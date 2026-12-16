use crate::model;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::DecisionId;
use temet_work_model::ids::FolderId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::MilestoneId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Addresses;
use temet_work_model::model::AgentState;
use temet_work_model::model::CheckState;
use temet_work_model::model::Cost;
use temet_work_model::model::DecisionKind;
use temet_work_model::model::Plan;
use temet_work_model::model::Point;
use temet_work_model::model::PointState;
use temet_work_model::model::Role;
use temet_work_model::model::Stage;
use temet_work_model::sender::Digest;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Value;
use temet_work_world::world::World;

/// When another agent's last turn ended on a usage limit.
pub const LIMITED_MS: u64 = 1_795_700_000_456;

/// The runtime the test's agents run, and the model most of them were
/// started with.
pub const RUNTIME: &str = "hex";

pub const MODEL: &str = "anthill";

/// The time of a test's `n`th event: one a minute.
pub fn minute(n: usize) -> u64 {
    1_795_000_000_000 + 60_000 * n as u64
}

pub fn added(project: &str, tracker: &str, name: &str) -> Event {
    Event::ProjectAdded {
        project: ProjectId::new(project),
        tracker: tracker.into(),
        name: name.into(),
        code_host: None,
        repo: None,
    }
}

pub fn synced(project: &str, key: &str, title: &str, depends_on: Vec<IssueId>) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new(project, key),
        title: title.into(),
        milestone: Some(MilestoneId::new("The Clacks")),
        depends_on,
        order: key.parse().unwrap_or_default(),
        from_outside: false,
        closed: false,
    }
}

/// The secret digest of the `n`th agent.
pub fn digest(n: u8) -> Digest {
    Digest::from_bytes(&[0xd0 + n; 32])
}

/// An agent: its id, role, the key of its issue in `watch`, its state, and
/// the runtime and model it was started with.
pub type Started = (
    &'static str,
    Role,
    &'static str,
    AgentState,
    Option<&'static str>,
    Option<&'static str>,
);

/// The agents. The refiner's settings named no model; the ended author is
/// from a log older than runtimes on its start.
pub fn agents() -> [Started; 5] {
    [
        (
            "refiner-1",
            Role::Refiner,
            "2",
            AgentState::Idle,
            Some(RUNTIME),
            None,
        ),
        (
            "author-2",
            Role::Author,
            "3",
            AgentState::Working {
                doing: "winding the clock".into(),
            },
            Some(RUNTIME),
            Some(MODEL),
        ),
        (
            "reviewer-3",
            Role::Reviewer,
            "4",
            AgentState::Blocked {
                reason: "permission".into(),
            },
            Some(RUNTIME),
            Some(MODEL),
        ),
        (
            "author-4",
            Role::Author,
            "5",
            AgentState::Errored {
                line: "usage limit reached".into(),
                limit: true,
            },
            Some(RUNTIME),
            Some(MODEL),
        ),
        ("author-5", Role::Author, "6", AgentState::Ended, None, None),
    ]
}

/// An arbiter's ruling on `watch#key`, with the cost and point a ruling
/// records.
pub fn ruled(id: u64, key: &str, approve: bool) -> Event {
    let (cost, point) = model::Decision::ruling_cost(approve);
    Event::DecisionMade {
        decision: model::Decision {
            id: DecisionId(id),
            issue: IssueId::new("watch", key),
            by: AgentId::new("arbiter-6"),
            kind: DecisionKind::Ruling { approve },
            question: format!("Does watch#{key} merge after 3 review rounds?"),
            options: vec!["merge".into(), "fix first".into()],
            chosen: usize::from(!approve),
            reason: "the bells were rung by the book".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: Some(cost),
            point: Some(point),
        },
    }
}

pub fn listed(project: &str, milestone: &str, due: Option<&str>) -> Event {
    Event::MilestoneSynced {
        project: ProjectId::new(project),
        milestone: MilestoneId::new(milestone),
        due: due.map(String::from),
        number: None,
        open: true,
    }
}

pub fn decided(id: u64, key: &str, by: &str, options: &[&str], chosen: usize) -> Event {
    Event::DecisionMade {
        decision: model::Decision {
            id: DecisionId(id),
            issue: IssueId::new("watch", key),
            by: AgentId::new(by),
            kind: DecisionKind::Choice,
            question: format!("How is watch#{key} to be done?"),
            options: options.iter().map(ToString::to_string).collect(),
            chosen,
            reason: "it is easier to undo".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: Some(Cost::Low),
            point: Some(Point::Merge),
        },
    }
}

