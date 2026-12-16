//! An hour in which nothing changes on GitHub costs only conditional checks against
//! a fake of its REST API, and nothing with the webhook channel connected, where each
//! delivery wakes only the read it names.

#![cfg(all(feature = "tracker-github", feature = "codehost-github"))]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use codehost::CodeHosts;
use temet_work_core::host::{carry_out_here, due_here};
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::{Channel, Stage};
use temet_work_core::settings::{Scope, Value};
use temet_work_core::{Command, Effect, Event, Part, Wake, World};
use tracker::Trackers;

mod each;

#[test]
fn an_hour_with_nothing_changed_costs_only_conditional_checks_and_each_delivery_wakes_only_the_read_it_names()
 {
    std::thread::scope(|lanes| {
        lanes.spawn(|| {
            each::cases!(
                an_hour_with_nothing_changed_makes_no_full_read_after_the_first,
                a_ci_ask_is_answered_from_the_checks_the_review_read_holds,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                with_the_channel_connected_an_hour_with_nothing_changed_makes_no_request,
                an_issues_delivery_makes_one_conditional_sync_of_its_repository,
                a_check_run_delivery_makes_one_read_of_its_pull_request,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                a_merge_waiting_on_main_with_the_channel_connected_reads_it_again_only_when_a_delivery_says,
                a_delivery_with_a_bad_signature_reads_nothing,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                a_push_to_the_default_branch_reads_the_pull_request_at_once_and_again_ci_every_later,
                a_drop_brings_the_timed_checks_back_and_a_reconnect_makes_one_sync,
                a_channel_that_keeps_dropping_reads_at_most_once_each_ci_every_and_sync_every,
            );
        });
    });
}

const REPO: &str = "/repos/ankh-morpork/watch";

/// One request the fake was sent: when on the test's clock, its path, whether
/// it carried an ETag to compare, and the status it was answered with.
#[derive(Clone, Debug)]
struct Seen {
    at_ms: u64,
    path: String,
    conditional: bool,
    status: u16,
}

/// What the fake answers at `path`: ankh-morpork/watch with issue 12, in review
/// with pull request 57, whose one check has passed, and issue 13, which
/// GitHub links as blocked by issue 3, closed and so not listed.
fn answer(path: &str) -> Option<String> {
    let issues = serde_json::json!([
        { "number": 12, "title": "The night watch keeps the rota", "body": "",
          "state": "open", "milestone": { "title": "Hogswatch" } },
        { "number": 13, "title": "The day watch reads it", "body": "",
          "state": "open", "milestone": null,
          "issue_dependencies_summary": { "blocked_by": 1, "total_blocked_by": 1 } },
        { "number": 57, "title": "Keep the rota", "state": "open", "pull_request": {} },
    ]);
    let body = match path.strip_prefix(REPO)? {
        "/issues?state=open&per_page=100" => issues,
        "/milestones?state=open&per_page=100" => serde_json::json!([
            { "title": "Hogswatch", "open_issues": 1, "due_on": "2026-12-31T08:00:00Z" },
        ]),
        "/issues/13/dependencies/blocked_by?per_page=100" => serde_json::json!([
            { "number": 3, "repository_url": "https://api.github.com/repos/ankh-morpork/watch" },
        ]),
        "/issues/3" => serde_json::json!({ "number": 3, "state": "closed" }),
        "/pulls/57" => serde_json::json!({
            "number": 57, "state": "open", "merged": false, "draft": false,
            "mergeable_state": "clean",
            "head": { "sha": "c0ffee", "ref": "watch-12-night-rota" },
        }),
        "/commits/c0ffee/check-runs?per_page=100" => serde_json::json!({
            "total_count": 1,
            "check_runs": [{ "name": "rust", "status": "completed", "conclusion": "success" }],
        }),
        "/commits/c0ffee/status?per_page=100" => {
            serde_json::json!({ "state": "pending", "statuses": [] })
        }
        _ => return None,
    };
    Some(body.to_string())
}

/// What the fake answers at a path in place of [`answer`], by the path under
/// the repository.
type Overrides = Arc<Mutex<BTreeMap<String, String>>>;

