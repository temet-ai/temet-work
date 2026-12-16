use temet_work_model::command::Command;
use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::LeaseHolder;
use temet_work_model::model::Role;
use temet_work_world::world::World;

pub const T0: u64 = 1_764_770_000_000;

pub const TERM: u64 = 180_000;

pub fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

pub fn holder(machine: &str, pid: u32) -> LeaseHolder {
    LeaseHolder {
        machine: MachineId::new(machine),
        pid,
    }
}

/// Projects ankh and quirm, with author-1 started on ankh, and the clock at
/// `T0`.
pub fn world() -> World {
    let mut events = Vec::new();
    for project in ["ankh", "quirm"] {
        events.push(Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: "fake".into(),
            name: format!("ankh-morpork/{project}"),
            code_host: None,
            repo: None,
        });
    }
    events.push(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: None,
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let mut w = World::replay(&events).0;
    w.clock.now_ms = T0;
    w
}

pub fn take(machine: &str, pid: u32, for_ms: u64) -> Command {
    Command::TakeLease {
        project: ankh(),
        kind: "drive".into(),
        key: "morpork".into(),
        holder: holder(machine, pid),
        for_ms,
    }
}
