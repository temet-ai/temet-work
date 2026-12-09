//! The wait before `continue` after a turn that ended on a usage limit: how it
//! grows with each such turn in a row, starts over after one that goes through,
//! and comes out the same from a replay, a store's objects and an older log.

use std::collections::BTreeMap;

use super::*;
use crate::ids::{GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{AgentSpec, Role};

const MINUTE: u64 = 60_000;
/// When the agent errors first, in milliseconds since 1970.
const AT: u64 = 1_796_775_060_000;

fn author() -> AgentId {
    AgentId::new("author-1")
}

/// ankh#1, the watch on runtime alpha, and author-1 started on it at [`AT`].
fn world() -> Vec<(u64, Event)> {
    let spec = AgentSpec {
        id: "alpha".into(),
        runtime: "alpha".into(),
        model: "hex".into(),
        effort: None,
        escalate_to: None,
    };
    let issue = IssueId::new("ankh", "1");
    [
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "The watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("m1")],
            refining_at_once: 3,
            model: None,
            queue_low: Some(0),
            investigate_every: None,
            does: None,
            agents: [(Role::Author, spec)].into_iter().collect(),
        },
        Event::IssueSynced {
            issue: issue.clone(),
            title: "Wind the clock of the Tower of Art".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: Vec::new(),
            order: 1,
            closed: false,
        },
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: author(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(issue),
            machine: MachineId::new(crate::world::LOCAL),
            folder: None,
            secret_digest: None,
            runtime: Some("alpha".into()),
            model: None,
            session_id: None,
        },
    ]
    .into_iter()
    .map(|e| (AT, e))
    .collect()
}

fn changed(state: AgentState) -> Event {
    Event::AgentChanged {
        agent: author(),
        state,
        lost: false,
    }
}

fn on_limit() -> Event {
    changed(AgentState::Errored {
        line: "You've hit your weekly limit · resets Dec 14, 9am".into(),
        limit: true,
    })
}

fn continued(due_ms: u64) -> Event {
    Event::Continued {
        agent: author(),
        due_ms,
    }
}

fn replayed(events: &[(u64, Event)]) -> World {
    World::default()
        .replay_at(events.iter().map(|(at, e)| (*at, e)))
        .0
}

#[test]
fn the_wait_is_15_then_30_then_60_minutes_then_every_2_hours() {
    let waits: Vec<u64> = (1..=6).map(|n| wait_ms(n) / MINUTE).collect();
    assert_eq!(waits, [15, 30, 60, 120, 120, 120]);
}

#[test]
fn each_turn_in_a_row_on_a_limit_waits_longer_and_one_that_goes_through_starts_over() {
    let mut events = world();
    let mut at = AT;
    let mut waits = Vec::new();
    for _ in 0..5 {
        events.push((at, on_limit()));
        let due = replayed(&events).agents[&author()]
            .continue_ms()
            .expect("it waits to be continued");
        waits.push((due - at) / MINUTE);
        events.push((due, continued(due)));
        let w = replayed(&events);
        assert_eq!(w.agents[&author()].continue_ms(), None, "working again");
        at = due + MINUTE;
    }
    assert_eq!(waits, [15, 30, 60, 120, 120]);

    events.push((at, changed(AgentState::Idle)));
    let through = replayed(&events);
    assert_eq!(through.agents[&author()].limits_in_row, 0);
    events.push((at + MINUTE, on_limit()));
    assert_eq!(
        replayed(&events).agents[&author()].continue_ms(),
        Some(at + MINUTE + 15 * MINUTE),
        "a turn that went through starts the count over"
    );
}

#[test]
fn an_error_of_another_kind_is_not_a_limit_and_starts_the_count_over() {
    let mut events = world();
    events.push((AT, on_limit()));
    events.push((AT + 15 * MINUTE, continued(AT + 15 * MINUTE)));
    events.push((
        AT + 16 * MINUTE,
        changed(AgentState::Errored {
            line: "API Error: 529 overloaded".into(),
            limit: false,
        }),
    ));
    let w = replayed(&events);
    let a = &w.agents[&author()];
    assert_eq!((a.continue_ms(), a.limits_in_row), (None, 0));
}

#[test]
fn a_replay_and_a_stores_objects_give_the_same_wait() {
    let mut events = world();
    events.push((AT, on_limit()));
    events.push((AT + 15 * MINUTE, continued(AT + 15 * MINUTE)));
    events.push((AT + 16 * MINUTE, on_limit()));
    let mut live = World::default();
    for (at, e) in &events {
        live.apply_at(*at, e);
    }
    let due = Some(AT + 16 * MINUTE + 30 * MINUTE);
    assert_eq!(live.agents[&author()].continue_ms(), due);
    assert_eq!(replayed(&events).agents[&author()].continue_ms(), due);
    let restarted = World::from_loaded(live.objects(), BTreeMap::new());
    assert_eq!(restarted.agents[&author()].continue_ms(), due);
}

#[test]
fn an_older_logs_reset_time_reads_as_a_limit_and_is_not_waited_for() {
    let mut events = world();
    let five_days = AT + 5 * 24 * 60 * MINUTE;
    let older: Event = serde_json::from_value(serde_json::json!({"AgentChanged": {
        "agent": "author-1",
        "state": {"Errored": {
            "line": "You've hit your weekly limit · resets Dec 14, 9am",
            "resets_ms": five_days,
        }},
        "lost": false,
    }}))
    .expect("an older build's event reads");
    assert_eq!(older, on_limit());
    events.push((AT, older));
    let old_continue: Event = serde_json::from_value(serde_json::json!({"Continued": {
        "agent": "author-1", "resets_ms": five_days,
    }}))
    .expect("an older build's continue reads");
    assert_eq!(
        replayed(&events).agents[&author()].continue_ms(),
        Some(AT + 15 * MINUTE)
    );
    events.push((AT + MINUTE, old_continue));
    assert_eq!(replayed(&events).agents[&author()].continue_ms(), None);
}
