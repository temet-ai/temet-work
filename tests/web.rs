//! The read-only status page: the daemon's loop and the page's listener on
//! 127.0.0.1, asked over raw TCP. The page answers only with its own token,
//! runs no command however one is put to it, changes when the view changes,
//! shows only what the public view holds, and escapes what the filers of
//! issues wrote. The daemon serves it only when `web` is set, and does not
//! start without the page's token file.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use temet_work::daemon::{Daemon, now_ms};
use temet_work::web;
use temet_work_core::host::Memory;
use temet_work_core::ids::{AgentId, DecisionId, GroupId, IssueId, ProjectId, RuleId};
use temet_work_core::model::Stage;
use temet_work_core::public::{PublicView, Waiting};
use temet_work_core::settings::Target;
use temet_work_core::view::StageWord;
use temet_work_core::{Command, Due, Event, Host, Part, Verdict, Wake, World};

/// The page's token in these tests.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A token from another file, as the TCP transport's (#75) would be.
const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

/// The projection an older daemon sent, from the core's fixtures.
const FIXTURE: &str = include_str!("../crates/core/tests/fixtures/public-view-288.json");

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
    /// The loop's full view, which it publishes after the public one: once
    /// this changes, the batch before it has been published to the page.
    full: tokio::sync::watch::Receiver<Option<Arc<str>>>,
}

impl Running {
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
        issue: IssueId::new("watch", key),
        title: title.into(),
        milestone: None,
        depends_on: Vec::new(),
        order: key.parse().unwrap_or_default(),
        closed: false,
    }
}

