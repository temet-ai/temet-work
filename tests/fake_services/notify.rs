//! Notices to a webhook, end to end with a local HTTP listener: one message for each
//! stage change, nothing again after a restart, and a problem line while the loop
//! goes on when the listener refuses.

#![cfg(all(
    feature = "notify-webhook",
    feature = "tracker",
    feature = "codehost",
    feature = "store-jsonl"
))]

use crate::each;
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use codehost::{CodeHosts, FakeCodeHost, Pull, PullState};
use temet_work_core::event::Verdict;
use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use temet_work_core::model::{Plan, Stage};
use temet_work_core::settings::{Scope, Value};
use temet_work_core::{Event, Host, Part, World};
use tracker::{FakeTracker, TrackedIssue, TrackedMilestone, Trackers};

/// One request the listener read.
#[derive(Clone, Debug)]
struct Request {
    method: String,
    content_type: String,
    body: String,
}

impl Request {
    /// The text of its JSON body.
    fn text(&self) -> String {
        let body: serde_json::Value = serde_json::from_str(&self.body).expect("JSON");
        body["text"].as_str().expect("a text").to_string()
    }
}

/// A local HTTP listener: it keeps each request and answers with the next
/// status of its list, then 200.
struct Listener {
    address: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Listener {
    fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("requests").clone()
    }

    /// The texts it took that tell of a stage change.
    fn moves(&self) -> Vec<String> {
        self.requests()
            .iter()
            .map(Request::text)
            .filter_map(|t| {
                t.lines()
                    .nth(1)
                    .filter(|l| l.contains(" → "))
                    .map(String::from)
            })
            .collect()
    }
}

fn listen(statuses: &[u16]) -> Listener {
    let socket = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = format!(
        "http://{}/services/T0/B0/k3y",
        socket.local_addr().expect("address")
    );
    let requests: Arc<Mutex<Vec<Request>>> = Arc::default();
    let kept = Arc::clone(&requests);
    let mut statuses: VecDeque<u16> = statuses.iter().copied().collect();
    std::thread::spawn(move || {
        for stream in socket.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let method = line
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string();
            let mut headers = BTreeMap::new();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    headers.insert(name.trim().to_lowercase(), value.trim().to_string());
                }
            }
            let length: usize = headers
                .get("content-length")
                .and_then(|l| l.parse().ok())
                .unwrap_or(0);
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            kept.lock().expect("requests").push(Request {
                method,
                content_type: headers.get("content-type").cloned().unwrap_or_default(),
                body: String::from_utf8_lossy(&body).into_owned(),
            });
            let status = statuses.pop_front().unwrap_or(200);
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
            );
        }
    });
    Listener { address, requests }
}

/// An address nothing listens on: a socket bound and closed.
fn closed() -> String {
    let socket = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = format!("http://{}/hook", socket.local_addr().expect("address"));
    drop(socket);
    address
}

const TITLE: &str = "Mend the <!channel> clock & co";

fn twelve() -> IssueId {
    IssueId::new("watch", "12")
}

