//! An hour in which nothing changes on GitHub costs only conditional checks: the
//! tracker and code-host parts, on GitHub's two services, against a fake of its
//! REST API that answers an unchanged read 304, on a clock the test moves. With
//! the project's webhook channel connected (a fake of smee on a local socket),
//! it costs nothing, and each delivery wakes only the read it names.

#![cfg(all(feature = "tracker-github", feature = "codehost-github"))]

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use codehost::CodeHosts;
use temet_work_core::host::due_here;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::{Channel, Stage};
use temet_work_core::settings::{Scope, Value};
use temet_work_core::{Event, Part, Wake, World};
use tracker::Trackers;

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
/// depends on issue 3, closed and so not listed.
fn answer(path: &str) -> Option<String> {
    let issues = serde_json::json!([
        { "number": 12, "title": "The night watch keeps the rota", "body": "",
          "state": "open", "milestone": { "title": "Hogswatch" } },
        { "number": 13, "title": "The day watch reads it", "body": "Depends on #3",
          "state": "open", "milestone": null },
        { "number": 57, "title": "Keep the rota", "state": "open", "pull_request": {} },
    ]);
    let body = match path.strip_prefix(REPO)? {
        "/issues?state=open&per_page=100" => issues,
        "/milestones?state=open&per_page=100" => serde_json::json!([
            { "title": "Hogswatch", "open_issues": 1, "due_on": "2026-12-31T08:00:00Z" },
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

/// The fake on a local socket: every answer has an ETag made from its body,
/// and a read that carries the same one gets 304 and no body, as GitHub does.
fn fake(now: Arc<AtomicU64>, seen: Arc<Mutex<Vec<Seen>>>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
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
            let (mut status, mut body) = match answer(&path) {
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
        w.apply(&event);
    }
}

#[test]
fn an_hour_with_nothing_changed_makes_no_full_read_after_the_first() {
    let (now, seen) = (Arc::new(AtomicU64::new(0)), Arc::default());
    let base = fake(Arc::clone(&now), Arc::clone(&seen));
    let mut trackers = Trackers::default();
    trackers.add(Box::new(github::tracker::GitHub::with(api(&base))));
    let mut code_hosts = CodeHosts::default();
    code_hosts.add(Box::new(github::codehost::GitHub::with(api(&base))));
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("watch"),
        tracker: "github".into(),
        name: "ankh-morpork/watch".into(),
        code_host: Some("github".into()),
        repo: Some("ankh-morpork/watch".into()),
    });
    let twelve = IssueId::new("watch", "12");
    // An hour on the default `sync_every` of a minute and `ci_every` of 30 s.
    for second in 0..=3600 {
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
    assert_eq!(seen.len(), 61 * 2 + 1 + 121 + 2);
}

/// What the test tells the fake channel.
enum Say {
    /// Send one event with this data.
    Data(String),
    /// Close the connection, and answer 503 to the next until `Open`.
    Drop,
    /// Take connections again.
    Open,
}

/// A fake smee channel on a local socket: it streams what the test says as
/// server-sent events, one connection at a time.
fn channel() -> (String, mpsc::Sender<Say>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!(
        "http://{}/a-channel",
        listener.local_addr().expect("address")
    );
    let (tx, rx) = mpsc::channel::<Say>();
    std::thread::spawn(move || {
        let mut open = true;
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                    break;
                }
            }
            while let Ok(say) = rx.try_recv() {
                open = matches!(say, Say::Open) || (open && !matches!(say, Say::Drop));
            }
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
                }
            }
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    });
    (url, tx)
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
    now: Arc<AtomicU64>,
    seen: Arc<Mutex<Vec<Seen>>>,
    trackers: Trackers,
    code_hosts: CodeHosts,
    w: World,
    wakes: mpsc::Receiver<()>,
    say: mpsc::Sender<Say>,
}

