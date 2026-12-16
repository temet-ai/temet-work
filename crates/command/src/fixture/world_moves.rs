use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::AgentState;
use temet_work_model::model::Check;
use temet_work_model::model::CheckState;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::model::Stage;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Value;
use temet_work_model::view::StageWord;
use temet_work_world::world::World;

/// A live world and every event applied to it, so a test can replay the log
/// as the daemon does at start.
#[derive(Default)]
pub struct Logged {
    pub w: World,
    pub log: Vec<Event>,
}

impl Logged {
    pub fn apply(&mut self, event: Event) -> Vec<Effect> {
        let effects = self.w.apply(&event);
        self.log.push(event);
        effects
    }

    pub fn apply_all(&mut self, events: impl IntoIterator<Item = Event>) -> Vec<Effect> {
        events.into_iter().flat_map(|e| self.apply(e)).collect()
    }

    /// Runs `command` as a person and applies what it becomes.
    pub fn person(&mut self, command: &Command) -> Vec<Effect> {
        let events = self
            .w
            .events(None, command)
            .unwrap_or_else(|e| panic!("a person is refused: {e}"));
        self.apply_all(events)
    }

    /// Runs `command` as the agent `by` and applies what it becomes.
    pub fn run(&mut self, by: &str, command: &Command) -> Vec<Effect> {
        let events = self
            .w
            .events(Some(&agent(by)), command)
            .unwrap_or_else(|e| panic!("{by} is refused: {e}"));
        self.apply_all(events)
    }

    /// Why `command` from `by` (a person for none) is refused; it becomes no
    /// event.
    pub fn refused(&self, by: Option<&str>, command: &Command) -> String {
        match self.w.events(by.map(agent).as_ref(), command) {
            Err(why) => why,
            Ok(events) => panic!("taken as {events:?}"),
        }
    }

    /// The world the log replays to, which is the live one.
    pub fn replayed(&self) -> World {
        let (w, _) = World::replay(&self.log);
        assert_eq!(w, self.w, "the replay gives the live state");
        w
    }
}

pub fn pid(id: &str) -> ProjectId {
    ProjectId::new(id)
}

pub fn watch(key: &str) -> IssueId {
    IssueId::new("watch", key)
}

/// The issue every test moves.
pub fn twelve() -> IssueId {
    watch("12")
}

pub fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

pub fn group() -> GroupId {
    GroupId::new("watch")
}

pub fn stop(id: &str) -> Effect {
    Effect::StopAgent { agent: agent(id) }
}

pub fn ended(id: &str) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: AgentState::Ended,
        lost: false,
    }
}

pub fn started(id: &str, role: Role, issue: IssueId, folder: Option<&str>) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: group(),
        role,
        issue: Some(issue),
        machine: MachineId::new("morpork"),
        folder: folder.map(FolderId::new),
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

pub fn synced(issue: IssueId, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        title: format!("issue {issue}"),
        issue,
        milestone: None,
        depends_on: vec![],
        order,
        from_outside: false,
        closed: false,
    }
}

/// A plan with one check, waiting, as a refiner's plan is recorded.
pub fn plan() -> Plan {
    Plan {
        checks: vec![Check {
            state: Some(CheckState::Waiting),
            ..Check::new(
                "a message names the tower that sent it",
                "cargo test overhead",
            )
        }],
        ..Plan::default()
    }
}

pub fn plan_of(issue: IssueId) -> Event {
    Event::PlanWritten {
        issue,
        plan: plan(),
    }
}

pub fn refiner_of(issue: IssueId) -> Effect {
    Effect::StartAgent {
        group: group(),
        role: Role::Refiner,
        issue,
        folder: None,
    }
}

pub fn author_of(issue: IssueId, folder: &str) -> Effect {
    Effect::StartAgent {
        group: group(),
        role: Role::Author,
        issue,
        folder: Some(FolderId::new(folder)),
    }
}

pub fn starts_on(effects: &[Effect], issue: &IssueId) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, Effect::StartAgent { issue: i, .. } if i == issue))
}

pub fn move_to(issue: IssueId, stage: StageWord) -> Command {
    Command::Move {
        guard: crate::version::Guard::FORCE,
        issue,
        stage: stage.name().into(),
    }
}

