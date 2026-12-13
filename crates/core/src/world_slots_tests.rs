//! Session admission, worktree placement and handoff between roles.

use std::collections::BTreeMap;

use super::*;
use crate::event::{Event, Verdict};
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{Plan, Role, Stage};
use crate::settings::{Scope, Value};

const MAC: &str = "mac";

fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

fn machine(id: &str) -> MachineId {
    MachineId::new(id)
}

fn group() -> Event {
    Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 3,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    }
}

fn folder(id: &str, on: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: ProjectId::new("ankh"),
        machine: machine(on),
        path: format!("/srv/ankh/{id}"),
        kind: Default::default(),
    }
}

fn slots(on: &str, n: Option<usize>) -> Event {
    Event::MachineSet {
        machine: machine(on),
        limits: crate::machine::Limits::sessions(n),
    }
}

fn sync(key: &str, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("The clock tower, part {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: Vec::new(),
        order,
        from_outside: false,
        closed: false,
    }
}

fn closed(key: &str, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("The clock tower, part {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: Vec::new(),
        order,
        from_outside: false,
        closed: true,
    }
}

fn planned(key: &str) -> Event {
    Event::PlanWritten {
        issue: issue(key),
        plan: Plan::default(),
    }
}

/// The machine `role` of issue `key` runs on, as a person sets it.
fn on(key: &str, role: Role, at: &str) -> Event {
    Event::SettingSet {
        scope: Scope::Task(issue(key)),
        role: Some(role),
        key: "machine".into(),
        value: Value::Text(at.into()),
        by: "person".into(),
    }
}

fn started(agent: &str, role: Role, key: &str, at: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue(key)),
        machine: machine(at),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

fn ready(key: &str) -> Event {
    Event::PullRequestReady {
        issue: issue(key),
        pull: Some(format!("5{key}")),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

/// CI passed on issue `key`'s change, which starts its reviewer.
fn passed(key: &str) -> Event {
    Event::ChecksFinished {
        issue: issue(key),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    }
}

fn verdict(key: &str, round: u8, approve: bool) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue(key),
        round,
        verdict: if approve {
            Verdict::Approve
        } else {
            Verdict::Block {
                points: vec!["the clock tower test stops at midnight".into()],
            }
        },
        failed: None,
        open: None,
    }
}

fn apply_all(w: &mut World, events: &[Event]) -> Vec<Effect> {
    events.iter().flat_map(|e| w.apply(e)).collect()
}

/// The issues `effects` start an author on.
fn authors(effects: &[Effect]) -> Vec<IssueId> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::StartAgent {
                role: Role::Author,
                issue,
                ..
            } => Some(issue.clone()),
            _ => None,
        })
        .collect()
}

/// The issues `effects` ask a review round of.
fn reviews(effects: &[Effect]) -> Vec<IssueId> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::StartReview { issue, .. } => Some(issue.clone()),
            _ => None,
        })
        .collect()
}

fn stage(w: &World, key: &str) -> Stage {
    w.issues[&issue(key)].stage
}

fn changed(agent: &str, state: AgentState) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(agent),
        state,
        lost: false,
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
fn all_roles_and_resumes_use_the_machine_of_the_launch() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            group(),
            slots(LOCAL, Some(1)),
            folder("f1", LOCAL),
            sync("1", 1),
            sync("2", 2),
            planned("1"),
            started("author-1", Role::Author, "1", LOCAL),
        ],
    );
    let resume = Effect::ResumeAgent {
        at: None,
        agent: AgentId::new("author-1"),
    };
    for role in [
        Role::Author,
        Role::Reviewer,
        Role::Refiner,
        Role::Arbiter,
        Role::Investigator,
        Role::Analyst,
    ] {
        let group = GroupId::new("watch");
        let e = match role {
            Role::Investigator => Effect::Investigate { group },
            Role::Analyst => Effect::Analyse { group },
            _ => Effect::StartAgent {
                group,
                role,
                issue: issue("2"),
                folder: None,
            },
        };
        assert!(w.waits_for_slot(&e), "{role:?}");
        w.apply(&slots(LOCAL, Some(2)));
        assert!(!w.waits_for_slot(&e), "{role:?}");
        w.apply(&Event::MachineSet {
            machine: machine(LOCAL),
            limits: crate::machine::Limits {
                accept: Some(vec![]),
                ..Default::default()
            },
        });
        assert!(w.waits_for_slot(&e), "{role:?}");
        assert!(w.waits_for_slot(&resume));
        w.apply(&slots(LOCAL, Some(1)));
    }
    assert!(w.waits_for_slot(&resume));
    w.apply(&on("2", Role::Reviewer, MAC));
    assert!(!w.waits_for_slot(&Effect::StartReview {
        issue: issue("2"),
        round: 1
    }));
    w.apply(&Event::AgentStoppedByPerson {
        agent: AgentId::new("author-1"),
    });
    assert!(!w.slot_free(&machine(LOCAL)));
    w.apply(&changed("author-1", AgentState::Ended));
    assert!(w.slot_free(&machine(LOCAL)));
}