impl Rig {
    fn new() -> Self {
        let (now, seen) = (Arc::new(AtomicU64::new(0)), Arc::default());
        let base = fake(Arc::clone(&now), Arc::clone(&seen));
        let (url, say) = channel();
        let secrets = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("quiet-hour-{}", std::process::id()));
        let file = secrets.join("ankh-morpork/watch");
        std::fs::create_dir_all(file.parent().expect("parent")).expect("dir");
        std::fs::write(&file, format!("{SECRET}\n")).expect("secret");
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("0600");
        }
        let channels = || {
            github::Channels::new(Some(secrets.clone()))
                .waits(Duration::from_millis(5), Duration::from_millis(20))
        };
        let (tx, wakes) = mpsc::channel();
        let wake = move || {
            let tx = Mutex::new(tx.clone());
            Wake::new(move || {
                let _ = tx.lock().expect("wake").send(());
            })
        };
        let mut trackers = Trackers::default();
        trackers.wake_with(wake());
        trackers.add(Box::new(
            github::tracker::GitHub::with(api(&base)).channels(channels()),
        ));
        let mut code_hosts = CodeHosts::default();
        code_hosts.wake_with(wake());
        code_hosts.add(Box::new(
            github::codehost::GitHub::with(api(&base)).channels(channels()),
        ));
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
        let mut rig = Self {
            now,
            seen,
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
        for part in [&mut self.trackers as &mut dyn Part, &mut self.code_hosts] {
            for event in due_here(part, &self.w, at).events {
                self.w.apply(&event);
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

#[test]
fn with_the_channel_connected_an_hour_with_nothing_changed_makes_no_request() {
    let mut rig = Rig::new();
    for second in 1..=3600 {
        rig.due(second * 1000);
    }
    assert_eq!(rig.since(0), [], "no request after the first round");
}

#[test]
fn an_issues_delivery_makes_one_conditional_sync_of_its_repository() {
    let mut rig = Rig::new();
    let body = serde_json::json!({ "action": "edited", "issue": { "number": 12 }, "repository": repository() });
    rig.send(1_000, delivery("issues", &body, SECRET), |r| {
        r.since(0).len() >= 2
    });
    rig.due(2_000);
    assert_eq!(
        rig.since(0),
        [
            ("/issues?state=open&per_page=100".into(), true, 304),
            ("/milestones?state=open&per_page=100".into(), true, 304),
        ]
    );
}

#[test]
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
    // CI was reported for the round, so the pull request is read alone.
    assert_eq!(rig.since(0), [("/pulls/57".into(), true, 304)]);
}

#[test]
fn a_delivery_with_a_bad_signature_reads_nothing() {
    let mut rig = Rig::new();
    let body = serde_json::json!({ "action": "edited", "issue": { "number": 12 }, "repository": repository() });
    rig.send(1_000, delivery("issues", &body, "not-the-secret"), |r| {
        r.trackers.problem().is_some() && r.code_hosts.problem().is_some()
    });
    rig.due(2_000);
    assert_eq!(rig.since(0), [], "no read");
    let problem = rig.trackers.problem().expect("a problem");
    assert!(
        problem.contains("watch: a delivery on its channel was refused")
            && problem.contains("does not match the secret"),
        "{problem}"
    );
}

#[test]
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
            "/milestones?state=open&per_page=100",
            "/pulls/57",
        ],
        "the pull request every 30 s and the sync every minute"
    );
    rig.say.send(Say::Open).expect("say");
    // Each part takes the reconnect in from its own service, so one may see it
    // a batch before the other.
    rig.until(61_000, |r| {
        r.connected() == Some(Channel::Connected) && r.since(60_000).len() >= 3
    });
    rig.due(61_000);
    let mut again = paths(&rig, 60_000);
    again.sort();
    assert_eq!(
        again,
        [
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

#[test]
fn a_push_to_the_default_branch_reads_the_pull_request_at_once_and_again_ci_every_later() {
    let mut rig = Rig::new();
    let body = serde_json::json!({ "ref": "refs/heads/main", "repository": repository() });
    rig.send(1_000, delivery("push", &body, SECRET), |r| {
        !r.since(0).is_empty()
    });
    assert_eq!(rig.since(0), [("/pulls/57".into(), true, 304)], "at once");
    for second in 2..=30 {
        rig.due(second * 1000);
    }
    assert_eq!(rig.since(1_000), [], "nothing until ci_every later");
    // GitHub works out whether it conflicts after the push, and sends nothing
    // when it has: the second read is what finds it.
    rig.due(31_000);
    assert_eq!(rig.since(1_000), [("/pulls/57".into(), true, 304)]);
    for second in 32..=600 {
        rig.due(second * 1000);
    }
    assert_eq!(rig.since(31_000), [], "quiet again");
}