pub fn pull_ready(pulls: &[(&str, &str)], replies: &[&str]) -> Event {
    Event::PullRequestReady {
        issue: twelve(),
        pull: None,
        pulls: pulls.iter().map(|(r, n)| (pid(r), n.to_string())).collect(),
        replies: replies.iter().map(ToString::to_string).collect(),
        tests: None,
    }
}

pub fn verdict(round: u8, verdict: Verdict, failed: Vec<usize>) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: twelve(),
        round,
        verdict,
        failed: Some(failed),
        open: Some(Vec::new()),
    }
}

pub fn block(point: &str) -> Verdict {
    Verdict::Block {
        points: vec![point.into()],
    }
}

/// The project watch with the work folders `folders`, two review rounds before
/// an arbiter rules, and the group watch, which refines one issue at a time.
pub fn watch_project(folders: &[&str]) -> Logged {
    let mut l = Logged::default();
    l.apply(Event::ProjectAdded {
        project: pid("watch"),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: Some("fake".into()),
        repo: None,
    });
    l.apply_all(folders.iter().map(|f| Event::FolderAdded {
        folder: FolderId::new(*f),
        project: pid("watch"),
        machine: MachineId::new("morpork"),
        path: format!("/srv/watch/{f}"),
        kind: Default::default(),
    }));
    l.apply_all([
        Event::SettingSet {
            scope: Scope::Project(pid("watch")),
            role: None,
            key: "review_rounds".into(),
            value: Value::Number(2),
            by: "person".into(),
        },
        Event::GroupCreated {
            group: group(),
            name: "Night watch".into(),
            projects: vec![pid("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ]);
    l
}

/// watch#12 refined by refiner-1, with watch#13 at new behind it, waiting for
/// the group's one refining slot.
pub fn refining() -> Logged {
    let mut l = watch_project(&["w1"]);
    assert!(l.apply(synced(twelve(), 5)).contains(&refiner_of(twelve())));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    assert!(!starts_on(&l.apply(synced(watch("13"), 1)), &watch("13")));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining);
    l
}

/// watch#13 takes the refining slot watch#12 left, so a move of watch#12 back
/// to new waits for the slot.
pub fn thirteen_refining(l: &mut Logged) {
    assert!(
        l.apply(synced(watch("13"), 1))
            .contains(&refiner_of(watch("13")))
    );
    l.apply(started("refiner-2", Role::Refiner, watch("13"), None));
}

/// watch#12 planned and ready, with no work folder for its author yet: the
/// project has none. watch#13 is refining.
pub fn ready() -> Logged {
    let mut l = watch_project(&[]);
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    assert!(!starts_on(&l.apply(plan_of(twelve())), &twelve()));
    l.apply(ended("refiner-1"));
    thirteen_refining(&mut l);
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Ready);
    l
}

/// watch#12 worked on by author-1 in the first of `folders`; watch#13 is
/// refining.
pub fn working(folders: &[&str]) -> Logged {
    let mut l = watch_project(folders);
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    assert!(
        l.apply(plan_of(twelve()))
            .contains(&author_of(twelve(), folders[0]))
    );
    l.apply(ended("refiner-1"));
    l.apply(started(
        "author-1",
        Role::Author,
        twelve(),
        Some(folders[0]),
    ));
    thirteen_refining(&mut l);
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Working);
    l
}

/// CI passed on watch#12's change.
pub fn ci_passed() -> Event {
    Event::ChecksFinished {
        issue: twelve(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    }
}

/// watch#12 with pull request 57 on the branch fix/12-gaspode in review round
/// 1 by reviewer-1, once CI passed on it.
pub fn in_review() -> Logged {
    let mut l = working(&["w1"]);
    l.apply(pull_ready(&[("watch", "57")], &[]));
    l.apply(ci_passed());
    l.apply(started("reviewer-1", Role::Reviewer, twelve(), None));
    l.apply(Event::PullBranch {
        from_fork: false,
        issue: twelve(),
        repo: pid("watch"),
        number: "57".into(),
        branch: "fix/12-gaspode".into(),
    });
    assert_eq!(l.w.issues[&twelve()].stage, Stage::InReview { round: 1 });
    l
}

/// watch#12 back with author-1 after round 1 blocked on its one check.
pub fn fixing() -> Logged {
    let mut l = in_review();
    l.apply(verdict(1, block("say which tower sent it"), vec![1]));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Fixing { round: 1 });
    l
}

/// watch#12 with arbiter-1 after round 2 blocked too.
pub fn arbitration() -> Logged {
    let mut l = fixing();
    l.apply(pull_ready(&[], &["it says so now"]));
    l.apply(ci_passed());
    l.apply(Event::Told {
        issue: twelve(),
        upto: 0,
    });
    l.apply(verdict(2, block("still the wrong tower"), vec![1]));
    l.apply(started("arbiter-1", Role::Arbiter, twelve(), None));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Arbitration { round: 2 });
    l
}

/// watch#12 approved after its checks passed: it is merging.
pub fn merging() -> Logged {
    let mut l = in_review();
    l.apply(verdict(1, Verdict::Approve, vec![]));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Merging);
    l
}

