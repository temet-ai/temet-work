//! The read-only status page on 127.0.0.1, asked over raw TCP: it answers only with
//! its own token, runs no command, changes when the view changes, and shows only what
//! the public view holds, escaped.

mod each;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use store::Fake;
use temet_work::Keep;
#[cfg(target_os = "linux")]
use with_database::Database;

mod with_database;
use temet_work::daemon::Daemon;
use temet_work::web;
use temet_work_core::ids::{AgentId, DecisionId, GroupId, IssueId, ProjectId, RuleId};
use temet_work_core::model::Stage;
use temet_work_core::public::{OpenIssue, PublicPull, PublicView, Waiting};
use temet_work_core::settings::Target;
use temet_work_core::view::StageWord;
use temet_work_core::{Command, Due, Event, Host, Part, Verdict, Wake, World};

/// The page's token in these tests.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A token from another file, as the TCP transport's would be.
const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

/// The projection an older daemon sent, from the core's fixtures.
const FIXTURE: &str = include_str!("../crates/view/tests/fixtures/public-view-288.json");

/// A part that brings in the events the test hands it, when woken.
struct News {
    seen: Arc<Mutex<Vec<Event>>>,
    wake: Arc<Mutex<Wake>>,
}

impl Part for News {
    fn id(&self) -> &'static str {
        "news"
    }
    fn wake_with(&mut self, wake: Wake) {
        *self.wake.lock().expect("wake") = wake;
    }
    fn due(&mut self, _world: &World, _now_ms: u64) -> Due {
        Due {
            events: std::mem::take(&mut *self.seen.lock().expect("seen")),
            ..Due::nothing()
        }
    }
}

/// The daemon's loop and the page, running.
struct Running {
    at: SocketAddr,
    seen: Arc<Mutex<Vec<Event>>>,
    wake: Arc<Mutex<Wake>>,
    /// Every event the loop has applied, in order.
    store: Fake,
    /// The loop's full view, which it publishes after the public one: once
    /// this changes, the batch before it has been published to the page.
    full: tokio::sync::watch::Receiver<Option<Arc<str>>>,
}

impl Running {
    /// Every event the store has been given, in order.
    fn applied(&self) -> Vec<Event> {
        self.store.events().into_iter().map(|(_, e)| e).collect()
    }

    /// Hands `event` to the loop through its part.
    fn news(&self, event: Event) {
        self.seen.lock().expect("seen").push(event);
        self.wake.lock().expect("wake").wake();
    }
}

/// A world with one project and three issues; `watch#2` is being worked on.
fn world() -> World {
    let events = [
        Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        synced("1", "Count the spoons"),
        synced("2", "Wind the clock"),
        synced("3", "Ring the bells"),
    ];
    let (mut w, _) = World::default().replay_at(
        events
            .iter()
            .enumerate()
            .map(|(n, e)| (1_795_000_000_000 + n as u64 * 60_000, e)),
    );
    w.issues
        .get_mut(&IssueId::new("watch", "2"))
        .expect("synced")
        .stage = Stage::Working;
    w
}

fn synced(key: &str, title: &str) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new("watch", key),
        title: title.into(),
        milestone: None,
        depends_on: Vec::new(),
        order: key.parse().unwrap_or_default(),
        from_outside: false,
        closed: false,
    }
}

/// Writes [`TOKEN`] to a token file of `name`'s own, readable by its user only.
fn token_file(name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = folder(name).join("web-token");
    std::fs::write(&file, format!("{TOKEN}\n")).expect("a token file");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("its mode");
    file
}

/// Starts the loop over [`world`] and the page's listener on 127.0.0.1:0, as
/// the daemon serves it, with a token file of `name`'s own.
fn start(name: &str) -> Running {
    start_with(web::Serving::new(token_file(name)))
}

/// Starts the loop over [`world`], on `serving`'s clock, and the page's listener on
/// 127.0.0.1:0, built from the loop's public view receiver and `serving` alone.
fn start_with(mut serving: web::Serving) -> Running {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let wake = Arc::new(Mutex::new(Wake::none()));
    let store = Fake::default();
    let part = News {
        seen: Arc::clone(&seen),
        wake: Arc::clone(&wake),
    };
    let host = Host::new(world(), vec![Box::new(part)]);
    let mut daemon = Daemon::new(host, Keep::store(Arc::new(store.clone())), serving.clock);
    daemon.view_every(0);
    serving.health = Some(daemon.store_check());
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let at = listener.local_addr().expect("address");
    let token = web::read_token(&serving.token).expect("the token file");
    web::serve(listener, serving, daemon.public_views()).expect("serving");
    let full = daemon.views().follow();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let _ = runtime.block_on(daemon.run());
    });
    let running = Running {
        at,
        seen,
        wake,
        store,
        full,
    };
    running.news(Event::Resumed);
    let began = Instant::now();
    while view_with(&running, &token).projects.is_empty() {
        assert!(began.elapsed() < Duration::from_secs(5), "no first view");
        std::thread::sleep(Duration::from_millis(1));
    }
    while running.full.borrow().is_none() {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "no first full view"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    running
}

/// What came back for one request: its status code, headers and body.
struct Answer {
    status: u16,
    head: String,
    body: String,
}

impl Answer {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim())
        })
    }
}

/// Sends `raw` as it is, says it has sent all it will, and reads the answer
/// to its end.
fn send(at: SocketAddr, raw: &str) -> Answer {
    let mut stream = TcpStream::connect(at).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    stream.write_all(raw.as_bytes()).expect("send");
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Answer {
        status,
        head: head.to_string(),
        body: body.to_string(),
    }
}

fn get(at: SocketAddr, path: &str, token: Option<&str>) -> Answer {
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    send(at, &format!("GET {path} HTTP/1.1\r\nHost: x\r\n{auth}\r\n"))
}

/// The public view the page serves as JSON now.
fn view(running: &Running) -> PublicView {
    view_with(running, TOKEN)
}

/// The public view the page serves as JSON now, asked for with `token`.
fn view_with(running: &Running, token: &str) -> PublicView {
    let answer = get(running.at, "/view.json", Some(token));
    assert_eq!(answer.status, 200, "{}", answer.head);
    serde_json::from_str(&answer.body).expect("the public view")
}

fn stage_of(view: &PublicView, key: &str) -> StageWord {
    view.projects
        .iter()
        .flat_map(|p| &p.open)
        .find(|i| i.id == format!("watch#{key}"))
        .map(|i| i.stage)
        .expect("the issue is open")
}

fn the_page_opens_with_its_token_in_a_header(r: &Running) {
    for path in ["/", "/view.json", "/page.js", "/page.css"] {
        let a = get(r.at, path, Some(TOKEN));
        assert_eq!(a.status, 200, "{path}: {}", a.head);
        assert_eq!(a.header("Cache-Control"), Some("no-store"), "{path}");
        assert_eq!(a.header("Referrer-Policy"), Some("no-referrer"), "{path}");
        let csp = a.header("Content-Security-Policy").expect("a policy");
        assert!(
            csp.contains("default-src 'none'")
                && csp.contains("script-src 'self'")
                && csp.contains("style-src 'self'")
                && !csp.contains("unsafe"),
            "{csp}"
        );
    }
    let page = get(r.at, "/", Some(TOKEN));
    assert!(page.body.contains("Wind the clock"), "{}", page.body);
    let head = send(
        r.at,
        &format!("HEAD / HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n"),
    );
    assert_eq!((head.status, head.body.as_str()), (200, ""));
}

fn the_token_once_in_the_address_becomes_a_cookie_and_leaves_the_address(r: &Running) {
    let first = get(r.at, &format!("/?token={TOKEN}"), None);
    assert_eq!(first.status, 303, "{}", first.head);
    assert_eq!(first.header("Location"), Some("/"));
    let cookie = first.header("Set-Cookie").expect("a cookie");
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"),
        "{cookie}"
    );
    let pair = cookie.split(';').next().expect("name=value");
    let again = send(r.at, &format!("GET / HTTP/1.1\r\nCookie: {pair}\r\n\r\n"));
    assert_eq!(again.status, 200, "{}", again.head);
    assert!(again.body.contains("Count the spoons"));
    let wrong = get(r.at, &format!("/?token={OTHER}"), None);
    assert_eq!(wrong.status, 401);
}

