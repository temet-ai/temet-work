use crate::effect::Effect;
use crate::event::Event;
use crate::ids::AgentId;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::Plan;
use crate::model::Role;
use crate::world::World;

pub const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/// One hour, in milliseconds.
pub const HOUR: u64 = 60 * 60 * 1000;

pub fn rota12() -> IssueId {
    IssueId::new("ankh-morpork/watch", "12")
}

pub fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

/// A world where ankh-morpork/watch#12 has a plan and a work folder, `w1` on the machine
/// `pseudopolis`, so its author starts there.
pub fn planned() -> World {
    World::replay(&rota_events()).0
}

pub fn rota_events() -> [Event; 4] {
    [
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh-morpork/watch")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Hogswatch")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("ankh-morpork/watch"),
            machine: MachineId::new("pseudopolis"),
            path: "/srv/rota/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: rota12(),
            title: "Mend the clock in the Watch House".into(),
            milestone: Some(MilestoneId::new("Hogswatch")),
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: rota12(),
            plan: Plan::default(),
        },
    ]
}

/// The start of `id`, an author of ankh-morpork/watch#12 in `w1`, with `model` and the
/// session `session`.
pub fn author(id: &str, model: Option<&str>, session: Option<&str>) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(rota12()),
        machine: MachineId::new("pseudopolis"),
        folder: Some(FolderId::new("w1")),
        fresh: None,
        secret_digest: None,
        runtime: Some("alpha".into()),
        model: model.map(String::from),
        session_id: session.map(String::from),
    }
}

pub fn lost(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: crate::model::AgentState::Ended,
        lost: true,
    }
}

pub fn ended(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: crate::model::AgentState::Ended,
        lost: false,
    }
}

pub fn resumed(id: &str, from: &str) -> Event {
    Event::SessionResumed {
        agent: agent(id),
        from: agent(from),
        session_id: SESSION.into(),
    }
}

/// The launch of the next author of ankh-morpork/watch#12, in `w1`.
pub fn next_author(w: &World) -> crate::launch::Launch {
    assert_eq!(
        w.missing().start,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: rota12(),
            folder: Some(FolderId::new("w1")),
        }]
    );
    w.launch(
        &GroupId::new("watch"),
        Role::Author,
        &rota12(),
        Some(&FolderId::new("w1")),
    )
    .expect("a launch")
}