/// The fake on a local socket: every answer has an ETag made from its body,
/// and a read that carries the same one gets 304 and no body, as GitHub does.
fn fake(now: Arc<AtomicU64>, seen: Arc<Mutex<Vec<Seen>>>) -> String {
    fake_with(now, seen, Overrides::default())
}

/// [`fake`], answering from `overrides` first.
fn fake_with(now: Arc<AtomicU64>, seen: Arc<Mutex<Vec<Seen>>>, overrides: Overrides) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_nodelay(true);
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_string();
            let mut etag = None;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.trim().eq_ignore_ascii_case("if-none-match")
                {
                    etag = Some(value.trim().to_string());
                }
            }
            let overridden = path
                .strip_prefix(REPO)
                .and_then(|p| overrides.lock().expect("overrides").get(p).cloned());
            let (mut status, mut body) = match overridden.or_else(|| answer(&path)) {
                Some(body) => (200, body),
                None => (404, r#"{"message":"Not Found"}"#.to_string()),
            };
            let tag = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                body.hash(&mut h);
                format!("\"{:x}\"", h.finish())
            };
            if status == 200 && etag.as_deref() == Some(tag.as_str()) {
                status = 304;
                body.clear();
            }
            seen.lock().expect("seen").push(Seen {
                at_ms: now.load(Ordering::SeqCst),
                path: path.strip_prefix(REPO).unwrap_or(&path).to_string(),
                conditional: etag.is_some(),
                status,
            });
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
                 etag: {tag}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    base
}

fn api(base: &str) -> github::Api {
    github::Api::new(base, None).expect("api")
}

/// Asks `part` what is due at `now_ms`, runs its work here, and applies what
/// it reports.
fn due(part: &mut dyn Part, w: &mut World, now_ms: u64) {
    let reported = due_here(part, w, now_ms);
    assert_eq!(reported.problem, None, "at {now_ms} ms");
    for event in reported.events {
        if now_ms > 0 {
            assert!(
                !matches!(
                    event,
                    Event::RepositoryChanged { .. } | Event::RepositoryObserved { .. }
                ),
                "extra feed write at {now_ms}: {event:?}"
            );
        }
        w.apply(&event);
    }
}

fn an_hour_with_nothing_changed_makes_no_full_read_after_the_first() {
    let (now, seen) = (Arc::new(AtomicU64::new(0)), Arc::default());
    let base = fake(Arc::clone(&now), Arc::clone(&seen));
    let mut trackers = Trackers::default();
    trackers.add_async(Arc::new(github::tracker::GitHub::with(api(&base))));
    let mut code_hosts = CodeHosts::default();
    code_hosts.add_async(Arc::new(github::codehost::GitHub::with(api(&base))));
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("watch"),
        tracker: "github".into(),
        name: "ankh-morpork/watch".into(),
        code_host: Some("github".into()),
        repo: Some("ankh-morpork/watch".into()),
    });
    let twelve = IssueId::new("watch", "12");
    for second in (0..=3600).step_by(5) {
        let at = second * 1000;
        now.store(at, Ordering::SeqCst);
        due(&mut trackers, &mut w, at);
        if second == 0 {
            let i = w.issues.get_mut(&twelve).expect("synced");
            i.stage = Stage::InReview { round: 1 };
            i.pulls.insert(ProjectId::new("watch"), "57".into());
        }
        due(&mut code_hosts, &mut w, at);
    }
    let three = &w.issues[&IssueId::new("watch", "3")];
    assert_eq!(three.stage, Stage::Done, "the dependency read as closed");
    assert_eq!(w.issues[&twelve].checks_ok, Some(true), "CI reported");
    let seen = seen.lock().expect("seen").clone();
    let first: Vec<(&str, bool, u16)> = seen
        .iter()
        .filter(|s| s.at_ms == 0)
        .map(|s| (s.path.as_str(), s.conditional, s.status))
        .collect();
    assert_eq!(
        first,
        [
            ("/issues?state=open&per_page=100", false, 200),
            (
                "/issues/13/dependencies/blocked_by?per_page=100",
                false,
                200
            ),
            ("/milestones?state=open&per_page=100", false, 200),
            ("/issues/3", false, 200),
            ("/pulls/57", false, 200),
            ("/commits/c0ffee/check-runs?per_page=100", false, 200),
            ("/commits/c0ffee/status?per_page=100", false, 200),
        ],
        "the first round reads everything once"
    );
    let full: Vec<&Seen> = seen
        .iter()
        .filter(|s| s.at_ms > 0 && (!s.conditional || s.status != 304))
        .collect();
    assert!(full.is_empty(), "full reads after the first: {full:?}");
    let count = |path: &str| seen.iter().filter(|s| s.path == path).count();
    assert_eq!(
        count("/issues?state=open&per_page=100"),
        61,
        "once a minute"
    );
    assert_eq!(count("/milestones?state=open&per_page=100"), 61);
    assert_eq!(
        count("/issues/13/dependencies/blocked_by?per_page=100"),
        61,
        "with each sync, for the one issue whose summary counts a link"
    );
    assert_eq!(
        count("/issues/3"),
        1,
        "a dependency is read until it is closed"
    );
    assert_eq!(count("/pulls/57"), 121, "every 30 s");
    assert_eq!(
        count("/commits/c0ffee/check-runs?per_page=100"),
        1,
        "CI is read only until it is reported"
    );
    assert_eq!(seen.len(), 61 * 3 + 1 + 121 + 2);
}

