//! Commands following merges, serialized per project with one newest waiting commit.

use crate::ids::{IssueId, ProjectId};
use crate::model::{Note, NoteKind, Stage};
use crate::{Effect, World};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// One merged commit and the issues its commands cover.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Run {
    /// The merged commit.
    pub commit: String,
    /// The commands at the time of the merge.
    pub commands: Vec<crate::flow::Run>,
    /// The issues waiting for this run.
    pub issues: BTreeSet<IssueId>,
}

/// A project's running and waiting commands and its unresolved failures.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Queue {
    /// The run in progress.
    pub running: Option<Run>,
    /// The newest merged commit waiting to run.
    pub waiting: Option<Run>,
    /// Issues a later passing run must close.
    pub failed: BTreeSet<IssueId>,
    /// The most recent failure's output tail.
    pub problem: Option<String>,
}

impl Queue {
    /// Whether no command or unresolved failure remains.
    pub fn is_empty(&self) -> bool {
        self.running.is_none()
            && self.waiting.is_none()
            && self.failed.is_empty()
            && self.problem.is_none()
    }
}

impl World {
    pub(crate) fn queue_after_merge(
        &mut self,
        issue: &IssueId,
        project: &ProjectId,
        commit: &str,
        out: &mut Vec<Effect>,
    ) {
        let commands = self.flow_of(project).0.after_merge();
        if commands.is_empty() {
            return;
        }
        let Some(p) = self.projects.get_mut(project) else {
            return;
        };
        self.issues
            .get_mut(issue)
            .expect("merged issue")
            .after_merge
            .insert(project.clone());
        let q = &mut p.after_merge;
        let mut run = Run {
            commit: commit.into(),
            commands,
            issues: BTreeSet::from([issue.clone()]),
        };
        if q.running.is_some() {
            if let Some(waiting) = q.waiting.take() {
                run.issues.extend(waiting.issues);
            }
            q.waiting = Some(run);
        } else {
            q.running = Some(run);
            out.push(Effect::RunAfterMerge {
                project: project.clone(),
            });
        }
    }

    pub(crate) fn after_merge_ran(
        &mut self,
        project: &ProjectId,
        commit: &str,
        passed: bool,
        output: &str,
    ) -> Vec<Effect> {
        let Some(p) = self.projects.get_mut(project) else {
            return Vec::new();
        };
        let q = &mut p.after_merge;
        if q.running.as_ref().is_none_or(|r| r.commit != commit) {
            return Vec::new();
        }
        let run = q.running.take().expect("running commit");
        let tail = crate::tests_changed::tail(output);
        let mut issues = run.issues;
        if passed {
            issues.append(&mut q.failed);
            q.problem = None;
        } else {
            q.failed.extend(issues.iter().cloned());
            q.problem = Some(format!("{commit}: {tail}"));
        }
        q.running = q.waiting.take();
        let mut out = Vec::new();
        if q.running.is_some() {
            out.push(Effect::RunAfterMerge {
                project: project.clone(),
            });
        }
        for id in issues {
            let Some(i) = self.issues.get_mut(&id) else {
                continue;
            };
            if passed {
                i.after_merge.remove(project);
                if i.after_merge.is_empty()
                    && i.stage == Stage::Merging
                    && i.pulls.keys().all(|p| i.merged.contains(p))
                {
                    i.stage = Stage::Done;
                    i.closed_by_loop = true;
                    out.push(Effect::Close { issue: id.clone() });
                }
            } else {
                i.closed_by_loop = false;
                out.push(Effect::Reopen { issue: id.clone() });
            }
            let outcome = if passed { "passed" } else { "failed" };
            let text = format!(
                "After-merge commands {outcome} in {project} at {commit}; this run covers {id}:\n{tail}"
            );
            self.command_result(&id, project, commit, "after-merge", text);
        }
        out
    }