/// The parts: a fake tracker that lists watch#12, a fake code host with its pull
/// request 57 open and passing, and the notify part posting through the webhook
/// service with the variables `vars`.
fn parts(vars: &BTreeMap<String, String>) -> Vec<Box<dyn Part>> {
    let mut trackers = Trackers::default();
    let mut tracker = FakeTracker::default();
    tracker.issues.push((
        "ankh-morpork/watch".into(),
        TrackedIssue {
            meta: None,
            key: "12".into(),
            title: TITLE.into(),
            body: "PLANTED-ISSUE-TEXT".into(),
            milestone: Some("m1".into()),
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
    ));
    tracker.milestones.push((
        "ankh-morpork/watch".into(),
        TrackedMilestone {
            title: "m1".into(),
            open: 1,
            due: None,
            number: None,
        },
    ));
    trackers.add(Box::new(tracker));
    let mut hosts = CodeHosts::default();
    let mut host = FakeCodeHost::default();
    host.pulls.push((
        "ankh-morpork/watch".into(),
        Pull {
            title: None,
            base: None,
            number: "57".into(),
            state: PullState::Open,
            checks: Some(codehost::Checks::Passed),
            conflicting: false,
            draft: false,
            from_fork: false,
            branch: String::new(),
            head: String::new(),
            runs: None,
        },
    ));
    hosts.add(Box::new(host));
    let vars = vars.clone();
    let webhook = webhook::notify::Webhook::with_env(Arc::new(move |name| vars.get(name).cloned()));
    let mut notices = notify::Notices::default().delays([0; 3]);
    notices.add(Arc::new(webhook));
    vec![Box::new(trackers), Box::new(hosts), Box::new(notices)]
}

fn log(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir.join("events.jsonl")
}

fn handle(h: &mut Host, at_ms: u64, events: Vec<Event>) {
    for e in events {
        h.handle(at_ms, e).expect("handled");
    }
    h.advance(at_ms).expect("advanced");
}

/// Commits what `h` applied to `keep`, as the writer does, and lets the log go.
fn commit(h: Host, keep: temet_work::Keep) {
    let mut h = h;
    temet_work_core::work::block_on(keep.commit(vec![h.take_batch()])).expect("committed");
}

fn stage(h: &Host) -> Stage {
    h.world().issues[&twelve()].stage
}

fn ready(at: &str) -> Event {
    Event::PullRequestReady {
        issue: twelve(),
        pull: None,
        pulls: BTreeMap::from([(ProjectId::new("watch"), at.to_string())]),
        replies: vec!["PLANTED-REPLY".into()],
        tests: None,
    }
}

fn reviewed(round: u8, approve: bool) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: twelve(),
        round,
        verdict: if approve {
            Verdict::Approve
        } else {
            Verdict::Block {
                points: vec!["PLANTED-REVIEW-POINT".into()],
            }
        },
        failed: None,
        open: None,
    }
}

/// The stage changes the log at `path` holds, as the listener's lines say
/// them: each issue's stage before and after each event, for issues seen before.
fn logged_moves(path: &Path) -> Vec<String> {
    let (_, entries) = jsonl::store::Log::open(path).expect("the log");
    let mut w = World::default();
    let mut out = Vec::new();
    for entry in entries {
        let before: BTreeMap<IssueId, Stage> = w
            .issues
            .iter()
            .map(|(id, i)| (id.clone(), i.stage))
            .collect();
        w.apply_at(entry.at_ms, &entry.event);
        for (id, from) in before {
            let to = w.issues[&id].stage;
            if to != from {
                out.push(format!(
                    "{} → {}",
                    temet_work_core::text::stage(from),
                    temet_work_core::text::stage(to)
                ));
            }
        }
    }
    out
}