/// What the test tells the fake channel.
enum Say {
    /// Send one event with this data.
    Data(String),
    /// Close the connection, and answer 503 to the next until `Open`.
    Drop,
    /// Take connections again.
    Open,
    /// Close the connection, and close each one after it at once, after its
    /// `ready` event.
    Flap,
}

/// A fake smee channel on a local socket: it streams what the test says as
/// server-sent events, one connection at a time; with how many connections
/// it took.
fn channel() -> (String, mpsc::Sender<Say>, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!(
        "http://{}/a-channel",
        listener.local_addr().expect("address")
    );
    let (tx, rx) = mpsc::channel::<Say>();
    let taken = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&taken);
    std::thread::spawn(move || {
        let (mut open, mut flap) = (true, false);
        for stream in listener.incoming().flatten() {
            let _ = stream.set_nodelay(true);
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
            }
            while let Ok(say) = rx.try_recv() {
                match say {
                    Say::Drop => open = false,
                    Say::Open => open = true,
                    Say::Flap => flap = true,
                    Say::Data(_) => {}
                }
            }
            count.fetch_add(1, Ordering::SeqCst);
            let mut stream = stream;
            if !open {
                let _ = write!(
                    stream,
                    "HTTP/1.1 503 X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                );
                continue;
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n\
                 id: 0\nevent: ready\ndata: {{}}\n\n"
            );
            let _ = stream.flush();
            if !flap {
                while let Ok(say) = rx.recv() {
                    match say {
                        Say::Data(data) => {
                            let _ = write!(stream, "event: ping\ndata: {{}}\n\ndata: {data}\n\n");
                            let _ = stream.flush();
                        }
                        Say::Drop => {
                            open = false;
                            break;
                        }
                        Say::Open => open = true,
                        Say::Flap => {
                            flap = true;
                            break;
                        }
                    }
                }
            }
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    });
    (url, tx, taken)
}

const SECRET: &str = "the-patrician-knows";

/// One delivery as smee carries it, signed with `secret`.
fn delivery(event: &str, body: &serde_json::Value, secret: &str) -> String {
    let body = body.to_string();
    let signature = github::channel::sign(secret.as_bytes(), body.as_bytes());
    format!(
        r#"{{"x-github-event":"{event}","x-github-delivery":"d-1","x-hub-signature-256":"{signature}","body":{body},"query":{{}},"timestamp":1}}"#
    )
}

fn repository() -> serde_json::Value {
    serde_json::json!({ "full_name": "ankh-morpork/watch", "default_branch": "main" })
}

/// The tracker and code-host parts on GitHub's services, against the fake API,
/// following the fake channel with ankh-morpork/watch's secret set, on a world
/// where issue 12 is in review with pull request 57; connected at 0 ms.
struct Rig {
    changes: Vec<temet_work_core::repository_change::Change>,
    now: Arc<AtomicU64>,
    seen: Arc<Mutex<Vec<Seen>>>,
    overrides: Overrides,
    /// How many connections the channel took.
    taken: Arc<AtomicUsize>,
    trackers: Trackers,
    code_hosts: CodeHosts,
    w: World,
    wakes: mpsc::Receiver<()>,
    say: mpsc::Sender<Say>,
}

