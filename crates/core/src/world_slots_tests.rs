//! A machine's build slots (`slots` in the machine file) cap how many issues
//! have an author or a reviewer building there at once; what would start
//! without one waits until a slot is given back.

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
        slots: n,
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

/// The issues `effects` send fixes to.
fn fixes(effects: &[Effect]) -> Vec<IssueId> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::RequestFix { issue, .. } => Some(issue.clone()),
            _ => None,
        })
        .collect()
}

fn stage(w: &World, key: &str) -> Stage {
    w.issues[&issue(key)].stage
}

fn holds<'a>(w: &'a World, key: &str) -> Option<&'a str> {
    w.slot_holders.get(&issue(key)).map(|m| m.0.as_str())
}

/// Three folders on this machine and three issues, refined in turn.
fn three_ready_on_local(limit: Option<Event>) -> (World, Vec<Effect>) {
    let mut w = World::default();
    let mut events: Vec<Event> = limit.into_iter().collect();
    events.extend([
        group(),
        folder("f1", LOCAL),
        folder("f2", LOCAL),
        folder("f3", LOCAL),
        sync("1", 1),
        sync("2", 2),
        sync("3", 3),
        planned("1"),
        planned("2"),
        planned("3"),
    ]);
    let effects = apply_all(&mut w, &events);
    (w, effects)
}

#[test]
fn a_machines_slots_limit_only_its_own_authors_and_without_slots_its_folders_do() {
    a_full_machine_starts_the_third_author_only_when_one_of_the_first_two_releases();
    a_machine_without_slots_starts_as_many_authors_as_it_has_folders();
    slots_on_another_machine_do_not_limit_this_one();
}

#[test]
fn a_reviewer_takes_a_slot_where_it_runs_and_two_machines_reviewing_each_other_do_not_deadlock() {
    a_reviewer_on_the_authors_machine_takes_its_slot_without_waiting();
    a_reviewer_on_another_machine_is_counted_where_it_runs();
    two_machines_reviewing_each_others_issues_do_not_deadlock();

    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            group(),
            slots(LOCAL, Some(1)),
            slots(MAC, Some(1)),
            folder("yard", LOCAL),
            sync("12", 12),
            on("12", Role::Reviewer, MAC),
            started("refiner-1", Role::Refiner, "12", LOCAL),
        ],
    );
    let id = issue("12");
    let run = |w: &mut World, by: &str, command| {
        let events = w.events(Some(&AgentId::new(by)), &command).unwrap();
        apply_all(w, &events)
    };
    use crate::command::Command;
    run(
        &mut w,
        "refiner-1",
        Command::Note {
            issue: id.clone(),
            id: "01950000-0000-7000-8000-000000000831".into(),
            kind: "result".into(),
            text: "Check the Watch clock.".into(),
            step: None,
            replaces: None,
        },
    );
    run(
        &mut w,
        "refiner-1",
        Command::Plan {
            issue: id.clone(),
            plan: Plan {
                checks: vec![crate::model::Check::new("clock rings", "listen at dusk")],
                ..Default::default()
            },
        },
    );
    for name in ["reviewer-1", "reviewer-2"] {
        w.apply(&started(name, Role::Reviewer, "12", MAC));
        assert_eq!(holds(&w, "12"), None);
        run(
            &mut w,
            name,
            Command::Review {
                issue: id.clone(),
                verdict: Verdict::Approve,
                failed: vec![],
                open: vec![],
            },
        );
    }
    assert_eq!(holds(&w, "12"), Some(LOCAL));
    w.apply(&ready("12"));
    assert_eq!(holds(&w, "12"), Some(MAC));
}

#[test]
fn an_approved_or_stopped_issue_gives_its_slot_up_and_slots_replay_and_show_as_they_were() {
    an_approved_issue_holds_no_slot_and_a_later_fix_waits_for_one();
    a_person_stopped_issue_gives_its_slot_up();
    a_restart_replays_slots_as_they_were();
    status_shows_each_machines_slots_in_use();
}

fn a_full_machine_starts_the_third_author_only_when_one_of_the_first_two_releases() {
    let (mut w, effects) = three_ready_on_local(Some(slots(LOCAL, Some(2))));
    assert_eq!(authors(&effects), vec![issue("1"), issue("2")]);
    assert_eq!(
        stage(&w, "3"),
        Stage::Ready,
        "a folder is free, a slot is not"
    );
    assert_eq!(w.slots_in_use(&machine(LOCAL)), 2);
    assert!(!authors(&w.missing().start).contains(&issue("3")));
    let status = crate::text::text(&w, &BTreeMap::new());
    assert!(
        status.contains("Waiting\n  ankh#3 waiting for a build slot on local (author)\n"),
        "{status}"
    );
    let effects = w.apply(&closed("1", 1));
    assert_eq!(authors(&effects), vec![issue("3")]);
    assert_eq!(stage(&w, "3"), Stage::Working);
    assert_eq!(holds(&w, "1"), None);
    assert_eq!(holds(&w, "3"), Some(LOCAL));
}

