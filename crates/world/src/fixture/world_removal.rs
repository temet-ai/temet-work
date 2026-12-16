use crate::effect::Effect;
use crate::event::Event;
use crate::event::Verdict;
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
use crate::model::Stage;
use crate::world::World;

pub fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub fn watch() -> GroupId {
    GroupId::new("watch")
}

pub fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

pub fn project() -> Event {
    Event::ProjectAdded {
        project: ankh(),
        tracker: "fake".into(),
        name: "city/ankh".into(),
        code_host: None,
        repo: None,
    }
}

pub fn group(projects: &[&str]) -> Event {
    Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: projects.iter().map(|p| ProjectId::new(*p)).collect(),
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("Clocks")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    }
}

pub fn folder(id: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: ankh(),
        machine: MachineId::new("morpork"),
        path: format!("/srv/{id}"),
        kind: Default::default(),
    }
}

pub fn sync(key: &str, milestone: &str, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new(milestone)),
        depends_on: Vec::new(),
        order,
        from_outside: false,
        closed: false,
    }
}

pub fn planned(key: &str) -> Event {
    Event::PlanWritten {
        issue: issue(key),
        plan: Plan::default(),
    }
}

pub fn author_started(agent: &str, key: &str, folder: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: watch(),
        role: Role::Author,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: Some(FolderId::new(folder)),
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

pub fn ready(key: &str) -> Event {
    Event::PullRequestReady {
        issue: issue(key),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

pub fn approved(key: &str) -> [Event; 2] {
    [
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue(key),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        },
        Event::ChecksFinished {
            issue: issue(key),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
    ]
}

pub fn merged(key: &str) -> Event {
    Event::Merged {
        snapshot: None,
        commit: None,
        issue: issue(key),
        repo: None,
    }
}

pub fn apply_all(w: &mut World, events: &[Event]) -> Vec<Effect> {
    events.iter().flat_map(|e| w.apply(e)).collect()
}

pub fn starts_author(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::StartAgent {
                role: Role::Author,
                ..
            }
        )
    })
}

/// `ankh#3` has an author working in `ankh-1`, the only work folder, and
/// `ankh#4` is ready and waits for one.
pub fn author_in_ankh_1() -> World {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            project(),
            group(&["ankh"]),
            folder("ankh-1"),
            sync("3", "Clocks", 1),
            planned("3"),
            author_started("author-1", "3", "ankh-1"),
            sync("4", "Clocks", 2),
            planned("4"),
        ],
    );
    assert_eq!(w.issues[&issue("3")].stage, Stage::Working);
    assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
    w
}