impl Rig {
    fn new() -> Self {
        let (now, seen) = (Arc::new(AtomicU64::new(0)), Arc::default());
        let overrides = Overrides::default();
        let base = fake_with(Arc::clone(&now), Arc::clone(&seen), Arc::clone(&overrides));
        let (url, say, taken) = channel();
        static RIGS: AtomicUsize = AtomicUsize::new(0);
        let secrets = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "quiet-hour-{}-{}",
            std::process::id(),
            RIGS.fetch_add(1, Ordering::SeqCst)
        ));
        let file = secrets.join("ankh-morpork/watch");
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(&file, format!("{SECRET}\n")).expect("secret");
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("0600");
        }
        let github = github::GitHub::with(
            api(&base),
            Some(
                github::Channels::new(Some(secrets.clone()))
                    .waits(Duration::from_millis(1), Duration::from_millis(4)),
            ),
        );
        let (tx, wakes) = mpsc::channel();
        let wake = move || {
            let tx = Mutex::new(tx.clone());
            Wake::new(move || {
                let _ = tx.lock().expect("wake").send(());
            })
        };
        let mut trackers = Trackers::default();
        trackers.wake_with(wake());
        trackers.add_async(Arc::new(github.tracker()));
        let mut code_hosts = CodeHosts::default();
        code_hosts.wake_with(wake());
        code_hosts.add_async(Arc::new(github.codehost()));
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "github".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("github".into()),
            repo: Some("ankh-morpork/watch".into()),
        });
        w.apply(&Event::SettingSet {
            scope: Scope::Project(ProjectId::new("watch")),
            role: None,
            key: "webhook_channel".into(),
            value: Value::Text(url),
            by: "person".into(),
        });
        w.apply(&Event::PersonalSchedulesSet { definitions: temet_work_core::schedule::personal(
            &"[[schedule]]\nproject='watch'\nname='bells'\non='push'\nbranch='main'\ndebounce='1s'\nrun='ring'".parse().unwrap()
        ).unwrap() });
        let mut rig = Self {
            changes: Vec::new(),
            now,
            seen,
            overrides,
            taken,
            trackers,
            code_hosts,
            w,
            wakes,
            say,
        };
        rig.due(0);
        let i = rig
            .w
            .issues
            .get_mut(&IssueId::new("watch", "12"))
            .expect("synced");
        i.stage = Stage::InReview { round: 1 };
        i.pulls.insert(ProjectId::new("watch"), "57".into());
        rig.due(0);
        rig.until(0, |r| r.connected() == Some(Channel::Connected));
        assert_eq!(
            rig.w.issues[&IssueId::new("watch", "12")].checks_ok,
            Some(true)
        );
        rig
    }

    /// Both parts at `at` ms, with what they report applied.
    fn due(&mut self, at: u64) {
        self.now.store(at, Ordering::SeqCst);
        let mut apply = |world: &mut World, events: Vec<Event>| {
            for event in events {
                if let Event::RepositoryChanged { change } = &event {
                    self.changes.push((**change).clone());
                    let mut host = temet_work_core::Host::new(std::mem::take(world), Vec::new());
                    host.handle(at, event).unwrap();
                    *world = host.world().clone();
                } else {
                    world.apply(&event);
                }
            }
        };
        for part in [&mut self.trackers as &mut dyn Part, &mut self.code_hosts] {
            let due = part.due(&self.w, at);
            apply(&mut self.w, due.events);
            for mut work in due.work {
                loop {
                    match part.settled(work.wait(), &self.w, at) {
                        temet_work_core::Outcome::Done { events, .. } => {
                            apply(&mut self.w, events);
                            break;
                        }
                        temet_work_core::Outcome::Later { events, work: next } => {
                            apply(&mut self.w, events);
                            work = next;
                        }
                        other => panic!("unexpected settlement at {at}: {other:?}"),
                    }
                }
            }
        }
    }

    /// Both parts at `at` ms after each wake, until `done` holds.
    fn until(&mut self, at: u64, done: impl Fn(&Self) -> bool) {
        while !done(self) {
            self.wakes
                .recv_timeout(Duration::from_secs(5))
                .expect("a wake from the channel");
            self.due(at);
        }
    }

    fn connected(&self) -> Option<Channel> {
        self.w.channels.get(&ProjectId::new("watch")).copied()
    }

    /// The requests after `at` ms, as (path, conditional, status).
    fn since(&self, at: u64) -> Vec<(String, bool, u16)> {
        self.seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|s| s.at_ms > at)
            .map(|s| (s.path.clone(), s.conditional, s.status))
            .collect()
    }

    /// Sends `data`, and calls both parts at `at` ms after each wake until
    /// `done` holds.
    fn send(&mut self, at: u64, data: String, done: impl Fn(&Self) -> bool) {
        self.say.send(Say::Data(data)).expect("say");
        self.until(at, done);
    }
}