fn an_issue_from_new_to_done_posts_one_message_per_stage_change_and_a_restart_none() {
    let listener = listen(&[]);
    let vars = BTreeMap::from([("WATCH_HOOK".to_string(), listener.address.clone())]);
    let path = log("notify-new-to-done");
    let (mut h, keep) = temet_work::start(&path, parts(&vars)).expect("a host");
    handle(
        &mut h,
        1_000,
        vec![
            Event::ProjectAdded {
                project: ProjectId::new("watch"),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: Some("fake".into()),
                repo: Some("ankh-morpork/watch".into()),
            },
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "notify".into(),
                value: Value::Text("env:WATCH_HOOK".into()),
                by: "person".into(),
            },
        ],
    );
    assert_eq!(stage(&h), Stage::New, "the sync brought it in");
    handle(
        &mut h,
        2_000,
        vec![Event::GroupCreated {
            group: GroupId::new("night"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("watch")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("m1")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        }],
    );
    handle(
        &mut h,
        3_000,
        vec![Event::PlanWritten {
            issue: twelve(),
            plan: Plan {
                checks: vec![temet_work_core::model::Check::new("PLANTED-PLAN", "a test")],
                ..Default::default()
            },
        }],
    );
    assert_eq!(stage(&h), Stage::Ready);
    handle(
        &mut h,
        4_000,
        vec![Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new("morpork"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        }],
    );
    handle(&mut h, 5_000, vec![ready("57")]);
    assert!(
        matches!(stage(&h), Stage::InReview { round: 1 }),
        "{:?}",
        stage(&h)
    );
    let before_restart = listener.requests().len();
    commit(h, keep);

    let (mut h, keep) = temet_work::start(&path, parts(&vars)).expect("a host again");
    h.advance(6_000).expect("advanced");
    h.advance(7_000).expect("advanced");
    let after_restart: Vec<String> = listener.requests()[before_restart..]
        .iter()
        .map(Request::text)
        .filter(|t| t.contains(" → "))
        .collect();
    assert!(after_restart.is_empty(), "{after_restart:?}");

    handle(&mut h, 40_000, vec![reviewed(1, false)]);
    handle(&mut h, 80_000, vec![ready("57")]);
    handle(&mut h, 120_000, vec![reviewed(2, true)]);
    for at in 1..20 {
        if stage(&h) == Stage::Done {
            break;
        }
        h.advance(120_000 + at * 31_000).expect("advanced");
    }
    assert_eq!(stage(&h), Stage::Done);
    commit(h, keep);

    let posted = listener.moves();
    assert_eq!(
        posted,
        logged_moves(&path),
        "one message per stage change, in order"
    );
    assert_eq!(posted.first().map(String::as_str), Some("new → refining"));
    assert_eq!(posted.last().map(String::as_str), Some("merging → done"));
    for want in [
        "refining → ready",
        "ready → working",
        "working → in review, round 1",
        "in review, round 1 → fixing, round 1",
        "fixing, round 1 → in review, round 2",
    ] {
        assert!(posted.iter().any(|p| p == want), "{want} in {posted:?}");
    }
    let requests = listener.requests();
    let stage_texts: Vec<String> = requests
        .iter()
        .map(Request::text)
        .filter(|t| t.contains(" → "))
        .collect();
    for r in &requests {
        assert_eq!(
            (r.method.as_str(), r.content_type.as_str()),
            ("POST", "application/json")
        );
        for planted in [
            "PLANTED-ISSUE-TEXT",
            "PLANTED-REVIEW-POINT",
            "PLANTED-PLAN",
            "PLANTED-REPLY",
        ] {
            assert!(!r.body.contains(planted), "{planted} went out: {}", r.body);
        }
    }
    let first = &stage_texts[0];
    assert_eq!(
        first.lines().next(),
        Some("watch: watch#12 Mend the &lt;!channel&gt; clock &amp; co"),
        "the project, the issue's id and its title, escaped"
    );
    assert!(
        first.contains("Issue: https://fake.example.com/ankh-morpork/watch/issues/12"),
        "{first}"
    );
    let in_review = stage_texts
        .iter()
        .find(|t| t.contains("working → in review, round 1"))
        .expect("into review");
    assert!(
        in_review.contains("Pull request: https://fake.example.com/ankh-morpork/watch/pull/57"),
        "{in_review}"
    );
}

/// A host over a world where watch#12 is being worked on, with pull requests
/// in watch and clocks, sending notices to `WATCH_HOOK`.
fn working(vars: &BTreeMap<String, String>, delays: [u64; 3]) -> Host {
    let mut w = World::default();
    for (id, notify) in [("watch", true), ("clocks", false)] {
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new(id),
            tracker: "fake".into(),
            name: format!("ankh-morpork/{id}"),
            code_host: Some("fake".into()),
            repo: Some(format!("ankh-morpork/{id}")),
        });
        if notify {
            w.apply(&Event::SettingSet {
                scope: Scope::Project(ProjectId::new(id)),
                role: None,
                key: "notify".into(),
                value: Value::Text("env:WATCH_HOOK".into()),
                by: "person".into(),
            });
        }
    }
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: twelve(),
        title: TITLE.into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let issue = w.issues.get_mut(&twelve()).expect("synced");
    issue.stage = Stage::Working;
    issue.pulls.insert(ProjectId::new("watch"), "57".into());
    issue.pulls.insert(ProjectId::new("clocks"), "3".into());
    let mut trackers = Trackers::default();
    trackers.add(Box::new(FakeTracker::default()));
    let mut hosts = CodeHosts::default();
    hosts.add(Box::new(FakeCodeHost::default()));
    let vars = vars.clone();
    let webhook = webhook::notify::Webhook::with_env(Arc::new(move |name| vars.get(name).cloned()));
    let mut notices = notify::Notices::default().delays(delays);
    notices.add(Arc::new(webhook));
    let parts: Vec<Box<dyn Part>> = vec![Box::new(trackers), Box::new(hosts), Box::new(notices)];
    let mut h = Host::new(w, parts);
    h.advance(0).expect("the first batch");
    h
}

