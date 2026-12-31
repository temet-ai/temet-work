//! Commands following merges, one stage at a time in each project.

#[cfg(test)]
use temet_work_world::after_merge::SCANS;

#[cfg(test)]
use temet_work_model::after_merge::Due;
pub use temet_work_model::after_merge::{Queue, Run};

#[cfg(test)]
use crate::ids::{IssueId, ProjectId};
#[cfg(test)]
use crate::model::{NoteKind, Stage};
#[cfg(test)]
use crate::{Effect, World};
#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use temet_work_view::fixture::after_merge::{
        checkout, merge_with, outcome, project, start_named, sync, synced,
    };

    use crate::command::Commands as _;

    use super::*;
    use crate::{Event, Host, Outcome, Part};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
        let (again, output) = problem.split_once('\n').unwrap();
        assert_eq!(
            again,
            "deploy at c: start it again with temet-work start \"watch#1\" --stage deploy once the cause is gone"
        );
        assert!(output.ends_with("failure") && !output.contains("hidden"));
        assert!(output.lines().count() <= 30 && output.len() <= 4096);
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
                    held: None,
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
    fn a_person_starts_a_stage_that_failed_after_the_merge_again() {
        for runs in [true, false] {
            a_failed_stage_runs_again(runs);
        }
    }

    /// A list of commands after the merge, each named with what it runs.
    fn commands(list: &[(&str, &str)]) -> serde_json::Value {
        let land = serde_json::json!({"name":"land","merge":true});
        let run =
            |(name, run): &(&str, &str)| serde_json::json!({"name":name,"run":run,"on":"morpork"});
        std::iter::once(land).chain(list.iter().map(run)).collect()
    }

    fn a_failed_stage_runs_again(runs: bool) {
        use crate::follow::tests::compare_start;
        use crate::view::{StageLook, StageRowState, StatusWord, View, WaitKind};
        use crate::world::tests::named;
        use temet_work_view::attention;
        let (mut w, p) = start_named();
        checkout(&mut w, &p);
        let id = IssueId::new("watch", "12");
        let other = IssueId::new("watch", "13");
        let list = [
            ("deploy", "make deploy"),
            ("evidence", "make evidence"),
            ("report", "make report"),
        ];
        let ran = |w: &World, passed: bool, said: &str| {
            let mut event = outcome(w, &p, passed);
            if let Event::AfterMergeRan { tail, .. } = &mut event {
                *tail = said.into();
            }
            event
        };
        let start = |w: &World, name: &str| {
            let mut events = w.events(None, &named(w, &id, name)).unwrap();
            assert_eq!(events.len(), 1);
            events.remove(0)
        };
        merge_with(&mut w, &p, "12", commands(&list), "cafe");
        let mut workflow = w.workflows[&id].clone();
        workflow.runs = runs;
        workflow.at_ms = 2;
        w.apply(&Event::WorkflowSet { workflow });
        w.apply(&ran(&w, true, "ok"));
        if !runs {
            w.apply(&start(&w, "evidence"));
        }
        w.apply(&ran(&w, false, "the rota is torn"));
        if !runs {
            merge_with(&mut w, &p, "13", commands(&list), "fade");
            w.apply(&ran(&w, true, "ok"));
            w.apply(&ran(&w, false, "no lamp was lit"));
        }

        let count = Arc::new(AtomicUsize::new(0));
        let calls = || count.load(Ordering::SeqCst);
        SCANS.set(0);
        let w = World::from_loaded(w.objects(), Default::default());
        let mut host = Host::new(w, vec![Box::new(Calls(count.clone()))]);
        for now in [1, 2, 3] {
            host.recover(now).unwrap();
        }
        assert_eq!((calls(), SCANS.get()), (0, 0));

        let failed = |w: &World, said: &str| {
            assert_eq!(w.issues[&id].stage, Stage::Merging);
            compare_start(w, &id, "report", "evidence failed");
            compare_start(w, &id, "deploy", "deploy has already passed");
            compare_start(w, &id, "evidence", "");
            let view = View::new(w, &Default::default());
            let issue = view.issues.iter().find(|i| i.id == id.to_string()).unwrap();
            assert_eq!(issue.status, StatusWord::Waiting);
            let row = issue.stages.iter().find(|s| s.stage == "evidence").unwrap();
            assert!(row.can_start);
            assert_eq!(
                (row.state, row.look),
                (StageRowState::Errored, StageLook::NeedsPerson)
            );
            let listed = attention::of(&view, &p);
            let line = listed.iter().find(|a| a.issue == issue.id).unwrap();
            assert_eq!(line.kind, attention::AttentionKind::Waits);
            assert_eq!(line.stage.as_deref(), Some("evidence"));
            assert_eq!(line.refusal, None);
            assert_eq!(
                line.why.as_deref(),
                Some("evidence failed after the merge; start it again once the cause is gone")
            );
            let problems = w.after_merge_problems();
            let own: Vec<_> = problems.values().filter(|t| t.contains("cafe")).collect();
            assert_eq!(
                own,
                [&format!(
                    "evidence at cafe: start it again with temet-work start \"watch#12\" --stage evidence once the cause is gone\n{said}"
                )]
            );
        };
        failed(host.world(), "the rota is torn");
        if runs {
            the_latest_list_decides_what_starts_again(host.world(), &id, &p);
        }

        let request = start(host.world(), "evidence");
        let mut missed = host.world().clone();
        let Event::StageStartRequested { request: asked, .. } = &request else {
            unreachable!()
        };
        let selection = &mut missed.issues.get_mut(&id).unwrap().selection;
        selection.requests += 1;
        selection.start = Some(asked.clone());
        let recovered = World::from_loaded(missed.objects(), Default::default());
        SCANS.set(0);
        host.handle(4, request).unwrap();
        assert_eq!((calls(), SCANS.get()), (1, 1));
        let w = host.world();
        assert_eq!(
            w.projects[&p].after_merge,
            recovered.projects[&p].after_merge
        );
        let run = w.projects[&p].after_merge.running.as_ref().unwrap();
        assert_eq!(run.commit, "cafe");
        assert_eq!(run.issues, BTreeSet::from([id.clone()]));
        compare_start(w, &id, "evidence", "running");
        let issue = crate::view::issue_view(w, &w.issues[&id]);
        assert_eq!(issue.status, StatusWord::Busy);
        assert!(issue.waits.iter().all(|w| w.kind != WaitKind::StageFailed));

        host.handle(5, ran(host.world(), false, "the bell is cracked"))
            .unwrap();
        host.recover(6).unwrap();
        assert_eq!(calls(), 1);
        failed(host.world(), "the bell is cracked");

        host.handle(7, start(host.world(), "evidence")).unwrap();
        host.handle(8, ran(host.world(), true, "ok")).unwrap();
        let problems = host.world().after_merge_problems();
        assert_eq!(problems.len(), usize::from(!runs));
        assert!(problems.values().all(|t| t.contains("no lamp was lit")));
        if !runs {
            assert_eq!(calls(), 2);
            host.handle(9, start(host.world(), "report")).unwrap();
        }
        host.handle(10, ran(host.world(), true, "ok")).unwrap();
        assert_eq!(calls(), 3);
        let w = host.world();
        assert_eq!(w.issues[&id].stage, Stage::Done);
        assert!(w.issues[&id].closed_by_loop);
        let due = &w.projects[&p].after_merge.due;
        assert_eq!(due.len(), usize::from(!runs));
        assert!(
            due.iter()
                .all(|d| d.issue == other && d.commit == "fade" && d.problem.is_some())
        );
    }

    fn the_latest_list_decides_what_starts_again(w: &World, id: &IssueId, p: &ProjectId) {
        use crate::follow::tests::compare_start;
        use crate::world::tests::named;
        let deploy = ("deploy", "make deploy");
        let report = ("report", "make report");
        let edited = |list: &[(&str, &str)]| {
            let mut w = w.clone();
            assert!(
                w.apply(&crate::flow::tests::saved(id, commands(list), 3))
                    .is_empty()
            );
            w
        };
        let start = |w: &mut World, name: &str| {
            let request = w.events(None, &named(w, id, name)).unwrap();
            w.apply(&request[0]);
            let q = &w.projects[p].after_merge;
            let run = q.running.as_ref().unwrap();
            assert_eq!(
                (q.active_stage(), run.commit.as_str()),
                (Some(name), "cafe")
            );
            run.commands[0].command.clone()
        };
        let mut corrected = edited(&[deploy, ("evidence", "make proof"), report]);
        assert_eq!(start(&mut corrected, "evidence"), "make proof");

        let mut mended = edited(&[
            deploy,
            ("mend", "make rota"),
            ("evidence", "make evidence"),
            report,
        ]);
        compare_start(&mended, id, "evidence", "mend has to pass first");
        compare_start(&mended, id, "report", "evidence failed");
        assert_eq!(start(&mut mended, "mend"), "make rota");
        let failed = w.after_merge_problems();
        let mut worse = World::from_loaded(mended.objects(), Default::default());
        assert_eq!(worse.after_merge_problems(), failed);
        let passed = outcome(&mended, p, true);
        assert!(mended.apply(&passed).is_empty());
        assert_eq!(mended.after_merge_problems(), failed);
        compare_start(&mended, id, "mend", "already passed");
        compare_start(&mended, id, "report", "evidence failed");
        compare_start(&mended, id, "evidence", "");
        assert_eq!(start(&mut mended, "evidence"), "make evidence");
        let passed = outcome(&mended, p, true);
        mended.apply(&passed);
        assert!(mended.after_merge_problems().is_empty());
        assert_eq!(
            mended.projects[p].after_merge.active_stage(),
            Some("report")
        );
        let broken = outcome(&worse, p, false);
        worse.apply(&broken);
        compare_start(&worse, id, "evidence", "mend failed");
        compare_start(&worse, id, "mend", "");
        start(&mut worse, "mend");
        let passed = outcome(&worse, p, true);
        assert!(worse.apply(&passed).is_empty());
        assert_eq!(worse.after_merge_problems(), failed);
        compare_start(&worse, id, "evidence", "");

        let dropped = edited(&[deploy, report]);
        compare_start(&dropped, id, "report", "put it back in the stage list");

        let mut batch = edited(&[deploy, ("evidence", "make proof"), report]);
        let due = &mut batch.projects.get_mut(p).unwrap().after_merge.due[0];
        due.fixed = true;
        due.completed.clear();
        compare_start(&batch, id, "deploy", "evidence failed");
        assert_eq!(start(&mut batch, "evidence"), "make evidence");
        let passed = outcome(&batch, p, true);
        batch.apply(&passed);
        assert_eq!(batch.projects[p].after_merge.active_stage(), Some("report"));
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
