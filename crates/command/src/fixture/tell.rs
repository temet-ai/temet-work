use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::fixture::tell::agent;
use temet_work_model::fixture::tell::watch_12;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::AgentState;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::model::Stage;
use temet_work_model::settings::Choice;
use temet_work_model::world::LOCAL;
use temet_work_world::world::World;

pub const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/// The start of `id`, of `role`, on `issue`, with the runtime `runtime` and
/// the session [`SESSION`]. An author runs in `w1` on morpork, a reader in
/// the readers' folder on this machine.
pub fn started_on(id: &str, role: Role, issue: &IssueId, runtime: &str) -> Event {
    let author = role == Role::Author;
    Event::AgentStarted {
        agent: agent(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue.clone()),
        machine: MachineId::new(if author { "morpork" } else { LOCAL }),
        folder: author.then(|| FolderId::new("w1")),
        fresh: None,
        secret_digest: None,
        runtime: Some(runtime.into()),
        model: None,
        session_id: Some(SESSION.into()),
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    }
}

pub fn started(id: &str, role: Role) -> Event {
    started_on(id, role, &watch_12(), "alpha")
}

pub fn state(id: &str, state: AgentState) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state,
        lost: false,
    }
}

pub fn working(id: &str) -> Event {
    state(
        id,
        AgentState::Working {
            doing: String::new(),
        },
    )
}

pub fn ended(id: &str) -> Event {
    state(id, AgentState::Ended)
}

/// The runtimes this build has: `alpha` resumes a session by its id, `gamma`
/// resumes none.
pub fn runtimes() -> Choice {
    Choice {
        key: "runtime".into(),
        allowed: vec!["alpha".into(), "gamma".into()],
        default: Some("alpha".into()),
        takes: Default::default(),
        accounts: Vec::new(),
        resumes: vec!["alpha".into()],
    }
}

/// watch#12 in review round 1, its plan written by refiner-1 on
/// `refiner_runtime`, which has ended, and author-1's pull request 57 passing CI.
/// Returns the world and every event it was built from.
pub fn in_review_with(refiner_runtime: &str) -> (World, Vec<Event>) {
    let mut w = World::default();
    w.catalog.insert("runtime".into(), runtimes());
    let mut events = vec![
        Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: Some("ankh-morpork/watch".into()),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("watch")],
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
            project: ProjectId::new("watch"),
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
        started_on("refiner-1", Role::Refiner, &watch_12(), refiner_runtime),
        Event::PlanWritten {
            issue: watch_12(),
            plan: Plan::default(),
        },
        ended("refiner-1"),
        started("author-1", Role::Author),
    ];
    for e in &events {
        w.apply(e);
    }
    let ready = Command::Ready {
        issue: watch_12(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    let more = w.events(Some(&agent("author-1")), &ready).expect("ready");
    let passed = Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    };
    for e in more
        .iter()
        .chain([&passed, &started("reviewer-1", Role::Reviewer)])
    {
        w.apply(e);
        events.push(e.clone());
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
    (w, events)
}

pub fn in_review() -> (World, Vec<Event>) {
    in_review_with("alpha")
}

pub fn tell(role: &str, text: &str) -> Command {
    Command::Tell {
        issue: watch_12(),
        role: role.into(),
        text: text.into(),
    }
}

/// What `by` telling `role` `text` logs, applied to `w` and added to `log`,
/// with the effects it led to.
pub fn told(w: &mut World, log: &mut Vec<Event>, by: &str, role: &str, text: &str) -> Vec<Effect> {
    let events = w
        .events(Some(&agent(by)), &tell(role, text))
        .expect("a tell");
    let mut effects = Vec::new();
    for e in events {
        effects.extend(w.apply(&e));
        log.push(e);
    }
    effects
}

pub fn heard(w: &mut World, log: &mut Vec<Event>, n: u32, by: &str, resumed: bool) -> Vec<Effect> {
    let e = Event::MessageHeard {
        issue: watch_12(),
        message: n,
        agent: agent(by),
        resumed,
    };
    log.push(e.clone());
    w.apply(&e)
}
