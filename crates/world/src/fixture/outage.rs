use crate::Event;
use crate::World;
use crate::ids::AgentId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::ProjectId;
use crate::model::Account;
use crate::model::AgentSpec;
use crate::model::AgentState;
use crate::model::Role;

pub const MINUTE: u64 = 60_000;

pub const AT: u64 = 1_800_000_000_000;

pub const ERROR: &str = "API Error: 529 overloaded";

pub fn issue(n: &str) -> IssueId {
    IssueId::new("watch", n)
}

pub fn account() -> Account {
    Account::of("hex", MachineId::new("local"))
}

pub fn started(id: &str, on: &str) -> Event {
    Event::AgentStarted {
        agent: AgentId::new(id),
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: Some(issue(on)),
        machine: MachineId::new("local"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("hex".into()),
        model: None,
        session_id: None,
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    }
}

pub fn changed(id: &str, state: AgentState) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(id),
        state,
        lost: false,
    }
}

pub fn working(id: &str) -> Event {
    changed(
        id,
        AgentState::Working {
            doing: "Inspecting the watch rota".into(),
        },
    )
}

pub fn error(id: &str) -> Event {
    changed(
        id,
        AgentState::Errored {
            line: ERROR.into(),
            limit: false,
        },
    )
}

pub fn events() -> Vec<Event> {
    let mut events = vec![Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "The Watch".into(),
        projects: vec![ProjectId::new("watch")],
        areas: vec![],
        milestones: vec![],
        refining_at_once: 4,
        model: None,
        queue_low: Some(0),
        investigate_every: None,
        does: None,
        agents: [(
            Role::Refiner,
            AgentSpec {
                id: "ponder".into(),
                runtime: "hex".into(),
                model: "hex".into(),
                effort: None,
                escalate_to: None,
            },
        )]
        .into(),
    }];
    for n in ["1", "2"] {
        events.push(Event::IssueSynced {
            labels: None,
            issue: issue(n),
            title: format!("Check watch rota {n}"),
            milestone: None,
            depends_on: vec![],
            order: n.parse().unwrap(),
            from_outside: false,
            closed: false,
        });
    }
    events.extend([started("refiner-1", "1"), started("refiner-2", "2")]);
    events
}

pub fn world(events: &[Event]) -> World {
    World::default().replay_at(events.iter().map(|e| (AT, e))).0
}

pub fn end(w: &mut World, id: &str) {
    w.apply_at(AT, &changed(id, AgentState::Ended));
}