fn a_machine_without_slots_starts_as_many_authors_as_it_has_folders() {
    let (_, effects) = three_ready_on_local(None);
    assert_eq!(authors(&effects), vec![issue("1"), issue("2"), issue("3")]);
    let (mut w, effects) = three_ready_on_local(Some(slots(LOCAL, Some(2))));
    assert_eq!(authors(&effects).len(), 2);
    assert_eq!(authors(&w.apply(&slots(LOCAL, None))), vec![issue("3")]);
    assert!(w.slots.is_empty());
}

fn slots_on_another_machine_do_not_limit_this_one() {
    let (_, effects) = three_ready_on_local(Some(slots(MAC, Some(1))));
    assert_eq!(authors(&effects), vec![issue("1"), issue("2"), issue("3")]);
}

fn a_reviewer_on_the_authors_machine_takes_its_slot_without_waiting() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            slots(LOCAL, Some(1)),
            group(),
            folder("f1", LOCAL),
            folder("f2", LOCAL),
            sync("1", 1),
            sync("2", 2),
            planned("1"),
            planned("2"),
            started("author-1", Role::Author, "1", LOCAL),
        ],
    );
    assert_eq!(stage(&w, "2"), Stage::Ready);
    assert_eq!(reviews(&w.apply(&ready("1"))), vec![]);
    assert_eq!(holds(&w, "1"), Some(LOCAL));
    assert_eq!(stage(&w, "2"), Stage::Ready);
    assert_eq!(reviews(&w.apply(&passed("1"))), vec![issue("1")]);
    w.apply(&started("reviewer-1", Role::Reviewer, "1", LOCAL));
    assert_eq!(fixes(&w.apply(&verdict("1", 1, false))), vec![issue("1")]);
    assert_eq!(holds(&w, "1"), Some(LOCAL));
    assert_eq!(stage(&w, "2"), Stage::Ready);
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    assert_eq!(reviews(&w.apply(&ready("1"))), vec![]);
    assert_eq!(holds(&w, "1"), Some(LOCAL));
    assert_eq!(reviews(&w.apply(&passed("1"))), vec![issue("1")]);
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    let effects = w.apply(&verdict("1", 2, true));
    assert_eq!(authors(&effects), vec![issue("2")]);
    assert_eq!(holds(&w, "1"), None);
}

fn a_reviewer_on_another_machine_is_counted_where_it_runs() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            slots(MAC, Some(1)),
            slots(LOCAL, Some(1)),
            group(),
            folder("f1", MAC),
            folder("f2", MAC),
            folder("f3", LOCAL),
            sync("1", 1),
            sync("2", 2),
            sync("3", 3),
            on("1", Role::Author, MAC),
            on("2", Role::Author, LOCAL),
            on("3", Role::Author, MAC),
            planned("1"),
            planned("2"),
            planned("3"),
            started("author-1", Role::Author, "1", MAC),
            started("author-2", Role::Author, "2", LOCAL),
        ],
    );
    assert_eq!(holds(&w, "1"), Some(MAC));
    assert_eq!(holds(&w, "2"), Some(LOCAL));
    assert_eq!(stage(&w, "3"), Stage::Ready, "mac's one slot is issue 1's");
    let effects = w.apply(&ready("1"));
    assert!(reviews(&effects).is_empty(), "{effects:?}");
    assert_eq!(authors(&effects), vec![issue("3")]);
    assert!(reviews(&w.missing().start).is_empty());
    assert_eq!(holds(&w, "1"), None);
    assert_eq!(holds(&w, "3"), Some(MAC));
    assert_eq!(w.slot_short(&w.issues[&issue("1")]), Some(machine(LOCAL)));
    assert!(
        crate::text::text(&w, &BTreeMap::new())
            .contains("  ankh#1 waiting for a build slot on local (review round 1)\n")
    );
    assert!(reviews(&w.apply(&passed("1"))).is_empty());
    assert_eq!(reviews(&w.apply(&ready("2"))), vec![]);
    assert_eq!(reviews(&w.apply(&passed("2"))), vec![issue("2")]);
    w.apply(&started("reviewer-2", Role::Reviewer, "2", LOCAL));
    w.apply(&Event::Told {
        issue: issue("2"),
        upto: 0,
    });
    w.apply(&verdict("2", 1, true));
    assert_eq!(holds(&w, "1"), Some(LOCAL));
    assert_eq!(reviews(&w.missing().start), vec![issue("1")]);
}

fn two_machines_reviewing_each_others_issues_do_not_deadlock() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            slots(LOCAL, Some(1)),
            slots(MAC, Some(1)),
            group(),
            folder("f1", LOCAL),
            folder("f2", MAC),
            sync("1", 1),
            sync("2", 2),
            on("1", Role::Author, LOCAL),
            on("1", Role::Reviewer, MAC),
            on("2", Role::Author, MAC),
            planned("1"),
            planned("2"),
            started("author-1", Role::Author, "1", LOCAL),
            started("author-2", Role::Author, "2", MAC),
        ],
    );
    assert_eq!(holds(&w, "1"), Some(LOCAL));
    assert_eq!(holds(&w, "2"), Some(MAC));
    assert!(reviews(&w.apply(&ready("1"))).is_empty());
    assert_eq!(holds(&w, "1"), None);
    assert!(reviews(&w.apply(&ready("2"))).is_empty());
    assert_eq!(holds(&w, "1"), Some(MAC));
    assert_eq!(holds(&w, "2"), Some(LOCAL));
    assert_eq!(reviews(&w.apply(&passed("2"))), vec![issue("2")]);
    assert_eq!(reviews(&w.apply(&passed("1"))), vec![issue("1")]);
    assert!(reviews(&w.missing().start).contains(&issue("1")));
}

