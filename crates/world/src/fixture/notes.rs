use crate::event::Event;
use crate::ids::AgentId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::ProjectId;
use crate::model::Note;
use crate::model::NoteKind;
use crate::model::Plan;
use crate::model::Role;
use crate::world::World;
use std::collections::BTreeMap;

pub const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

pub fn ankh(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub fn id(n: u32) -> String {
    format!("0193a1b2-7c3d-4e4f-8a5b-{n:012x}")
}

pub fn started(agent: &str, role: Role, key: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(ankh(key)),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: Some(SESSION.into()),
    }
}

/// Issues 1 and 2 of ankh in review round 1: author-1 and reviewer-1 on 1,
/// author-2 on 2, and pull request 51's head known.
pub fn in_review() -> World {
    review_events(true)
}

pub fn review_events(with_agents: bool) -> World {
    let mut events = vec![Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 2,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    }];
    for key in ["1", "2"] {
        events.push(Event::IssueSynced {
            labels: None,
            issue: ankh(key),
            title: format!("The lamp on Treacle Mine Road {key}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        });
        events.push(Event::PlanWritten {
            issue: ankh(key),
            plan: Plan::default(),
        });
        events.push(started(&format!("author-{key}"), Role::Author, key));
    }
    events.push(Event::PullRequestReady {
        issue: ankh("1"),
        pull: Some("51".into()),
        pulls: BTreeMap::new(),
        replies: Vec::new(),
        tests: None,
    });
    events.push(Event::PullHead {
        issue: ankh("1"),
        repo: ProjectId::new("ankh"),
        number: "51".into(),
        head: "c0ffee".into(),
    });
    events.push(started("reviewer-1", Role::Reviewer, "1"));
    if !with_agents {
        events.retain(|e| !matches!(e, Event::AgentStarted { .. }));
    }
    World::replay(&events).0
}

/// Note `n` on ankh#1 by `by` of `role`, written at applied count `at`.
pub fn written(n: u32, by: &str, role: Role, kind: NoteKind, at: u64, text: &str) -> Note {
    Note {
        id: id(n),
        issue: ankh("1"),
        kind,
        by: Some(AgentId::new(by)),
        stage: Some(crate::model::Step::of(role).name().to_string()),
        round: None,
        step: None,
        session: None,
        heads: BTreeMap::new(),
        replaces: None,
        at,
        at_ms: 0,
        text: text.into(),
    }
}
