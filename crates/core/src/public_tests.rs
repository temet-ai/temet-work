use super::*;
use crate::event::Event;
use crate::ids::{DecisionId, FolderId, GroupId, MachineId, MilestoneId};
use crate::model::{AgentState, Check, DecisionKind, Plan, Point, Role};

/// The time of the last event: the projection's `as_of_ms`.
const AS_OF: u64 = 1_795_000_000_000;

/// A marker each private field of the world holds, which must reach neither
/// the projection nor the page.
const MARK: &str = "OCTARINE";

/// The path of the work folder, which must not reach the page.
const PATH: &str = "/home/vimes/OCTARINE-yard";

fn watch(key: &str) -> IssueId {
    IssueId::new("watch", key)
}

fn synced(project: &str, key: &str, title: &str, closed: bool) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new(project, key),
        title: title.into(),
        milestone: Some(MilestoneId::new("The Clacks")),
        depends_on: Vec::new(),
        order: key.parse().unwrap_or_default(),
        from_outside: false,
        closed,
    }
}

fn decided(id: u64, key: &str, chosen: usize) -> Event {
    Event::DecisionMade {
        decision: model::Decision {
            id: DecisionId(id),
            issue: watch(key),
            by: AgentId::new("author-2"),
            kind: DecisionKind::Choice,
            question: format!("Is watch#{key} to be done in {PATH}?"),
            options: vec!["by hand".into(), format!("by golem in {PATH}/clock")],
            chosen,
            reason: format!("{MARK}-reason"),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: Some(Cost::Medium),
            point: Some(Point::Merge),
        },
    }
}