fn the_body_holds_each_pull_requests_address_across_repositories() {
    let listener = listen(&[]);
    let vars = BTreeMap::from([("WATCH_HOOK".to_string(), listener.address.clone())]);
    let mut h = working(&vars, [0; 3]);
    h.handle(1_000, ready_both()).expect("ready");
    h.advance(1_000).expect("advanced");
    let texts: Vec<String> = listener.requests().iter().map(Request::text).collect();
    let text = texts
        .iter()
        .find(|t| t.contains("working → in review, round 1"))
        .unwrap_or_else(|| panic!("{texts:?}"));
    assert_eq!(
        text,
        "watch: watch#12 Mend the &lt;!channel&gt; clock &amp; co\n\
         working → in review, round 1\n\
         Issue: https://fake.example.com/ankh-morpork/watch/issues/12\n\
         Pull request: https://fake.example.com/ankh-morpork/clocks/pull/3\n\
         Pull request: https://fake.example.com/ankh-morpork/watch/pull/57"
    );
}

fn ready_both() -> Event {
    Event::PullRequestReady {
        issue: twelve(),
        pull: None,
        pulls: BTreeMap::from([
            (ProjectId::new("watch"), "57".to_string()),
            (ProjectId::new("clocks"), "3".to_string()),
        ]),
        replies: vec![],
        tests: None,
    }
}

fn a_listener_that_refuses_gives_the_problem_line_while_the_issue_moves_on() {
    let refusing = closed();
    let vars = BTreeMap::from([("WATCH_HOOK".to_string(), refusing.clone())]);
    let mut h = working(&vars, [0; 3]);
    h.handle(1_000, ready_both()).expect("ready");
    h.advance(1_000).expect("advanced");
    let line = h
        .problems()
        .get("notify")
        .cloned()
        .expect("the notify line");
    assert!(
        line.starts_with("notify env:WATCH_HOOK: connection refused, 4 times; dropped watch#12"),
        "{line}"
    );
    assert!(
        !line.contains(&refusing),
        "the line names the address: {line}"
    );
    assert!(
        !h.world()
            .shown_notices()
            .any(|r| r.text.starts_with("notify")),
        "a webhook that fails posts nothing about itself"
    );
    h.handle(2_000, reviewed(1, false)).expect("reviewed");
    h.advance(2_000).expect("advanced");
    assert_eq!(stage(&h), Stage::Fixing { round: 1 });
}

fn a_listener_that_answers_500_twice_takes_the_third_attempt_in_order() {
    let listener = listen(&[500, 500]);
    let vars = BTreeMap::from([("WATCH_HOOK".to_string(), listener.address.clone())]);
    let mut h = working(&vars, [1_000, 1_000, 1_000]);
    h.handle(1_000, ready_both()).expect("ready");
    h.advance(1_000).expect("advanced");
    h.handle(1_500, reviewed(1, false)).expect("reviewed");
    h.advance(1_500).expect("advanced");
    assert_eq!(
        listener.requests().len(),
        1,
        "the second waits for the first"
    );
    h.advance(2_000).expect("the second attempt");
    h.advance(3_000).expect("the third attempt");
    h.advance(3_000).expect("the next message");
    let lines: Vec<String> = listener
        .requests()
        .iter()
        .map(|r| r.text().lines().nth(1).unwrap_or_default().to_string())
        .filter(|l| l.contains(" → "))
        .collect();
    assert_eq!(
        lines,
        [
            "working → in review, round 1",
            "working → in review, round 1",
            "working → in review, round 1",
            "in review, round 1 → fixing, round 1",
        ]
    );
    assert!(!h.problems().contains_key("notify"), "{:?}", h.problems());
}

