use crate::event::Event;
use crate::ids::AgentId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::ProjectId;
use crate::model::Role;
use crate::world::World;

pub fn issue() -> IssueId {
    IssueId::new("ankh", "1")
}

/// ankh#1 is being refined by refiner-1.
pub fn refining() -> World {
    let (w, _) = World::replay(&[
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "t".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: issue(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("refiner-1"),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(issue()),
            machine: MachineId::new("local"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        },
    ]);
    w
}
