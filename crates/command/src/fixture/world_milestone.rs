use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::event::Event;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::MilestoneId;
use temet_work_model::ids::ProjectId;
use temet_work_model::milestone_run::Action;
use temet_work_model::view::StageWord;
use temet_work_world::world::World;

pub const WATCH: &str = "ankh-morpork/watch";

pub fn pid() -> ProjectId {
    ProjectId::new(WATCH)
}

pub fn hog() -> MilestoneId {
    MilestoneId::new("Hogswatch")
}

pub fn wi(key: &str) -> IssueId {
    IssueId::new(WATCH, key)
}

pub fn wsync(key: &str, milestone: &str, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: wi(key),
        title: format!("issue {key}"),
        milestone: Some(MilestoneId::new(milestone)),
        depends_on: vec![],
        order,
        from_outside: false,
        closed: false,
    }
}

/// The night watch taking Hogswatch and Soul Cake of `ankh-morpork/watch`, refining `at_once`
/// issues at a time, with two folders.
pub fn city(at_once: usize) -> World {
    let (w, _) = World::replay(&[
        Event::ProjectAdded {
            project: pid(),
            tracker: "fake".into(),
            name: "watch".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![pid()],
            areas: Vec::new(),
            milestones: vec![hog(), MilestoneId::new("Soul Cake")],
            refining_at_once: at_once,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: pid(),
            machine: MachineId::new("morpork"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
    ]);
    w
}

pub fn ran(action: Action, until: Option<StageWord>) -> Event {
    Event::MilestoneRunSet {
        project: pid(),
        milestone: hog(),
        action,
        until,
        until_stage: None,
    }
}

pub fn person(w: &World, command: &Command) -> Result<Vec<Event>, String> {
    w.events(None, command)
}

pub fn command_of(action: Action, at_ms: Option<u64>) -> Command {
    let (project, milestone) = (pid(), hog());
    match action {
        Action::Run => Command::RunMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            until: None,
            at_ms,
        },
        Action::Resume => Command::ResumeMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            at_ms,
        },
        Action::Pause => Command::PauseMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            at_ms,
        },
        Action::Stop => Command::StopMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            at_ms,
        },
    }
}