#[test]
fn one_session_hands_off_after_the_idle_holder_ends_and_the_author_can_fix() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            slots(LOCAL, Some(1)),
            group(),
            folder("f1", LOCAL),
            sync("1", 1),
            planned("1"),
            started("author-1", Role::Author, "1", LOCAL),
            ready("1"),
        ],
    );
    let stop = |name| Effect::StopAgent {
        agent: AgentId::new(name),
    };
    assert!(reviews(&w.missing().start).is_empty());
    w.apply(&changed("author-1", AgentState::Idle));
    let mut outside = sync("2", 2);
    if let Event::IssueSynced { from_outside, .. } = &mut outside {
        *from_outside = true;
    }
    w.apply(&outside);
    for id in ["1", "2"] {
        assert!(w.capacity_waits(&w.issues[&issue(id)]).is_empty(), "{id}");
    }
    assert!(!w.missing().start.contains(&stop("author-1")));
    w.apply(&passed("1"));
    assert!(
        w.capacity_waits(&w.issues[&issue("1")])
            .iter()
            .any(|s| s.contains("author-1"))
    );
    assert!(w.missing().start.contains(&stop("author-1")));
    assert!(!w.slot_free(&machine(LOCAL)));
    w.apply(&changed("author-1", AgentState::Ended));
    assert!(w.slot_free(&machine(LOCAL)));
    w.apply(&started("reviewer-1", Role::Reviewer, "1", LOCAL));
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    w.apply(&verdict("1", 1, false));
    assert!(authors(&w.missing().start).is_empty());
    w.apply(&changed("reviewer-1", AgentState::Idle));
    assert!(w.missing().start.contains(&stop("reviewer-1")));
    w.apply(&changed("reviewer-1", AgentState::Ended));
    assert!(authors(&w.missing().start).contains(&issue("1")));
}

fn tree(name: &str, on: &str) -> Event {
    let mut e = folder(name, on);
    if let Event::FolderAdded { kind, .. } = &mut e {
        *kind = crate::model::FolderKind::Worktree {
            checkout: "/srv/watch".into(),
        };
    }
    e
}

#[test]
fn pending_authors_use_one_place_each_until_their_sessions_start() {
    for (limit, other, expected) in [
        (Some(2), LOCAL, [Some("f1"), Some("f2"), None]),
        (None, LOCAL, [Some("f1"), Some("f2"), Some("f3")]),
        (Some(1), MAC, [Some("f1"), Some("f3"), None]),
    ] {
        let mut w = World::default();
        let mut events = vec![
            group(),
            slots(LOCAL, limit),
            slots(MAC, Some(1)),
            tree("f1", LOCAL),
            tree("f2", LOCAL),
            tree("f3", other),
            sync("1", 1),
            sync("2", 2),
            sync("3", 3),
            Event::Held,
            planned("1"),
            planned("2"),
            planned("3"),
        ];
        apply_all(&mut w, &events);
        events.push(Event::Resumed);
        let starts = w.apply(&Event::Resumed);
        assert_eq!(
            starts
                .iter()
                .filter(|e| matches!(e, Effect::Prepare { .. }))
                .count(),
            expected.iter().flatten().count(),
            "{limit:?} {other} {starts:?}"
        );
        let folders = |w: &World| ["1", "2", "3"].map(|key| w.issues[&issue(key)].folder.clone());
        let placed = expected.map(|f| f.map(FolderId::new));
        assert_eq!(folders(&w), placed, "{limit:?} {other}");
        assert_eq!(folders(&World::replay(&events).0), placed);
        assert_eq!(w.slots_in_use(&machine(LOCAL)), 0);
        assert_eq!(w.slots_in_use(&machine(MAC)), 0);
        assert_eq!(
            stage(&w, "3"),
            if limit.is_some() {
                Stage::Ready
            } else {
                Stage::Working
            }
        );
        if let Some(n) = limit {
            let first = Effect::StartAgent {
                group: GroupId::new("watch"),
                role: Role::Author,
                issue: issue("1"),
                folder: Some(FolderId::new("f1")),
            };
            let s = w.slot_for(&first).unwrap();
            w.apply(&Event::SlotRequested {
                slot: s.clone(),
                ticket: 0,
            });
            assert_eq!(w.pending_authors(&machine(LOCAL)).count(), n - 1);
            assert_eq!(w.slots_in_use(&machine(LOCAL)), 1);
            w.apply(&started("author-1", Role::Author, "1", LOCAL));
            w.apply(&Event::SlotReleased { slot: s, ticket: 0 });
            assert_eq!(w.pending_authors(&machine(LOCAL)).count(), n - 1);
            assert_eq!(folders(&w), placed);
            w.apply(&ready("1"));
            assert_eq!(stage(&w, "3"), Stage::Ready);
            w.apply(&changed("author-1", AgentState::Ended));
            assert_eq!(
                w.issues[&issue("3")].folder,
                Some(FolderId::new(if other == LOCAL { "f3" } else { "f2" }))
            );
        }
    }
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            group(),
            slots(LOCAL, Some(1)),
            tree("f1", LOCAL),
            tree("f2", LOCAL),
            sync("1", 1),
            planned("1"),
            sync("2", 2),
            planned("2"),
        ],
    );
    assert_eq!(stage(&w, "2"), Stage::Ready);
    assert!(
        w.capacity_waits(&w.issues[&issue("2")])
            .iter()
            .any(|s| s.contains("ankh#1 pending author"))
    );
    w.held = true;
    assert!(w.author_room(&machine(LOCAL)));
    w.held = false;
    w.stopped_issues
        .insert(issue("1"), AgentId::new("author-1"));
    assert!(w.author_room(&machine(LOCAL)));
}