fn with_the_channel_connected_an_hour_with_nothing_changed_makes_no_request() {
    let mut rig = Rig::new();
    let id = IssueId::new("watch", "13");
    rig.w.issues.get_mut(&id).unwrap().stage = Stage::Refining;
    rig.w.apply(&Event::PlanWritten {
        issue: id.clone(),
        plan: temet_work_core::model::Plan {
            functions: vec!["light_lamp".into()],
            ..Default::default()
        },
    });
    rig.w.apply(&Event::PlanCompared {
        issue: id,
        revision: 1,
    });
    assert!(rig.w.plans.dirty.is_empty());
    let baseline = rig.w.repository_feeds.clone();
    let queues = rig.w.schedule_queues.clone();
    assert!(
        queues[&ProjectId::new("watch")].entries["bells"]
            .since
            .is_some()
    );
    for second in (5..=3600).step_by(5) {
        rig.due(second * 1000);
    }
    assert_eq!(rig.w.repository_feeds, baseline, "no feed writes");
    assert_eq!(rig.w.schedule_queues, queues, "no schedule writes");
    assert_eq!(rig.w.schedule_due_ms(), None);
    assert!(rig.w.schedule_runs.is_empty() && rig.w.requests.is_empty());
    assert_eq!(rig.since(0), [], "no request after the first round");
    assert!(rig.changes.is_empty(), "an initial snapshot is silent");
}

fn an_issues_delivery_makes_one_conditional_sync_of_its_repository() {
    let mut rig = Rig::new();
    let path = "/issues?state=open&per_page=100";
    let mut issues: serde_json::Value =
        serde_json::from_str(&answer(&format!("{REPO}{path}")).unwrap()).unwrap();
    issues[0]["labels"] = serde_json::json!([{"name":"night"}]);
    rig.overrides
        .lock()
        .expect("overrides")
        .insert(path.into(), issues.to_string());
    let body = serde_json::json!({ "action": "labeled", "label": {"name": "night"}, "issue": { "number": 12 }, "repository": repository() });
    rig.send(1_000, delivery("issues", &body, SECRET), |r| {
        r.since(0).len() >= 3
    });
    rig.due(2_000);
    assert_eq!(rig.changes.len(), 1);
    assert_eq!(rig.changes[0].id, "d-1");
    assert!(
        matches!(&rig.changes[0].detail,temet_work_core::repository_change::Detail::Labelled { number, label, .. } if number == "12" && label == "night")
    );
    assert_eq!(
        rig.since(0),
        [
            (path.into(), true, 200),
            (
                "/issues/13/dependencies/blocked_by?per_page=100".into(),
                true,
                304
            ),
            ("/milestones?state=open&per_page=100".into(), true, 304),
        ]
    );
}

fn a_check_run_delivery_makes_one_read_of_its_pull_request() {
    let mut rig = Rig::new();
    let body = serde_json::json!({
        "action": "completed",
        "check_run": { "pull_requests": [{ "number": 57 }] },
        "repository": repository(),
    });
    rig.send(1_000, delivery("check_run", &body, SECRET), |r| {
        !r.since(0).is_empty()
    });
    rig.due(2_000);
    assert_eq!(rig.since(0), [("/pulls/57".into(), true, 304)]);
}