/// An area `ankh-morpork` holding `watch`, a project `unseen` outside it, a
/// group, issues in most stages and agents in every state, each event a
/// minute after the one before, and two open milestones on `watch`.
pub fn world() -> World {
    let watch = |key: &str| IssueId::new("watch", key);
    let mut events = vec![
        added("watch", "fake", "ankh-morpork/watch"),
        added("unseen", "fake", "unseen/university"),
        Event::AreaDefined {
            area: ProjectId::new("ankh-morpork"),
            name: "Ankh-Morpork".into(),
            projects: vec![ProjectId::new("watch")],
            tracker: "fake".into(),
            tracker_name: "AM".into(),
        },
        Event::FolderAdded {
            folder: FolderId::new("yard-1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new("pseudopolis"),
            path: FOLDER_PATH.into(),
            kind: Default::default(),
        },
        listed("watch", "The Clacks", Some("2026-12-12")),
        listed("watch", "Snuff", None),
        Event::SettingSet {
            scope: Scope::Project(ProjectId::new("watch")),
            role: None,
            key: "investigate".into(),
            value: Value::Text("make ring-the-bells".into()),
            by: "person".into(),
        },
        Event::GroupCreated {
            group: GroupId::new("night-watch"),
            name: "Night Watch".into(),
            projects: vec![ProjectId::new("watch"), ProjectId::new("unseen")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("The Clacks")],
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        synced("watch", "1", "Count the spoons", vec![]),
        synced("watch", "2", "Light the lamps", vec![]),
        synced("watch", "3", "Wind the clock", vec![]),
        synced("watch", "4", "Ring the bells", vec![]),
        synced("watch", "5", "Sweep the yard", vec![]),
        synced("watch", "6", "Feed the swamp dragon", vec![]),
        synced("watch", "7", "Oil the gate", vec![]),
        synced("unseen", "1", "Catalogue the library", vec![watch("3")]),
    ];
    for (n, (agent, role, key, state, runtime, model)) in (1..).zip(agents()) {
        events.push(Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(agent),
            group: GroupId::new("night-watch"),
            role,
            issue: Some(watch(key)),
            machine: MachineId::new("pseudopolis"),
            folder: (role == Role::Author).then(|| FolderId::new("yard-1")),
            fresh: None,
            secret_digest: Some(digest(n)),
            runtime: runtime.map(String::from),
            model: model.map(String::from),
            session_id: None,
        });
        events.push(Event::AgentChanged {
            agent: AgentId::new(agent),
            state,
            lost: false,
        });
    }
    events.extend([
        decided(
            1,
            "3",
            "author-2",
            &["wind it nightly", "wind it weekly"],
            0,
        ),
        decided(2, "4", "reviewer-3", &["one bell", "two", "all of them"], 1),
        Event::DecisionOverturned {
            decision: DecisionId(2),
            to: 2,
            reason: "the guild pays by the bell".into(),
            by: "person".into(),
        },
        ruled(3, "4", true),
        ruled(4, "6", false),
        Event::AgentStoppedByPerson {
            agent: AgentId::new("refiner-1"),
        },
        Event::AgentChanged {
            agent: AgentId::new("author-2"),
            state: AgentState::Idle,
            lost: false,
        },
        Event::AgentChanged {
            agent: AgentId::new("author-2"),
            state: AgentState::Working {
                doing: "oiling the escapement".into(),
            },
            lost: false,
        },
        Event::AgentChanged {
            agent: AgentId::new("author-2"),
            state: AgentState::Working {
                doing: "winding the clock".into(),
            },
            lost: false,
        },
    ]);
    let (mut w, _) =
        World::default().replay_at(events.iter().enumerate().map(|(n, e)| (minute(n), e)));
    let id = watch("12");
    let now = minute(events.len() - 1);
    w.apply_at(
        now,
        &synced("watch", "12", "Check the signal shutters", vec![]),
    );
    w.issues.get_mut(&id).unwrap().stage = Stage::Refining;
    w.apply_at(
        now,
        &Event::PlanWritten {
            issue: id.clone(),
            plan: Plan::default(),
        },
    );
    let reviewing = w.issues.get_mut(&id).expect("synced");
    reviewing.stage = Stage::InReview { round: 1 };
    reviewing.round = 1;
    reviewing.group = Some(GroupId::new("night-watch"));
    w.apply_at(
        now,
        &Event::ReviewFinished {
            issue: id.clone(),
            round: 1,
            verdict: Verdict::Block {
                points: vec!["Check the shutters at dusk".into()],
            },
            failed: None,
            open: None,
            size: None,
            opened: None,
            took_ms: None,
        },
    );
    w.apply_at(
        now,
        &Event::AgentStarted {
            agent: AgentId::new("author-6"),
            group: GroupId::new("night-watch"),
            role: Role::Author,
            issue: Some(id),
            machine: MachineId::new("pseudopolis"),
            folder: None,
            fresh: None,
            secret_digest: Some(digest(6)),
            runtime: Some(RUNTIME.into()),
            model: Some(MODEL.into()),
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        },
    );
    change_at(&mut w, now, "author-6", working("checking the shutters"));
    let mut at = |id: IssueId, stage: Stage, round: u8| {
        let i = w.issues.get_mut(&id).expect("synced");
        i.stage = stage;
        i.round = round;
        i.group = (stage != Stage::New).then(|| GroupId::new("night-watch"));
    };
    at(watch("1"), Stage::New, 0);
    at(watch("2"), Stage::Refining, 0);
    at(watch("3"), Stage::Working, 0);
    at(watch("4"), Stage::InReview { round: 3 }, 3);
    at(watch("5"), Stage::Fixing { round: 1 }, 1);
    at(watch("6"), Stage::Done, 1);
    at(watch("7"), Stage::Done, 0);
    at(IssueId::new("unseen", "1"), Stage::Ready, 0);
    w.issues.get_mut(&watch("3")).expect("synced").person_checks = vec![
        model::Check::new(
            "the clock keeps time through the night",
            "comparing it with the Patrician's at dawn",
        ),
        model::Check::new("the key hangs by the door", ""),
    ];
    let check = |done_when: &str, proven_by: &str, state| model::Check {
        state: Some(state),
        ..model::Check::new(done_when, proven_by)
    };
    let checks = [
        (
            "4",
            vec![check(
                "the clock strikes thirteen",
                "listening at midnight",
                CheckState::Running,
            )],
        ),
        (
            "5",
            vec![
                check(
                    "the cobbles are clear",
                    "walking the yard at dawn",
                    CheckState::Passed,
                ),
                check("the drains run", "pouring a bucket", CheckState::Running),
                check(
                    "the leaves are bagged",
                    "counting the bags",
                    CheckState::Waiting,
                ),
                check(
                    "the corner smells of nothing",
                    "sniffing the corner",
                    CheckState::Failed,
                ),
            ],
        ),
    ];
    for ((key, checks), number) in checks.into_iter().zip(["41", "52"]) {
        let i = w.issues.get_mut(&watch(key)).expect("synced");
        i.pulls.insert(ProjectId::new("watch"), number.into());
        i.plan = Some(Plan {
            checks,
            settings: [("model".to_string(), Value::Text("the-luggage".into()))].into(),
            ..Plan::default()
        });
    }
    let reviewed = w.issues.get_mut(&watch("4")).expect("synced");
    reviewed.review_ok = true;
    reviewed.checks_ok = Some(false);
    reviewed.reviews = vec![
        model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 1,
            reviewer: Some(AgentId::new("reviewer-3")),
            approve: false,
            points: vec!["the bell is cracked".into(), "the rope is frayed".into()],
            replies: vec![
                "recast the bell".into(),
                "the rope stays: it was checked".into(),
            ],
            states: vec![PointState::Resolved, PointState::Open],
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        },
        model::Review {
            size: None,
            opened: None,
            took_ms: None,
            round: 2,
            reviewer: Some(AgentId::new("reviewer-3")),
            approve: false,
            points: vec!["the rope is frayed".into()],
            replies: vec!["a new rope is on order".into()],
            states: vec![PointState::Open],
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        },
    ];
    let address = |issues: Option<&str>, code: Option<&str>| Addresses {
        issues: issues.map(String::from),
        code: code.map(String::from),
        ..Default::default()
    };
    w.addresses = [
        (
            ProjectId::new("watch"),
            address(
                Some("https://tracker.example.com/ankh-morpork/watch/issues"),
                Some("https://git.example.com/ankh-morpork/watch"),
            ),
        ),
        (
            ProjectId::new("ankh-morpork"),
            address(Some("https://tracker.example.com/browse/AM"), None),
        ),
    ]
    .into();
    let fixing = w.issues.get_mut(&watch("5")).expect("synced");
    fixing.fix = vec!["the broom is missing".into()];
    w.issues.get_mut(&watch("5")).expect("synced").milestone = None;
    w.agents
        .get_mut(&AgentId::new("author-2"))
        .expect("started")
        .limited_ms = Some(LIMITED_MS);
    let reading = |context_tokens, context_window, total_tokens, cost_cents| model::Reading {
        context_tokens,
        context_window,
        total_tokens,
        cost_cents,
        requests: None,
    };
    w.readings = [
        (
            AgentId::new("author-2"),
            reading(84_000, Some(200_000), 1_250_000, None),
        ),
        (
            AgentId::new("reviewer-3"),
            reading(20_500, None, 41_000, None),
        ),
        (
            AgentId::new("author-4"),
            reading(176_000, Some(258_400), 2_900_000, Some(1_234)),
        ),
    ]
    .into();
    w
}

pub const FOLDER_PATH: &str = "/srv/pseudopolis-yard/watch";

pub fn change_at(w: &mut World, at_ms: u64, agent: &str, state: AgentState) {
    w.apply_at(
        at_ms,
        &Event::AgentChanged {
            agent: AgentId::new(agent),
            state,
            lost: false,
        },
    );
}

pub fn working(doing: &str) -> AgentState {
    AgentState::Working {
        doing: doing.into(),
    }
}
