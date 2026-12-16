//! Session admission, worktree placement and handoff between roles.

pub(crate) use temet_work_world::fixture::world_slots::{
    MAC, apply_all, changed, group, issue, planned, ready, reviews, slots, started, sync,
};
pub use temet_work_world::fixture::world_slots::{folder, machine};

use std::collections::BTreeMap;

use super::*;
use crate::event::Event;
use crate::model::Role;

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