fn an_unset_variable_gives_the_line_at_once() {
    let mut h = working(&BTreeMap::new(), [60_000; 3]);
    h.handle(1_000, ready_both()).expect("ready");
    h.advance(1_000).expect("advanced");
    assert_eq!(
        h.problems().get("notify").map(String::as_str),
        Some(
            "notify env:WATCH_HOOK: the variable WATCH_HOOK is not set; dropped watch#12: working \
             to in review, round 1"
        )
    );
}

fn a_stopped_daemon_tells_each_distinct_notify_address_once() {
    let hook = listen(&[]);
    let dir = log("notify-daemon-failed")
        .parent()
        .expect("a folder")
        .to_path_buf();
    let address = dir.join("hook");
    std::fs::write(&address, &hook.address).expect("the address file");
    std::fs::set_permissions(
        &address,
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )
    .expect("0600");
    let machine = format!(
        "[[project]]\nid = \"watch\"\nrepo = \"github:ankh-morpork/watch\"\npath = \"/srv/watch\"\n\
         notify = \"file:{0}\"\n\n[[project]]\nid = \"clocks\"\nrepo = \"github:ankh-morpork/clocks\"\n\
         path = \"/srv/clocks\"\nnotify = \"file:{0}\"\n",
        address.display()
    );
    let restarts = temet_work_core::starts::Restarts::of(
        "1000\tstarted\tabc\n1001\tfailed\tthe clacks are down\n",
        2_000,
    );
    let text = temet_work::starts::stopped_text("pseudopolis", Some(&restarts));
    assert_eq!(temet_work::starts::tell(&machine, &text), Ok(1));
    let told = hook.requests();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0]
            .text()
            .contains("temet-workd on pseudopolis has stopped")
    );
    assert!(told[0].text().contains("the clacks are down"));
}

/// Ends a batch as the daemon does once it is committed: the notices it began are posted.
fn batch(h: &mut Host, at_ms: u64) {
    use temet_work_core::notice::Change;
    h.advance(at_ms).expect("advanced");
    let began: Vec<_> = h
        .take_batch()
        .events
        .into_iter()
        .filter_map(|(_, e)| match e {
            Event::NoticeChanged { change, .. } => match *change {
                Change::Began { notice, .. } => Some(notice),
                _ => None,
            },
            _ => None,
        })
        .collect();
    h.announce(at_ms, &began).expect("announced");
}

fn a_health_problem_is_posted_to_the_notify_webhook_once() {
    let hook = listen(&[]);
    let vars = BTreeMap::from([("WATCH_HOOK".to_string(), hook.address.clone())]);
    let mut h = working(&vars, [0; 3]);
    batch(&mut h, 1_000);
    let mut watch = temet_work::health::Watch::new(temet_work_core::health::Budgets {
        views_per_10_minutes: 1,
        ..Default::default()
    });
    watch.view_built(60_000, std::time::Instant::now());
    watch.view_built(60_001, std::time::Instant::now());
    watch.update(60_002, &mut h);
    batch(&mut h, 60_003);
    watch.update(120_000, &mut h);
    batch(&mut h, 120_001);
    let told: Vec<String> = hook
        .requests()
        .iter()
        .map(Request::text)
        .filter(|t| t.contains("health: views built"))
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        told[0].contains("2 in the last 10 minutes, budget 1"),
        "{told:?}"
    );
}

#[test]
fn the_notify_webhook_gets_each_message_once() {
    each::cases!(
        an_issue_from_new_to_done_posts_one_message_per_stage_change_and_a_restart_none,
        the_body_holds_each_pull_requests_address_across_repositories,
        a_listener_that_refuses_gives_the_problem_line_while_the_issue_moves_on,
        a_listener_that_answers_500_twice_takes_the_third_attempt_in_order,
        an_unset_variable_gives_the_line_at_once,
        a_stopped_daemon_tells_each_distinct_notify_address_once,
        a_health_problem_is_posted_to_the_notify_webhook_once,
    );
}
