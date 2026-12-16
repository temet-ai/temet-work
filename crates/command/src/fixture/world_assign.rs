use crate::command::Commands as _;
use crate::fixture::world::apply_all;
use std::collections::BTreeMap;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::model::Agent;
use temet_work_model::model::Role;
use temet_work_world::fixture::world::ended;
use temet_work_world::fixture::world::folder;
use temet_work_world::fixture::world::group;
use temet_work_world::fixture::world::issue;
use temet_work_world::fixture::world::planned;
use temet_work_world::fixture::world::started;
use temet_work_world::fixture::world::sync;
use temet_work_world::world::World;

pub fn assign(key: &str, agent: &str) -> Command {
    Command::Assign {
        issue: issue(key),
        agent: AgentId::new(agent),
    }
}

pub fn unassign(key: &str, agent: &str) -> Command {
    Command::Unassign {
        issue: issue(key),
        agent: AgentId::new(agent),
    }
}

/// Runs a person's `command` on `w` and returns what its one event led to.
pub fn person(w: &mut World, command: &Command) -> Vec<Effect> {
    let events = w
        .events(None, command)
        .unwrap_or_else(|why| panic!("refused: {why}"));
    assert_eq!(events.len(), 1, "one event: {events:?}");
    apply_all(w, &events)
}

pub fn agent<'a>(w: &'a World, id: &str) -> &'a Agent {
    &w.agents[&AgentId::new(id)]
}

pub fn stop(agent: &str) -> Effect {
    Effect::StopAgent {
        agent: AgentId::new(agent),
    }
}

pub fn brief(agent: &str, key: &str) -> Effect {
    Effect::Brief {
        agent: AgentId::new(agent),
        issue: issue(key),
    }
}

pub fn round(key: &str, round: u8) -> Effect {
    Effect::StartReview {
        issue: issue(key),
        round,
    }
}

pub fn approve(key: &str) -> Command {
    Command::Review {
        issue: issue(key),
        verdict: Verdict::Approve,
        failed: Vec::new(),
        open: Vec::new(),
    }
}

pub fn ready(key: &str) -> Command {
    Command::Ready {
        issue: issue(key),
        pull: Some("57".into()),
        pulls: BTreeMap::new(),
        replies: Vec::new(),
    }
}

pub fn by(agent: &str) -> AgentId {
    AgentId::new(agent)
}

/// Issues 1 and 2 of ankh being refined, refiner-1 on 1 and refiner-2 on 2.
pub fn two_refining_events() -> Vec<Event> {
    vec![
        group(&["m1"], 2),
        folder("f1"),
        folder("f2"),
        sync("1", "m1", 1, &[]),
        sync("2", "m1", 2, &[]),
        started("refiner-1", Role::Refiner, "1"),
        started("refiner-2", Role::Refiner, "2"),
    ]
}

pub fn two_refining() -> World {
    World::replay(&two_refining_events()).0
}

/// Issues 1 and 2 in review round 1 on pull requests 51 and 52, CI passed on
/// each: author-1 and reviewer-1 on 1, author-2 and reviewer-2 on 2, each
/// reviewer told.
pub fn two_in_review_events() -> Vec<Event> {
    let mut events = two_refining_events();
    for key in ["1", "2"] {
        events.push(planned(key));
        events.push(ended(&format!("refiner-{key}")));
    }
    for key in ["1", "2"] {
        events.push(started(&format!("author-{key}"), Role::Author, key));
        events.push(Event::PullRequestReady {
            issue: issue(key),
            pull: Some(format!("5{key}")),
            pulls: BTreeMap::new(),
            replies: Vec::new(),
            tests: None,
        });
        events.push(ci_passed(key));
        events.push(started(&format!("reviewer-{key}"), Role::Reviewer, key));
    }
    events
}

/// CI passed on issue `key`'s change.
pub fn ci_passed(key: &str) -> Event {
    Event::ChecksFinished {
        issue: issue(key),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    }
}

pub fn two_in_review() -> World {
    World::replay(&two_in_review_events()).0
}
