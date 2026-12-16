use crate::effect::Effect;
use crate::event::Event;
use crate::ids::AgentId;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::AgentState;
use crate::model::Plan;
use crate::model::Role;
use crate::world::World;

pub const MAC: &str = "mac";

pub fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub fn machine(id: &str) -> MachineId {
    MachineId::new(id)
}

pub fn group() -> Event {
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

pub fn folder(id: &str, on: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: ProjectId::new("ankh"),
        machine: machine(on),
        path: format!("/srv/ankh/{id}"),
        kind: Default::default(),
    }
}

pub fn slots(on: &str, n: Option<usize>) -> Event {
    Event::MachineSet {
        machine: machine(on),
        limits: crate::machine::Limits::sessions(n),
    }
}

pub fn sync(key: &str, order: u64) -> Event {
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

pub fn closed(key: &str, order: u64) -> Event {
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

pub fn planned(key: &str) -> Event {
    Event::PlanWritten {
        issue: issue(key),
        plan: Plan::default(),
    }
}

pub fn started(agent: &str, role: Role, key: &str, at: &str) -> Event {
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

pub fn ready(key: &str) -> Event {
    Event::PullRequestReady {
        issue: issue(key),
        pull: Some(format!("5{key}")),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

pub fn apply_all(w: &mut World, events: &[Event]) -> Vec<Effect> {
    events.iter().flat_map(|e| w.apply(e)).collect()
}

/// The issues `effects` ask a review round of.
pub fn reviews(effects: &[Effect]) -> Vec<IssueId> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::StartReview { issue, .. } => Some(issue.clone()),
            _ => None,
        })
        .collect()
}

pub fn changed(agent: &str, state: AgentState) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(agent),
        state,
        lost: false,
    }
}

pub fn tree(name: &str, on: &str) -> Event {
    let mut e = folder(name, on);
    if let Event::FolderAdded { kind, .. } = &mut e {
        *kind = crate::model::FolderKind::Worktree {
            checkout: "/srv/watch".into(),
        };
    }
    e
}