    pub(crate) fn command_result(
        &mut self,
        id: &IssueId,
        project: &ProjectId,
        commit: &str,
        kind: &str,
        text: String,
    ) -> String {
        let hash = Sha256::digest(format!("{kind}:{project}:{commit}:{id}").as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let key = format!(
            "{}-{}-{}-{}-{}",
            &hash[..8],
            &hash[8..12],
            &hash[12..16],
            &hash[16..20],
            &hash[20..32]
        );
        self.notes.entry(key.clone()).or_insert(Note {
            id: key.clone(),
            issue: id.clone(),
            kind: NoteKind::Result,
            by: None,
            stage: None,
            round: None,
            step: None,
            session: None,
            heads: BTreeMap::from([(project.clone(), commit.into())]),
            replaces: None,
            at: self.applied,
            at_ms: self.activity.as_of_ms().unwrap_or_default(),
            text,
        });
        key
    }

    /// The current after-merge failures, for the problem and notify channels.
    pub fn after_merge_problems(&self) -> BTreeMap<String, String> {
        self.projects
            .values()
            .filter_map(|p| {
                p.after_merge
                    .problem
                    .as_ref()
                    .map(|line| (format!("after merge of {}", p.id), line.clone()))
            })
            .collect()
    }

    pub(crate) fn after_merge_again(&self) -> Vec<Effect> {
        self.projects
            .values()
            .filter(|p| p.after_merge.running.is_some())
            .map(|p| Effect::RunAfterMerge {
                project: p.id.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Event;

    fn project(w: &mut World, name: &str, run: bool) -> ProjectId {
        let id = ProjectId::new(name);
        w.apply(&Event::ProjectAdded {
            project: id.clone(),
            tracker: "fake".into(),
            name: format!("ankh-morpork/{name}"),
            code_host: None,
            repo: None,
        });
        if run {
            w.apply(&Event::ProjectFileRead { project: id.clone(), commit: "c0".into(), text: None,
                briefs: BTreeMap::from([(crate::flow::FILE.into(), "[[stage]]\nname = 'merge'\nmerge = true\n[[stage]]\nname = 'deploy'\nafter = 'build'\nrun = 'make deploy'\non = 'morpork'\n[[stage]]\nname = 'build'\nafter = 'merge'\nrun = 'make build'\non = 'morpork'\n".into())]) });
        }
        id
    }

    fn sync(w: &mut World, project: &ProjectId, n: &str) -> IssueId {
        let issue = IssueId::new(&project.0, n);
        w.apply(&Event::IssueSynced {
            issue: issue.clone(),
            title: format!("Light lamp {n}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 0,
            from_outside: false,
            closed: false,
        });
        issue
    }

    fn merge(w: &mut World, project: &ProjectId, n: &str) -> Vec<Effect> {
        let issue = sync(w, project, n);
        let i = w.issues.get_mut(&issue).expect("issue");
        i.stage = Stage::Merging;
        i.pulls.insert(project.clone(), n.into());
        w.apply(&Event::Merged {
            issue,
            repo: Some(project.clone()),
            commit: Some(format!("c{n}")),
        })
    }

    #[test]
    fn after_merge_coalesces_waiting_commits_and_closes_only_after_success() {
        for passed in [true, false] {
            let mut w = World::default();
            let p = project(&mut w, "watch", true);
            let other = project(&mut w, "guild", false);
            let run = Effect::RunAfterMerge { project: p.clone() };
            let id = |n| IssueId::new("watch", n);
            let parent = sync(&mut w, &p, "5");
            let split = w.issues.get_mut(&parent).unwrap();
            split.stage = Stage::Ready;
            split.pieces = vec![id("1"), id("3")];
            assert_eq!(merge(&mut w, &p, "1"), vec![run.clone()]);
            assert!(merge(&mut w, &p, "2").is_empty());
            assert!(merge(&mut w, &p, "3").is_empty());
            let q = &w.projects[&p].after_merge;
            for run in [&q.running, &q.waiting].into_iter().flatten() {
                assert_eq!(
                    run.commands
                        .iter()
                        .map(|c| c.command.as_str())
                        .collect::<Vec<_>>(),
                    ["make build", "make deploy"]
                );
            }
            assert_eq!(q.waiting.as_ref().expect("waiting").commit, "c3");
            assert_eq!(
                q.waiting.as_ref().expect("waiting").issues,
                BTreeSet::from([id("2"), id("3")])
            );
            assert_eq!(
                merge(&mut w, &other, "4"),
                vec![Effect::Close {
                    issue: IssueId::new("guild", "4")
                }]
            );
            assert!(
                !w.missing()
                    .start
                    .iter()
                    .any(|e| matches!(e, Effect::Merge { .. }))
            );
            let event = Event::AfterMergeRan {
                project: p.clone(),
                commit: "c1".into(),
                passed,
                tail: "last output line".into(),
            };
            let out = w.apply(&event);
            assert_eq!(w.issues[&parent].stage, Stage::Ready);
            assert_eq!(out.iter().filter(|e| **e == run).count(), 1);
            assert_eq!(out.contains(&Effect::Close { issue: id("1") }), passed);
            assert_eq!(out.contains(&Effect::Reopen { issue: id("1") }), !passed);
            assert_eq!(
                w.notes.values().any(|n| n.kind == NoteKind::Result
                    && n.text.contains("failed")
                    && n.text.contains("last output line")),
                !passed
            );
            assert_eq!(w.after_merge_problems().is_empty(), passed);
            assert!(
                w.apply(&event).is_empty(),
                "a repeated completion does nothing"
            );
            let (w, out) = w.replay_onto(&[Event::AfterMergeRan {
                project: p.clone(),
                commit: "c3".into(),
                passed: true,
                tail: "done".into(),
            }]);
            assert_eq!(w.issues[&parent].stage, Stage::Done);
            let close = Effect::Close { issue: parent };
            assert_eq!(out.iter().filter(|e| **e == close).count(), 1);
            assert_eq!(
                out.iter()
                    .filter(|e| matches!(e, Effect::Close { .. }))
                    .count(),
                if passed { 3 } else { 4 }
            );
            for n in ["1", "2", "3"] {
                assert_eq!(w.issues[&id(n)].stage, Stage::Done);
                assert!(w.issues[&id(n)].closed_by_loop);
            }
            assert!(w.notes.values().any(|n| n.issue == id("2")
                && n.text.contains("passed")
                && n.heads.get(&p).is_some_and(|c| c == "c3")));
            assert!(w.after_merge_problems().is_empty());
            assert!(w.projects[&p].after_merge.running.is_none());
            assert!(w.after_merge_again().is_empty());
        }
    }
}