fn a_request_without_the_pages_token_gets_401_and_nothing_else(r: &Running) {
    for token in [None, Some(OTHER), Some("abc"), Some("")] {
        for path in ["/", "/events", "/view.json", "/page.js", "/nowhere"] {
            let a = get(r.at, path, token);
            assert_eq!(a.status, 401, "{path} with {token:?}");
            assert_eq!(a.body, "", "{path}: nothing else");
        }
    }
    let cookie = send(
        r.at,
        &format!("GET / HTTP/1.1\r\nCookie: temet_work_web={OTHER}\r\n\r\n"),
    );
    assert_eq!(cookie.status, 401);
}

fn another_method_gets_405_and_another_path_404(r: &Running) {
    let post = send(
        r.at,
        &format!("POST / HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Length: 0\r\n\r\n"),
    );
    assert_eq!(post.status, 405);
    assert_eq!(get(r.at, "/status", Some(TOKEN)).status, 404);
    assert_eq!(get(r.at, "/?view=all", Some(TOKEN)).status, 404);
}

/// Each [`Command`] variant's place in [`commands`]: the match has no
/// catch-all, so a variant added to `Command` fails to compile here until this
/// test is told about it.
fn index(c: &Command) -> usize {
    match c {
        Command::ReadRepo { .. } => 0,
        Command::AddProject { .. } => 1,
        Command::Status => 2,
        Command::View => 3,
        Command::Watch => 4,
        Command::Issue { .. } => 5,
        Command::Closed { .. } => 6,
        Command::Screen { .. } => 7,
        Command::Change { .. } => 8,
        Command::Docs { .. } => 112,
        Command::Sessions { .. } => 113,
        Command::Show { .. } => 9,
        Command::Search { .. } => 10,
        Command::Ci { .. } => 11,
        Command::Plan { .. } => 12,
        Command::Ready { .. } => 13,
        Command::Review { .. } => 14,
        Command::Set { .. } => 15,
        Command::Unset { .. } => 16,
        Command::Settings { .. } => 17,
        Command::Rule { .. } => 18,
        Command::Choose { .. } => 19,
        Command::Overturn { .. } => 20,
        Command::Proposal { .. } => 21,
        Command::File { .. } => 22,
        Command::Investigated { .. } => 23,
        Command::Refine { .. } => 24,
        Command::Hold => 25,
        Command::Resume => 26,
        Command::Move { .. } => 27,
        Command::Stop { .. } => 28,
        Command::Start { .. } => 29,
        Command::Assign { .. } => 30,
        Command::Unassign { .. } => 31,
        Command::Repo { .. } => 32,
        Command::Write { .. } => 33,
        Command::Trial { .. } => 34,
        Command::Note { .. } => 35,
        Command::Notes { .. } => 36,
        Command::Timeline { .. } => 37,
        Command::Decisions { .. } => 38,
        Command::SetWorkflow { .. } => 39,
        Command::Workflow { .. } => 40,
        Command::StartStep { .. } => 41,
        Command::ChangeStep { .. } => 42,
        Command::EndStep { .. } => 43,
        Command::RenewSteps { .. } => 44,
        Command::Steps { .. } => 45,
        Command::ImportSteps { .. } => 46,
        Command::SetRecord { .. } => 47,
        Command::RemoveRecord { .. } => 48,
        Command::Records { .. } => 49,
        Command::KeepText { .. } => 50,
        Command::Text { .. } => 51,
        Command::TakeLease { .. } => 52,
        Command::RenewLease { .. } => 53,
        Command::GiveLease { .. } => 54,
        Command::Leases { .. } => 55,
        Command::Depend { .. } => 56,
        Command::Tell { .. } => 57,
        Command::Scores { .. } => 58,
        Command::ExperimentStart { .. } => 59,
        Command::Experiments => 60,
        Command::BuildCases { .. } => 61,
        Command::Cases { .. } => 62,
        Command::Health => 63,
        Command::ReportProblem { .. } => 64,
        Command::Offer { .. } => 65,
        Command::Analysed { .. } => 66,
        Command::Offerings => 67,
        Command::OverturnOffering { .. } => 68,
        Command::Pull { .. } => 69,
        Command::RunMilestone { .. } => 70,
        Command::PauseMilestone { .. } => 71,
        Command::ResumeMilestone { .. } => 72,
        Command::StopMilestone { .. } => 73,
        Command::CancelMilestoneAt { .. } => 74,
        Command::Hear => 76,
        Command::Heard { .. } => 77,
        Command::WatchSummary => 78,
        Command::Follow { .. } => 79,
        Command::Unfollow { .. } => 80,
        Command::Machine { .. } => 81,
        Command::Arbitrate { .. } => 82,
        Command::BriefParts { .. } => 75,
        Command::Runs { .. } => 83,
        Command::ResumeAgent { .. } => 84,
        Command::Version { .. } => 85,
        Command::Code { .. } => 86,
        Command::ProjectOf { .. } => 87,
        Command::Changes { .. } => 88,
        Command::Emit { .. } => 89,
        Command::SearchIssues { .. } => 90,
        Command::Offers { .. } => 91,
        Command::List { .. } => 92,
        Command::ClosedMilestone { .. } => 93,
        Command::ReadTracker { .. } => 94,
        Command::Pulls { .. } => 95,
        Command::PlanStages { .. } => 96,
        Command::Order { .. } => 97,
        Command::Ask { .. } => 98,
        Command::Answer { .. } => 99,
        Command::Questions { .. } => 100,
        Command::Preview { .. } => 101,
        Command::NotesAsRead { .. } => 102,
        Command::Refusal => 103,
        Command::Merged { .. } => 104,
        Command::Called { .. } => 105,
        Command::Points { .. } => 106,
        Command::PreviewWorkflow { .. } => 107,
        Command::ApplyWorkflow { .. } => 108,
        Command::StartStage { .. } => 109,
        Command::RunNote { .. } => 110,
        Command::Tidy { .. } => 111,
        Command::Functions { .. } => 114,
        Command::Schedule { .. } => 115,
        Command::Notices { .. } => 116,
        Command::DismissNotice { .. } => 117,
        Command::Warm { .. } => 118,
        Command::PauseProject { .. } => 119,
        Command::StartProject { .. } => 120,
    }
}

