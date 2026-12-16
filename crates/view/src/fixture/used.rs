use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::AgentState;
use temet_work_model::model::Role;

pub fn ankh(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

pub fn setup() -> Vec<Event> {
    vec![
        Event::GroupCreated {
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
        },
        Event::IssueSynced {
            labels: None,
            issue: ankh("1"),
            title: "The lamp on Treacle Mine Road".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    ]
}

pub fn started(id: &str, role: Role, runtime: &str, model: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(ankh("1")),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some(runtime.into()),
        model: Some(model.into()),
        session_id: None,
    }
}

pub fn ended(id: &str, lost: bool) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: AgentState::Ended,
        lost,
    }
}

pub fn used(id: &str, tokens: u64, cost_cents: Option<u64>) -> Event {
    Event::AgentUsed {
        agent: agent(id),
        tokens,
        cost_cents,
        requests: None,
    }
}
