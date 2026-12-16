use crate::event::Event;
use crate::event::Verdict;
use crate::ids::AgentId;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::MachineId;
use crate::model::AgentState;
use crate::model::Plan;
use crate::model::Role;
use crate::world::World;

pub fn watch_12() -> crate::ids::IssueId {
    crate::ids::IssueId::new("watch", "12")
}

pub fn start(id: &str, role: Role, machine: &str, model: &str) -> Event {
    start_on(&watch_12(), id, role, machine, model)
}

pub fn start_on(
    issue: &crate::ids::IssueId,
    id: &str,
    role: Role,
    machine: &str,
    model: &str,
) -> Event {
    Event::AgentStarted {
        agent: AgentId::new(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue.clone()),
        machine: MachineId::new(machine),
        folder: (role == Role::Author).then(|| FolderId::new("w1")),
        fresh: Some(crate::launch::Fresh::FirstOfRole),
        secret_digest: None,
        runtime: Some("golem".into()),
        model: Some(model.into()),
        session_id: None,
        effort: Some("high".into()),
        brief: None,
        base: None,
        issue_text: None,
    }
}

pub fn ended(id: &str) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(id),
        state: AgentState::Ended,
        lost: false,
    }
}

pub fn ready() -> Event {
    Event::PullRequestReady {
        issue: watch_12(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

pub fn checks() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    }
}

pub fn reviewed(round: u8, verdict: Verdict) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round,
        verdict,
        failed: None,
        open: None,
    }
}

pub fn setup() -> [Event; 4] {
    [
        Event::ProjectAdded {
            project: crate::ids::ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: Some("ankh-morpork/watch".into()),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![crate::ids::ProjectId::new("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: crate::ids::ProjectId::new("watch"),
            machine: MachineId::new("morpork"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "A night shift rota".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
    ]
}

pub fn world() -> World {
    World::replay(&setup()).0
}

pub fn rows() -> Vec<(u64, Event)> {
    vec![
        (1_000, start("vimes", Role::Refiner, "ankh", "opus")),
        (
            2_000,
            Event::PlanWritten {
                issue: watch_12(),
                plan: Plan::default(),
            },
        ),
        (2_100, ended("vimes")),
        (3_000, start("carrot", Role::Author, "morpork", "sonnet")),
        (4_000, ready()),
        (4_100, checks()),
        (4_200, start("angua", Role::Reviewer, "ankh", "opus")),
        (
            5_000,
            reviewed(
                1,
                Verdict::Block {
                    points: vec!["The rota omits Sam Vimes".into()],
                },
            ),
        ),
        (5_100, ended("angua")),
        (6_000, ready()),
        (6_100, checks()),
        (6_200, start("angua-2", Role::Reviewer, "ankh", "opus")),
        (7_000, reviewed(2, Verdict::Approve)),
        (7_100, ended("angua-2")),
        (
            8_000,
            Event::Merged {
                snapshot: None,
                commit: None,
                issue: watch_12(),
                repo: None,
            },
        ),
        (8_100, ended("carrot")),
    ]
}
