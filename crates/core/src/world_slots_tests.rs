//! Session admission, worktree placement and handoff between roles.

pub(crate) use temet_work_world::fixture::world_slots::{
    MAC, apply_all, changed, closed, folder, group, issue, machine, planned, ready, reviews, slots,
    started, sync, tree,
};

use crate::command::Commands as _;

use std::collections::BTreeMap;

use super::*;
use crate::event::Event;
use crate::ids::{FolderId, MachineId, ProjectId};
use crate::model::{Role, Stage};

/// CI passed on issue `key`'s change.
fn passed(key: &str) -> Event {
    Event::ChecksFinished {
        issue: issue(key),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    }
}

#[test]
fn a_reviewer_waits_for_the_refiner_or_author_and_holders_survive_replay() {
    let events = [
        group(),
        slots(LOCAL, Some(2)),
        folder("f1", LOCAL),
        folder("f2", LOCAL),
        sync("1", 1),
        sync("2", 2),
        sync("3", 3),
        planned("1"),
        planned("2"),
        started("refiner-1", Role::Refiner, "3", LOCAL),
        started("author-1", Role::Author, "1", LOCAL),
        ready("2"),
        passed("2"),
    ];
    let mut w = World::default();
    let effects = apply_all(&mut w, &events);
    assert!(reviews(&effects).is_empty());
    assert!(reviews(&w.missing().start).is_empty());
    assert_eq!(w.slots_in_use(&machine(LOCAL)), 2);
    let status = crate::text::text(&w, &BTreeMap::new());
    for expected in [
        "no free session slot on local",
        "ankh#3 refiner (refiner-1)",
        "ankh#1 author (author-1)",
        "2 of 2 session slots in use",
    ] {
        assert!(status.contains(expected), "{expected}: {status}");
    }
    let (replayed, _) = World::replay(&events);
    assert_eq!(
        replayed.holders(&machine(LOCAL), false),
        w.holders(&machine(LOCAL), false)
    );
    assert_eq!(replayed.issues, w.issues);
    assert_eq!(
        serde_json::from_str::<Event>(r#"{"MachineSet":{"machine":"mac","slots":3}}"#).unwrap(),
        slots(MAC, Some(3))
    );
    w.apply(&changed("refiner-1", AgentState::Ended));
    assert!(w.missing().start.iter().any(|e|matches!(e,Effect::StartReview{issue:i,..}|Effect::StartAgent{issue:i,role:Role::Reviewer,..} if *i==issue("2"))));
    w.apply(&started("reviewer-1", Role::Reviewer, "2", LOCAL));
    assert!(
        !w.apply(&slots(LOCAL, Some(1)))
            .iter()
            .any(|e| matches!(e, Effect::StopAgent { .. }))
    );
    assert_eq!(w.slots_in_use(&machine(LOCAL)), 2);
    assert!(
        w.apply(&slots(LOCAL, None))
            .iter()
            .all(|e| !matches!(e, Effect::StopAgent { .. }))
    );
    assert!(w.slot_free(&machine(LOCAL)));
}

#[test]
fn schedule_placement_uses_the_first_eligible_machine() {
    use crate::machine::Limits;
    use crate::schedule::{
        Cause, Change,
        tests::{Runs, world},
    };
    use crate::{Claims, Host, Part};
    struct Checks;
    impl Part for Checks {
        fn id(&self) -> &'static str {
            "watch-checks"
        }
        fn disk_free(&self) -> BTreeMap<MachineId, crate::model::DiskReading> {
            [(
                machine("attic"),
                crate::model::DiskReading {
                    free_bytes: 0,
                    read_ms: 5,
                },
            )]
            .into()
        }

        fn schedule_candidate(
            &mut self,
            _: &World,
            t: &crate::schedule_run::Target,
            _: u64,
        ) -> Result<(), String> {
            match t.machine.0.as_str() {
                "door" => Err("runner is local only".into()),
                "yard" if t.account.is_some() => Err("not signed in".into()),
                "tower" if !t.plugins.is_empty() => Err("missing plugin".into()),
                _ => Ok(()),
            }
        }
    }
    let project = ProjectId::new("watch");
    for (case, action, prefs, winner) in [
        (
            "rejected and full",
            "run='ring'",
            "'keep','cells','yard'",
            "yard",
        ),
        ("preference", "run='ring'", "'tower','yard'", "tower"),
        ("fallback", "run='ring'", "'keep','cells','door'", "local"),
        ("disk", "run='ring'", "'attic','tower'", "tower"),
        (
            "separate pools",
            "brief='report'",
            "'cells','yard'",
            "cells",
        ),
        (
            "login and plugin",
            "brief='report'\nplugins=['bells']",
            "'yard','tower','cells'",
            "cells",
        ),
        (
            "account",
            "brief='report'\nprogram='quill'\naccount='vimes'",
            "'tower','cells'",
            "cells",
        ),
        ("all blocked", "run='ring'", "'keep','cells'", ""),
    ] {
        let mut w = world(&format!(
            "[[schedule]]\nname='bell'\nevery='hour'\n{action}\nmachines=[{prefs}]"
        ));
        w.account_folders.insert(
            "vimes".into(),
            crate::model::AccountFolder {
                machine: machine("cells"),
                folder: "/watch/vimes".into(),
                runtime: "quill".into(),
            },
        );
        for id in ["keep", "cells", "yard", "local", "door", "attic", "tower"] {
            w.apply(&Event::MachineSet {
                machine: machine(id),
                limits: Limits {
                    commands: Some(1),
                    sessions: Some(1),
                    accept: (id == "keep").then(Vec::new),
                    disk_free_min: (id == "attic").then_some(1),
                },
            });
        }
        let holder = |id: &str| crate::capacity::Slot {
            owner: crate::Stream::Project(ProjectId::new("guild")),
            machine: machine(id),
            job: "repair clock".into(),
            command: true,
        };
        for id in ["cells", "local", "yard", "tower"] {
            if id == "cells" || winner.is_empty() {
                w.apply(&Event::SlotRequested {
                    slot: holder(id),
                    ticket: 41,
                });
                w.apply(&Event::SlotGranted {
                    slot: holder(id),
                    ticket: Some(41),
                });
            }
        }
        let runs = Runs::default();
        let mut host = Host::new(w, vec![Box::new(Checks), Box::new(runs.clone())]).defer();
        host.set_claims(Some(Claims {
            projects: [project.clone()].into(),
            others: [(holder("cells").owner, "carrot".into())].into(),
            global: true,
            ..Default::default()
        }));
        host.flush(5).unwrap();
        assert_eq!(
            host.world().holders(&machine("cells"), true),
            ["repair clock"],
            "{case}"
        );
        host.handle(
            6,
            Event::ScheduleChanged {
                project: project.clone(),
                name: "bell".into(),
                change: Box::new(Change::Triggered {
                    cause: Cause::Signal("watch".into()),
                }),
            },
        )
        .unwrap();
        let mut batch = host.flush(6).unwrap();
        if winner.is_empty() {
            assert!(
                batch.jobs.is_empty()
                    && host
                        .world()
                        .requests
                        .keys()
                        .all(|s| s.job == "repair clock")
                    && !batch.batch.events.iter().any(|(_, e)| matches!(
                        e,
                        Event::SlotRequested { .. }
                            | Event::SlotGranted {
                                ticket: Some(_),
                                ..
                            }
                    )),
                "{case}"
            );
            assert!(host.problems().values().any(|why|why.contains("project not accepted") && why.contains("no free slot")),"{case}");
            assert!(host.flush(7).unwrap().batch.events.is_empty());
            host.follow(
                8,
                &Event::SlotReleased {
                    slot: holder("cells"),
                    ticket: 41,
                },
            )
            .unwrap();
            batch = host.flush(8).unwrap();
        }
        let expected = if winner.is_empty() { "cells" } else { winner };
        assert_eq!(batch.jobs.len(), 1, "{case}: {:?}", host.problems());
        for kind in ["request", "grant"] {
            let selected: Vec<_> = batch
                .batch
                .events
                .iter()
                .filter_map(|(_, e)| match e {
                    Event::SlotRequested { slot, .. } if kind == "request" => {
                        Some(slot.machine.0.as_str())
                    }
                    Event::SlotGranted {
                        slot,
                        ticket: Some(_),
                    } if kind == "grant" => Some(slot.machine.0.as_str()),
                    _ => None,
                })
                .collect();
            assert_eq!(selected, [expected], "{case} {kind}");
        }
        host.settle(9, batch.jobs.pop().unwrap().run()).unwrap();
        let starts = runs.take();
        assert_eq!(starts.len(), 1, "{case}");
        assert_eq!(starts[0].work.option("machine"), Some(expected), "{case}");
        assert!(host.flush(10).unwrap().jobs.is_empty(), "{case}");
        assert!(runs.take().is_empty(), "{case}");
    }
}