/// Starts the loop over [`world`] and the page's listener on 127.0.0.1:0. The
/// listener is built from the loop's public view receiver and the token alone:
/// it is handed nothing that sends to the loop.
fn start() -> Running {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let wake = Arc::new(Mutex::new(Wake::none()));
    let part = News {
        seen: Arc::clone(&seen),
        wake: Arc::clone(&wake),
    };
    let host = Host::new(world(), vec![Box::new(part)], Box::new(Memory::default()));
    let daemon = Daemon::new(host, now_ms);
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let at = listener.local_addr().expect("address");
    web::serve(listener, TOKEN.into(), daemon.public_views()).expect("serving");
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
        full,
    };
    // The loop's first batch publishes the first view.
    running.news(Event::Resumed);
    let began = Instant::now();
    while view(&running).projects.is_empty() {
        assert!(began.elapsed() < Duration::from_secs(5), "no first view");
        std::thread::sleep(Duration::from_millis(10));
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
    let answer = get(running.at, "/view.json", Some(TOKEN));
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

#[test]
fn the_page_opens_with_its_token_in_a_header() {
    let r = start();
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

#[test]
fn the_token_once_in_the_address_becomes_a_cookie_and_leaves_the_address() {
    let r = start();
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

#[test]
fn a_request_without_the_pages_token_gets_401_and_nothing_else() {
    let r = start();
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

#[test]
fn another_method_gets_405_and_another_path_404() {
    let r = start();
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
    }
}

/// One of every command, `hold` and `move` among them.
fn commands() -> Vec<Command> {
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
        Command::Issue { issue: issue() },
        Command::Closed {
            group: GroupId::new("night-watch"),
        },
        Command::Screen {
            agent: AgentId::new("author-1"),
        },
        Command::Change {
            issue: issue(),
            project: None,
            by_commit: false,
        },
        Command::Show {
            project: watch(),
            path: "README.md".into(),
            at: None,
        },
        Command::Search {
            project: watch(),
            pattern: "clock".into(),
            at: None,
        },
        Command::Ci { issue: issue() },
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
            target: Target::Global,
            role: None,
            key: "merge".into(),
            value: "rebase".into(),
        },
        Command::Unset {
            target: Target::Global,
            role: None,
            key: "merge".into(),
        },
        Command::Settings {
            target: Target::Global,
            role: None,
        },
        Command::Rule {
            issue: issue(),
            approve: true,
            reason: "the clock is wound".into(),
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
            project: watch(),
            title: "Oil the gate".into(),
            body: String::new(),
            milestone: None,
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
        Command::Hold,
        Command::Resume,
        Command::Move {
            issue: issue(),
            stage: StageWord::New,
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
        Command::Repo {
            repo: "ankh-morpork/watch".into(),
        },
        // A write a person would fear from the page: merging a pull request.
        Command::Write {
            repo: "ankh-morpork/watch".into(),
            id: "w-1".into(),
            write: temet_work_core::write::Write::Merge {
                pull: 7,
                method: None,
                sha: None,
            },
        },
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

#[test]
fn the_pages_token_runs_no_command_however_it_is_put() {
    let all = commands();
    let indexes: BTreeSet<usize> = all.iter().map(index).collect();
    assert_eq!(
        indexes,
        (0..all.len()).collect(),
        "one of every command, each once"
    );
    let r = start();
    let before = view(&r);
    assert!(!before.held);
    assert_eq!(stage_of(&before, "2"), StageWord::Working);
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
    for command in &all {
        let request = temet_work_core::Request {
            by: None,
            secret: None,
            relayed: false,
            command: command.clone(),
        };
        let line = serde_json::to_string(&request).expect("json");
        // The JSON line the socket takes, as the first line of a stream.
        tries.push(format!("{line}\n{auth}\r\n\r\n"));
        for path in paths {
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
    }
    // Sent from a few threads at once, so a thousand connections take little time.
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
    // Nothing reached the loop: the daemon is not held, no stage moved, and
    // the issue a refine would have retitled keeps its title.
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
        let mut s = TcpStream::connect(at).expect("connect");
        s.write_all(
            format!("GET /events HTTP/1.1\r\nAuthorization: Bearer {TOKEN}\r\n\r\n").as_bytes(),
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

    /// The data of the next event, within `wait`; none when nothing came.
    fn next(&mut self, wait: Duration) -> Option<String> {
        self.0
            .get_ref()
            .set_read_timeout(Some(wait))
            .expect("timeout");
        let mut data = Vec::new();
        let mut line = String::new();
        loop {
            line.clear();
            match self.0.read_line(&mut line) {
                Ok(0) | Err(_) => return None,
                Ok(_) => {}
            }
            if line == "\n" && !data.is_empty() {
                return Some(data.join("\n"));
            }
            if let Some(d) = line.strip_prefix("data: ") {
                data.push(d.trim_end_matches('\n').to_string());
            }
        }
    }
}

#[test]
fn the_stream_sends_the_page_again_when_an_issue_moves_and_not_when_nothing_changed() {
    let r = start();
    let mut stream = Stream::open(r.at);
    let first = stream
        .next(Duration::from_secs(5))
        .expect("the page at once");
    assert!(first.contains("stage-working"), "{first}");
    // An event that changes nothing on the page sends nothing: a setting
    // changes the loop's full view and not the page. Once the full view has
    // changed, that batch is published, so the next page the stream sends
    // must be the one after the move below.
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
        std::thread::sleep(Duration::from_millis(5));
    }
    let began = Instant::now();
    r.news(Event::PullRequestReady {
        issue: IssueId::new("watch", "2"),
        pull: None,
        pulls: [(ProjectId::new("watch"), "41".to_string())].into(),
        replies: Vec::new(),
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
    // A stream opened later is sent the page as it is now, first.
    let mut later = Stream::open(r.at);
    let now = later
        .next(Duration::from_secs(5))
        .expect("the page at once");
    assert_eq!(now, second);
}

#[test]
fn the_page_made_from_a_recorded_view_shows_each_issues_stage_and_pull_requests() {
    let view: PublicView = serde_json::from_str(FIXTURE).expect("the fixture");
    let page = web::page(Some(&view));
    for p in &view.projects {
        for i in &p.open {
            assert!(page.contains(&web::escape(&i.title)), "{}", i.title);
            assert!(
                page.contains(&format!("stage-{}", i.stage.name())),
                "{}",
                i.id
            );
            for pull in &i.pulls {
                assert!(page.contains(&format!("{}#{}", pull.repo, pull.number)));
            }
        }
    }
    // Waiting on a person comes first.
    let waiting = page.find("Waiting on a person").expect("the section");
    let first_issue = page.find("Count the spoons").expect("an issue");
    assert!(waiting < first_issue);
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

#[test]
fn the_pages_text_holds_only_the_projections_fields() {
    let view: PublicView = serde_json::from_str(FIXTURE).expect("the fixture");
    let mut allowed: BTreeSet<String> = BTreeSet::new();
    let mut allow = |text: &str| allowed.extend(words(&web::escape(text)));
    // The page's own words.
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
    // The projection's fields.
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

#[test]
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
    // The page's one script is its own file.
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

#[test]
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
/// socket and a log of its own there.
fn daemon(dir: &std::path::Path, config: &str) -> std::process::Child {
    let file = dir.join("config.toml");
    std::fs::write(&file, config).expect("a config");
    std::process::Command::new(env!("CARGO_BIN_EXE_temet-workd"))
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

/// What `temet-workd` on `config` says as it refuses to start.
fn refused(dir: &std::path::Path, config: &str) -> String {
    let out = daemon(dir, config).wait_with_output().expect("ends");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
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
            // State 0A is LISTEN; the tenth column is the socket's inode.
            (cols.get(3) == Some(&"0A") && cols.get(9).is_some_and(|i| inodes.contains(*i)))
                .then(|| cols[1].to_string())
        })
        .collect()
}

/// Waits until the daemon at `dir` answers on its socket.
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
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_daemon_without_web_opens_no_port_and_one_with_it_serves_the_page_and_refuses_the_tcp_token() {
    let dir = folder("ports");
    let mut quiet = daemon(&dir, "");
    answering(&dir, &mut quiet);
    let none = listening(quiet.id());
    let _ = quiet.kill();
    let _ = quiet.wait();
    assert_eq!(none, Vec::<String>::new(), "no TCP port without web");

    let dir = folder("ports-web");
    let file = dir.join("temet-work").join("web-token");
    let made = web_token(&dir, &[]);
    assert!(made.status.success(), "{made:?}");
    let token = web::read_token(&file).expect("a token");
    // The TCP transport's own token, which the page refuses.
    let tcp_file = dir.join("temet-work").join("token");
    temet_work::token::make(&tcp_file, false).expect("a TCP token");
    let tcp_token = temet_work::token::read(&tcp_file).expect("the TCP token");
    let free = TcpListener::bind("127.0.0.1:0").expect("a free port");
    let other = TcpListener::bind("127.0.0.1:0").expect("another free port");
    let at = free.local_addr().expect("address");
    let listen = other.local_addr().expect("address");
    drop((free, other));
    let mut serving = daemon(&dir, &format!("web = \"{at}\"\nlisten = \"{listen}\"\n"));
    answering(&dir, &mut serving);
    let ports = listening(serving.id());
    let page = get(at, "/view.json", Some(&token));
    let refused = get(at, "/view.json", Some(&tcp_token));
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
}
