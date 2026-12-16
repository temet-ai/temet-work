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
use crate::model::FolderKind;
use crate::model::Plan;
use crate::model::Role;
use crate::model::Stage;
use crate::world::World;

pub fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub fn main_folder() -> FolderId {
    FolderId::new("ankh/main")
}

pub const PATH: &str = "/home/vimes/ankh";

pub fn setup() -> Vec<Event> {
    vec![
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Clocks")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: main_folder(),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: PATH.into(),
            kind: FolderKind::Main,
        },
    ]
}

/// ankh#`key` synced and planned: ready, and placed in the main folder when
/// it is free.
pub fn ready_issue(key: &str, order: u64) -> [Event; 2] {
    [
        Event::IssueSynced {
            labels: None,
            issue: issue(key),
            title: format!("Mend clock {key}"),
            milestone: Some(MilestoneId::new("Clocks")),
            depends_on: Vec::new(),
            order,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: issue(key),
            plan: Plan::default(),
        },
    ]
}

pub fn prepared(key: &str) -> Event {
    Event::FolderPrepared {
        commit: None,
        folder: main_folder(),
        issue: issue(key),
    }
}

pub fn author_started(agent: &str, key: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: Some(main_folder()),
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

pub fn ended(agent: &str) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(agent),
        state: AgentState::Ended,
        lost: false,
    }
}

/// How ankh#3 finishes: merged by the loop, or closed in its tracker, as when
/// a person merges its pull request on the code host.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Finish {
    Merged,
    Closed,
}

impl Finish {
    pub fn event(self) -> Event {
        match self {
            Self::Merged => Event::Merged {
                snapshot: None,
                commit: None,
                issue: issue("3"),
                repo: None,
            },
            Self::Closed => Event::IssueSynced {
                labels: None,
                issue: issue("3"),
                title: "Mend clock 3".into(),
                milestone: Some(MilestoneId::new("Clocks")),
                depends_on: Vec::new(),
                order: 1,
                from_outside: false,
                closed: true,
            },
        }
    }

    /// What finishing ankh#3 asks for with `author` still running.
    pub fn effects(self, author: Option<&str>) -> Vec<Effect> {
        let close = (self == Self::Merged).then(|| Effect::Close { issue: issue("3") });
        let stop = author.map(|a| Effect::StopAgent {
            agent: AgentId::new(a),
        });
        close
            .into_iter()
            .chain(stop)
            .chain([Effect::ReleaseFolder {
                folder: main_folder(),
            }])
            .collect()
    }
}

pub fn back() -> Effect {
    Effect::SwitchBack {
        machine: MachineId::new("morpork"),
        path: PATH.into(),
    }
}

pub fn finished() -> Event {
    Event::SwitchBackFinished {
        machine: MachineId::new("morpork"),
        path: PATH.into(),
    }
}

/// ankh#4 is given the main folder: its preparation is asked for.
pub fn prepare_4() -> Effect {
    Effect::Prepare {
        issue: issue("4"),
        folder: main_folder(),
    }
}

/// ankh#3 holds the main folder, prepared for it when `prepared`, with an
/// author started in it when `author`; ankh#4 is ready and waits for it.
pub fn worked(prepared_for_3: bool, author: bool) -> (World, Vec<Event>) {
    let mut log = setup();
    log.extend(ready_issue("3", 1));
    if prepared_for_3 {
        log.push(prepared("3"));
    }
    if author {
        log.push(author_started("author-1", "3"));
    }
    log.extend(ready_issue("4", 2));
    let (w, _) = World::replay(&log);
    assert_eq!(w.folders[&main_folder()].holder, Some(issue("3")));
    assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
    (w, log)
}