fn an_approved_issue_holds_no_slot_and_a_later_fix_waits_for_one() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            slots(LOCAL, Some(1)),
            group(),
            folder("f1", LOCAL),
            folder("f2", LOCAL),
            sync("1", 1),
            sync("2", 2),
            planned("1"),
            planned("2"),
            started("author-1", Role::Author, "1", LOCAL),
            ready("1"),
            passed("1"),
            started("reviewer-1", Role::Reviewer, "1", LOCAL),
            Event::Told {
                issue: issue("1"),
                upto: 0,
            },
        ],
    );
    assert_eq!(stage(&w, "2"), Stage::Ready);
    assert_eq!(authors(&w.apply(&verdict("1", 1, true))), vec![issue("2")]);
    assert_eq!(stage(&w, "1"), Stage::Merging);
    w.apply(&started("author-2", Role::Author, "2", LOCAL));
    let refused = Event::MergeRefused {
        issue: issue("1"),
        reason: "the clock tower branch moved".into(),
    };
    let effects = w.apply(&refused);
    assert!(matches!(stage(&w, "1"), Stage::Fixing { .. }));
    assert!(fixes(&effects).is_empty(), "{effects:?}");
    assert!(fixes(&w.missing().start).is_empty());
    assert!(
        !w.waiting_on(&w.agents[&AgentId::new("author-1")]),
        "its idle author is neither reminded nor replaced"
    );
    assert!(
        crate::text::text(&w, &BTreeMap::new())
            .contains("  ankh#1 waiting for a build slot on local (fix)\n")
    );
    w.apply(&ready("2"));
    w.apply(&passed("2"));
    w.apply(&started("reviewer-2", Role::Reviewer, "2", LOCAL));
    w.apply(&Event::Told {
        issue: issue("2"),
        upto: 0,
    });
    w.apply(&verdict("2", 1, true));
    assert_eq!(fixes(&w.missing().start), vec![issue("1")]);
    assert!(w.waiting_on(&w.agents[&AgentId::new("author-1")]));
}

fn a_person_stopped_issue_gives_its_slot_up() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            slots(LOCAL, Some(1)),
            group(),
            folder("f1", LOCAL),
            folder("f2", LOCAL),
            sync("1", 1),
            sync("2", 2),
            planned("1"),
            planned("2"),
            started("author-1", Role::Author, "1", LOCAL),
        ],
    );
    let effects = w.apply(&Event::AgentStoppedByPerson {
        agent: AgentId::new("author-1"),
    });
    assert_eq!(authors(&effects), vec![issue("2")]);
    w.apply(&Event::IssueStartedByPerson { issue: issue("1") });
    assert_eq!(holds(&w, "1"), None);
    assert_eq!(authors(&w.missing().start), vec![issue("2")]);
    assert!(
        crate::text::text(&w, &BTreeMap::new())
            .contains("  ankh#1 waiting for a build slot on local (author)\n")
    );
}

fn a_restart_replays_slots_as_they_were() {
    let events = [
        slots(LOCAL, Some(1)),
        group(),
        folder("f1", LOCAL),
        folder("f2", LOCAL),
        sync("1", 1),
        sync("2", 2),
        planned("1"),
        planned("2"),
    ];
    let mut live = World::default();
    apply_all(&mut live, &events);
    let (mut w, _) = World::replay(&events);
    assert_eq!(w.slot_holders, live.slot_holders);
    assert_eq!(w.issues, live.issues);
    assert_eq!(holds(&w, "1"), Some(LOCAL));
    assert_eq!(stage(&w, "2"), Stage::Ready);
    assert_eq!(authors(&w.apply(&slots(LOCAL, Some(2)))), vec![issue("2")]);
    let effects = w.apply(&slots(LOCAL, Some(1)));
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::StopAgent { .. })),
        "{effects:?}"
    );
    assert_eq!(w.slots_in_use(&machine(LOCAL)), 2);
    let line = serde_json::to_string(&slots(MAC, Some(3))).expect("written");
    assert_eq!(
        serde_json::from_str::<Event>(&line).expect("read"),
        slots(MAC, Some(3))
    );
}

fn status_shows_each_machines_slots_in_use() {
    let (w, _) = three_ready_on_local(None);
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(
        text.contains("Machines\n  local  not read yet, no limit\nGroups"),
        "{text}"
    );
    let (mut w, _) = three_ready_on_local(Some(slots(LOCAL, Some(3))));
    w.apply(&closed("3", 3));
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(
        text.contains("Machines\n  local  not read yet, no limit; 2 of 3 build slots in use\n"),
        "{text}"
    );
}
