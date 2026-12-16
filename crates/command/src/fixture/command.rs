use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Check;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::model::Stage;
use temet_work_world::world::World;

pub fn issue() -> IssueId {
    IssueId::new("ankh", "1")
}

pub fn plan() -> Plan {
    Plan {
        repos: Vec::new(),
        settings: Default::default(),
        checks: vec![Check {
            done_when: "the clock strikes thirteen".into(),
            proven_by: "listening at midnight".into(),
            state: None,
        }],
        ..Default::default()
    }
}

/// A world where ankh#1 is being refined.
pub fn refining() -> World {
    let (w, _) = World::replay(&[
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: "/srv/ankh/f1".into(),
            kind: Default::default(),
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
        agent(Role::Refiner, "ankh", "1"),
        agent(Role::Author, "ankh", "1"),
        agent(Role::Reviewer, "ankh", "1"),
        agent(Role::Arbiter, "ankh", "1"),
        agent(Role::Author, "ankh", "2"),
    ]);
    w
}

pub fn agent(role: Role, project: &str, key: &str) -> Event {
    let id = if key == "1" {
        format!("{}-1", role.name())
    } else {
        format!("{}-{key}", role.name())
    };
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(&id),
        group: GroupId::new("watch"),
        role,
        issue: Some(IssueId::new(project, key)),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

/// The agent whose step the command is, on ankh#1.
pub fn owner(command: &Command) -> Option<AgentId> {
    let role = match command {
        Command::Plan { .. } => Role::Refiner,
        Command::Ready { .. } => Role::Author,
        Command::Review { .. } => Role::Reviewer,
        Command::Rule { .. } => Role::Arbiter,
        _ => return None,
    };
    Some(AgentId::new(format!("{}-1", role.name())))
}

/// Text holding the controls the intake drops and the line breaks it makes
/// line feeds.
pub const NOISY: &str =
    "a\u{b}b\u{c}c\u{8}d\u{1b}[1Ee\0f\u{7f}g\u{85}h\u{2028}i\u{2029}j\rk\r\nl\tm";

/// [`NOISY`] as it is stored: only line feeds and tabs are left.
pub const STORED: &str = "abcd[1Eefg\nh\ni\nj\nk\nl\tm";

/// The event `command` from its owner becomes on `w`, applied to it.
pub fn logged(w: &mut World, command: &Command) -> Event {
    if matches!(command, Command::Review { .. }) {
        w.apply(&Event::Told {
            issue: issue(),
            upto: 0,
        });
    }
    let event = w
        .check(owner(command).as_ref(), command)
        .expect("accepted")
        .expect("an event");
    w.apply(&event);
    event
}

/// ankh#1 being worked on by author-1, its plan written.
pub fn working() -> World {
    let mut w = refining();
    logged(
        &mut w,
        &Command::Plan {
            issue: issue(),
            plan: plan(),
        },
    );
    assert_eq!(w.issues[&issue()].stage, Stage::Working);
    w
}