fn a_delivery_with_a_bad_signature_reads_nothing() {
    let mut rig = Rig::new();
    let body = serde_json::json!({ "action": "closed", "issue": { "number": 12 }, "repository": repository() });
    rig.send(1_000, delivery("issues", &body, "not-the-secret"), |r| {
        r.trackers.problem().is_some() && r.code_hosts.problem().is_some()
    });
    rig.due(2_000);
    assert_eq!(rig.since(0), [], "no read");
    assert!(rig.changes.is_empty(), "no change from a refused delivery");
    let problem = rig.trackers.problem().expect("a problem");
    assert!(
        problem.contains("watch: a delivery on its channel was refused")
            && problem.contains("does not match the secret"),
        "{problem}"
    );
}

fn a_drop_brings_the_timed_checks_back_and_a_reconnect_makes_one_sync() {
    let mut rig = Rig::new();
    rig.say.send(Say::Drop).expect("say");
    rig.until(1_000, |r| r.connected() == Some(Channel::Lost));
    assert_eq!(rig.since(0), [], "the drop itself reads nothing");
    for second in 2..=60 {
        rig.due(second * 1000);
    }
    let paths = |r: &Rig, at| -> Vec<String> { r.since(at).into_iter().map(|s| s.0).collect() };
    assert_eq!(
        paths(&rig, 0),
        [
            "/pulls/57",
            "/issues?state=open&per_page=100",
            "/issues/13/dependencies/blocked_by?per_page=100",
            "/milestones?state=open&per_page=100",
            "/pulls/57",
        ],
        "the pull request every 30 s and the sync every minute"
    );
    rig.say.send(Say::Open).expect("say");
    rig.until(61_000, |r| {
        r.connected() == Some(Channel::Connected) && r.since(60_000).len() >= 4
    });
    rig.due(61_000);
    let mut again = paths(&rig, 60_000);
    again.sort();
    assert_eq!(
        again,
        [
            "/issues/13/dependencies/blocked_by?per_page=100",
            "/issues?state=open&per_page=100",
            "/milestones?state=open&per_page=100",
            "/pulls/57",
        ],
        "one sync, and one read of the pull request, for what was missed"
    );
    for second in 62..=600 {
        rig.due(second * 1000);
    }
    assert_eq!(paths(&rig, 61_000), Vec::<String>::new(), "quiet again");
}

fn a_push_to_the_default_branch_reads_the_pull_request_at_once_and_again_ci_every_later() {
    let mut rig = Rig::new();
    let before = "a".repeat(40);
    let after = "b".repeat(40);
    let path = format!("/compare/{before}...{after}?per_page=100");
    rig.overrides.lock().expect("overrides").insert(
        path.clone(),
        serde_json::json!({"total_commits":1,"commits":[{"sha":after}]}).to_string(),
    );
    let body = serde_json::json!({ "ref": "refs/heads/main", "repository": repository(), "before":before,"after":after });
    rig.send(1_000, delivery("push", &body, SECRET), |r| {
        !r.changes.is_empty() && r.since(0).len() >= 2
    });
    assert_eq!(rig.changes.len(), 1);
    assert_eq!(rig.changes[0].id, "d-1");
    let queued = rig.w.schedule_queues[&ProjectId::new("watch")].entries["bells"]
        .waiting
        .as_ref()
        .unwrap();
    assert_eq!(
        queued.causes,
        [temet_work_core::schedule::Cause::Signal("d-1".into())]
    );
    assert!(
        matches!(&rig.changes[0].detail,temet_work_core::repository_change::Detail::Push(push) if push.branch == "main" && push.before == before && push.after == after && push.complete && push.commits == std::slice::from_ref(&after))
    );
    let mut requests = rig.since(0);
    requests.sort();
    assert_eq!(
        requests,
        [(path, false, 200), ("/pulls/57".into(), true, 304)],
        "at once"
    );
    for second in 2..=30 {
        rig.due(second * 1000);
    }
    assert_eq!(rig.since(1_000), [], "nothing until ci_every later");
    rig.due(31_000);
    assert_eq!(rig.since(1_000), [("/pulls/57".into(), true, 304)]);
    for second in 32..=600 {
        rig.due(second * 1000);
    }
    assert_eq!(rig.since(31_000), [], "quiet again");
    rig.send(601_000, delivery("push", &body, SECRET), |r| {
        !r.since(600_000).is_empty()
    });
    assert_eq!(rig.changes.len(), 1);
    assert_eq!(rig.since(600_000), [("/pulls/57".into(), true, 304)]);
    let next = "c".repeat(40);
    let moved = serde_json::json!({"ref":"refs/heads/main", "repository":repository(), "before":after,"after":next});
    rig.send(
        602_000,
        delivery("push", &moved, SECRET).replace("d-1", "d-2"),
        |r| r.changes.len() == 2,
    );
    assert!(
        matches!(&rig.changes[1].detail, temet_work_core::repository_change::Detail::Push(p)
        if !p.complete && p.before == after && p.after == next && p.commits.is_empty())
    );
    assert!(
        rig.code_hosts
            .problem()
            .is_some_and(|p| p.contains("could not read the pushed commits"))
    );
    let compares: Vec<_> = rig
        .since(601_000)
        .into_iter()
        .filter(|(path, ..)| path.starts_with("/compare/"))
        .collect();
    assert_eq!(
        compares,
        [(
            format!("/compare/{after}...{next}?per_page=100"),
            false,
            404
        )]
    );
}