#[test]
fn tidy_proof_is_bound_to_the_completed_issue_and_repository_across_reloads() {
    use crate::tidy::{Branch, Proof, Retire, Source, proof};
    use crate::{Claims, ObjectKey, Stream};
    let project = ProjectId::new("ankh");
    let id = issue("1");
    let src = Source {
        project: project.clone(),
        host: "fake".into(),
        repo: "ankh-morpork/watch".into(),
        number: "51".into(),
        branch: "issue-1".into(),
        head: "a".repeat(40),
    };
    let branch = Branch {
        project: project.clone(),
        issue: id.clone(),
        host: src.host.clone(),
        repo: src.repo.clone(),
        run: 3,
        machine: machine(MAC),
        checkout: "/srv/watch".into(),
        origin: "c".repeat(40),
        path: "/srv/watch/issue-1".into(),
        name: src.branch.clone(),
        source: None,
        local_done: false,
        remote_done: false,
    };
    let mut seed = World::default();
    apply_all(
        &mut seed,
        &[
            Event::ProjectAdded {
                project: project.clone(),
                tracker: "fake".into(),
                name: src.repo.clone(),
                repo: None,
                code_host: None,
            },
            tree("f1", MAC),
            tree("f2", MAC),
            sync("1", 1),
            sync("2", 2),
        ],
    );
    let i = seed.issues.get_mut(&id).unwrap();
    i.stage = Stage::Merging;
    i.pulls.insert(project.clone(), src.number.clone());
    let created = proof(
        &id,
        Proof::Created {
            project: project.clone(),
            branch: Box::new(branch.clone()),
        },
    );
    let merged = proof(&id, Proof::Merged(src.clone()));
    let finish = Event::Merged {
        snapshot: None,
        issue: id.clone(),
        repo: Some(project.clone()),
        commit: Some("b".repeat(40)),
    };
    let count = |w: &World| w.tidy_request(&None, false).unwrap().sources().len();
    for (case, events) in [
        ("tracker", vec![&created, &closed("1", 1)]),
        ("external", vec![&created, &finish]),
        ("personal", vec![&merged, &finish]),
        ("unfinished", vec![&created, &merged]),
        (
            "other repo",
            vec![
                &created,
                &proof(
                    &id,
                    Proof::Merged(Source {
                        project: ProjectId::new("lancre"),
                        ..src.clone()
                    }),
                ),
                &finish,
            ],
        ),
    ] {
        assert_eq!(count(&seed.clone().replay_onto(events).0), 0, "{case}");
    }
    let mut moved = seed.clone();
    moved.apply(&created);
    assert!(moved.owns_branch(&id, &project, &src.branch));
    for (stage, kept) in [("review", true), ("plan", false)] {
        let event = moved
            .check(
                None,
                &crate::Command::Move {
                    issue: id.clone(),
                    stage: stage.into(),
                    guard: crate::version::Guard::FORCE,
                },
            )
            .unwrap()
            .unwrap();
        moved.apply(&event);
        moved = World::from_loaded(moved.objects(), Default::default());
        assert_eq!(
            moved.owns_branch(&id, &project, &src.branch),
            kept,
            "{stage}"
        );
        assert_eq!(
            moved.issues[&id].pulls.contains_key(&project),
            kept,
            "{stage}"
        );
    }
    let (mut w, effects) = seed.replay_onto([&created, &merged, &finish]);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Tidy { .. })));
    assert_eq!(count(&w), 1);
    assert_eq!(w.stream(&created), Stream::Issue(id.clone()));
    assert_eq!(
        w.owner(&ObjectKey::Issue(id.clone()), None),
        Stream::Issue(id.clone())
    );
    let reload =
        |w: &World| World::from_loaded(w.objects().without_done_plans(), Default::default());
    assert_eq!(count(&reload(&w)), 1);
    for case in [
        "held",
        "in use",
        "reopen",
        "new pull",
        "wrong repo",
        "removing",
        "pending",
    ] {
        let mut trial = w.clone();
        match case {
            "held" => {
                trial.folders.get_mut(&FolderId::new("f2")).unwrap().holder = Some(id.clone())
            }
            "in use" => {
                trial
                    .issues
                    .get_mut(&issue("2"))
                    .unwrap()
                    .branches
                    .insert(project.clone(), src.branch.clone());
            }
            "reopen" => {
                trial.issues.get_mut(&id).unwrap().closed_by_loop = false;
                trial.apply(&sync("1", 1));
                assert!(trial.issues[&id].tidy.is_empty());
            }
            "new pull" => {
                trial
                    .issues
                    .get_mut(&id)
                    .unwrap()
                    .pulls
                    .insert(project.clone(), "55".into());
            }
            "wrong repo" => trial.projects.get_mut(&project).unwrap().repo = "lancre/watch".into(),
            "removing" => {
                trial
                    .folders
                    .get_mut(&FolderId::new("f2"))
                    .unwrap()
                    .removing = Some(crate::model::Removal {
                    machine: machine(MAC),
                    path: branch.path.clone(),
                    checkout: branch.checkout.clone(),
                })
            }
            _ => {
                trial.apply(&trial.tidy_request(&None, false).unwrap().reservation());
                trial = reload(&trial);
            }
        }
        assert_eq!(count(&trial), 0, "{case}");
    }
    let scope = Some(project.clone());
    w.claims = Some(Claims {
        projects: [project.clone()].into(),
        ..Default::default()
    });
    assert!(w.tidy_request(&scope, true).is_ok());
    assert!(w.tidy_request(&scope, false).is_err());
    assert!(w.tidy_request(&None, true).is_err());
    w.claims.as_mut().unwrap().global = true;
    let request = w.tidy_request(&scope, false).unwrap();
    w.apply(&request.reservation());
    let mut report = request.report(&machine(MAC));
    report.retired = vec![branch.local(), Retire::Remote(src)];
    let event = report.event();
    let stream = Stream::Project(project);
    assert_eq!(w.stream(&event), stream);
    assert_eq!(w.owner(&ObjectKey::Tidy(stream.clone()), None), stream);
    w.apply(&event);
    w.apply(&Event::TidyFinished {
        request: request.id,
    });
    assert_eq!(count(&reload(&w)), 0);
}