/// One of every command, `hold` and `move` among them.
fn commands() -> Vec<Command> {
    let edit = temet_work_core::workflow::Edit {
        issue: IssueId::new("watch", "12"),
        runs: true,
        chain: true,
        stop: Default::default(),
    };
    let issue = || IssueId::new("watch", "2");
    let watch = || ProjectId::new("watch");
    vec![
        Command::ReadRepo {
            source: "github:ankh-morpork/watch".into(),
            path: None,
        },
        Command::AddProject {
            answers: Default::default(),
            print: false,
        },
        Command::Status,
        Command::View,
        Command::Watch,
        Command::Issue {
            json: false,
            issue: issue(),
        },
        Command::Closed {
            group: GroupId::new("night-watch"),
        },
        Command::Screen {
            agent: AgentId::new("author-1"),
        },
        Command::Change {
            json: false,
            issue: issue(),
            project: None,
            by_commit: false,
            hide: Vec::new(),
        },
        Command::ProjectOf {
            machine: temet_work_core::ids::MachineId::new("pseudopolis"),
            path: "/srv/watch".into(),
        },
        Command::SearchIssues {
            project: ProjectId::new("watch"),
            words: "lamp".into(),
            hide: Default::default(),
        },
        Command::Offers {
            project: ProjectId::new("watch"),
            hide: Vec::new(),
        },
        Command::Pulls {
            project: ProjectId::new("watch"),
        },
        Command::Docs { project: watch() },
        Command::Sessions { project: watch() },
        Command::Show {
            on: None,
            project: watch(),
            path: "README.md".into(),
            at: None,
        },
        Command::Search {
            project: watch(),
            pattern: "clock".into(),
            at: None,
            hide: Vec::new(),
        },
        Command::Code {
            project: watch(),
            query: "ring".into(),
            callers: true,
            at: Some("beef".into()),
            hide: Vec::new(),
        },
        Command::Ci {
            json: false,
            issue: issue(),
        },
        Command::Plan {
            issue: issue(),
            plan: Default::default(),
        },
        Command::Ready {
            issue: issue(),
            pull: Some("41".into()),
            pulls: Default::default(),
            replies: Vec::new(),
        },
        Command::Review {
            issue: issue(),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        },
        Command::Set {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::Global,
            role: None,
            key: "merge".into(),
            value: "rebase".into(),
        },
        Command::Unset {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::Global,
            role: None,
            key: "merge".into(),
        },
        Command::Settings {
            json: false,
            target: Target::Global,
            role: None,
        },
        Command::Rule {
            issue: issue(),
            approve: true,
            reason: "the clock is wound".into(),
            question: None,
        },
        Command::Choose {
            issue: issue(),
            question: "how".into(),
            options: vec!["a".into(), "b".into()],
            took: "a".into(),
            why: "it is".into(),
            cost: Some("low".into()),
        },
        Command::Overturn {
            decision: DecisionId(1),
            option: 0,
            reason: "no".into(),
        },
        Command::Proposal {
            rule: RuleId(1),
            keep: true,
        },
        Command::File {
            labels: Vec::new(),
            part_of: None,
            project: watch(),
            title: "Oil the gate".into(),
            body: String::new(),
            milestone: None,
            depends_on: Vec::new(),
        },
        Command::Investigated {
            group: GroupId::new("night-watch"),
        },
        Command::Refine {
            issue: issue(),
            title: Some("Stop the clock".into()),
            checks: None,
            send: true,
        },
        Command::ReadTracker { project: watch() },
        Command::Tidy {
            project: Some(watch()),
            dry_run: true,
        },
        Command::Schedule {
            project: watch(),
            verb: temet_work_core::schedule::Verb::Run {
                name: "bells".into(),
            },
        },
        Command::Hold,
        Command::PauseProject { project: watch() },
        Command::StartProject { project: watch() },
        Command::Resume,
        Command::Move {
            guard: temet_work_core::version::Guard::FORCE,
            issue: issue(),
            stage: "new".into(),
        },
        Command::Stop {
            agent: AgentId::new("author-1"),
        },
        Command::Start { issue: issue() },
        Command::Assign {
            issue: issue(),
            agent: AgentId::new("author-1"),
        },
        Command::Unassign {
            issue: issue(),
            agent: AgentId::new("author-1"),
        },
        Command::List { project: watch() },
        Command::Repo {
            repo: "ankh-morpork/watch".into(),
        },
        Command::Write {
            guard: temet_work_core::version::Guard::FORCE,
            repo: "ankh-morpork/watch".into(),
            id: "w-1".into(),
            write: temet_work_core::write::Write::Merge {
                pull: 7,
                method: None,
                sha: None,
            },
        },
        Command::Trial { rule: RuleId(1) },
        Command::Note {
            issue: issue(),
            id: "0193a5f0-0000-7000-8000-000000000001".into(),
            kind: "finding".into(),
            text: "The gate's hinge is rusted".into(),
            replaces: None,
            step: None,
        },
        Command::Notes {
            issue: Some(issue()),
            kind: None,
            stage: None,
            search: None,
            project: None,
            after: None,
        },
        Command::Timeline {
            json: false,
            before: None,
            issue: issue(),
            after: None,
        },
        Command::Runs { issue: issue() },
        Command::ResumeAgent {
            at: None,
            agent: AgentId::new("carrot"),
        },
        Command::Decisions {
            issue: issue(),
            after: None,
        },
        Command::SetWorkflow {
            force: false,
            issue: issue(),
            stages: None,
            planned: false,
            runs: true,
            until: None,
            at_ms: 1,
            expect: None,
        },
        Command::Workflow {
            issue: None,
            project: Some(watch()),
        },
        Command::StartStep {
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            agent: None,
            base: None,
            issue: issue(),
            stage: "plan".into(),
            seat: None,
            kind: temet_work_core::model::StepKind::Session,
            machine: temet_work_core::ids::MachineId::new("morpork"),
            body: serde_json::Map::new(),
            again: false,
            expect: None,
        },
        Command::ChangeStep {
            issue: issue(),
            step: 1,
            set: serde_json::Map::new(),
            expect: None,
        },
        Command::EndStep {
            issue: issue(),
            step: 1,
            result: temet_work_core::model::StepResult::Stopped(()),
            expect: None,
        },
        Command::RenewSteps {
            machine: temet_work_core::ids::MachineId::new("morpork"),
            steps: Vec::new(),
        },
        Command::Called {
            step: temet_work_core::model::StepRef {
                issue: issue(),
                step: 1,
            },
        },
        Command::Points {
            step: temet_work_core::model::StepRef {
                issue: issue(),
                step: 1,
            },
        },
        Command::Steps {
            before: None,
            issue: None,
            project: Some(watch()),
            open: true,
        },
        Command::ImportSteps {
            issue: issue(),
            machine: temet_work_core::ids::MachineId::new("morpork"),
            steps: Vec::new(),
        },
        Command::SetRecord {
            project: watch(),
            kind: "order".into(),
            key: "milestones".into(),
            body: serde_json::json!({"milestones": ["Hogswatch"]}),
            version: Some(0),
        },
        Command::RemoveRecord {
            project: watch(),
            kind: "order".into(),
            key: "milestones".into(),
            version: Some(1),
        },
        Command::Records {
            project: watch(),
            kind: "order".into(),
            prefix: None,
            after: None,
        },
        Command::KeepText {
            project: watch(),
            key: "step/6/1/gathered".into(),
            text: "The bell rang".into(),
            version: Some(0),
        },
        Command::Text {
            project: watch(),
            key: "step/6/1/gathered".into(),
        },
        Command::TakeLease {
            project: watch(),
            kind: "drive".into(),
            key: "morpork".into(),
            holder: temet_work_core::model::LeaseHolder {
                machine: temet_work_core::ids::MachineId::new("morpork"),
                pid: 4242,
            },
            for_ms: 180_000,
        },
        Command::RenewLease {
            project: watch(),
            kind: "drive".into(),
            key: "morpork".into(),
            epoch: 1,
            for_ms: 180_000,
        },
        Command::GiveLease {
            project: watch(),
            kind: "drive".into(),
            key: "morpork".into(),
            epoch: 1,
        },
        Command::Leases { project: watch() },
        Command::Depend {
            issue: issue(),
            on: vec![IssueId::new("watch", "1")],
        },
        Command::Tell {
            issue: issue(),
            role: "author".into(),
            text: "Does the rota cover Pseudopolis Yard?".into(),
        },
        Command::Scores {
            by: None,
            since: None,
        },
        Command::ExperimentStart {
            start: Box::new(temet_work_core::experiment::Start {
                project: watch(),
                variant: temet_work_core::experiment::Variant::Stages {
                    stages: vec![serde_json::json!({"name": "plan"})],
                },
                share: 50,
                judge: temet_work_core::experiment::Judge {
                    score: "rounds".into(),
                    better: temet_work_core::experiment::Better::Lower,
                },
                size: 5,
                budget: Default::default(),
                origin: temet_work_core::experiment::Origin::Person("Sam Vimes".into()),
                replay: Vec::new(),
            }),
        },
        Command::Experiments,
        Command::Notices { json: false },
        Command::DismissNotice {
            id: "c0ffee-1".into(),
            guard: Default::default(),
        },
        Command::Warm {
            project: watch(),
            stage: "plan".into(),
            guard: Default::default(),
        },
        Command::BuildCases { project: watch() },
        Command::Cases {
            project: watch(),
            holdout: false,
            case: None,
            json: false,
        },
        Command::Health,
        Command::ReportProblem {
            project: watch(),
            key: "git/mac".into(),
            problem: Some("120 git processes a minute".into()),
        },
        Command::Offer {
            offer: Box::new(temet_work_core::offering::Offer {
                project: watch(),
                role: temet_work_core::model::Role::Author,
                pattern: "authors miss the rota's edge cases".into(),
                change: temet_work_core::offering::Change::Agent {
                    runtime: None,
                    model: Some("opus".into()),
                    effort: None,
                },
                expects_fix: vec!["7".into()],
                expects_break: Vec::new(),
            }),
        },
        Command::Analysed {
            group: GroupId::new("night-watch"),
        },
        Command::Offerings,
        Command::BriefParts {
            project: temet_work_core::ids::ProjectId::new("ankh"),
            issue: None,
            files: Default::default(),
        },
        Command::OverturnOffering {
            id: temet_work_core::ids::OfferingId(1),
            gate: temet_work_core::offering::Gate::Working,
            reason: "the replay ran on the wrong clock".into(),
        },
        Command::Pull {
            project: None,
            repo: "ankh-morpork/watch".into(),
            number: 12,
            sha: "c0ffee1".into(),
        },
        Command::RunMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: watch(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            until: None,
            at_ms: None,
        },
        Command::PauseMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: watch(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            at_ms: None,
        },
        Command::ResumeMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: watch(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            at_ms: None,
        },
        Command::StopMilestone {
            guard: temet_work_core::version::Guard::FORCE,
            project: watch(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            at_ms: None,
        },
        Command::CancelMilestoneAt {
            guard: temet_work_core::version::Guard::FORCE,
            project: watch(),
            milestone: temet_work_core::ids::MilestoneId::new("Hogswatch"),
            action: temet_work_core::milestone_run::Action::Pause,
        },
        Command::Hear,
        Command::Heard {
            messages: Vec::new(),
        },
        Command::WatchSummary,
        Command::Follow {
            what: temet_work_core::follow::Followed::Project(watch()),
        },
        Command::Unfollow {
            what: temet_work_core::follow::Followed::Project(watch()),
        },
        Command::Machine {
            change: temet_work_core::machine::MachineChange::ProjectRemove { id: "watch".into() },
        },
        Command::Arbitrate {
            issue: issue(),
            text: "Which bell?".into(),
            options: Vec::new(),
        },
        Command::Changes {
            project: watch(),
            after: None,
            kind: None,
        },
        Command::Emit {
            project: watch(),
            detail: temet_work_core::repository_change::Detail::parse(
                "opened",
                &["number=12".into()],
            )
            .unwrap(),
        },
        Command::Version {
            target: temet_work_core::version::Target::Setting {
                target: temet_work_core::settings::Target::Global,
                role: None,
                key: "sync_every".into(),
            },
        },
        Command::ClosedMilestone {
            project: watch(),
            milestone: 2,
            days: temet_work_core::closed::DEFAULT_DAYS,
        },
        Command::PlanStages {
            issue: issue(),
            plan: Default::default(),
            stages: vec![serde_json::json!({"name":"implement"})],
            expect: Some(0),
        },
        Command::Order {
            project: watch(),
            edit: temet_work_core::records::Order {
                milestone: 2,
                issue: None,
                position: temet_work_core::records::Position::End,
                members: vec![2],
            },
            expect: Some(0),
        },
        Command::Ask {
            issue: issue(),
            role: "refiner".into(),
            text: "Which bell?".into(),
        },
        Command::Answer {
            issue: issue(),
            question: 1,
            text: "The first.".into(),
        },
        Command::Questions {
            issue: issue(),
            before: None,
        },
        Command::Preview {
            issue: "#12".into(),
            stage: "review".into(),
            json: true,
        },
        Command::NotesAsRead {
            issue: issue(),
            step: 1,
        },
        Command::Refusal,
        Command::Merged {
            project: ProjectId::new("watch"),
            label: None,
            file: None,
        },
        Command::PreviewWorkflow { edit: edit.clone() },
        Command::ApplyWorkflow {
            edit,
            members: Vec::new(),
            force: false,
        },
        Command::StartStage {
            issue: issue(),
            stage: "plan".into(),
            guard: Default::default(),
        },
        Command::RunNote {
            run: "bell".into(),
            text: "Lanterns are ready".into(),
        },
        Command::Functions { issue: issue() },
    ]
}

/// `text` written for a query string.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn the_page_checks_the_token_and_runs_no_command() {
    let all = commands();
    let indexes: BTreeSet<usize> = all.iter().map(index).collect();
    assert_eq!(
        indexes,
        (0..all.len()).collect(),
        "one of every command, each once"
    );
    let r = start("page-token");
    the_page_opens_with_its_token_in_a_header(&r);
    the_token_once_in_the_address_becomes_a_cookie_and_leaves_the_address(&r);
    a_request_without_the_pages_token_gets_401_and_nothing_else(&r);
    another_method_gets_405_and_another_path_404(&r);

    let before = view(&r);
    assert!(!before.held);
    assert_eq!(stage_of(&before, "2"), StageWord::Working);
    let applied = r.applied();
    let mut full = r.full.clone();
    full.mark_unchanged();
    let paths = [
        "/",
        "/events",
        "/view.json",
        "/page.js",
        "/page.css",
        "/command",
        "/hold",
        "/move",
    ];
    let auth = format!("Authorization: Bearer {TOKEN}");
    let mut tries = Vec::new();
    for (n, command) in all.iter().enumerate() {
        let request = temet_work_core::Request::new(None, command.clone());
        let line = serde_json::to_string(&request).expect("json");
        tries.push(format!("{line}\n{auth}\r\n\r\n"));
        let path = paths[n % paths.len()];
        tries.push(format!(
            "POST {path} HTTP/1.1\r\n{auth}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n{line}\n",
            line.len() + 1
        ));
        tries.push(format!(
            "GET {path}?command={} HTTP/1.1\r\n{auth}\r\n\r\n",
            encoded(&line)
        ));
        tries.push(format!(
            "POST {path} HTTP/1.1\r\n{auth}\r\nX-Temet-Work-Command: {line}\r\n\r\n"
        ));
    }
    assert!(all.len() >= paths.len(), "every path is tried");
    std::thread::scope(|scope| {
        for share in tries.chunks(tries.len().div_ceil(8)) {
            scope.spawn(move || {
                for raw in share {
                    let a = send(r.at, raw);
                    assert!(
                        matches!(a.status, 401 | 404 | 405),
                        "{} for {raw}",
                        a.status
                    );
                }
            });
        }
    });
    assert!(
        !full.has_changed().expect("the loop runs"),
        "the loop's view changed"
    );
    assert_eq!(r.applied(), applied);
    let mark = Event::SettingSet {
        scope: temet_work_core::settings::Scope::Global,
        role: None,
        key: "sync_every".into(),
        value: temet_work_core::settings::Value::Number(61),
        by: "person".into(),
    };
    r.news(mark.clone());
    let began = Instant::now();
    while !full.has_changed().expect("the loop runs") {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the mark is applied"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let since = r.applied()[applied.len()..].to_vec();
    assert_eq!(since, [mark], "only the mark was applied");
    let after = view(&r);
    assert!(!after.held, "the daemon is not held");
    assert_eq!(stage_of(&after, "2"), StageWord::Working);
    assert_eq!(stage_of(&after, "1"), StageWord::New);
    assert_eq!(
        after.projects[0]
            .open
            .iter()
            .map(|i| &i.title)
            .collect::<Vec<_>>(),
        before.projects[0]
            .open
            .iter()
            .map(|i| &i.title)
            .collect::<Vec<_>>()
    );
    assert!(after.projects[0].waiting.is_empty(), "{after:?}");
}

/// A follower of the page's event stream.
struct Stream(BufReader<TcpStream>);

impl Stream {
    fn open(at: SocketAddr) -> Self {
        Self::open_with(at, TOKEN)
    }

    fn open_with(at: SocketAddr, token: &str) -> Self {
        let mut s = TcpStream::connect(at).expect("connect");
        s.write_all(
            format!("GET /events HTTP/1.1\r\nAuthorization: Bearer {token}\r\n\r\n").as_bytes(),
        )
        .expect("send");
        let mut reader = BufReader::new(s);
        let mut line = String::new();
        reader.read_line(&mut line).expect("status");
        assert!(line.starts_with("HTTP/1.1 200"), "{line}");
        loop {
            line.clear();
            reader.read_line(&mut line).expect("header");
            if line == "\r\n" {
                break;
            }
            assert!(!line.is_empty(), "the head ends");
        }
        Self(reader)
    }

    /// The data of the next page sent, within `wait`, past any keepalive;
    /// none when no page came.
    fn next(&mut self, wait: Duration) -> Option<String> {
        loop {
            let (name, data) = self.next_event(wait)?;
            if name == "page" {
                return Some(data);
            }
        }
    }

    /// The name and data of the next event, within `wait`; none when nothing
    /// came or the stream ended.
    fn next_event(&mut self, wait: Duration) -> Option<(String, String)> {
        self.0
            .get_ref()
            .set_read_timeout(Some(wait))
            .expect("timeout");
        let mut name = String::new();
        let mut data = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            match self.0.read_line(&mut line) {
                Ok(0) | Err(_) => return None,
                Ok(_) => {}
            }
            if line == "\n" && !data.is_empty() {
                return Some((name, data.join("\n")));
            }
            if let Some(n) = line.strip_prefix("event: ") {
                name = n.trim_end().to_string();
            }
            if let Some(d) = line.strip_prefix("data: ") {
                data.push(d.trim_end_matches('\n').to_string());
            }
        }
    }
}