fn a_ci_ask_is_answered_from_the_checks_the_review_read_holds() {
    let mut rig = Rig::new();
    rig.due(1_000);
    let twelve = IssueId::new("watch", "12");
    let ask = |rig: &mut Rig| {
        let command = Command::Ci {
            json: false,
            issue: twelve.clone(),
        };
        rig.code_hosts
            .read(&rig.w, &command)
            .expect("the code host answers ci")
            .expect("an answer")
            .wait()
            .expect("the checks")
    };
    let text = ask(&mut rig);
    assert!(text.contains("rust"), "{text}");
    assert_eq!(
        rig.since(0),
        [],
        "no request: the review read holds the checks"
    );
    let body = serde_json::json!({
        "action": "rerequested",
        "check_run": { "pull_requests": [{ "number": 57 }] },
        "repository": repository(),
    });
    rig.send(2_000, delivery("check_run", &body, SECRET), |r| {
        !r.since(0).is_empty()
    });
    assert_eq!(rig.since(0), [("/pulls/57".into(), true, 304)]);
    assert!(ask(&mut rig).contains("rust"));
    assert_eq!(
        rig.since(0),
        [
            ("/pulls/57".into(), true, 304),
            ("/pulls/57".into(), true, 304),
            ("/commits/c0ffee/check-runs?per_page=100".into(), true, 304),
            ("/commits/c0ffee/status?per_page=100".into(), true, 304),
        ]
    );
}