#[test]
fn a_project_counts_issues_in_worktrees_until_release_across_machines() {
    let scope = Scope::Project(ProjectId::new("ankh"));
    let cap = Event::SettingSet {
        scope: scope.clone(),
        role: None,
        key: "worktree_cap".into(),
        value: Value::Number(1),
        by: "person".into(),
    };
    for remove in [false, true] {
        let mut w = World::default();
        let mut second = tree("f3", MAC);
        let other = ProjectId::new("guild");
        if let Event::FolderAdded { project, .. } = &mut second {
            *project = other.clone();
        }
        let mut multiple = planned("2");
        if let Event::PlanWritten { plan, .. } = &mut multiple {
            plan.repos = vec![ProjectId::new("ankh"), other];
        }
        apply_all(
            &mut w,
            &[
                group(),
                second,
                slots(LOCAL, Some(2)),
                slots(MAC, Some(2)),
                tree("f1", LOCAL),
                tree("f2", MAC),
                cap.clone(),
                sync("1", 1),
                sync("2", 2),
                on("1", Role::Author, LOCAL),
                on("2", Role::Author, MAC),
                planned("1"),
                multiple,
            ],
        );
        assert_eq!(stage(&w, "1"), Stage::Working);
        assert_eq!(stage(&w, "2"), Stage::Ready);
        assert!(
            w.capacity_waits(&w.issues[&issue("2")])
                .iter()
                .any(|s| s.contains("worktree_cap"))
        );
        w.apply(&ready("1"));
        let stop = Effect::StopAgent {
            agent: AgentId::new("author-1"),
        };
        w.apply(&slots(MAC, Some(1)));
        w.apply(&started("author-1", Role::Author, "1", MAC));
        w.apply(&changed("author-1", AgentState::Idle));
        assert_eq!(
            w.capacity_waits(&w.issues[&issue("2")]),
            ["ankh worktree_cap of 1 reached"]
        );
        assert!(!w.missing().start.contains(&stop));
        w.apply(&changed("author-1", AgentState::Ended));
        assert_eq!(stage(&w, "2"), Stage::Ready);
        assert_eq!(w.folders[&FolderId::new("f3")].holder, None);
        if remove {
            w.apply(&Event::SettingUnset {
                scope: scope.clone(),
                role: None,
                key: "worktree_cap".into(),
                by: "person".into(),
            });
        } else {
            w.apply(&closed("1", 1));
        }
        assert_eq!(stage(&w, "2"), Stage::Working, "remove {remove}");
        assert_eq!(w.issues[&issue("2")].folder, Some(FolderId::new("f2")));
        assert_eq!(w.folders[&FolderId::new("f3")].holder, Some(issue("2")));
    }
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