/// Asks for the view until the page answers, for at most `wait`: whether it
/// answered.
fn answers_within(at: SocketAddr, wait: Duration) -> bool {
    let began = Instant::now();
    while began.elapsed() < wait {
        if get(at, "/view.json", Some(TOKEN)).status == 200 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

/// [`web::Serving::new`] with a token file of `name`'s own and a keepalive
/// short enough for a test.
fn quick(name: &str) -> web::Serving {
    web::Serving {
        keepalive: Duration::from_millis(20),
        ..web::Serving::new(token_file(name))
    }
}

fn a_token_made_anew_refuses_the_old_one_at_once_and_ends_its_streams() {
    let file = folder("page-new-token").join("web-token");
    web::make_token(&file, false).expect("the first token");
    let old = web::read_token(&file).expect("the first token");
    let r = start_with(web::Serving {
        keepalive: Duration::from_millis(20),
        ..web::Serving::new(file.clone())
    });
    assert_eq!(get(r.at, "/view.json", Some(&old)).status, 200);
    let mut stream = Stream::open_with(r.at, &old);
    stream.next(Duration::from_secs(5)).expect("the page");
    web::make_token(&file, true).expect("a new token");
    let new = web::read_token(&file).expect("the new token");
    assert_ne!(new, old);
    assert_eq!(get(r.at, "/view.json", Some(&old)).status, 401);
    assert_eq!(get(r.at, "/view.json", Some(&new)).status, 200);
    let began = Instant::now();
    while stream.next_event(Duration::from_secs(2)).is_some() {
        assert!(began.elapsed() < Duration::from_secs(2), "the stream ends");
    }
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "{:?}",
        began.elapsed()
    );
}

fn a_follower_that_left_frees_its_place_at_the_next_keepalive() {
    let r = start_with(web::Serving {
        connections: 2,
        ..quick("page-left")
    });
    {
        let mut first = Stream::open(r.at);
        first.next(Duration::from_secs(5)).expect("the page");
        let (name, data) = first
            .next_event(Duration::from_secs(2))
            .expect("a keepalive");
        assert_eq!((name.as_str(), data.as_str()), ("alive", "20"));
        let mut second = Stream::open(r.at);
        second.next(Duration::from_secs(5)).expect("the page");
        assert_eq!(get(r.at, "/view.json", Some(TOKEN)).status, 0);
    }
    assert!(
        answers_within(r.at, Duration::from_secs(1)),
        "the places of followers that left are freed"
    );
}

/// The recorded view's own time.
fn fixture_time() -> u64 {
    1_795_000_000_000
}

fn a_view_that_changes_but_leaves_the_body_the_same_does_not_hold_back_the_keepalive() {
    let base: PublicView = serde_json::from_str(FIXTURE).expect("the fixture");
    let (views, followed) = tokio::sync::watch::channel(Some(Arc::new(base.clone())));
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let at = listener.local_addr().expect("address");
    web::serve(
        listener,
        web::Serving {
            clock: fixture_time,
            keepalive: Duration::from_millis(5),
            ..web::Serving::new(token_file("page-busy"))
        },
        followed,
    )
    .expect("serving");
    let mut stream = Stream::open(at);
    stream.next(Duration::from_secs(5)).expect("the page");
    let busy = std::thread::spawn(move || {
        for n in 1..=60 {
            let mut view = base.clone();
            view.as_of_ms = Some(fixture_time() - n);
            views.send_replace(Some(Arc::new(view)));
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    let began = Instant::now();
    let (mut pages, mut alive) = (0, 0);
    while began.elapsed() < Duration::from_millis(60) {
        match stream.next_event(Duration::from_millis(60)) {
            Some((name, _)) if name == "page" => pages += 1,
            Some((name, data)) if name == "alive" => {
                assert_eq!(data, "5");
                alive += 1;
            }
            Some(other) => panic!("{other:?}"),
            None => break,
        }
    }
    busy.join().expect("the views");
    assert_eq!(pages, 0, "the body did not change");
    assert!(alive >= 4, "{alive} keepalives in 60 ms");
}

fn a_client_that_sends_its_head_a_byte_at_a_time_is_cut_off_at_the_deadline() {
    let r = start_with(web::Serving {
        connections: 1,
        head_within: Duration::from_millis(30),
        ..quick("page-slow-head")
    });
    let mut slow = TcpStream::connect(r.at).expect("connect");
    slow.set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout");
    let mut writer = slow.try_clone().expect("a writer");
    let began = Instant::now();
    std::thread::spawn(move || {
        for b in format!("GET / HTTP/1.1\r\nX-Slow: {}", "a".repeat(200)).bytes() {
            if writer.write_all(&[b]).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let mut answer = Vec::new();
    let read = slow.read_to_end(&mut answer);
    assert!(
        began.elapsed() < Duration::from_millis(500),
        "cut off after {:?}",
        began.elapsed()
    );
    let answer = String::from_utf8_lossy(&answer);
    match read {
        Ok(_) => assert!(answer.starts_with("HTTP/1.1 401"), "{answer}"),
        Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset, "{e}"),
    }
    assert!(
        answers_within(r.at, Duration::from_secs(1)),
        "its place is freed"
    );
}

/// The time the page and the loop of [`an_issue_done_15_days_ago_leaves_an_idle_page`] are at.
static NOW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now() -> u64 {
    NOW.load(std::sync::atomic::Ordering::SeqCst)
}

fn an_issue_done_15_days_ago_leaves_an_idle_page() {
    use std::sync::atomic::Ordering;
    const DAY: u64 = 24 * 60 * 60 * 1000;
    NOW.store(1_795_000_000_000 + 3_600_000, Ordering::SeqCst);
    let r = start_with(web::Serving {
        clock: now,
        ..quick("page-idle")
    });
    r.news(Event::IssueSynced {
        labels: None,
        issue: IssueId::new("watch", "3"),
        title: "Ring the bells".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 3,
        from_outside: false,
        closed: true,
    });
    let began = Instant::now();
    while view(&r).projects[0].done.is_empty() {
        assert!(began.elapsed() < Duration::from_secs(5), "watch#3 is done");
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut stream = Stream::open(r.at);
    let first = stream.next(Duration::from_secs(5)).expect("the page");
    assert!(first.contains("Ring the bells"), "{first}");
    NOW.store(1_795_000_000_000 + 3_600_000 + 15 * DAY, Ordering::SeqCst);
    assert_eq!(view(&r).projects[0].done, []);
    let later = stream
        .next(Duration::from_secs(2))
        .expect("the page again, at the next wake");
    assert!(!later.contains("Ring the bells"), "{later}");
}

/// A marker each private field of [`private_world`] holds.
const MARK: &str = "OCTARINE";

/// The work folder's path in [`private_world`], which holds [`MARK`].
const PATH: &str = "/home/vimes/OCTARINE-yard";

/// [`world`] with a work folder at [`PATH`], an agent, a plan and a decision
/// whose question and option name the folder's path, each holding [`MARK`].
fn private_world() -> World {
    use temet_work_core::ids::{FolderId, MachineId};
    use temet_work_core::model::{
        AgentState, Check, Cost, Decision, DecisionKind, Plan, Point, Role,
    };
    let events = [
        Event::FolderAdded {
            folder: FolderId::new("yard-1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new(format!("{MARK}-machine")),
            path: PATH.into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: GroupId::new("night-watch"),
            name: format!("{MARK}-group"),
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
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("author-2"),
            group: GroupId::new("night-watch"),
            role: Role::Author,
            issue: Some(IssueId::new("watch", "2")),
            machine: MachineId::new(format!("{MARK}-machine")),
            folder: Some(FolderId::new("yard-1")),
            fresh: None,
            secret_digest: None,
            runtime: Some(format!("{MARK}-runtime")),
            model: Some(format!("{MARK}-model")),
            session_id: Some(format!("{MARK}-session")),
        },
        Event::AgentChanged {
            agent: AgentId::new("author-2"),
            state: AgentState::Working {
                doing: format!("editing {PATH}/clock.rs"),
            },
            lost: false,
        },
        Event::PlanWritten {
            issue: IssueId::new("watch", "2"),
            plan: Plan {
                checks: vec![Check::new(format!("{MARK}-check"), format!("{PATH}/proof"))],
                ..Plan::default()
            },
        },
        Event::DecisionMade {
            decision: Decision {
                id: DecisionId(1),
                issue: IssueId::new("watch", "2"),
                by: AgentId::new("author-2"),
                kind: DecisionKind::Choice,
                question: format!("Is the clock wound in {PATH}?"),
                options: vec![format!("wind it in {PATH}/clock"), "leave it".into()],
                chosen: 0,
                reason: format!("{MARK}-reason in {PATH}"),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: Some(Cost::Medium),
                point: Some(Point::Merge),
            },
        },
    ];
    let (mut w, _) = world().replay_at(
        events
            .iter()
            .enumerate()
            .map(|(n, e)| (1_795_000_600_000 + n as u64 * 60_000, e)),
    );
    w.issues
        .get_mut(&IssueId::new("watch", "2"))
        .expect("synced")
        .fix = vec![format!("{MARK}-fix in {PATH}")];
    w
}

fn neither_a_private_field_nor_a_folders_path_reaches_the_json_or_the_page() {
    let w = private_world();
    let remove = temet_work_core::Effect::RemoveWorktree {
        folder: temet_work_core::ids::FolderId::new("yard-1"),
        project: ProjectId::new("watch"),
        machine: temet_work_core::ids::MachineId::new("pseudopolis"),
        checkout: "/home/vimes/watch".into(),
        path: PATH.into(),
    };
    let problems: Vec<String> = vec![
        "run author-2".into(),
        remove.describe(),
        "tracker".into(),
        "config".into(),
    ];
    let view = PublicView::new(&w, problems.iter());
    let json = serde_json::to_string(&view).expect("json");
    let page = web::page(Some(&view));
    for (what, text) in [("the JSON", &json), ("the page", &page)] {
        assert!(!text.contains(MARK), "{what}: {text}");
        assert!(!text.contains(PATH), "{what}: {text}");
        assert!(
            text.contains("Is the clock wound in folder yard-1?"),
            "{what}: {text}"
        );
        assert!(
            text.contains("wind it in folder yard-1/clock"),
            "{what}: {text}"
        );
    }
    assert_eq!(view.daemon_problems, 2, "tracker and config");
    assert!(
        view.projects[0]
            .waiting
            .iter()
            .any(|w| matches!(w, Waiting::Problem { issue: None, .. })),
        "{:?}",
        view.projects[0].waiting
    );
}

fn the_stream_sends_the_page_again_when_an_issue_moves_and_not_when_nothing_changed() {
    let r = start("page-stream");
    let mut stream = Stream::open(r.at);
    let first = stream
        .next(Duration::from_secs(5))
        .expect("the page at once");
    assert!(first.contains("stage-working"), "{first}");
    let mut full = r.full.clone();
    full.mark_unchanged();
    r.news(Event::SettingSet {
        scope: temet_work_core::settings::Scope::Global,
        role: None,
        key: "sync_every".into(),
        value: temet_work_core::settings::Value::Number(61),
        by: "person".into(),
    });
    let began = Instant::now();
    while !full.has_changed().expect("the loop runs") {
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the setting is applied"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let began = Instant::now();
    r.news(Event::PullRequestReady {
        issue: IssueId::new("watch", "2"),
        pull: None,
        pulls: [(ProjectId::new("watch"), "41".to_string())].into(),
        replies: Vec::new(),
        tests: None,
    });
    let second = stream
        .next(Duration::from_secs(5))
        .expect("the page after the move");
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(
        second.contains("stage-in_review"),
        "the page after the move, with no page sent for the setting: {second}"
    );
    assert!(second.contains("watch#41"), "{second}");
    let mut later = Stream::open(r.at);
    let now = later
        .next(Duration::from_secs(5))
        .expect("the page at once");
    assert_eq!(now, second);
}

fn the_page_made_from_a_recorded_view_shows_each_issues_stage_and_pull_requests() {
    let view: PublicView = serde_json::from_str(FIXTURE).expect("the fixture");
    let page = web::page(Some(&view));
    let rows = open_rows(&page);
    let mut open = 0;
    for p in &view.projects {
        for i in &p.open {
            open += 1;
            let row = rows.get(&web::escape(&i.id)).expect("a row for the issue");
            assert!(
                row.contains(&format!(
                    "<span class=\"title\">{}</span>",
                    web::escape(&i.title)
                )),
                "{}: {row}",
                i.id
            );
            assert_eq!(
                row.matches("class=\"stage ").count(),
                1,
                "{}: one stage: {row}",
                i.id
            );
            assert!(
                row.contains(&format!("stage-{}\"", i.stage.name())),
                "{}: {row}",
                i.id
            );
            for pull in &i.pulls {
                assert!(
                    row.contains(&format!("{}#{}", pull.repo, pull.number)),
                    "{}: {}#{}: {row}",
                    i.id,
                    pull.repo,
                    pull.number
                );
            }
            assert_eq!(
                row.matches("<span class=\"pull\">").count(),
                i.pulls.len(),
                "{}: {row}",
                i.id
            );
        }
    }
    assert_eq!(rows.len(), open, "a row for each open issue and no more");
    let waiting = page.find("Waiting on a person").expect("the section");
    let first_issue = page.find("Count the spoons").expect("an issue");
    assert!(waiting < first_issue);
}

/// The rows of each project's open list in `page`, one line each, by the
/// issue each is for.
fn open_rows(page: &str) -> std::collections::BTreeMap<String, &str> {
    let mut rows = std::collections::BTreeMap::new();
    for list in page.split("<ul class=\"rows open\">").skip(1) {
        let list = list.split("</ul>").next().expect("the list ends");
        for row in list.lines().filter(|l| l.starts_with("<li>")) {
            let id = row
                .split("<span class=\"id\">")
                .nth(1)
                .and_then(|r| r.split("</span>").next())
                .expect("the row names its issue");
            assert!(rows.insert(id.to_string(), row).is_none(), "{id} twice");
        }
    }
    rows
}

fn each_issues_row_shows_its_stage_word_its_pull_requests_states_and_when_it_changed() {
    let words = [
        (StageWord::New, "new"),
        (StageWord::Refining, "refining"),
        (StageWord::Ready, "ready"),
        (StageWord::Working, "working"),
        (StageWord::InReview, "in review"),
        (StageWord::Fixing, "fixing"),
        (StageWord::Arbitration, "with arbiter"),
        (StageWord::Merging, "merging"),
    ];
    let changed = [
        None,
        Some(("2026-11-18T12:08:43Z", "2026-11-18 12:08 UTC")),
        Some(("2026-11-18T13:10:46Z", "2026-11-18 13:10 UTC")),
        Some(("2026-11-18T14:12:49Z", "2026-11-18 14:12 UTC")),
        Some(("2026-11-18T15:14:52Z", "2026-11-18 15:14 UTC")),
        Some(("2026-11-18T16:16:55Z", "2026-11-18 16:16 UTC")),
        Some(("2026-11-18T17:18:58Z", "2026-11-18 17:18 UTC")),
        Some(("2026-11-18T18:21:01Z", "2026-11-18 18:21 UTC")),
    ];
    let pull = |number: usize, merged: bool| PublicPull {
        repo: ProjectId::new("watch"),
        number: number.to_string(),
        merged,
        url: Some(format!("https://example.com/watch/pull/{number}")),
    };
    let mut view: PublicView = serde_json::from_str(FIXTURE).expect("the fixture");
    view.projects[0].open = words
        .iter()
        .enumerate()
        .map(|(n, (stage, _))| OpenIssue {
            id: format!("watch#{}", 10 + n),
            url: None,
            title: format!("Polish badge {n}"),
            stage: *stage,
            updated_ms: (n > 0).then(|| 1_795_000_000_000 + n as u64 * 3_723_000),
            pulls: if n == 0 {
                vec![pull(200, false)]
            } else {
                vec![pull(100 + n, true), pull(200 + n, false)]
            },
        })
        .collect();
    let page = web::page(Some(&view));
    let rows = open_rows(&page);
    for (n, (stage, word)) in words.iter().enumerate() {
        let issue = &view.projects[0].open[n];
        let row = rows.get(&issue.id).expect("a row for the issue");
        assert!(
            row.contains(&format!("stage-{}\"", stage.name()))
                && row.contains(&format!("</svg>{word}</span>")),
            "{}: the word {word}: {row}",
            issue.id
        );
        for p in &issue.pulls {
            let state = if p.merged { "merged" } else { "open" };
            assert!(
                row.contains(&format!(
                    "<a href=\"https://example.com/watch/pull/{0}\">PR watch#{0}</a> <span class=\"state {state}\">{state}</span>",
                    p.number
                )),
                "{}: PR {} {state}: {row}",
                issue.id,
                p.number
            );
        }
        match changed[n] {
            Some((instant, text)) => assert!(
                row.contains(&format!(
                    "<span class=\"when\"><time datetime=\"{instant}\" data-show=\"at\">{text}</time></span>"
                )),
                "{}: changed {text}: {row}",
                issue.id
            ),
            None => assert!(
                row.ends_with("<span class=\"when\"></span></li>"),
                "{}: never changed: {row}",
                issue.id
            ),
        }
    }
    assert_eq!(
        rows.len(),
        view.projects.iter().map(|p| p.open.len()).sum::<usize>(),
        "a row for each open issue and no more: {rows:?}"
    );
}

/// The words of the page's text, with its tags and references taken out.
fn words(html: &str) -> Vec<String> {
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                text.push(' ');
            }
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = text
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    text.split(|c: char| c.is_whitespace() || ",.:;()".contains(c))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn the_pages_text_holds_only_the_projections_fields() {
    let view: PublicView = serde_json::from_str(FIXTURE).expect("the fixture");
    let mut allowed: BTreeSet<String> = BTreeSet::new();
    let mut allow = |text: &str| allowed.extend(words(&web::escape(text)));
    allow(
        "temet-work status not live yet Waiting on a person Held since · takes no new work \
         until a person resumes it Problem Problems details with the person running Approved, for to merge Overturned Decision Chosen \
         Cost to overturn overturned by Agent stopped starts again when starts all issues \
         Open Done in the last 14 days less than day ago 1 PR merged open UTC low medium high \
         unknown with arbiter No and none done Waiting for the daemon's first view",
    );
    for word in StageWord::ALL {
        allow(&word.name().replace('_', " "));
    }
    let utc = |t: u64| web::utc(t);
    if let Some(t) = view.held_since {
        allow(&utc(t));
    }
    allow(&view.daemon_problems.to_string());
    for p in &view.projects {
        allow(&p.id.0);
        for w in &p.waiting {
            match w {
                Waiting::Decision {
                    issue,
                    number,
                    question,
                    taken,
                    ..
                } => {
                    allow(issue);
                    allow(&number.to_string());
                    allow(question);
                    allow(taken);
                }
                Waiting::Problem { issue, .. } => allow(issue.as_deref().unwrap_or("")),
                Waiting::Stopped {
                    issue, since_ms, ..
                } => {
                    allow(issue);
                    if let Some(t) = since_ms {
                        allow(&utc(*t));
                    }
                }
                Waiting::Merge {
                    issue,
                    repo,
                    number,
                    ..
                } => {
                    allow(issue);
                    allow(&format!("{repo}#{number}"));
                }
                Waiting::Unknown => {}
            }
        }
        for i in &p.open {
            allow(&i.id);
            allow(&i.title);
            if let Some(t) = i.updated_ms {
                allow(&utc(t));
            }
            for pull in &i.pulls {
                allow(&format!("{}#{}", pull.repo, pull.number));
            }
        }
        for d in &p.done {
            allow(&d.id);
            allow(&d.title);
            allow(&d.days_ago.to_string());
        }
    }
    let page = web::page(Some(&view));
    let extra: Vec<String> = words(&page)
        .into_iter()
        .filter(|w| !allowed.contains(w))
        .collect();
    assert_eq!(
        extra,
        Vec::<String>::new(),
        "words the projection does not hold"
    );
}

fn nothing_the_filers_wrote_can_run_script_in_the_page() {
    let mut view: PublicView = serde_json::from_str(FIXTURE).expect("the fixture");
    let hostile = [
        "<script>alert(1)</script>",
        "\" onmouseover=\"x",
        "javascript:alert(1)",
        "<img src=x onerror=alert(1)>",
    ];
    for p in &mut view.projects {
        for (n, i) in p.open.iter_mut().enumerate() {
            i.title = hostile[n % hostile.len()].into();
            i.url = Some("javascript:alert(1)".into());
            for pull in &mut i.pulls {
                pull.repo = ProjectId::new("<b>repo</b>");
                pull.url = Some("JaVaScRiPt:alert(1)".into());
            }
        }
        for w in &mut p.waiting {
            if let Waiting::Decision { question, url, .. } = w {
                *question = "<script>alert(1)</script>".into();
                *url = Some("data:text/html,<script>alert(1)</script>".into());
            }
        }
        p.issues_url = Some("javascript:alert(1)".into());
    }
    let page = web::page(Some(&view));
    assert!(!page.contains("<script>alert"), "{page}");
    assert!(!page.contains("\" onmouseover"), "{page}");
    assert!(!page.contains("<img"), "{page}");
    assert!(!page.contains("<b>"), "{page}");
    let lower = page.to_lowercase();
    assert!(!lower.contains("href=\"javascript:"), "{page}");
    assert!(!lower.contains("href=\"data:"), "{page}");
    assert_eq!(page.matches("<script").count(), 1);
    assert!(page.contains("<script src=\"/page.js\" defer></script>"));
}

/// A folder of its own for one test, under the build's temporary folder.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("web")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

/// Runs `temet-work web-token` with `args`, its configuration under `config`.
fn web_token(config: &std::path::Path, args: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .arg("web-token")
        .args(args)
        .env("XDG_CONFIG_HOME", config)
        .env("TEMET_WORK_SANDBOX", "1")
        .output()
        .expect("runs")
}

fn web_token_makes_a_file_only_its_user_reads_and_replaces_it_only_when_asked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("web-token");
    let file = dir.join("temet-work").join("web-token");
    let made = web_token(&dir, &[]);
    assert!(made.status.success(), "{made:?}");
    let printed = String::from_utf8_lossy(&made.stdout);
    assert_eq!(
        printed.trim(),
        file.display().to_string(),
        "the path, not the token"
    );
    let mode = std::fs::metadata(&file).expect("made").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let token = std::fs::read_to_string(&file).expect("read");
    assert_eq!(token.trim().len(), 64);
    assert!(!printed.contains(token.trim()));
    let again = web_token(&dir, &[]);
    assert_eq!(again.status.code(), Some(1), "{again:?}");
    assert!(String::from_utf8_lossy(&again.stderr).contains("--new"));
    assert_eq!(std::fs::read_to_string(&file).expect("read"), token, "kept");
    let new = web_token(&dir, &["--new"]);
    assert!(new.status.success(), "{new:?}");
    assert_ne!(
        std::fs::read_to_string(&file).expect("read"),
        token,
        "replaced"
    );
    assert_eq!(web::read_token(&file).map(|t| t.len()), Ok(64));
}

/// Starts `temet-workd` on `config`, with its configuration folder `dir`, a
/// socket and a log of its own there, on the database at `url`.
fn daemon(url: &str, dir: &std::path::Path, config: &str) -> std::process::Child {
    let file = dir.join("config.toml");
    std::fs::write(&file, with_database::with_store(config)).expect("a config");
    std::process::Command::new(env!("CARGO_BIN_EXE_temet-workd"))
        .env(with_database::VAR, url)
        .arg("--config")
        .arg(&file)
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .env("XDG_CONFIG_HOME", dir)
        .env("TEMET_WORK_SOCKET", dir.join("daemon.sock"))
        .env("TEMET_WORK_SANDBOX", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("starts")
}

/// What `temet-workd` on `config` says as it refuses to start. It refuses
/// before it reaches its database, so the address names none that exists.
fn refused(dir: &std::path::Path, config: &str) -> String {
    let out = daemon("postgres://temet@db.invalid/none", dir, config)
        .wait_with_output()
        .expect("ends");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn the_daemon_does_not_start_the_page_without_its_own_token_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("no-token");
    let config = "web = \"127.0.0.1:0\"\n";
    let missing = refused(&dir, config);
    assert!(
        missing.contains("web-token") && missing.contains("temet-work web-token makes it"),
        "{missing}"
    );
    assert_eq!(missing.lines().count(), 1, "{missing}");
    let file = dir.join("temet-work").join("web-token");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("a folder");
    std::fs::write(&file, format!("{TOKEN}\n")).expect("a token");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).expect("mode");
    let shared = refused(&dir, config);
    assert!(shared.contains("can be read by others"), "{shared}");
    assert_eq!(shared.lines().count(), 1, "{shared}");
}

/// The TCP ports `pid` listens on, read from `/proc`.
#[cfg(target_os = "linux")]
fn listening(pid: u32) -> Vec<String> {
    let inodes: BTreeSet<String> = std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("its descriptors")
        .flatten()
        .filter_map(|e| std::fs::read_link(e.path()).ok())
        .filter_map(|l| {
            let l = l.to_string_lossy().into_owned();
            l.strip_prefix("socket:[")?
                .strip_suffix(']')
                .map(String::from)
        })
        .collect();
    ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .flat_map(|t| t.lines().skip(1).map(String::from).collect::<Vec<_>>())
        .filter_map(|line| {
            let cols: Vec<&str> = line.split_whitespace().collect();
            (cols.get(3) == Some(&"0A") && cols.get(9).is_some_and(|i| inodes.contains(*i)))
                .then(|| cols[1].to_string())
        })
        .collect()
}

/// Waits until the daemon at `dir` answers on its socket.
#[cfg(target_os = "linux")]
fn answering(dir: &std::path::Path, child: &mut std::process::Child) {
    let began = Instant::now();
    while !dir.join("daemon.sock").exists() {
        if let Ok(Some(status)) = child.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            panic!("the daemon ended: {status}: {err}");
        }
        assert!(began.elapsed() < Duration::from_secs(10), "no socket");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_daemon_without_web_or_listen_opens_no_port_and_one_with_both_serves_the_page_answers_status_with_its_database_over_tcp_and_the_page_refuses_the_tcp_token()
 {
    let db = Database::new();
    let quiet_dir = folder("ports");
    let mut quiet = daemon(db.url(), &quiet_dir, "daemon_host = \"quirm\"\n");
    answering(&quiet_dir, &mut quiet);
    let none = listening(quiet.id());
    let _ = quiet.kill();
    let _ = quiet.wait();
    assert_eq!(
        none,
        Vec::<String>::new(),
        "no TCP port without web or listen"
    );

    let dir = folder("ports-web");
    let file = dir.join("temet-work").join("web-token");
    let made = web_token(&dir, &[]);
    assert!(made.status.success(), "{made:?}");
    let token = web::read_token(&file).expect("a token");
    let tcp_file = dir.join("temet-work").join("token");
    temet_work::token::make(&tcp_file, false).expect("a TCP token");
    let tcp_token = temet_work::token::read(&tcp_file).expect("the TCP token");
    let free = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let other = TcpListener::bind("127.0.0.1:0").expect("another free port");
    let at = free.local_addr().expect("address");
    let listen = other.local_addr().expect("address");
    drop((free, other));
    let mut serving = daemon(
        db.url(),
        &dir,
        &format!("daemon_host = \"pseudopolis\"\nweb = \"{at}\"\nlisten = \"{listen}\"\n"),
    );
    answering(&dir, &mut serving);
    let ports = listening(serving.id());
    let page = get(at, "/view.json", Some(&token));
    let refused = get(at, "/view.json", Some(&tcp_token));
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .arg("status")
        .env("TEMET_WORK_DAEMON", format!("tcp://{listen}"))
        .env("XDG_CONFIG_HOME", &dir)
        .env_remove(temet_work::token::TOKEN_VAR)
        .env_remove("TEMET_WORK_AGENT")
        .env_remove(temet_work_core::launch::SECRET_VAR)
        .output()
        .expect("it runs");
    let _ = serving.kill();
    let _ = serving.wait();
    assert_eq!(
        ports.len(),
        2,
        "the page's port and the TCP transport's: {ports:?}"
    );
    assert_eq!(page.status, 200, "{}", page.head);
    assert_eq!(
        refused.status, 401,
        "the TCP transport's token is not the page's"
    );
    assert_eq!(status.status.code(), Some(0), "{status:?}");
    let text = String::from_utf8_lossy(&status.stdout);
    assert!(text.contains("Database\n  database round trip: "), "{text}");
    assert!(text.contains("  statements "), "{text}");
}

#[test]
fn the_health_route_answers_a_monitor_without_a_token() {
    assert_eq!(
        web::Serving::new(token_file("health-limit")).health_within,
        Duration::from_secs(2)
    );
    let r = start_with(web::Serving {
        health_within: Duration::from_millis(100),
        ..web::Serving::new(token_file("page-health"))
    });
    assert_eq!(r.store.pings(), 0, "the page pings nothing while idle");
    let ok = get(r.at, "/health", None);
    assert_eq!((ok.status, ok.body.as_str()), (200, r#"{"store":"ok"}"#));
    assert_eq!(ok.header("Content-Type"), Some("application/json"));
    assert_eq!(ok.header("Cache-Control"), Some("no-store"));
    assert_eq!(r.store.pings(), 1);
    assert_eq!(get(r.at, "/health?x=1", None).status, 404);
    let post = send(r.at, "POST /health HTTP/1.1\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(post.status, 405);
    assert_eq!(get(r.at, "/view.json", None).status, 401);
    assert_eq!(r.store.pings(), 1, "only a GET of /health pings");

    r.store.hang();
    let down = get(r.at, "/health", None);
    assert_eq!(
        (down.status, down.body.as_str()),
        (503, r#"{"store":"no answer"}"#)
    );
    assert_eq!(r.store.pings(), 2);
    let again = get(r.at, "/health", None);
    assert_eq!(again.status, 503);
    assert_eq!(r.store.pings(), 2, "no new ping while one has not ended");
    assert_eq!(get(r.at, "/view.json", None).status, 401);
    assert_eq!(get(r.at, "/view.json", Some(TOKEN)).status, 200);

    r.store.unhang();
    let began = Instant::now();
    while get(r.at, "/health", None).status != 200 {
        assert!(began.elapsed() < Duration::from_secs(5), "never recovered");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_page_serves_only_with_its_own_token() {
    std::thread::scope(|lanes| {
        lanes.spawn(|| each::cases!(the_page_checks_the_token_and_runs_no_command));
        lanes.spawn(|| {
            each::cases!(a_token_made_anew_refuses_the_old_one_at_once_and_ends_its_streams);
        });
        lanes.spawn(|| {
            each::cases!(
                web_token_makes_a_file_only_its_user_reads_and_replaces_it_only_when_asked
            );
        });
        lanes.spawn(|| {
            each::cases!(the_daemon_does_not_start_the_page_without_its_own_token_file);
        });
    });
}

/// The case that counts keepalives in a short time runs alone, and the others side by side.
#[test]
fn the_pages_stream_follows_the_view() {
    each::cases!(a_view_that_changes_but_leaves_the_body_the_same_does_not_hold_back_the_keepalive);
    std::thread::scope(|lanes| {
        lanes.spawn(|| {
            each::cases!(a_follower_that_left_frees_its_place_at_the_next_keepalive);
        });
        lanes.spawn(|| {
            each::cases!(a_client_that_sends_its_head_a_byte_at_a_time_is_cut_off_at_the_deadline);
        });
        lanes.spawn(|| each::cases!(an_issue_done_15_days_ago_leaves_an_idle_page));
        lanes.spawn(|| {
            each::cases!(
                the_stream_sends_the_page_again_when_an_issue_moves_and_not_when_nothing_changed
            );
        });
    });
}

#[test]
fn the_page_shows_only_the_public_view() {
    each::cases!(
        neither_a_private_field_nor_a_folders_path_reaches_the_json_or_the_page,
        the_page_made_from_a_recorded_view_shows_each_issues_stage_and_pull_requests,
        each_issues_row_shows_its_stage_word_its_pull_requests_states_and_when_it_changed,
        the_pages_text_holds_only_the_projections_fields,
        nothing_the_filers_wrote_can_run_script_in_the_page,
    );
}