fn a_merge_waiting_on_main_with_the_channel_connected_reads_it_again_only_when_a_delivery_says() {
    let mut rig = Rig::new();
    let twelve = IssueId::new("watch", "12");
    {
        let mut overrides = rig.overrides.lock().expect("overrides");
        overrides.insert(
            "/pulls/57".into(),
            serde_json::json!({
                "number": 57, "state": "closed", "merged": true, "draft": false,
                "merge_commit_sha": "m3rg3",
                "head": { "sha": "c0ffee", "ref": "watch-12-night-rota" },
            })
            .to_string(),
        );
        overrides.insert(
            "/actions/runs?head_sha=m3rg3&per_page=100".into(),
            serde_json::json!({
                "workflow_runs": [{ "name": "rust", "status": "in_progress", "conclusion": null }],
            })
            .to_string(),
        );
    }
    rig.w.apply(&Event::ProjectAdded {
        project: ProjectId::new("clacks"),
        tracker: String::new(),
        name: "ankh-morpork/clacks".into(),
        code_host: Some("github".into()),
        repo: Some("ankh-morpork/clacks".into()),
    });
    rig.w.apply(&Event::AreaDefined {
        area: ProjectId::new("city"),
        name: "City".into(),
        projects: vec![ProjectId::new("watch"), ProjectId::new("clacks")],
        tracker: String::new(),
        tracker_name: String::new(),
    });
    let city = IssueId::new("city", "CITY-1");
    rig.w.apply(&Event::IssueSynced {
        labels: None,
        issue: city.clone(),
        title: "The clacks carry the rota".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    rig.w.issues.get_mut(&twelve).expect("issue 12").stage = Stage::Done;
    let i = rig.w.issues.get_mut(&city).expect("the city's issue");
    i.stage = Stage::Merging;
    i.plan = Some(temet_work_core::model::Plan {
        repos: vec![ProjectId::new("watch"), ProjectId::new("clacks")],
        ..Default::default()
    });
    i.pulls = [
        (ProjectId::new("watch"), "57".to_string()),
        (ProjectId::new("clacks"), "58".to_string()),
    ]
    .into();
    i.merged.insert(ProjectId::new("watch"));
    let merge = Effect::Merge { issue: city };
    let offer = |rig: &mut Rig, at: u64| {
        rig.due(at);
        let outcome = carry_out_here(&mut rig.code_hosts, &merge, &rig.w, at);
        assert!(
            matches!(outcome, temet_work_core::Outcome::Done { .. }),
            "{outcome:?}"
        );
    };
    for second in (5..=3600).step_by(5) {
        offer(&mut rig, second * 1000);
    }
    assert_eq!(
        rig.since(0),
        [
            ("/pulls/57".into(), true, 200),
            (
                "/actions/runs?head_sha=m3rg3&per_page=100".into(),
                false,
                200
            ),
        ],
        "read once in the hour: it runs, and the channel is connected"
    );
    let body = serde_json::json!({
        "action": "completed",
        "workflow_run": { "head_branch": "main", "pull_requests": [] },
        "repository": repository(),
    });
    let delivered = |rig: &mut Rig, at: u64| {
        rig.say
            .send(Say::Data(delivery("workflow_run", &body, SECRET)))
            .expect("say");
        let before = rig.since(0).len();
        while rig.since(0).len() == before {
            rig.wakes
                .recv_timeout(Duration::from_secs(5))
                .expect("a wake from the delivery");
            offer(rig, at);
        }
    };
    delivered(&mut rig, 3_601_000);
    for second in 3602..=3700 {
        offer(&mut rig, second * 1000);
    }
    assert_eq!(
        rig.since(3_600_000),
        [
            ("/pulls/57".into(), true, 304),
            (
                "/actions/runs?head_sha=m3rg3&per_page=100".into(),
                true,
                304
            ),
        ]
    );

    delivered(&mut rig, 3_701_000);
    rig.say.send(Say::Drop).expect("say");
    rig.until(3_702_000, |r| r.connected() == Some(Channel::Lost));
    rig.say.send(Say::Open).expect("say");
    rig.until(3_703_000, |r| r.connected() == Some(Channel::Connected));
    for second in 3704..=3720 {
        offer(&mut rig, second * 1000);
    }
    let main = "/actions/runs?head_sha=m3rg3&per_page=100";
    assert_eq!(
        rig.since(3_702_000)
            .iter()
            .filter(|(path, ..)| path == main)
            .count(),
        1,
        "main read once after the reconnect: {:?}",
        rig.since(3_702_000)
    );
}

fn a_channel_that_keeps_dropping_reads_at_most_once_each_ci_every_and_sync_every() {
    let mut rig = Rig::new();
    rig.say.send(Say::Flap).expect("say");
    for step in 1..=24 {
        let before = rig.taken.load(Ordering::SeqCst);
        while rig.taken.load(Ordering::SeqCst) <= before {
            rig.wakes
                .recv_timeout(Duration::from_secs(5))
                .expect("a wake from the channel");
        }
        rig.due(step * 5_000);
    }
    let count = |path: &str| rig.since(0).iter().filter(|s| s.0 == path).count();
    assert!(
        rig.taken.load(Ordering::SeqCst) > 24,
        "it connected again before each step"
    );
    assert!(count("/pulls/57") <= 9, "{:?}", rig.since(0));
    assert!(
        count("/issues?state=open&per_page=100") <= 5,
        "{:?}",
        rig.since(0)
    );
}