pub fn done() -> Logged {
    let mut l = merging();
    l.apply(Event::Merged {
        snapshot: None,
        commit: None,
        issue: twelve(),
        repo: Some(pid("watch")),
    });
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Done);
    l
}

/// The area guild of ui and api, one folder in each, and the group watch.
pub fn guild() -> Logged {
    let mut l = Logged::default();
    l.apply_all([
        Event::AreaDefined {
            area: pid("guild"),
            name: "Thieves' Guild".into(),
            projects: vec![pid("ui"), pid("api")],
            tracker: "fake".into(),
            tracker_name: "GLD".into(),
        },
        Event::ProjectAdded {
            project: pid("ui"),
            tracker: String::new(),
            name: "guild/ui".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::ProjectAdded {
            project: pid("api"),
            tracker: "fake".into(),
            name: "guild/api".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("ui-1"),
            project: pid("ui"),
            machine: MachineId::new("morpork"),
            path: "/srv/ui-1".into(),
            kind: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("api-1"),
            project: pid("api"),
            machine: MachineId::new("morpork"),
            path: "/srv/api-1".into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: group(),
            name: "Night watch".into(),
            projects: Vec::new(),
            areas: vec![pid("guild")],
            milestones: Vec::new(),
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ]);
    l
}

pub fn gld() -> IssueId {
    IssueId::new("guild", "GLD-12")
}

/// GLD-12 changing ui and api, with pull requests 3 in ui and 4 in api in
/// review.
pub fn guild_in_review() -> Logged {
    let mut l = guild();
    l.apply(synced(gld(), 1));
    l.apply(Event::PlanWritten {
        issue: gld(),
        plan: Plan {
            repos: vec![pid("ui"), pid("api")],
            ..plan()
        },
    });
    l.apply(started("author-1", Role::Author, gld(), Some("ui-1")));
    l.apply(Event::PullRequestReady {
        issue: gld(),
        pull: None,
        pulls: [(pid("ui"), "3".into()), (pid("api"), "4".into())].into(),
        replies: vec![],
        tests: None,
    });
    assert_eq!(l.w.issues[&gld()].stage, Stage::InReview { round: 1 });
    l
}

/// GLD-12 back with its author after ui's pull request merged and api's was
/// refused.
pub fn guild_half_merged() -> Logged {
    let mut l = guild_in_review();
    l.apply(Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    l.apply(Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: Some(vec![]),
        open: Some(vec![]),
    });
    l.apply(Event::Merged {
        snapshot: None,
        commit: None,
        issue: gld(),
        repo: Some(pid("ui")),
    });
    l.apply(Event::MergeRefused {
        issue: gld(),
        reason: "it conflicts with main".into(),
    });
    let i = &l.w.issues[&gld()];
    assert!(matches!(i.stage, Stage::Fixing { .. }) && i.merged.contains(&pid("ui")));
    l
}

pub fn named(stage: &str) -> Command {
    Command::Move {
        issue: twelve(),
        stage: stage.into(),
        guard: crate::version::Guard::FORCE,
    }
}

pub fn assert_loaded(l: &Logged) {
    let w = l.replayed();
    let loaded = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(loaded.issues, w.issues);
    assert_eq!(loaded.steps, w.steps);
    assert_eq!(loaded.missing().start, w.missing().start);
}

pub fn approved(stage: &str, generation: u32, seat: &str) -> Event {
    Event::SeatReviewRecorded {
        issue: twelve(),
        stage: stage.into(),
        generation,
        round: 1,
        seat: seat.into(),
        agent: None,
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    }
}