/// The log of two projects, `watch` and `unseen`, with an issue in every
/// stage, issues done 13 and 15 days before the last event, decisions, a
/// stopped issue, and agents, a folder, a plan and review points holding [`MARK`].
fn log() -> Vec<(u64, Event)> {
    let day = DAY_MS;
    let start = AS_OF - 20 * day;
    let mut at = start;
    let mut next = || {
        at += 60_000;
        at
    };
    let mut log = vec![
        (
            next(),
            Event::ProjectAdded {
                project: ProjectId::new("watch"),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
        ),
        (
            next(),
            Event::ProjectAdded {
                project: ProjectId::new("unseen"),
                tracker: "fake".into(),
                name: "unseen/university".into(),
                code_host: None,
                repo: None,
            },
        ),
        (
            next(),
            Event::FolderAdded {
                folder: FolderId::new("yard-1"),
                project: ProjectId::new("watch"),
                machine: MachineId::new("pseudopolis"),
                path: PATH.into(),
                kind: Default::default(),
            },
        ),
        (
            next(),
            Event::GroupCreated {
                group: GroupId::new("night-watch"),
                name: format!("{MARK}-group"),
                projects: vec![ProjectId::new("watch"), ProjectId::new("unseen")],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
        ),
    ];
    let titles = [
        ("1", "Count the spoons"),
        ("2", "Light the lamps"),
        ("3", "Wind the clock"),
        ("4", "Ring the bells"),
        ("5", "Sweep the yard"),
        ("6", "Feed the swamp dragon"),
        ("7", "Oil the gate"),
        ("8", "Mend the boat"),
        ("9", "Polish the badge"),
        ("10", "Walk the wall"),
    ];
    for (key, title) in titles {
        log.push((next(), synced("watch", key, title, false)));
    }
    log.push((
        next(),
        synced("unseen", "1", "Catalogue the library", false),
    ));
    log.push((
        next(),
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("author-2"),
            group: GroupId::new("night-watch"),
            role: Role::Author,
            issue: Some(watch("3")),
            machine: MachineId::new("pseudopolis"),
            folder: Some(FolderId::new("yard-1")),
            fresh: None,
            secret_digest: None,
            runtime: Some(format!("{MARK}-runtime")),
            model: Some(format!("{MARK}-model")),
            session_id: Some(format!("{MARK}-session")),
        },
    ));
    log.push((
        next(),
        Event::AgentChanged {
            agent: AgentId::new("author-2"),
            state: AgentState::Working {
                doing: format!("editing {PATH}/clock.rs"),
            },
            lost: false,
        },
    ));
    log.push((
        next(),
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("reviewer-3"),
            group: GroupId::new("night-watch"),
            role: Role::Reviewer,
            issue: Some(watch("8")),
            machine: MachineId::new("pseudopolis"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        },
    ));
    log.push((
        next(),
        Event::PlanWritten {
            issue: watch("4"),
            plan: Plan {
                checks: vec![Check::new(format!("{MARK}-check"), format!("{MARK}-proof"))],
                repos: vec![ProjectId::new("watch"), ProjectId::new("unseen")],
                ..Plan::default()
            },
        },
    ));
    log.push((
        next(),
        Event::PullRequestReady {
            issue: watch("4"),
            pull: None,
            pulls: [
                (ProjectId::new("watch"), "41".to_string()),
                (ProjectId::new("unseen"), "7".to_string()),
            ]
            .into(),
            replies: vec![format!("{MARK}-reply")],
            tests: None,
        },
    ));
    log.push((
        next(),
        Event::PullRequestReady {
            issue: watch("5"),
            pull: None,
            pulls: [(ProjectId::new("watch"), "52".to_string())].into(),
            replies: Vec::new(),
            tests: None,
        },
    ));
    log.push((next(), decided(1, "3", 0)));
    log.push((next(), decided(2, "4", 1)));
    log.push((
        next(),
        Event::DecisionOverturned {
            decision: DecisionId(2),
            to: 0,
            reason: format!("{MARK}-overturn"),
            by: "person".into(),
        },
    ));
    log.push((next(), decided(3, "9", 0)));
    log.push((
        next(),
        Event::AgentStoppedByPerson {
            agent: AgentId::new("reviewer-3"),
        },
    ));
    log.push((
        AS_OF - 15 * day,
        synced("watch", "10", "Walk the wall", true),
    ));
    log.push((
        AS_OF - 13 * day,
        synced("watch", "9", "Polish the badge", true),
    ));
    log.push((AS_OF - day - 3_600_000, Event::Held));
    log.push((AS_OF, synced("unseen", "1", "Catalogue the library", false)));
    log
}

/// The world the log replays to, with each open issue put at the stage the
/// page is to show, whatever the loop did with it on the way, and review
/// points that hold [`MARK`].
fn world() -> World {
    let log = log();
    let (mut w, _) = World::default().replay_at(log.iter().map(|(at, e)| (*at, e)));
    let stages = [
        ("1", Stage::New),
        ("2", Stage::Refining),
        ("3", Stage::Working),
        ("4", Stage::InReview { round: 2 }),
        ("5", Stage::Fixing { round: 1 }),
        ("6", Stage::Arbitration { round: 3 }),
        ("7", Stage::Merging),
        ("8", Stage::Ready),
    ];
    for (key, stage) in stages {
        w.issues.get_mut(&watch(key)).expect("synced").stage = stage;
    }
    w.issues.get_mut(&watch("4")).expect("synced").reviews = vec![model::Review {
        size: None,
        opened: None,
        took_ms: None,
        round: 1,
        reviewer: Some(AgentId::new("reviewer-3")),
        approve: false,
        points: vec![format!("{MARK}-point")],
        replies: vec![format!("{MARK}-reply")],
        states: Vec::new(),
        outcome: None,
        ran_as: None,
        tests: None,
        heads: Default::default(),
    }];
    w.issues.get_mut(&watch("5")).expect("synced").fix = vec![format!("{MARK}-fix")];
    w.addresses = [
        (
            ProjectId::new("watch"),
            model::Addresses {
                issues: Some("https://tracker.example.com/ankh-morpork/watch/issues".into()),
                code: Some("https://git.example.com/ankh-morpork/watch".into()),
                issue: Some("https://tracker.example.com/ankh-morpork/watch/issues/{}".into()),
                pull: Some("https://git.example.com/ankh-morpork/watch/pull/{}".into()),
            },
        ),
        (
            ProjectId::new("unseen"),
            model::Addresses {
                pull: Some("https://git.example.com/unseen/university/pull/{}".into()),
                ..model::Addresses::default()
            },
        ),
    ]
    .into();
    w
}

/// Problems the daemon lists, whose text names a path on its machine.
fn problems() -> BTreeMap<String, String> {
    [
        ("run author-2", format!("{PATH}: no such folder")),
        ("unseen: work", format!("{MARK}: the clacks are down")),
        ("tracker", format!("{MARK}-tracker")),
        ("config", format!("{PATH}/config.toml: refused")),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

fn view() -> PublicView {
    let problems = problems();
    PublicView::new(&world(), problems.keys())
}

fn project<'a>(view: &'a PublicView, id: &str) -> &'a PublicProject {
    view.projects
        .iter()
        .find(|p| p.id.0 == id)
        .expect("the project is listed")
}

#[test]
fn each_open_issue_has_its_stage_and_pull_requests() {
    let view = view();
    let watch = project(&view, "watch");
    let stages: Vec<(&str, StageWord)> = watch
        .open
        .iter()
        .map(|i| (i.id.as_str(), i.stage))
        .collect();
    assert_eq!(
        stages,
        [
            ("watch#1", StageWord::New),
            ("watch#2", StageWord::Refining),
            ("watch#3", StageWord::Working),
            ("watch#4", StageWord::InReview),
            ("watch#5", StageWord::Fixing),
            ("watch#6", StageWord::Arbitration),
            ("watch#7", StageWord::Merging),
            ("watch#8", StageWord::Ready),
        ]
    );
    let four = &watch.open[3];
    assert_eq!(four.title, "Ring the bells");
    assert_eq!(
        four.url.as_deref(),
        Some("https://tracker.example.com/ankh-morpork/watch/issues/4")
    );
    assert!(four.updated_ms.is_some());
    assert_eq!(
        four.pulls,
        [
            PublicPull {
                repo: ProjectId::new("watch"),
                number: "41".into(),
                merged: false,
                url: Some("https://git.example.com/ankh-morpork/watch/pull/41".into()),
            },
            PublicPull {
                repo: ProjectId::new("unseen"),
                number: "7".into(),
                merged: false,
                url: Some("https://git.example.com/unseen/university/pull/7".into()),
            },
        ]
    );
    assert_eq!(watch.open[4].pulls.len(), 1);
    let unseen = project(&view, "unseen");
    assert_eq!(unseen.open.len(), 1);
    assert_eq!(unseen.open[0].url, None, "its tracker gave no address");
}

#[test]
fn an_issue_done_within_14_days_of_the_last_event_is_listed_and_a_dependency_heard_of_closed_is_not()
 {
    let view = view();
    assert_eq!(view.as_of_ms, Some(AS_OF));
    let done = &project(&view, "watch").done;
    assert_eq!(
        done,
        &[DoneIssue {
            id: "watch#9".into(),
            url: Some("https://tracker.example.com/ankh-morpork/watch/issues/9".into()),
            title: "Polish the badge".into(),
            done_ms: AS_OF - 13 * DAY_MS,
            days_ago: 13,
        }]
    );

    let mut later = log();
    later.push((
        AS_OF + 2 * DAY_MS,
        synced("unseen", "1", "Catalogue the library", false),
    ));
    let (w, _) = World::default().replay_at(later.iter().map(|(at, e)| (*at, e)));
    let later_view = PublicView::new(&w, []);
    assert_eq!(project(&later_view, "watch").done, [], "15 days is past");

    let view = self::view();
    let day_on = view.at(AS_OF + DAY_MS);
    assert_eq!(day_on.as_of_ms, Some(AS_OF + DAY_MS));
    let done = &project(&day_on, "watch").done;
    assert_eq!(
        done.iter()
            .map(|d| (d.id.as_str(), d.days_ago))
            .collect::<Vec<_>>(),
        [("watch#9", 14)]
    );
    assert_eq!(project(&view.at(AS_OF + 2 * DAY_MS), "watch").done, []);
    assert_eq!(view.at(AS_OF - DAY_MS), view);

    let mut closed = log();
    closed.push((
        AS_OF,
        Event::IssueSynced {
            labels: None,
            issue: watch("11"),
            title: String::new(),
            milestone: None,
            depends_on: Vec::new(),
            order: 0,
            from_outside: false,
            closed: true,
        },
    ));
    let (w, _) = World::default().replay_at(closed.iter().map(|(at, e)| (*at, e)));
    let view = PublicView::new(&w, []);
    let done: Vec<&str> = project(&view, "watch")
        .done
        .iter()
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!(done, ["watch#9"], "only the issue done here");
}

#[test]
fn what_waits_on_a_person_is_under_its_project_including_an_approved_pull_request_they_merge() {
    let view = view();
    let watched = project(&view, "watch");
    assert_eq!(
        watched.waiting,
        [
            Waiting::Decision {
                issue: "watch#3".into(),
                url: Some("https://tracker.example.com/ankh-morpork/watch/issues/3".into()),
                number: 1,
                question: "Is watch#3 to be done in folder yard-1?".into(),
                taken: "by hand".into(),
                cost: Some(Cost::Medium),
                overturned: false,
            },
            Waiting::Decision {
                issue: "watch#4".into(),
                url: Some("https://tracker.example.com/ankh-morpork/watch/issues/4".into()),
                number: 2,
                question: "Is watch#4 to be done in folder yard-1?".into(),
                taken: "by golem in folder yard-1/clock".into(),
                cost: Some(Cost::Medium),
                overturned: true,
            },
            Waiting::Problem {
                issue: Some("watch#3".into()),
                url: Some("https://tracker.example.com/ankh-morpork/watch/issues/3".into()),
            },
            Waiting::Stopped {
                issue: "watch#8".into(),
                url: Some("https://tracker.example.com/ankh-morpork/watch/issues/8".into()),
                since_ms: view
                    .projects
                    .iter()
                    .flat_map(|p| &p.waiting)
                    .find_map(|w| match w {
                        Waiting::Stopped { since_ms, .. } => *since_ms,
                        _ => None,
                    }),
            },
        ]
    );
    assert_eq!(
        project(&view, "unseen").waiting,
        [Waiting::Problem {
            issue: None,
            url: None
        }]
    );
    assert_eq!(view.daemon_problems, 2, "tracker and config");
    assert!(view.held);
    assert_eq!(view.held_since, Some(AS_OF - DAY_MS - 3_600_000));

    let mut w = world();
    w.issues.get_mut(&watch("4")).expect("synced").stage = Stage::Merging;
    let merge = |v: &PublicView| -> Vec<Waiting> {
        v.projects
            .iter()
            .flat_map(|p| p.waiting.iter())
            .filter(|x| matches!(x, Waiting::Merge { .. }))
            .cloned()
            .collect()
    };
    assert_eq!(merge(&PublicView::new(&w, &[])), Vec::new());
    w.apply(&Event::SettingSet {
        scope: crate::settings::Scope::Global,
        role: None,
        key: "merged_by".into(),
        value: crate::settings::Value::Text("person".into()),
        by: "person".into(),
    });
    let view = PublicView::new(&w, &[]);
    let Some((repo, number, _)) = w.person_to_merge(&w.issues[&watch("4")]) else {
        panic!("watch#4 waits for a person to merge it");
    };
    assert_eq!(
        merge(&view),
        vec![Waiting::Merge {
            issue: "watch#4".into(),
            url: Some("https://tracker.example.com/ankh-morpork/watch/issues/4".into()),
            pull_url: w.addresses[&repo].pull(&number),
            repo,
            number,
        }]
    );
    let watch_page = view
        .projects
        .iter()
        .find(|p| p.id.0 == "watch")
        .expect("watch");
    assert!(
        watch_page
            .waiting
            .iter()
            .any(|x| matches!(x, Waiting::Merge { issue, .. } if issue == "watch#4"))
    );
}

#[test]
fn a_problem_is_placed_by_its_key_alone() {
    let w = world();
    assert_eq!(subject(&w, "run author-2"), Subject::Issue(watch("3")));
    assert_eq!(
        subject(&w, "start a author on watch#5"),
        Subject::Issue(watch("5"))
    );
    assert_eq!(
        subject(&w, "unseen: work"),
        Subject::Project(ProjectId::new("unseen"))
    );
    assert_eq!(
        subject(&w, "ankh-morpork/watch: a delivery"),
        Subject::Project(ProjectId::new("watch"))
    );
    let remove = crate::Effect::RemoveWorktree {
        folder: FolderId::new("yard-1"),
        project: ProjectId::new("watch"),
        machine: MachineId::new("pseudopolis"),
        checkout: "/home/vimes/watch".into(),
        path: PATH.into(),
    };
    assert_eq!(
        subject(&w, &remove.describe()),
        Subject::Project(ProjectId::new("watch"))
    );
    let switch = crate::Effect::SwitchBack {
        machine: MachineId::new("pseudopolis"),
        path: format!("{PATH}/"),
    };
    assert_eq!(
        subject(&w, &switch.describe()),
        Subject::Project(ProjectId::new("watch"))
    );
    let mut w = w;
    w.project_files.insert(
        ProjectId::new("unseen"),
        crate::files::ProjectFileState {
            commit: "bad2222222222222".into(),
            error: Some("no such key".into()),
            ..Default::default()
        },
    );
    let lines = w.project_file_problems();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        subject(&w, &lines[0].0),
        Subject::Project(ProjectId::new("unseen")),
        "{}",
        lines[0].0
    );
    assert_eq!(
        subject(&w, &format!("remove the worktree {PATH}-old")),
        Subject::Daemon
    );
    assert_eq!(subject(&w, "tracker"), Subject::Daemon);
}

#[test]
fn nothing_private_reaches_the_projection_and_an_older_daemons_projection_still_parses() {
    let json = serde_json::to_string(&view()).expect("json");
    assert!(!json.contains(MARK), "{json}");
    assert!(!json.contains(PATH), "{json}");
    assert!(json.contains("done in folder yard-1?"), "{json}");
    for word in [
        "author-2",
        "reviewer-3",
        "night-watch",
        "pseudopolis",
        "secret",
        "model",
        "runtime",
        "reason",
    ] {
        assert!(!json.contains(word), "{word} in {json}");
    }

    let sent: PublicView =
        serde_json::from_str(include_str!("../tests/fixtures/public-view-288.json"))
            .expect("the projection of temet-work#288 parses");
    assert_eq!(project(&sent, "watch").open.len(), 8);
    let newer = r#"{"projects":[{"id":"watch","waiting":[{"kind":"comet"}]}],"later":1}"#;
    let read: PublicView = serde_json::from_str(newer).expect("a newer one parses");
    assert_eq!(read.projects[0].waiting, [Waiting::Unknown]);
}
