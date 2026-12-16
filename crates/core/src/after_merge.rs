//! Commands following merges, one stage at a time in each project.

#[cfg(test)]
#[cfg(test)]
use temet_work_world::after_merge::SCANS;

#[cfg(test)]
#[cfg(test)]
use temet_work_model::after_merge::Due;
pub use temet_work_model::after_merge::{Queue, Run};

#[cfg(test)]
#[cfg(test)]
use crate::ids::{IssueId, ProjectId};
#[cfg(test)]
#[cfg(test)]
use crate::model::{NoteKind, Stage};
#[cfg(test)]
#[cfg(test)]
use crate::{Effect, World};
#[cfg(test)]
#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
pub(crate) mod tests {
    use crate::command::Commands as _;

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
        w.apply(&synced(&issue));
        issue
    }

    fn synced(issue: &IssueId) -> Event {
        Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: format!("Light lamp {}", issue.key),
            milestone: None,
            depends_on: Vec::new(),
            order: 0,
            from_outside: false,
            closed: false,
        }
    }

    pub(crate) fn merge(w: &mut World, project: &ProjectId, n: &str) -> Vec<Effect> {
        let issue = sync(w, project, n);
        let i = w.issues.get_mut(&issue).expect("issue");
        i.stage = Stage::Merging;
        i.pulls.insert(project.clone(), n.into());
        w.apply(&Event::Merged {
            snapshot: None,
            issue,
            repo: Some(project.clone()),
            commit: Some(format!("c{n}")),
        })
    }

    pub(crate) fn start_named() -> (World, ProjectId) {
        let mut w = World::default();
        let p = project(&mut w, "watch", true);
        w.apply(&Event::IssueFlowsEnabled);
        w.apply(&Event::AfterMergeStagesEnabled);
        (w, p)
    }

    fn merge_with(
        w: &mut World,
        p: &ProjectId,
        key: &str,
        stages: serde_json::Value,
        head: &str,
    ) -> Vec<Effect> {
        let id = sync(w, p, key);
        w.apply(&crate::flow::tests::saved(&id, stages, 1));
        let i = w.issues.get_mut(&id).unwrap();
        i.stage = Stage::Merging;
        i.pulls.insert(p.clone(), key.into());
        w.apply(&Event::Merged {
            snapshot: None,
            issue: id,
            repo: Some(p.clone()),
            commit: Some(head.into()),
        })
    }

    pub(crate) fn outcome(w: &World, p: &ProjectId, passed: bool) -> Event {
        let q = &w.projects[p].after_merge;
        Event::AfterMergeRan {
            key: q.execution_key(p),
            project: p.clone(),
            commit: q.running.as_ref().unwrap().commit.clone(),
            passed,
            tail: if passed {
                "ok".into()
            } else {
                format!("hidden\n{}failure", "long output\n".repeat(400))
            },
        }
    }

    #[test]
    fn a_workflow_stop_keeps_its_second_command_across_recovery_and_another_merge() {
        let (mut w, p) = start_named();
        let id = IssueId::new("watch", "12");
        let other = IssueId::new("watch", "13");
        let stages = serde_json::json!([
            {"name":"land","merge":true},
            {"name":"deploy","run":"make deploy","on":"morpork"},
            {"name":"verify","run":"make verify","on":"morpork","after":"deploy"}
        ]);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        assert_eq!(
            merge_with(&mut w, &p, "12", stages.clone(), "first"),
            std::slice::from_ref(&dispatch)
        );
        let mut policy = w.workflows[&id].clone();
        policy.until = Some("deploy".into());
        policy.at_ms = 2;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        let deploy = outcome(&w, &p, true);
        assert!(w.apply(&deploy).is_empty());
        assert!(w.projects[&p].after_merge.running.is_none());
        assert!(w.after_merge_again().is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert_eq!(
            w.projects[&p].after_merge.waiting_stage(&id),
            Some("verify")
        );
        assert!(w.after_merge_again().is_empty());
        let view = crate::view::View::new(&w, &Default::default());
        let row = view.issues.iter().find(|i| i.id == id.to_string()).unwrap();
        assert_eq!(row.workflow_stop_state, crate::view::StopState::At);
        assert!(row.waits.iter().any(|w| w.words == "stopped at deploy"));
        assert_eq!(
            merge_with(&mut w, &p, "13", stages, "second"),
            std::slice::from_ref(&dispatch)
        );
        let peer = IssueId::new("watch", "14");
        let siblings = serde_json::json!([
            {"name":"land","merge":true},
            {"name":"publish","run":"make publish","on":"morpork","after":"land"},
            {"name":"verify","run":"make verify","on":"morpork","after":"land"}
        ]);
        assert!(merge_with(&mut w, &p, "14", siblings, "third").is_empty());
        let mut sibling = w.workflows[&peer].clone();
        sibling.until = Some("verify".into());
        sibling.at_ms = 2;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: sibling.clone()
            })
            .is_empty()
        );
        let second = outcome(&w, &p, true);
        assert_eq!(w.apply(&second), std::slice::from_ref(&dispatch));
        let verify = outcome(&w, &p, true);
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().issues,
            BTreeSet::from([other.clone(), peer.clone()])
        );
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("verify"));
        assert_eq!(q.executions(&peer).collect::<Vec<_>>(), [("verify", false)]);
        assert_eq!(outcome(&w, &p, true), verify);
        assert_eq!(w.apply(&verify), [Effect::Close { issue: other }]);
        assert!(w.apply(&verify).is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.executions(&peer).collect::<Vec<_>>(), [("verify", true)]);
        assert_eq!(q.waiting_stage(&peer), Some("publish"));
        assert!(q.running.is_none());
        sibling.until = None;
        sibling.at_ms = 3;
        let publish = Event::WorkflowSet { workflow: sibling };
        assert_eq!(w.apply(&publish), std::slice::from_ref(&dispatch));
        assert!(w.apply(&publish).is_empty());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("publish"));
        assert_eq!(
            q.running.as_ref().unwrap().commands[0].command,
            "make publish"
        );
        let published = outcome(&w, &p, true);
        assert_eq!(w.apply(&published), [Effect::Close { issue: peer }]);
        assert!(w.apply(&published).is_empty());
        assert_ne!(w.issues[&id].stage, Stage::Done);
        policy.until = None;
        policy.at_ms = 1;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        policy.at_ms = 3;
        policy.runs = false;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        assert!(w.missing().start.is_empty());
        policy.at_ms = 4;
        policy.runs = true;
        let mut missed = w.clone();
        missed.workflows.insert(id.clone(), policy.clone());
        let recovered = World::from_loaded(missed.objects(), Default::default());
        let release = Event::WorkflowSet { workflow: policy };
        let mut issue_owner = w.clone();
        issue_owner.claims = Some(crate::Claims {
            issues: [id.clone()].into(),
            ..Default::default()
        });
        assert!(issue_owner.apply(&release).is_empty());
        assert_eq!(w.apply(&release), std::slice::from_ref(&dispatch));
        assert_eq!(
            w.projects[&p].after_merge,
            recovered.projects[&p].after_merge
        );
        assert_eq!(
            w.start_machine(&dispatch),
            Some(crate::ids::MachineId::new("morpork"))
        );
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().commit,
            "first"
        );
        assert!(w.apply(&release).is_empty());
        let last = outcome(&w, &p, true);
        assert_ne!(verify, last);
        assert!(w.apply(&verify).is_empty());
        assert_eq!(
            issue_owner.apply(&last),
            [Effect::Close { issue: id.clone() }]
        );
        assert!(issue_owner.apply(&last).is_empty());
        assert_eq!(w.apply(&last), [Effect::Close { issue: id.clone() }]);
        assert_eq!(w.issues[&id].stage, Stage::Done);
        assert!(w.projects[&p].after_merge.is_empty());
    }

    pub(crate) fn checkout(w: &mut World, project: &ProjectId) {
        w.apply(&Event::FolderAdded {
            folder: crate::ids::FolderId::new("watch-main"),
            project: project.clone(),
            machine: crate::ids::MachineId::new("morpork"),
            path: "/watch".into(),
            kind: crate::model::FolderKind::Main,
        });
    }

    fn requested_commands() {
        use crate::follow::tests::compare_start;
        use crate::world::tests::named;
        let (mut w, p) = start_named();
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let id = |key: &str| IssueId::new("watch", key);
        let definition = |prior: &str| Event::ProjectFileRead {
            project: p.clone(),
            commit: "fade".into(),
            text: None,
            briefs: [(
                crate::flow::FILE.into(),
                format!(
                    r#"[[stage]]
name="land"
merge=true
{prior}[[stage]]
name="deploy"
run="make deploy"
check="make check"
on="morpork"
[[stage]]
name="verify"
after="deploy"
run="make verify"
on="morpork"
"#
                ),
            )]
            .into(),
        };
        w.apply(&definition(""));
        let add = |w: &mut World, key: &str| {
            let Event::WorkflowSet { mut workflow } =
                crate::flow::tests::saved(&id(key), serde_json::Value::Null, 1)
            else {
                unreachable!()
            };
            workflow.runs = false;
            workflow.until = Some("land".into());
            w.apply(&Event::WorkflowSet { workflow });
            assert!(merge(w, &p, key).is_empty());
        };
        let start = |w: &mut World, key, name| {
            let request = w.events(None, &named(w, &id(key), name)).unwrap();
            assert_eq!(request.len(), 1);
            w.apply(&request[0])
        };
        add(&mut w, "1");
        let policy = w.workflows[&id("1")].clone();
        compare_start(&w, &id("1"), "deploy", "unavailable");
        checkout(&mut w, &p);
        let mut missing = w.clone();
        missing.projects.get_mut(&p).unwrap().after_merge.due[0]
            .commit
            .clear();
        compare_start(&missing, &id("1"), "deploy", "commit");
        compare_start(&w, &id("1"), "verify", "not due");
        compare_start(&w, &id("1"), "deploy", "");
        assert_eq!(
            start(&mut w, "1", "deploy"),
            std::slice::from_ref(&dispatch)
        );
        compare_start(&w, &id("1"), "deploy", "running");
        assert_eq!(
            w.start_machine(&dispatch),
            Some(crate::ids::MachineId::new("morpork"))
        );
        let first = outcome(&w, &p, true);
        for key in ["2", "3", "4"] {
            add(&mut w, key);
            if key != "4" {
                assert!(start(&mut w, key, "deploy").is_empty());
                compare_start(&w, &id(key), "deploy", "pending");
            }
        }
        let mut edited = w.clone();
        let mut edit = definition("[[stage]]\nname='build'\nrun='make build'\non='morpork'\n");
        if let Event::ProjectFileRead { commit, .. } = &mut edit {
            *commit = "bead".into();
        }
        assert!(edited.apply(&edit).is_empty());
        for key in ["2", "3"] {
            assert!(edited.issues[&id(key)].selection.start.is_none());
            compare_start(&edited, &id(key), "deploy", "not due");
            compare_start(&edited, &id(key), "build", "");
        }
        assert!(edited.apply(&first).is_empty());
        assert_eq!(
            start(&mut edited, "2", "build"),
            std::slice::from_ref(&dispatch)
        );
        assert_eq!(
            edited.projects[&p].after_merge.active_stage(),
            Some("build")
        );
        let built = outcome(&edited, &p, true);
        assert!(edited.apply(&built).is_empty());
        compare_start(&edited, &id("2"), "deploy", "");
        assert_eq!(
            start(&mut edited, "2", "deploy"),
            std::slice::from_ref(&dispatch)
        );
        assert!(!edited.workflows[&id("2")].runs);
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert_eq!(w.apply(&first), std::slice::from_ref(&dispatch));
        let run = w.projects[&p].after_merge.running.as_ref().unwrap();
        assert_eq!(run.issues, BTreeSet::from([id("2"), id("3")]));
        assert_eq!(run.commit, "c3");
        assert_eq!(run.commands[0].check.as_deref(), Some("make check"));
        assert!(w.apply(&first).is_empty());
        for (exit, reason) in [(9, "run"), (7, "check"), (124, "timed out")] {
            let mut failed = w.clone();
            let mut event = outcome(&failed, &p, false);
            if let Event::AfterMergeRan { tail, .. } = &mut event {
                *tail = format!("{reason} exit {exit}");
            }
            let out = failed.apply(&event);
            assert_eq!(out.len(), 2);
            for key in ["2", "3"] {
                assert!(out.contains(&Effect::Reopen { issue: id(key) }));
                let notes: Vec<_> = failed
                    .notes
                    .values()
                    .filter(|n| n.issue == id(key))
                    .collect();
                assert_eq!(notes.len(), 1);
                assert!(notes[0].text.contains(&format!("{reason} exit {exit}")));
            }
            assert!(
                failed
                    .after_merge_problems()
                    .values()
                    .any(|s| s.contains("deploy"))
            );
            assert!(failed.apply(&event).is_empty());
            assert!(failed.after_merge_again().is_empty());
        }
        let next = outcome(&w, &p, true);
        assert!(w.apply(&next).is_empty());
        assert_eq!(w.workflows[&id("1")], policy);
        compare_start(&w, &id("1"), "verify", "");
        assert_eq!(start(&mut w, "1", "verify"), [dispatch]);
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().commit,
            "c1"
        );
        let last = outcome(&w, &p, true);
        assert_eq!(w.apply(&last), [Effect::Close { issue: id("1") }]);
        assert!(w.apply(&last).is_empty());
        assert_eq!(w.issues[&id("4")].stage, Stage::Merging);
    }

    fn requested_area_commands() {
        use crate::follow::tests::compare_start;
        use crate::world::tests::named;
        let (mut w, watch) = start_named();
        let guild = project(&mut w, "guild", false);
        let area = ProjectId::new("city");
        let repos = vec![watch.clone(), guild.clone()];
        w.apply(&Event::AreaDefined {
            area: area.clone(),
            name: "Ankh-Morpork".into(),
            projects: repos.clone(),
            tracker: "fake".into(),
            tracker_name: "CITY".into(),
        });
        let issue = sync(&mut w, &area, "12");
        let Event::WorkflowSet { mut workflow } =
            crate::flow::tests::saved(&issue, serde_json::Value::Null, 1)
        else {
            unreachable!()
        };
        workflow.runs = false;
        w.apply(&Event::WorkflowSet { workflow });
        let targets = [(&watch, "morpork", "cafe"), (&guild, "ankh", "fade")];
        for (repo, machine, _) in targets {
            let text = format!(
                "[[stage]]\nname='land'\nmerge=true\n[[stage]]\nname='deploy'\nrun='make deploy'\non='{machine}'\n"
            );
            w.apply(&Event::ProjectFileRead {
                project: repo.clone(),
                commit: "bead".into(),
                text: None,
                briefs: [(crate::flow::FILE.into(), text)].into(),
            });
            w.apply(&Event::FolderAdded {
                folder: crate::ids::FolderId::new(format!("{repo}-main")),
                project: repo.clone(),
                machine: crate::ids::MachineId::new(machine),
                path: format!("/{repo}"),
                kind: crate::model::FolderKind::Main,
            });
        }
        let i = w.issues.get_mut(&issue).unwrap();
        i.stage = Stage::Merging;
        i.plan = Some(crate::model::Plan {
            repos,
            ..Default::default()
        });
        i.pulls.insert(watch.clone(), "1".into());
        i.pulls.insert(guild.clone(), "2".into());
        for (repo, _, commit) in targets {
            let effects = w.apply(&Event::Merged {
                snapshot: None,
                issue: issue.clone(),
                repo: Some(repo.clone()),
                commit: Some(commit.into()),
            });
            assert!(
                !effects
                    .iter()
                    .any(|e| matches!(e, Effect::RunAfterMerge { .. } | Effect::Close { .. }))
            );
            if repo == &watch {
                let mut writing = w.clone();
                let attempt = crate::model::MergeAttempt {
                    execution: writing.issues[&issue].selection.merge_execution,
                    serial: writing.applied,
                    repo: guild.clone(),
                    number: "2".into(),
                    head: "fade".into(),
                };
                writing.apply(&Event::MergeIssued {
                    issue: issue.clone(),
                    attempt: attempt.clone(),
                });
                let request = writing.events(None, &named(&writing, &issue, "deploy"));
                assert_eq!(
                    writing.apply(&request.unwrap()[0]),
                    [Effect::RunAfterMerge {
                        project: watch.clone()
                    }]
                );
                let selection = &writing.issues[&issue].selection;
                assert_eq!(selection.issued.as_ref(), Some(&attempt));
                assert_eq!(selection.merge_execution, attempt.execution);
            }
        }
        assert!(w.workflows[&issue].stages.is_none());
        assert!(w.issue_flow(&issue).stage_by_name("deploy").is_none());
        for (repo, machine, commit) in targets {
            compare_start(&w, &issue, "deploy", "");
            let events = w.events(None, &named(&w, &issue, "deploy")).unwrap();
            let dispatch = Effect::RunAfterMerge {
                project: repo.clone(),
            };
            assert_eq!(w.apply(&events[0]), std::slice::from_ref(&dispatch));
            assert_eq!(
                w.start_machine(&dispatch),
                Some(crate::ids::MachineId::new(machine))
            );
            assert_eq!(
                w.projects[repo]
                    .after_merge
                    .running
                    .as_ref()
                    .unwrap()
                    .commit,
                commit
            );
            compare_start(&w, &issue, "deploy", "running");
            let passed = outcome(&w, repo, true);
            let effects = w.apply(&passed);
            if repo == &watch {
                assert!(effects.is_empty());
                assert_eq!(w.issues[&issue].stage, Stage::Merging);
            } else {
                assert_eq!(
                    effects,
                    [Effect::Close {
                        issue: issue.clone()
                    }]
                );
                assert_eq!(w.issues[&issue].stage, Stage::Done);
            }
            assert!(w.apply(&passed).is_empty());
        }
    }

    fn named_failures() {
        use serde_json::json;
        let (mut w, p) = start_named();
        let id = |key| IssueId::new("watch", key);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let deploy =
            json!([{"name":"land","merge":true},{"name":"deploy","run":"deploy","on":"morpork"}]);
        let unrelated =
            json!([{"name":"land","merge":true},{"name":"status","run":"deploy","on":"morpork"}]);
        assert_eq!(
            merge_with(&mut w, &p, "1", deploy.clone(), "c"),
            std::slice::from_ref(&dispatch)
        );
        assert!(merge_with(&mut w, &p, "2", unrelated, "c").is_empty());
        let failed = outcome(&w, &p, false);
        let mut bad = failed.clone();
        if let Event::AfterMergeRan { key, .. } = &mut bad {
            *key = None;
        }
        let before = w.projects[&p].after_merge.clone();
        assert!(w.apply(&bad).is_empty());
        assert_eq!(before, w.projects[&p].after_merge);
        assert_eq!(
            w.apply_at(11, &failed),
            [dispatch.clone(), Effect::Reopen { issue: id("1") }]
        );
        assert_eq!(w.projects[&p].after_merge.active_stage(), Some("status"));
        let problem = &w.after_merge_problems()["after merge of watch"];
        assert!(
            problem.starts_with("deploy at c: ")
                && problem.ends_with("failure")
                && !problem.contains("hidden")
        );
        assert!(problem.lines().count() <= 30 && problem.len() <= 4120);
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert!(w.apply(&failed).is_empty());
        let success = outcome(&w, &p, true);
        assert_eq!(w.apply_at(14, &success), [Effect::Close { issue: id("2") }]);
        assert_eq!(w.projects[&p].after_merge.failed, BTreeSet::from([id("1")]));
        assert_eq!(w.issues[&id("1")].stage, Stage::Merging);
        assert!(!w.after_merge_problems().is_empty());
        assert!(w.after_merge_again().is_empty());
        assert_eq!(merge_with(&mut w, &p, "3", deploy.clone(), "c"), [dispatch]);
        let last = outcome(&w, &p, true);
        assert!(w.apply(&failed).is_empty());
        assert!(w.apply(&success).is_empty());
        let mut replay = w.clone();
        let closes = w.apply_at(17, &last);
        assert_eq!(
            closes,
            [
                Effect::Close { issue: id("1") },
                Effect::Close { issue: id("3") }
            ]
        );
        assert_eq!(replay.replay_event_at(17, &last), closes);
        assert_eq!(w.notes, replay.notes);
        assert!(w.apply(&last).is_empty());
        assert!(w.after_merge_problems().is_empty());
        let notes: Vec<_> = w.notes.values().filter(|n| n.issue == id("1")).collect();
        assert_eq!(notes.len(), 2);
        assert!(notes.iter().all(|n| n.heads[&p] == "c"
            && n.text.contains("deploy")
            && !n.text.contains("hidden")));
        assert!(
            notes
                .iter()
                .any(|n| n.at_ms == 11 && n.text.contains("failed"))
        );
        assert!(
            notes
                .iter()
                .any(|n| n.at_ms == 17 && n.text.contains("passed"))
        );
        assert!(w.projects[&p].after_merge.is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert_eq!(w.projects[&p].after_merge.serial, 3);
        merge_with(&mut w, &p, "4", deploy, "c");
        assert_eq!(w.projects[&p].after_merge.serial, 4);
        assert!(w.apply(&last).is_empty());
    }

    fn named_order() {
        use serde_json::json;
        let (mut w, p) = start_named();
        let id = |key| IssueId::new("watch", key);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let parent = sync(&mut w, &p, "9");
        let i = w.issues.get_mut(&parent).unwrap();
        i.stage = Stage::Ready;
        i.pieces = vec![id("1"), id("2"), id("3")];
        assert_eq!(merge(&mut w, &p, "1"), std::slice::from_ref(&dispatch));
        let first = outcome(&w, &p, true);
        let stages = json!([{"name":"land","merge":true},{"name":"deploy","run":"make deploy","on":"morpork"},
            {"name":"verify","run":"make verify","on":"morpork","after":"deploy"}]);
        assert!(merge_with(&mut w, &p, "2", stages, "c2").is_empty());
        let short = json!([{"name":"land","merge":true},{"name":"deploy","run":"make deploy","on":"morpork"}]);
        assert!(merge_with(&mut w, &p, "3", short, "c3").is_empty());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("build"));
        assert_eq!(
            q.running.as_ref().unwrap().issues,
            BTreeSet::from([id("1")])
        );
        assert_eq!(q.running.as_ref().unwrap().commands.len(), 1);
        assert_eq!(w.apply(&first), std::slice::from_ref(&dispatch));
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("deploy"));
        let run = q.running.as_ref().unwrap();
        assert_eq!(run.commit, "c3");
        assert_eq!(run.issues, BTreeSet::from([id("1"), id("2"), id("3")]));
        let deploy = outcome(&w, &p, true);
        let Event::WorkflowSet { workflow } = crate::flow::tests::saved(
            &id("2"),
            json!([
            {"name":"land","merge":true},
            {"name":"ship","run":"different","on":"morpork"},
            {"name":"verify","run":"new check","on":"morpork","after":"ship"}]),
            2,
        ) else {
            unreachable!()
        };
        w.apply(&Event::WorkflowRenamed {
            workflow,
            renames: BTreeMap::from([("deploy".into(), "ship".into())]),
        });
        assert_eq!(outcome(&w, &p, true), deploy);
        assert!(w.apply(&first).is_empty());
        assert_eq!(
            w.apply(&deploy),
            [
                dispatch,
                Effect::Close { issue: id("1") },
                Effect::Close { issue: id("3") }
            ]
        );
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("verify"));
        let run = q.running.as_ref().unwrap();
        assert_eq!(run.commit, "c3");
        assert_eq!(run.commands[0].command, "new check");
        assert_eq!(w.issues[&parent].stage, Stage::Ready);
        assert!(w.apply(&deploy).is_empty());
        let last = outcome(&w, &p, true);
        let out = w.apply(&last);
        assert!(out.contains(&Effect::Close { issue: id("2") }));
        assert_eq!(
            out.iter()
                .filter(|e| matches!(e,Effect::Close{issue} if *issue==parent))
                .count(),
            1
        );
        assert!(w.apply(&last).is_empty());
        let none = json!([{"name":"land","merge":true}]);
        assert_eq!(
            merge_with(&mut w, &p, "4", none, ""),
            [Effect::Close { issue: id("4") }]
        );
        assert!(w.projects[&p].after_merge.is_empty());
    }

    fn restored_batches() {
        use serde_json::json;
        let mut w = World::default();
        let p = project(&mut w, "watch", false);
        for key in ["1", "2", "3"] {
            let id = sync(&mut w, &p, key);
            let item = w.issues.get_mut(&id).unwrap();
            item.stage = Stage::Merging;
            item.after_merge.insert(p.clone());
        }
        let queue:Queue=serde_json::from_value(json!({
            "running":{"commit":"first","commands":[
                {"command":"prepare","on":"ankh","timeout_minutes":4},
                {"command":"ring","on":"watch","timeout_minutes":5}],
                "issues":[{"project":"watch","key":"1"}]},
            "waiting":{"commit":"last","commands":[{"command":"ship","on":"watch","timeout_minutes":5}],
                "issues":[{"project":"watch","key":"2"}]},
            "failed":[{"project":"watch","key":"3"}],"problem":"not ready"
        })).unwrap();
        w.projects.get_mut(&p).unwrap().after_merge = queue;
        let old: Event = serde_json::from_value(
            json!({"AfterMergeRan":{"project":"watch","commit":"first","passed":true,"tail":"ok"}}),
        )
        .unwrap();
        let mut replay = w.clone();
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let out = replay.apply(&old);
        assert!(out.contains(&dispatch));
        assert_eq!(
            out.iter()
                .filter(|e| matches!(e, Effect::Close { .. }))
                .count(),
            2
        );
        assert!(replay.apply(&old).is_empty());
        assert!(replay.projects[&p].after_merge.problem.is_none());
        w.apply(&Event::IssueFlowsEnabled);
        w.apply(&Event::AfterMergeStagesEnabled);
        let first = outcome(&w, &p, true);
        assert_eq!(w.apply(&first), std::slice::from_ref(&dispatch));
        assert!(w.apply(&old).is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert!(w.apply(&first).is_empty());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.slot(), 1);
        assert_eq!(
            q.running.as_ref().unwrap().commands[q.slot()].command,
            "ring"
        );
        let second = outcome(&w, &p, true);
        assert_ne!(first, second);
        assert_eq!(
            w.apply(&second),
            [
                dispatch,
                Effect::Close {
                    issue: IssueId::new("watch", "1")
                }
            ]
        );
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.slot(), 0);
        assert_eq!(q.running.as_ref().unwrap().commit, "last");
        assert_eq!(q.running.as_ref().unwrap().commands[0].command, "ship");
        assert!(w.apply(&second).is_empty());
        let end = outcome(&w, &p, true);
        assert_eq!(
            w.apply(&end),
            [Effect::Close {
                issue: IssueId::new("watch", "2")
            }]
        );
        assert!(w.after_merge_again().is_empty());
        assert!(
            w.projects[&p]
                .after_merge
                .failed
                .contains(&IssueId::new("watch", "3"))
        );
    }

    fn compatible_steps() {
        use crate::ids::MachineId;
        let command = crate::flow::Run {
            command: "deploy".into(),
            on: MachineId::new("ankh"),
            check: Some("verify".into()),
            timeout_minutes: 4,
        };
        let (w, p) = start_named();
        for change in ["command", "check", "machine", "timeout", "name", "none"] {
            let mut other = command.clone();
            let mut stage = "ship";
            match change {
                "command" => other.command = "make".into(),
                "check" => other.check = None,
                "machine" => other.on = MachineId::new("watch"),
                "timeout" => other.timeout_minutes = 5,
                "name" => stage = "send",
                _ => {}
            }
            let mut q = w.projects[&p].after_merge.clone();
            for (id, action, n) in [
                ("1", ("ship".to_string(), command.clone()), 1),
                ("2", (stage.to_string(), other), 2),
            ] {
                q.due.push(Due {
                    issue: IssueId::new("watch", id),
                    commit: id.into(),
                    covered_at: n,
                    completed: BTreeSet::new(),
                    remaining: vec![action],
                    problem: None,
                    fixed: false,
                });
            }
            let mut out = Vec::new();
            q.admit(&p, &mut out, |_, _| true);
            let run = q.running.unwrap();
            assert_eq!(out.len(), 1, "{change}");
            assert_eq!(
                run.issues.len(),
                if change == "none" { 2 } else { 1 },
                "{change}"
            );
            assert_eq!(
                run.commit,
                if change == "none" { "2" } else { "1" },
                "{change}"
            );
        }
    }

    fn claims_and_repositories() {
        use crate::{Host, Outcome, Part};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        struct Calls(Arc<AtomicUsize>);
        impl Part for Calls {
            fn id(&self) -> &'static str {
                "after_merge"
            }
            fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
                if matches!(effect, Effect::RunAfterMerge { .. }) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                    Outcome::done()
                } else {
                    Outcome::NotMine
                }
            }
        }
        let (mut w, p) = start_named();
        let other = project(&mut w, "guild", true);
        let issue = sync(&mut w, &p, "9");
        let i = w.issues.get_mut(&issue).unwrap();
        i.stage = Stage::Merging;
        i.pulls.insert(p.clone(), "first".into());
        i.pulls.insert(other.clone(), "second".into());
        for repo in [&p, &other] {
            let event = Event::Merged {
                snapshot: None,
                issue: issue.clone(),
                repo: Some(repo.clone()),
                commit: Some("head".into()),
            };
            assert_eq!(
                w.apply(&event),
                [Effect::RunAfterMerge {
                    project: repo.clone()
                }]
            );
            assert!(w.apply(&event).is_empty());
        }
        assert_ne!(outcome(&w, &p, true), outcome(&w, &other, true));
        let recover = |mut world: World, claimed: bool, calls: usize| {
            if !claimed {
                world.claims = Some(Default::default());
            }
            let count = Arc::new(AtomicUsize::new(0));
            let mut host = Host::new(world, vec![Box::new(Calls(count.clone()))]);
            for now in [1, 2, 3] {
                host.recover(now).unwrap();
                assert!(host.take_batch().is_empty());
            }
            assert_eq!(count.load(Ordering::SeqCst), calls);
        };
        let (mut stopped, repo) = start_named();
        let member = IssueId::new("watch", "12");
        let m = crate::ids::MilestoneId::new("2");
        let run = |until: Option<&str>| Event::MilestoneRunSet {
            project: repo.clone(),
            milestone: m.clone(),
            action: crate::milestone_run::Action::Run,
            until: None,
            until_stage: until.map(str::to_owned),
        };
        let dispatch = Effect::RunAfterMerge {
            project: repo.clone(),
        };
        assert_eq!(
            merge(&mut stopped, &repo, "12"),
            std::slice::from_ref(&dispatch)
        );
        stopped.issues.get_mut(&member).unwrap().milestone = Some(m.clone());
        stopped.apply(&run(Some("build")));
        let built = outcome(&stopped, &repo, true);
        assert!(stopped.apply(&built).is_empty());
        recover(stopped.clone(), true, 0);
        let mut stopped = World::from_loaded(stopped.objects(), Default::default());
        recover(stopped.clone(), true, 0);
        assert!(
            crate::text::issue_stage(&stopped, &stopped.issues[&member])
                .contains("2 runs only to build")
        );
        let mut moved = stopped.clone();
        let transfer = synced(&member);
        let saved = moved.workflows.clone();
        assert_eq!(moved.apply(&transfer), std::slice::from_ref(&dispatch));
        assert!(moved.apply(&transfer).is_empty());
        assert_eq!(moved.workflows, saved);
        assert_eq!(
            moved.projects[&repo].after_merge.active_stage(),
            Some("deploy")
        );
        let mut independent = stopped.clone();
        let Event::WorkflowSet { mut workflow } =
            crate::flow::tests::saved(&member, serde_json::Value::Null, 2)
        else {
            unreachable!()
        };
        workflow.until = Some("build".into());
        independent.apply(&Event::WorkflowSet { workflow });
        let saved = independent.workflows.clone();
        assert!(independent.apply(&transfer).is_empty());
        assert_eq!(independent.workflows, saved);
        assert!(independent.after_merge_again().is_empty());
        let mut pair = stopped.clone();
        let second = IssueId::new("watch", "14");
        assert_eq!(
            merge(&mut pair, &repo, "14"),
            std::slice::from_ref(&dispatch)
        );
        pair.issues.get_mut(&second).unwrap().milestone = Some(m.clone());
        let build = outcome(&pair, &repo, true);
        assert!(pair.apply(&build).is_empty());
        SCANS.set(0);
        assert!(pair.apply(&run(Some("build"))).is_empty());
        assert_eq!(SCANS.get(), 1);
        crate::milestone_run::TRAVERSALS.set(0);
        crate::view::View::new(&pair, &Default::default());
        assert_eq!(crate::milestone_run::TRAVERSALS.get(), 1);
        SCANS.set(0);
        assert_eq!(pair.apply(&run(None)), std::slice::from_ref(&dispatch));
        assert_eq!(SCANS.get(), 1);
        let combined = pair.projects[&repo].after_merge.running.as_ref().unwrap();
        assert_eq!(combined.issues, BTreeSet::from([member.clone(), second]));
        assert_eq!(combined.commit, "c14");
        assert_eq!(
            merge(&mut stopped, &repo, "13"),
            std::slice::from_ref(&dispatch)
        );
        for stage in ["build", "deploy"] {
            assert_eq!(
                stopped.projects[&repo].after_merge.active_stage(),
                Some(stage)
            );
            let next = outcome(&stopped, &repo, true);
            stopped.apply(&next);
        }
        assert_ne!(stopped.issues[&member].stage, Stage::Done);
        recover(stopped.clone(), true, 0);
        let count = Arc::new(AtomicUsize::new(0));
        let mut host = Host::new(stopped, vec![Box::new(Calls(count.clone()))]);
        host.handle(4, run(None)).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(
            host.world().start_machine(&dispatch),
            Some(crate::ids::MachineId::new("morpork"))
        );
        let active = host.world().projects[&repo]
            .after_merge
            .running
            .as_ref()
            .unwrap();
        assert_eq!(active.commit, "c12");
        let mut failed = host.world().clone();
        let fail = outcome(&failed, &repo, false);
        failed.apply(&fail);
        assert!(!failed.after_merge_problems().is_empty());
        let success = outcome(host.world(), &repo, true);
        host.handle(5, success).unwrap();
        assert_eq!(host.world().issues[&member].stage, Stage::Done);
        recover(host.world().clone(), true, 0);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        recover(w.clone(), false, 0);
        recover(w.clone(), true, 6);
        let mut limited = w.clone();
        let build = Effect::RunAfterMerge { project: p.clone() };
        let deploy = Effect::RunAfterMerge {
            project: other.clone(),
        };
        let place = limited.slot_for(&build).unwrap();
        limited.slots.insert(
            place.machine.clone(),
            crate::machine::Limits {
                commands: Some(1),
                ..Default::default()
            },
        );
        let mut target = limited.clone();
        target.projects.get_mut(&p).unwrap().after_merge.running = None;
        target.slots.get_mut(&place.machine).unwrap().accept = Some(vec![p.clone()]);
        assert_eq!(
            target.capacity_waits(&target.issues[&issue]),
            [format!("{} does not accept {other}", place.machine)]
        );
        target.slots.get_mut(&place.machine).unwrap().accept = Some(vec![other.clone()]);
        assert!(target.capacity_waits(&target.issues[&issue]).is_empty());
        limited.active_slots.insert(place.clone());
        assert!(!limited.missing().start.contains(&deploy));
        limited.active_slots.remove(&place);
        assert!(limited.missing().start.contains(&deploy));
        for (n, repo) in [&p, &other].into_iter().enumerate() {
            let build = outcome(&w, repo, true);
            assert_eq!(
                w.apply(&build),
                [Effect::RunAfterMerge {
                    project: repo.clone()
                }]
            );
            let deploy = outcome(&w, repo, true);
            assert!(w.apply(&build).is_empty());
            let out = w.apply(&deploy);
            assert_eq!(
                out.contains(&Effect::Close {
                    issue: issue.clone()
                }),
                n == 1
            );
            assert_eq!(w.issues[&issue].closed_by_loop, n == 1);
        }
        recover(w, true, 0);
    }

    fn only_a_matching_list_covers_a_failed_or_waiting_issue() {
        use crate::flow::tests::saved;
        use serde_json::json;
        let mut w = World::default();
        let old = project(&mut w, "guild", true);
        merge(&mut w, &old, "7");
        w.apply(&Event::AfterMergeRan {
            key: None,
            project: old.clone(),
            commit: "c7".into(),
            passed: false,
            tail: "broken".into(),
        });
        let p = project(&mut w, "watch", false);
        let other = old;
        w.apply(&Event::IssueFlowsEnabled);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let id = |key| IssueId::new("watch", key);
        for (key, machine) in [
            ("1", "morpork"),
            ("2", "quirm"),
            ("3", "quirm"),
            ("4", "morpork"),
            ("5", ""),
        ] {
            let repo = if machine.is_empty() { &other } else { &p };
            let issue = sync(&mut w, repo, key);
            let i = w.issues.get_mut(&issue).unwrap();
            i.stage = Stage::Merging;
            i.pulls.insert(repo.clone(), key.into());
            let mut list = json!([{"name":"land","merge":true}]);
            if !machine.is_empty() {
                list.as_array_mut()
                    .unwrap()
                    .push(json!({"name":"ring","run":"make bell","on":machine}));
            }
            w.apply(&saved(&issue, list, 1));
            w.apply(&saved(&issue, json!(null), 2));
            let event = Event::Merged {
                snapshot: None,
                issue: issue.clone(),
                repo: Some(repo.clone()),
                commit: (!machine.is_empty()).then(|| "feed".into()),
            };
            let out = w.apply(&event);
            assert!(w.apply(&event).is_empty());
            match key {
                "1" => assert_eq!(out, std::slice::from_ref(&dispatch)),
                "5" => assert_eq!(out, [Effect::Close { issue }]),
                _ => assert!(out.is_empty(), "{key}"),
            }
        }
        let finish = |w: &World, passed| Event::AfterMergeRan {
            project: p.clone(),
            commit: "feed".into(),
            passed,
            tail: "bells".into(),
            key: Some(w.projects[&p].after_merge.running.as_ref().unwrap().key()),
        };
        let failed = finish(&w, false);
        assert_eq!(
            w.apply(&failed),
            [dispatch.clone(), Effect::Reopen { issue: id("1") }]
        );
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert!(w.apply(&failed).is_empty());
        assert_eq!(w.after_merge_again(), std::slice::from_ref(&dispatch));
        let passed = finish(&w, true);
        assert_eq!(
            w.apply(&passed),
            [
                dispatch,
                Effect::Close { issue: id("2") },
                Effect::Close { issue: id("3") }
            ]
        );
        assert!(w.apply(&passed).is_empty());
        assert_eq!(w.projects[&p].after_merge.failed, BTreeSet::from([id("1")]));
        assert!(!w.after_merge_problems().is_empty());
        let last = finish(&w, true);
        assert_eq!(
            w.apply(&last),
            [
                Effect::Close { issue: id("1") },
                Effect::Close { issue: id("4") }
            ]
        );
        assert!(w.projects[&p].after_merge.is_empty());
        assert!(w.after_merge_again().is_empty());
        assert_eq!(
            merge(&mut w, &other, "8"),
            [Effect::RunAfterMerge {
                project: other.clone()
            }]
        );
        let key = w.projects[&other]
            .after_merge
            .running
            .as_ref()
            .unwrap()
            .key();
        let committed = w.apply(&Event::AfterMergeRan {
            key: Some(key),
            project: other.clone(),
            commit: "c8".into(),
            passed: true,
            tail: "done".into(),
        });
        assert_eq!(
            committed
                .iter()
                .filter(|e| matches!(e, Effect::Close { .. }))
                .count(),
            2
        );
        assert!(w.projects[&other].after_merge.is_empty());
    }

    #[test]
    fn after_merge_coalesces_waiting_commits_and_closes_only_after_success() {
        requested_commands();
        requested_area_commands();
        named_failures();
        named_order();
        compatible_steps();
        restored_batches();
        claims_and_repositories();
        only_a_matching_list_covers_a_failed_or_waiting_issue();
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
                key: None,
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
                key: None,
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
