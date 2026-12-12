//! One issue at a time checks its change and merges in each repository.

use crate::ids::{IssueId, ProjectId};
use crate::model::{Issue, Stage};
use crate::{Effect, World};
use std::collections::BTreeMap;

/// A project's current check, held until this issue merges or leaves merging.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MergeCheck {
    /// The issue holding the worktree.
    pub issue: IssueId,
    /// The pull request head under review.
    pub head: String,
    /// The default branch head the check passed on, absent while running.
    pub main: Option<String>,
    #[serde(default)]
    pub execution: u32,
    #[serde(default)]
    pub attempt: u32,
}

impl World {
    fn next_merge(&self, i: &Issue) -> Option<ProjectId> {
        self.repos_of(i)
            .into_iter()
            .find(|r| i.pulls.contains_key(r) && !i.merged.contains(r))
    }

    pub(crate) fn index_merge_command(&mut self, repo: &ProjectId) {
        if let Some(run) = self.flow_of(repo).0.merge_check() {
            self.merge_commands.insert(repo.clone(), run);
        } else {
            self.merge_commands.remove(repo);
            if !self.issue_flows_enabled()
                && let Some(p) = self.projects.get_mut(repo)
            {
                p.merge_check = None;
            }
        }
    }

    /// The work still owed on a daemon merge, including after a restart.
    pub fn merge_action(&self, i: &Issue) -> Option<Effect> {
        let issue = i.id.clone();
        if let Some(repo) = self.next_merge(i)
            && self.merge_command(&i.id, &repo).is_some()
        {
            let check = self.projects.get(&repo)?.merge_check.as_ref()?;
            if check.issue != issue || i.heads.get(&repo).map_or("", String::as_str) != check.head {
                return None;
            }
            if check.main.is_none() {
                return Some(Effect::RunMergeCheck { issue, repo });
            }
        }
        Some(Effect::Merge { issue })
    }

