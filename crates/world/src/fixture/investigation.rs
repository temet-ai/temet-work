use crate::effect::Effect;
use crate::event::Event;
use crate::ids::AgentId;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::launch::Launch;
use crate::model::AgentState;
use crate::model::Role;
use crate::model::Stage;
use crate::world::World;

pub const MINUTE: u64 = 60_000;

pub fn watch() -> GroupId {
    GroupId::new("watch")
}

pub fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

pub fn project(id: &str, name: &str) -> Event {
    Event::ProjectAdded {
        project: ProjectId::new(id),
        tracker: "fake".into(),
        name: name.into(),
        code_host: None,
        repo: None,
    }
}

pub fn group(
    milestones: &[&str],
    queue_low: Option<usize>,
    investigate_every: Option<u64>,
) -> Event {
    Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: vec![ankh()],
        areas: Vec::new(),
        milestones: milestones.iter().map(|m| MilestoneId::new(*m)).collect(),
        refining_at_once: 1,
        model: None,
        queue_low,
        investigate_every,
        does: None,
        agents: Default::default(),
    }
}

pub fn folder(id: &str, project: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: ProjectId::new(project),
        machine: MachineId::new("morpork"),
        path: format!("/srv/{project}/{id}"),
        kind: Default::default(),
    }
}

pub fn sync(key: &str, milestone: Option<&str>) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", key),
        title: format!("issue {key}"),
        milestone: milestone.map(MilestoneId::new),
        depends_on: vec![],
        order: key.parse().unwrap_or(0),
        from_outside: false,
        closed: false,
    }
}

/// A world with project ankh, one work folder of it, and the group watch.
pub fn short(queue_low: Option<usize>) -> World {
    World::replay(&[
        project("ankh", "city/ankh"),
        folder("f1", "ankh"),
        group(&["First"], queue_low, None),
    ])
    .0
}

/// What the host does at `now_ms`, with parts that start every investigator
/// asked for: applies the clock's events and starts each investigator the loop
/// asks for. Returns the investigators started.
pub fn tick(w: &mut World, now_ms: u64) -> Vec<Launch> {
    let mut started = Vec::new();
    for event in w.investigation_events(now_ms, true) {
        for effect in w.apply(&event) {
            if let Effect::Investigate { group } = effect {
                let launch = w.launch_investigator(&group).expect("a launch");
                w.apply(&Event::AgentStarted {
                    effort: None,
                    brief: None,
                    base: None,
                    issue_text: None,
                    agent: launch.agent.clone(),
                    group: launch.group.clone(),
                    role: launch.brief.role,
                    issue: launch.brief.issue.clone(),
                    machine: launch.machine.clone(),
                    folder: launch.folder.clone(),
                    fresh: None,
                    secret_digest: None,
                    runtime: None,
                    model: None,
                    session_id: None,
                });
                started.push(launch);
            }
        }
    }
    started
}

/// Has the running investigator say it is done, as `temet-work investigated`.
pub fn investigated(w: &mut World) {
    let agent = w.investigating(&watch()).expect("running").agent.clone();
    w.apply(&Event::Investigated {
        group: watch(),
        agent,
    });
}

/// Ends the running investigation as its session ending would, at `now_ms`.
pub fn end(w: &mut World, now_ms: u64) {
    end_session(w, now_ms, false);
}

/// Ends the running investigation by its session ending, at `now_ms`, with its
/// program `lost` or not.
pub fn end_session(w: &mut World, now_ms: u64, lost: bool) {
    let agent = w.investigating(&watch()).expect("running").agent.clone();
    w.apply(&Event::AgentChanged {
        agent,
        state: AgentState::Ended,
        lost,
    });
    for e in w.investigation_events(now_ms, false) {
        w.apply(&e);
    }
}

pub fn ankh_issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

/// A world where investigator-1 runs for watch, which takes milestones First and
/// Second of ankh, and klatch is a project no group takes.
pub fn investigating() -> World {
    let mut w = World::replay(&[
        project("ankh", "city/ankh"),
        project("klatch", "desert/klatch"),
        folder("f1", "ankh"),
        group(&["First", "Second"], None, None),
        sync("1", Some("First")),
    ])
    .0;
    tick(&mut w, 0);
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("refiner-9"),
        group: watch(),
        role: Role::Refiner,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    w
}

/// Syncs `project#key` as the tracker lists it, `closed` or open.
pub fn titled(w: &mut World, project: &str, key: &str, title: &str, order: u64, closed: bool) {
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: IssueId::new(project, key),
        title: title.into(),
        milestone: None,
        depends_on: vec![],
        order,
        from_outside: false,
        closed,
    });
}

/// A person closes `project#key` in the tracker after the loop saw it open.
pub fn close_by_person(w: &mut World, project: &str, key: &str, title: &str, order: u64) {
    titled(w, project, key, title, order, false);
    titled(w, project, key, title, order, true);
}

/// The loop closes `project#key`, which it holds, after its merge.
pub fn close_by_loop(w: &mut World, project: &str, key: &str) {
    let issue = IssueId::new(project, key);
    w.issues.get_mut(&issue).expect("held").stage = Stage::Merging;
    w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: issue.clone(),
        repo: None,
    });
    assert!(w.issues[&issue].closed_by_loop, "{issue}");
}

pub fn brief_of(w: &World) -> String {
    w.launch_investigator(&watch()).expect("launch").brief.task
}

/// The line a brief introduces its list of the issues a person closed with.
pub const CLOSED_HEAD: &str = "A person closed these issues. Never file one of them again, because \
                           closing an issue is how a person says no, and a person who wants it \
                           built reopens it:";

/// The entries of `brief`'s list of the issues a person closed, when it has one.
pub fn closed_list(brief: &str) -> Option<Vec<&str>> {
    let mut lines = brief.lines().skip_while(|l| *l != CLOSED_HEAD);
    lines.next()?;
    Some(lines.take_while(|l| l.starts_with("- ")).collect())
}