    pub(crate) fn settle_merge_checks(&mut self, out: &mut Vec<Effect>) {
        if !self.issue_flows_enabled() && self.merge_commands.is_empty() {
            return;
        }
        let mut waiting: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for i in self.issues.values().filter(|i| i.stage == Stage::Merging) {
            if let Some(repo) = self.next_merge(i)
                && self.merge_command(&i.id, &repo).is_some()
                && !self.person_merges(&i.id)
                && !self.paused(i)
            {
                waiting.entry(repo).or_default().push(i);
            }
        }
        for (repo, p) in &self.projects {
            if p.merge_check.is_some() {
                waiting.entry(repo.clone()).or_default();
            }
        }
        for (ref repo, candidates) in waiting {
            let Some(p) = self.projects.get(repo) else {
                continue;
            };
            if let Some(check) = &p.merge_check
                && candidates.iter().any(|i| {
                    check.issue == i.id
                        && check.execution == i.selection.merge_execution
                        && i.heads.get(repo).map_or("", String::as_str) == check.head
                })
            {
                continue;
            }
            let next = candidates.into_iter().min_by_key(|i| {
                i.group
                    .as_ref()
                    .and_then(|g| self.groups.get(g))
                    .map(|g| self.rank(g, i))
                    .unwrap_or_else(|| (usize::MAX, usize::MAX, i.order, i.id.key.clone()))
            });
            self.projects.get_mut(repo).expect("project").merge_check = next.map(|i| {
                out.push(Effect::RunMergeCheck {
                    issue: i.id.clone(),
                    repo: repo.clone(),
                });
                MergeCheck {
                    issue: i.id.clone(),
                    head: i.heads.get(repo).cloned().unwrap_or_default(),
                    main: None,
                    execution: i.selection.merge_execution,
                    attempt: 0,
                }
            });
        }
        out.retain(|e| match e {
            Effect::Merge { issue } => self.merge_action(&self.issues[issue]).as_ref() == Some(e),
            _ => true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NoteKind;
    use crate::{Event, Verdict};

    fn watch() -> World {
        let mut w = World::default();
        let project = ProjectId::new("watch");
        w.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::ProjectFileRead {
            project,
            commit: "c0".into(),
            text: None,
            briefs: [(
                crate::flow::FILE.into(),
                "[[stage]]\nname='merge'\nmerge=true\ncheck='make check'".into(),
            )]
            .into(),
        });
        w
    }

    fn ready(w: &mut World, issue: &IssueId) -> Vec<Effect> {
        w.apply(&Event::IssueSynced {
            issue: issue.clone(),
            title: "Light the lamps".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        w.issues.get_mut(issue).unwrap().stage = Stage::Working;
        w.apply(&Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some(issue.key.clone()),
            pulls: BTreeMap::new(),
            replies: vec![],
            tests: None,
        });
        w.apply(&Event::PullHead {
            issue: issue.clone(),
            repo: issue.project.clone(),
            number: issue.key.clone(),
            head: "feed".into(),
        });
        w.apply(&Event::ChecksFinished {
            issue: issue.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        });
        w.apply(&Event::ReviewFinished {
            issue: issue.clone(),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
            size: None,
            opened: None,
            took_ms: None,
        })
    }

    fn run(issue: &IssueId) -> Effect {
        Effect::RunMergeCheck {
            issue: issue.clone(),
            repo: issue.project.clone(),
        }
    }

    fn checked(issue: &IssueId, main: &str, passed: bool) -> Event {
        Event::MergeCheckRan {
            execution: 0,
            attempt: 0,
            issue: issue.clone(),
            repo: issue.project.clone(),
            head: "feed".into(),
            main: main.into(),
            passed,
            tail: "bell failed to ring".into(),
        }
    }

    #[test]
    fn a_merge_check_runs_before_the_merge_and_a_failure_sends_the_issue_back() {
        let mut w = watch();
        let first = IssueId::new("watch", "12");
        let second = IssueId::new("watch", "11");
        assert_eq!(ready(&mut w, &first), [run(&first)]);
        w.projects.get_mut(&first.project).unwrap().merge_check = None;
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert_eq!(w.missing().start, [run(&first)]);
        assert!(ready(&mut w, &second).is_empty());
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert_eq!(w.missing().start, [run(&first)]);
        assert!(w.apply(&checked(&second, "c0", true)).is_empty());
        assert_eq!(
            w.apply(&checked(&first, "c0", true)),
            [Effect::Merge {
                issue: first.clone()
            }]
        );
        assert_eq!(
            w.missing().start,
            [Effect::Merge {
                issue: first.clone()
            }]
        );
        w = World::from_loaded(w.objects(), w.catalog.clone());
        assert_eq!(
            w.missing().start,
            [Effect::Merge {
                issue: first.clone()
            }]
        );
        let next = w.apply(&Event::Merged {
            issue: first.clone(),
            repo: Some(first.project.clone()),
            commit: Some("c1".into()),
        });
        assert!(next.contains(&run(&second)));
        assert_eq!(w.missing().start, [run(&second)]);
        let failed = checked(&second, "c1", false);
        let out = w.apply_at(42, &failed);
        let i = &w.issues[&second];
        assert_eq!(i.stage, Stage::Fixing { round: 1 });
        assert!(i.fix_keeps_round);
        assert_eq!(i.send_backs, 1);
        assert!(
            matches!(&out[..], [Effect::RequestFix { issue, points }] if *issue == second && *points == i.fix && points[0].contains("make check") && points[0].contains("feed") && points[0].contains("c1")),
            "{out:?}"
        );
        assert!(
            matches!(w.notes_on(&second).as_slice(), [note] if note.kind == NoteKind::Result && note.at_ms == 42 && note.text.ends_with("bell failed to ring"))
        );
        assert!(w.projects[&second.project].merge_check.is_none());
        assert!(w.apply(&failed).is_empty());
        assert_eq!(w.notes_on(&second).len(), 1);

        let mut w = watch();
        w.apply(&Event::SettingSet {
            scope: crate::settings::Scope::Global,
            role: None,
            key: "merged_by".into(),
            value: crate::settings::Value::Text("person".into()),
            by: "person".into(),
        });
        assert!(ready(&mut w, &first).is_empty());
        assert!(w.projects[&first.project].merge_check.is_none());
        assert!(w.missing().start.is_empty());
    }

    #[test]
    fn main_moving_before_the_merge_runs_the_check_again() {
        let mut w = watch();
        let id = IssueId::new("watch", "12");
        let next = IssueId::new("watch", "11");
        w.apply(&Event::IssueFlowsEnabled);
        w.apply(&crate::flow::tests::saved(
            &id,
            serde_json::json!([
                {"name":"land","merge":true,"check":"make bell","on":"quirm","timeout_minutes":3}
            ]),
            1,
        ));
        let result = |main: &str, attempt, passed| {
            let mut event = checked(&id, main, passed);
            if let Event::MergeCheckRan {
                execution,
                attempt: serial,
                ..
            } = &mut event
            {
                *execution = 1;
                *serial = attempt;
            }
            event
        };
        assert_eq!(ready(&mut w, &id), [run(&id)]);
        assert_eq!(
            w.apply(&result("c0", 0, true)),
            [Effect::Merge { issue: id.clone() }]
        );
        w.apply(&crate::flow::tests::saved(&id, serde_json::json!(null), 2));
        let pinned = w.merge_command(&id, &id.project).unwrap();
        assert_eq!(pinned.command, "make bell");
        assert_eq!(pinned.on.0, "quirm");
        assert_eq!(pinned.timeout_minutes, 3);
        assert!(ready(&mut w, &next).is_empty());
        let moved = Event::MainMovedBeforeMerge {
            issue: id.clone(),
            repo: id.project.clone(),
            main: "c1".into(),
        };
        assert_eq!(w.apply(&moved), [run(&id)]);
        assert!(w.apply(&result("c0", 0, true)).is_empty());
        assert_eq!(w.missing().start, [run(&id)]);
        assert!(w.apply(&moved).is_empty());
        assert_eq!(
            w.apply(&result("c1", 1, true)),
            [Effect::Merge { issue: id.clone() }]
        );
        assert!(w.apply(&moved).is_empty());
        let out = w.apply(&Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: id.key.clone(),
            head: "cafe".into(),
        });
        assert!(out.contains(&run(&next)));
        assert!(w.apply(&result("c1", 1, false)).is_empty());
        assert_eq!(w.issues[&id].stage, Stage::InReview { round: 1 });
        assert!(w.notes_on(&id).is_empty());
    }
}
