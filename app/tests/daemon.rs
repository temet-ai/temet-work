//! The daemon entity against a Unix socket each test serves on a thread, in a temp folder of its
//! own. The entity's waits and deadline run on gpui's fake clock, and a test waits in real time,
//! at most [`WAIT`], for an answer that comes.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixListener;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext, Entity, TestAppContext};
use temet_work_app::daemon::{Action, Daemon, DaemonEvent, Limits, Place, Problem, Recovery, Run};
use temet_work_view::command::{
    COMMAND_DEADLINE, FIRST_VIEW_DEADLINE, RECONNECT_FROM, RECONNECT_UP_TO,
};
use temet_work_view::event::Event;
use temet_work_view::follow::{Followed, Following, Snapshot};
use temet_work_view::ids::{AgentId, IssueId, ProjectId};
use temet_work_view::{Command, Reply, Request, View, World};

/// A tick of the fake clock.
const TICK: Duration = Duration::from_millis(1);

/// The longest a test waits in real time for a thread, the socket's or the app's: far longer than
/// either takes on a loaded machine. A test waits this long only when it is about to fail.
const WAIT: Duration = Duration::from_secs(5);

/// A folder of the test's own under the temp folder, made private and removed when the test
/// ends. Its path stays short, since a socket's path has a limit of about a hundred bytes.
struct Folder(tempfile::TempDir);

impl Folder {
    fn new() -> Self {
        Self(
            tempfile::Builder::new()
                .prefix("tw-app-")
                .tempdir()
                .expect("a temp folder"),
        )
    }

    fn join(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }
}

/// What the socket does with a connection once it has read the request line.
#[derive(Clone)]
enum Answer {
    /// Writes this line.
    Line(String),
    /// Closes the connection without writing.
    Close,
    /// Holds the connection open and never writes.
    Silent,
    /// Writes these lines and holds the connection open, as a daemon does for a follower: a
    /// test sends it more ([`Socket::to_followers`]) or closes it ([`Socket::close_followers`]).
    Follow(Vec<String>),
}

/// The line the daemon answers `watch_summary` with, and sends when the state changes: every
/// item of `view` a connection hears before it follows anything.
fn changed(view: &View) -> String {
    let first = Snapshot::of(view, 0).heard_by(&Following::default());
    serde_json::to_string(&Reply::Changed {
        version: 0,
        changes: first.puts(),
    })
    .expect("json")
}

fn follow(views: &[&View]) -> Answer {
    Answer::Follow(views.iter().map(|v| changed(v)).collect())
}

fn line(reply: &Reply) -> Answer {
    Answer::Line(serde_json::to_string(reply).expect("json"))
}

/// A view of one project with one problem line, so two problems make two different views.
fn view(problem: &str) -> View {
    let (world, _) = World::replay(&[Event::ProjectAdded {
        project: ProjectId::new("watch"),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    }]);
    let problems = [("tracker".to_string(), problem.to_string())].into();
    View::new(&world, &problems)
}

/// A socket served on a thread. It answers the n-th connection with the n-th answer, and every
/// connection after the last with the last.
struct Socket {
    path: PathBuf,
    /// Requests read; counted before the answer is written, so an ask that has returned is
    /// always counted.
    asks: Arc<AtomicUsize>,
    /// A message for each request read, sent once it is counted.
    heard: mpsc::Receiver<()>,
    /// The first line of each connection, with its line end, in the order read; sent before the
    /// answer is written.
    requests: mpsc::Receiver<String>,
    /// For each connection answered with a line or a close, what came after its first line, sent
    /// once the app has closed it, or why [`Answer::Close`] failed. Connections closed together
    /// come in any order.
    closed: mpsc::Receiver<std::io::Result<String>>,
    /// The connections that closed after they were told the run, with no request.
    turned: Arc<AtomicUsize>,
    /// The connections held open for followers.
    followers: Arc<Mutex<Vec<UnixStream>>>,
    /// How many followers' connections the app has closed.
    ended: Arc<AtomicUsize>,
    /// The lines followers sent after their first, in the order read.
    later: Arc<Mutex<Vec<String>>>,
    _folder: Folder,
}

impl Socket {
    fn serve(answers: Vec<Answer>) -> Self {
        Self::serve_in(Folder::new(), answers)
    }

    fn serve_in(folder: Folder, answers: Vec<Answer>) -> Self {
        Self::serve_runs(folder, vec![None], answers)
    }

    /// A socket that says on its n-th connection that it is the n-th of `runs`, and on those
    /// after the last the last; none for a daemon too old to say.
    fn serve_runs(folder: Folder, runs: Vec<Option<&'static str>>, answers: Vec<Answer>) -> Self {
        let path = folder.join("daemon.sock");
        let listener = UnixListener::bind(&path).expect("bind the socket");
        let asks = Arc::new(AtomicUsize::new(0));
        let (hear, heard) = mpsc::channel();
        let (ask, requests) = mpsc::channel();
        let (close, closed) = mpsc::channel();
        let counted = asks.clone();
        let followers: Arc<Mutex<Vec<UnixStream>>> = Arc::default();
        let ended = Arc::new(AtomicUsize::new(0));
        let (held_followers, counted_ends) = (followers.clone(), ended.clone());
        let later: Arc<Mutex<Vec<String>>> = Arc::default();
        let read_later = later.clone();
        let turned = Arc::new(AtomicUsize::new(0));
        let counted_turned = turned.clone();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for (n, stream) in listener.incoming().enumerate() {
                let Ok(stream) = stream else { return };
                let mut reader = BufReader::new(stream);
                let mut request = String::new();
                if reader.read_line(&mut request).is_err() {
                    continue;
                }
                if request.trim_end() == r#"{"ask":"run"}"# {
                    let run = match runs[n.min(runs.len() - 1)] {
                        Some(run) => Reply::Done { text: run.into() },
                        None => Reply::Refused {
                            why: "not a request: missing field `command`".into(),
                            conflict: None,
                        },
                    };
                    let run = serde_json::to_string(&run).expect("json");
                    let _ = writeln!(reader.get_mut(), "{run}");
                    request.clear();
                    if matches!(reader.read_line(&mut request), Ok(0) | Err(_)) {
                        counted_turned.fetch_add(1, Ordering::SeqCst);
                        continue;
                    }
                }
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = hear.send(());
                let _ = ask.send(request);
                let answer = answers[n.min(answers.len() - 1)].clone();
                match answer {
                    Answer::Line(text) => {
                        let _ = writeln!(reader.get_mut(), "{text}");
                    }
                    Answer::Close => {
                        if let Err(failed) = reader.get_ref().shutdown(Shutdown::Write) {
                            drop(reader);
                            let _ = close.send(Err(failed));
                            continue;
                        }
                    }
                    Answer::Silent => {
                        held.push(reader);
                        continue;
                    }
                    Answer::Follow(lines) => {
                        if let Ok(stream) = reader.get_ref().try_clone() {
                            held_followers.lock().expect("followers").push(stream);
                        }
                        for text in lines {
                            let _ = writeln!(reader.get_mut(), "{text}");
                        }
                        let (ends, later) = (counted_ends.clone(), read_later.clone());
                        std::thread::spawn(move || {
                            for line in reader.lines().map_while(Result::ok) {
                                later.lock().expect("lines").push(line);
                            }
                            ends.fetch_add(1, Ordering::SeqCst);
                        });
                        continue;
                    }
                }
                let close = close.clone();
                std::thread::spawn(move || {
                    let mut rest = String::new();
                    let _ = reader.read_to_string(&mut rest);
                    let _ = close.send(Ok(rest));
                });
            }
        });
        Self {
            path,
            asks,
            heard,
            requests,
            closed,
            turned,
            followers,
            ended,
            later,
            _folder: folder,
        }
    }

    /// Sends `view` to every follower, as a daemon does when its state changes.
    fn to_followers(&self, view: &View) {
        self.say(&changed(view));
    }

    /// Sends the line `text` to every follower, as a daemon sends its news.
    fn say(&self, text: &str) {
        for stream in self.followers.lock().expect("followers").iter_mut() {
            let _ = writeln!(stream, "{text}");
        }
    }

    /// Closes every follower's connection, as a daemon that stops does.
    fn close_followers(&self) {
        for stream in self.followers.lock().expect("followers").drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// The requests followers sent after their first, once there are `n`.
    fn later(&self, n: usize) -> Vec<Request> {
        let end = Instant::now() + WAIT;
        loop {
            let lines = self.later.lock().expect("lines").clone();
            if lines.len() >= n || Instant::now() > end {
                return lines
                    .iter()
                    .map(|l| serde_json::from_str(l).expect("a request"))
                    .collect();
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// How many lines followers have sent after their first.
    fn told(&self) -> usize {
        self.later.lock().expect("lines").len()
    }

    fn ended(&self) -> usize {
        self.ended.load(Ordering::SeqCst)
    }

    fn asks(&self) -> usize {
        self.asks.load(Ordering::SeqCst)
    }

    /// Waits until the socket has read `n` requests.
    fn heard(&self, n: usize) {
        while self.asks() < n {
            self.heard
                .recv_timeout(WAIT)
                .expect("the socket read a request");
        }
    }

    /// The first line of the next connection, in the order the socket read them.
    fn next_request(&self) -> String {
        self.requests
            .recv_timeout(WAIT)
            .expect("the socket read a request")
    }

    /// Waits until the app has closed a connection the socket answered, and gives what the app
    /// wrote on it after the first line.
    fn next_closed(&self) -> String {
        self.closed
            .recv_timeout(WAIT)
            .expect("the app closed a connection")
            .expect("the socket closed its side")
    }
}

/// Makes the entity, which starts its first ask. The app's reading thread wakes the test's
/// executor from outside it, which gpui's test executor allows only once parking is allowed;
/// nothing here parks it.
fn new(cx: &mut TestAppContext, path: PathBuf) -> Entity<Daemon> {
    cx.executor().allow_parking();
    cx.new(|cx| Daemon::at(path, cx))
}

fn start(cx: &mut TestAppContext, path: PathBuf) -> Entity<Daemon> {
    let daemon = new(cx, path);
    cx.run_until_parked();
    daemon
}

/// Runs the entity until the app has closed a connection answered with a line, then runs what the
/// line woke. The app hands the line over before it closes, so the entity has taken it when this
/// returns. After [`Answer::Close`] a test waits for the entity's state, then for the close.
#[track_caller]
fn answered(cx: &mut TestAppContext, socket: &Socket) {
    until(cx, |_| {
        let closed = socket.closed.try_recv();
        closed
            .map(|end| end.expect("the socket closed its side"))
            .is_ok()
    });
    cx.run_until_parked();
}

/// Runs what is ready until `done` holds. Between tries the test's thread parks, at most [`WAIT`]
/// in all, and the app's reading thread unparks it when it wakes the executor. That parking is
/// the thread's own, not gpui's, so the fake clock does not move.
#[track_caller]
fn until(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    let end = Instant::now() + WAIT;
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        let left = end.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "not done within {WAIT:?}");
        std::thread::park_timeout(left.min(Duration::from_millis(5)));
    }
}

/// Moves the fake clock on and runs what that wakes.
fn wait(cx: &mut TestAppContext, time: Duration) {
    cx.executor().advance_clock(time);
    cx.run_until_parked();
}

/// What the entity holds: its view, its problem and its stale mark.
fn state(
    cx: &mut TestAppContext,
    daemon: &Entity<Daemon>,
) -> (Option<View>, Option<Problem>, bool) {
    daemon.read_with(cx, |d, _| {
        (d.view().cloned(), d.problem().cloned(), d.stale())
    })
}

fn recovery(cx: &mut TestAppContext, daemon: &Entity<Daemon>) -> Recovery {
    daemon.read_with(cx, |d, _| d.recovery())
}

#[gpui::test]
fn holds_the_view_the_socket_sends(cx: &mut TestAppContext) {
    let sent = view("the clacks are down");
    let socket = Socket::serve(vec![follow(&[&sent])]);
    let daemon = start(cx, socket.path.clone());

    let line = socket.next_request();
    until(cx, |cx| state(cx, &daemon).0.is_some());
    assert_eq!(state(cx, &daemon), (Some(sent), None, false));
    assert_eq!(recovery(cx, &daemon), Recovery::default(), "nothing to say");
    assert!(line.ends_with('\n'), "{line:?}");
    let request: Request = serde_json::from_str(&line).expect("a request");
    assert_eq!(
        request,
        Request::new(None, Command::WatchSummary),
        "it follows the summary"
    );
}

/// The view a daemon from before milestones, checks and reviews sends, as the core's tests keep
/// it.
const OLDER_VIEW: &str = include_str!("../../crates/view/tests/fixtures/view-before-130.json");

#[gpui::test]
fn holds_the_view_an_older_daemon_sends(cx: &mut TestAppContext) {
    let sent: serde_json::Value = serde_json::from_str(OLDER_VIEW).expect("json");
    assert_eq!(sent.get("milestones"), None, "not an older view");
    let want: View = serde_json::from_str(OLDER_VIEW).expect("a view");
    let socket = Socket::serve(vec![follow(&[&want])]);
    let daemon = start(cx, socket.path.clone());

    until(cx, |cx| state(cx, &daemon).0.is_some());
    let (held, problem, _) = state(cx, &daemon);
    let mut held = held.expect("a view");
    assert_eq!(problem, None);
    for project in &mut held.projects {
        project.attention.clear();
    }
    assert_eq!(
        (held.projects, held.groups, held.agents, held.done),
        (want.projects, want.groups, want.agents, want.done),
        "the summary of an older view"
    );
}

#[gpui::test]
fn no_socket(cx: &mut TestAppContext) {
    let folder = Folder::new();

    let missing = folder.join("daemon.sock");
    let daemon = start(cx, missing.clone());
    until(cx, |cx| state(cx, &daemon).1.is_some());
    let want = Problem::NoSocket {
        path: missing.clone(),
    };
    assert_eq!(state(cx, &daemon), (None, Some(want.clone()), false));
    assert_eq!(
        want.to_string(),
        format!("no socket at {}", missing.display())
    );

    let left = folder.join("left.sock");
    drop(UnixListener::bind(&left).expect("bind"));
    assert!(left.exists());
    let daemon = start(cx, left.clone());
    until(cx, |cx| state(cx, &daemon).1.is_some());
    assert_eq!(
        state(cx, &daemon),
        (None, Some(Problem::NoSocket { path: left }), false)
    );
}

#[gpui::test]
fn a_retry_connects_now_in_place_of_the_wait_and_leaves_one_loop(cx: &mut TestAppContext) {
    let folder = Folder::new();
    let daemon = start(cx, folder.join("daemon.sock"));
    until(cx, |cx| state(cx, &daemon).1.is_some());
    for secs in [1, 2, 4, 8, 16] {
        wait(cx, Duration::from_secs(secs));
    }
    assert_eq!(recovery(cx, &daemon).tries, 6);

    let first = view("the clacks are down");
    let second = view("the clacks are slow");
    let socket = Socket::serve_in(
        folder,
        vec![follow(&[&first]), Answer::Silent, follow(&[&second])],
    );
    let retry = |cx: &mut TestAppContext| {
        daemon.update(cx, |d, cx| d.recover(Action::Retry, cx));
    };
    retry(cx);
    assert!(recovery(cx, &daemon).retrying);
    until(cx, |cx| state(cx, &daemon).0.is_some());
    assert_eq!(recovery(cx, &daemon), Recovery::default());
    wait(cx, RECONNECT_UP_TO * 2);
    assert_eq!(socket.asks(), 1, "the delayed try is gone");

    socket.close_followers();
    until(cx, |cx| state(cx, &daemon).2);
    retry(cx);
    until(cx, |_| socket.asks() == 2);
    assert_eq!(state(cx, &daemon).0, Some(first), "the stale board stays");
    retry(cx);
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&second));
    wait(cx, FIRST_VIEW_DEADLINE * 2);
    assert_eq!(socket.asks(), 3, "the silent connection is not waited for");
    assert_eq!(state(cx, &daemon), (Some(second), None, false));
}

#[gpui::test]
fn a_refusal_gives_its_reason(cx: &mut TestAppContext) {
    let why = "no daemon of this user answers at Pseudopolis Yard".to_string();
    let socket = Socket::serve(vec![line(&Reply::Refused {
        conflict: None,
        why: why.clone(),
    })]);
    let daemon = start(cx, socket.path.clone());

    answered(cx, &socket);
    assert_eq!(
        state(cx, &daemon),
        (None, Some(Problem::Refused { why }), false)
    );
}

#[gpui::test]
fn an_unreadable_reply_says_why(cx: &mut TestAppContext) {
    let not_a_reply = r#"{"shrug":1}"#;
    let parser = serde_json::from_str::<Reply>(not_a_reply)
        .expect_err("not a reply")
        .to_string();
    let socket = Socket::serve(vec![
        Answer::Line(not_a_reply.into()),
        line(&Reply::Done {
            text: "watch#1 is ready".into(),
        }),
        Answer::Close,
    ]);
    let daemon = start(cx, socket.path.clone());
    answered(cx, &socket);
    assert_eq!(
        state(cx, &daemon),
        (None, Some(Problem::Unreadable { why: parser }), false)
    );

    wait(cx, RECONNECT_FROM);
    answered(cx, &socket);
    let (view, problem, _) = state(cx, &daemon);
    assert_eq!(view, None);
    let Some(Problem::Unreadable { why }) = problem else {
        panic!("{problem:?}")
    };
    assert!(why.contains("watch#1 is ready"), "{why}");

    wait(cx, RECONNECT_FROM * 2);
    until(cx, |cx| {
        state(cx, &daemon).1
            == Some(Problem::Unreadable {
                why: "the socket closed without a reply".into(),
            })
    });
    assert_eq!(
        state(cx, &daemon),
        (
            None,
            Some(Problem::Unreadable {
                why: "the socket closed without a reply".into()
            }),
            false
        )
    );
    assert_eq!(socket.asks(), 3, "one connection for each answer");
    assert_eq!(socket.next_closed(), "", "the app wrote nothing more");
    assert!(
        Problem::Unreadable { why: "x".into() }
            .to_string()
            .starts_with("can't read the reply")
    );
}

#[gpui::test]
fn takes_each_view_on_one_connection_and_asks_nothing_while_nothing_changes(
    cx: &mut TestAppContext,
) {
    let first = view("the clacks are down");
    let second = view("the clacks are slow");
    let socket = Socket::serve(vec![follow(&[&first])]);
    let daemon = start(cx, socket.path.clone());
    until(cx, |cx| state(cx, &daemon).0.is_some());
    assert_eq!(socket.asks(), 1, "one connection as soon as it is made");

    wait(cx, RECONNECT_FROM * 5);
    assert_eq!(socket.asks(), 1, "no ask while nothing changes");
    assert_eq!(state(cx, &daemon), (Some(first), None, false));

    socket.to_followers(&second);
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&second));
    assert_eq!(socket.asks(), 1, "the change came on the same connection");

    let heard: Rc<std::cell::RefCell<Vec<Vec<IssueId>>>> = Rc::default();
    let into = heard.clone();
    let progress = Rc::new(std::cell::RefCell::new(Vec::new()));
    let progress_into = progress.clone();
    cx.update(|cx| {
        cx.subscribe(&daemon, move |_, event: &DaemonEvent, _| match event {
            DaemonEvent::News(issues) => into.borrow_mut().push(issues.clone()),
            DaemonEvent::Progress(progress) => progress_into.borrow_mut().push(progress.clone()),
            _ => {}
        })
        .detach()
    });
    let news = |json: &str| {
        let reply: Reply = serde_json::from_str(json).expect("a reply");
        serde_json::to_string(&reply).expect("json")
    };
    socket.say(&news(
        r#"{"reply":"progress","id":"vimes-1","state":"pending"}"#,
    ));
    socket.say(&news(
        r#"{"reply":"workflow","workflows":[{"issue":{"project":"watch","key":"14"},"stages":[{"key":"plan"}],"runs":true,"at_ms":5}]}"#,
    ));
    socket.say(&news(r#"{"reply":"notes","notes":[]}"#));
    socket.say(&news(
        r#"{"reply":"progress","id":"vimes-1","state":"done"}"#,
    ));
    until(cx, |_| {
        !heard.borrow().is_empty() && progress.borrow().len() == 2
    });
    assert_eq!(socket.asks(), 1);
    assert_eq!(
        progress
            .borrow()
            .iter()
            .map(|p| p.state.clone())
            .collect::<Vec<_>>(),
        [
            temet_work_view::follow::CommandState::Pending,
            temet_work_view::follow::CommandState::Done
        ]
    );
    assert_eq!(
        heard.borrow().as_slice(),
        [vec![IssueId::new("watch", "14")]],
        "a workflow set is news of its issue, a note is none"
    );
}

#[gpui::test]
fn dropping_the_entity_closes_its_connection(cx: &mut TestAppContext) {
    let socket = Socket::serve(vec![follow(&[&view("the clacks are down")])]);
    let daemon = start(cx, socket.path.clone());
    until(cx, |cx| state(cx, &daemon).0.is_some());

    let weak = daemon.downgrade();
    drop(daemon);
    cx.update(|_| {});
    assert!(weak.upgrade().is_none(), "the entity is released");
    until(cx, |_| socket.ended() == 1);
    wait(cx, RECONNECT_FROM * 5);
    assert_eq!(socket.asks(), 1, "after the entity is released");
}

#[gpui::test]
fn an_unchanged_view_does_not_notify(cx: &mut TestAppContext) {
    let same = view("the clacks are down");
    let socket = Socket::serve(vec![follow(&[&same, &same])]);
    let daemon = new(cx, socket.path.clone());
    let notified = Rc::new(Cell::new(0));
    let _observing = cx.update(|cx| {
        let notified = notified.clone();
        cx.observe(&daemon, move |_, _| notified.set(notified.get() + 1))
    });
    until(cx, |cx| state(cx, &daemon).0.is_some());
    socket.to_followers(&same);
    let marker = view("the clacks are slow");
    socket.to_followers(&marker);
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&marker));
    assert_eq!(
        notified.get(),
        2,
        "the first view and the marker changed the entity; the same view again did not"
    );
}

#[gpui::test]
fn what_the_window_follows_is_asked_once_each_and_again_on_a_new_connection(
    cx: &mut TestAppContext,
) {
    let socket = Socket::serve(vec![follow(&[&view("a")]), follow(&[&view("a")])]);
    let daemon = start(cx, socket.path.clone());
    until(cx, |cx| state(cx, &daemon).0.is_some());
    let project = Followed::Project(ProjectId::new("watch"));
    let issue = Followed::Issue(IssueId::new("watch", "12"));
    daemon.update(cx, |d, cx| {
        d.follow(project.clone(), true, cx);
        d.follow(issue.clone(), true, cx);
        d.follow(issue.clone(), true, cx);
        d.follow(issue.clone(), false, cx);
    });
    let command = |what: &Followed, on: bool| {
        let what = what.clone();
        Request::new(
            None,
            if on {
                Command::Follow { what }
            } else {
                Command::Unfollow { what }
            },
        )
    };
    assert_eq!(
        socket.later(3),
        [
            command(&project, true),
            command(&issue, true),
            command(&issue, false)
        ],
        "each follow and stop asked once"
    );

    socket.close_followers();
    until(cx, |cx| state(cx, &daemon).2);
    wait(cx, RECONNECT_FROM);
    until(cx, |_| socket.asks() == 2);
    until(cx, |_| socket.told() == 4);
    assert_eq!(
        socket.later(4)[3],
        command(&project, true),
        "the new connection asks for what the window still follows, after its first answer"
    );
}

#[gpui::test]
fn a_closed_connection_marks_it_stale_and_the_next_view_clears_the_mark(cx: &mut TestAppContext) {
    let first = view("the clacks are down");
    let second = view("the clacks are slow");
    let socket = Socket::serve(vec![follow(&[&first]), follow(&[&second])]);
    let daemon = start(cx, socket.path.clone());
    let reconnected = Rc::new(Cell::new(0));
    let _subscription = cx.update(|cx| {
        let reconnected = reconnected.clone();
        cx.subscribe(&daemon, move |_, event: &DaemonEvent, _| {
            if *event == DaemonEvent::Reconnected {
                reconnected.set(reconnected.get() + 1);
            }
        })
    });
    until(cx, |cx| state(cx, &daemon).0.is_some());
    assert_eq!(reconnected.get(), 0);

    socket.close_followers();
    until(cx, |cx| state(cx, &daemon).2);
    assert_eq!(
        state(cx, &daemon),
        (
            Some(first),
            Some(Problem::Unreadable {
                why: "the daemon closed the connection".into()
            }),
            true
        )
    );
    assert_eq!(socket.asks(), 1, "not before the period has passed");

    wait(cx, RECONNECT_FROM);
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&second));
    assert_eq!(state(cx, &daemon), (Some(second), None, false));
    assert_eq!(socket.asks(), 2);
    assert_eq!(reconnected.get(), 1);
}

#[gpui::test]
fn no_first_view_in_time_marks_it_stale(cx: &mut TestAppContext) {
    let first = view("the clacks are down");
    let second = view("the clacks are slow");
    let socket = Socket::serve(vec![follow(&[&first]), Answer::Silent, follow(&[&second])]);
    let daemon = start(cx, socket.path.clone());
    until(cx, |cx| state(cx, &daemon).0.is_some());
    socket.close_followers();
    until(cx, |cx| state(cx, &daemon).2);

    wait(cx, RECONNECT_FROM);
    socket.heard(2);
    wait(cx, FIRST_VIEW_DEADLINE - TICK);
    assert_eq!(
        state(cx, &daemon).1,
        Some(Problem::Unreadable {
            why: "the daemon closed the connection".into()
        }),
        "before the deadline"
    );
    wait(cx, TICK);
    assert_eq!(
        state(cx, &daemon),
        (
            Some(first),
            Some(Problem::NoAnswer {
                within: FIRST_VIEW_DEADLINE
            }),
            true
        )
    );
    assert_eq!(
        Problem::NoAnswer {
            within: FIRST_VIEW_DEADLINE
        }
        .to_string(),
        "no answer within 60 s"
    );

    wait(cx, RECONNECT_FROM * 2);
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&second));
    assert_eq!(state(cx, &daemon), (Some(second), None, false));
}

/// What a daemon answers a request it does not know, named `command`.
fn unknown(command: &str) -> Answer {
    let refusal = serde_json::from_str::<Request>(r#"{"by":null,"command":{"command":"nope"}}"#)
        .expect_err("not a request")
        .to_string()
        .replace("nope", command);
    line(&Reply::Refused {
        conflict: None,
        why: format!("not a request: {refusal}"),
    })
}

/// The line the daemon answers `watch` with.
fn whole(view: &View) -> String {
    serde_json::to_string(&Reply::View { view: view.clone() }).expect("json")
}

/// `line`, a `changed` reply, with the change `more` at its end.
fn and(line: &str, more: &str) -> String {
    let mut reply: serde_json::Value = serde_json::from_str(line).expect("json");
    let changes = reply["changes"].as_array_mut().expect("changes");
    changes.push(serde_json::from_str(more).expect("a change"));
    reply.to_string()
}

/// A change of a kind this app does not know, and one it knows in a shape it does not.
const NEW_KIND: &str = r#"{"put":{"semaphore":{"tower":4}}}"#;
const NEW_SHAPE: &str = r#"{"put":{"problems":["the clacks are down"]}}"#;

#[gpui::test]
fn a_board_from_another_build_is_read_whole_or_without_what_this_app_does_not_know(
    cx: &mut TestAppContext,
) {
    let first = view("the clacks are down");
    let second = view("the clacks are slow");
    let board = changed(&first);
    let held = |lines: &[String]| Answer::Follow(lines.to_vec());
    let left_out = |limits: Limits| Limits {
        left_out: ["semaphore".to_string()].into(),
        ..limits
    };
    let full = Limits {
        whole_board: true,
        ..Limits::default()
    };
    let only_new = and(r#"{"reply":"changed","version":1,"changes":[]}"#, NEW_KIND);
    for (name, answers, feeds, limits) in [
        (
            "a new kind of item stays on the summary",
            vec![held(&[and(&board, NEW_KIND)])],
            vec![Command::WatchSummary],
            left_out(Limits::default()),
        ),
        (
            "a known item in a new shape needs the whole view",
            vec![held(&[and(&board, NEW_SHAPE)]), held(&[whole(&first)])],
            vec![Command::WatchSummary, Command::Watch],
            full.clone(),
        ),
        (
            "a new kind after the whole view",
            vec![
                held(&[and(&board, NEW_SHAPE)]),
                held(&[whole(&first), only_new]),
            ],
            vec![Command::WatchSummary, Command::Watch],
            left_out(full.clone()),
        ),
        (
            "a notice in a new shape after the whole view",
            vec![
                held(&[and(&board, NEW_SHAPE)]),
                held(&[
                    whole(&first),
                    and(
                        r#"{"reply":"changed","version":1,"changes":[]}"#,
                        r#"{"put":{"notice":{"id":4}}}"#,
                    ),
                ]),
            ],
            vec![Command::WatchSummary, Command::Watch],
            Limits {
                left_out: ["notice".to_string()].into(),
                ..full.clone()
            },
        ),
        (
            "a new shape in a later change",
            vec![
                held(&[
                    board.clone(),
                    and(r#"{"reply":"changed","version":1,"changes":[]}"#, NEW_SHAPE),
                ]),
                held(&[whole(&first)]),
            ],
            vec![Command::WatchSummary, Command::Watch],
            full.clone(),
        ),
        (
            "an older daemon sends the whole view",
            vec![unknown("watch_summary"), held(&[whole(&first)])],
            vec![Command::WatchSummary, Command::Watch],
            Limits {
                older: true,
                ..full.clone()
            },
        ),
    ] {
        let asked = feeds.len();
        let build = line(&Reply::Done {
            text: "parade".into(),
        });
        let last = answers.len();
        let socket = Socket::serve(answers.into_iter().chain([build]).collect());
        let daemon = start(cx, socket.path.clone());
        until(cx, |cx| {
            recovery(cx, &daemon).limits == limits
                && recovery(cx, &daemon).daemon_build.as_deref() == Some("parade")
        });
        assert_eq!(
            state(cx, &daemon),
            (Some(first.clone()), None, false),
            "{name}"
        );
        for feed in feeds {
            let request: Request = serde_json::from_str(&socket.next_request()).expect("a request");
            assert_eq!(request, Request::new(None, feed), "{name}");
        }
        wait(cx, RECONNECT_UP_TO * 4);
        assert_eq!(socket.asks(), asked + 1, "{name}: then only its build");

        daemon.update(cx, |d, cx| {
            d.follow(Followed::Project(ProjectId::new("watch")), true, cx);
        });
        if last == 1 {
            assert_eq!(socket.later(1).len(), 1, "{name}");
            socket.to_followers(&second);
        } else {
            socket.say(&whole(&second));
        }
        until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&second));
        if last > 1 {
            assert_eq!(socket.told(), 0, "{name}: a whole view takes no follow");
        }
        assert_eq!(recovery(cx, &daemon).limits, limits, "{name}");
    }
}

#[gpui::test]
fn a_daemon_neither_board_can_be_read_from_is_tried_again_and_heals_the_window(
    cx: &mut TestAppContext,
) {
    let sent = view("the clacks are back");
    let new_view = r#"{"reply":"view","view":{"projects":"many"}}"#;
    for (name, full, summary, too_old) in [
        (
            "an older daemon",
            unknown("watch"),
            unknown("watch_summary"),
            true,
        ),
        (
            "a newer daemon",
            Answer::Line(new_view.into()),
            Answer::Line(r#"{"reply":"parade"}"#.into()),
            false,
        ),
    ] {
        let socket = Socket::serve(vec![summary, full, Answer::Close, follow(&[&sent])]);
        let daemon = start(cx, socket.path.clone());
        until(cx, |cx| state(cx, &daemon).1.is_some());
        let (board, problem, _) = state(cx, &daemon);
        assert_eq!(board, None, "{name}");
        let problem = problem.expect(name);
        assert!(problem.answered(), "{name}: not called silent");
        match problem {
            Problem::DaemonTooOld => assert!(too_old, "{name}"),
            Problem::AppTooOld { .. } => assert!(!too_old, "{name}"),
            other => panic!("{name}: {other}"),
        }
        until(cx, |_| socket.asks() == 3);
        wait(cx, RECONNECT_FROM - TICK);
        assert_eq!(socket.asks(), 3, "{name}: both feeds and the build at once");
        wait(cx, TICK);
        until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&sent));
        assert_eq!(state(cx, &daemon), (Some(sent.clone()), None, false));
    }
}

#[gpui::test]
fn a_later_board_that_cannot_be_read_stays_stale_until_a_new_connection_brings_one(
    cx: &mut TestAppContext,
) {
    let first = view("the clacks are down");
    let second = view("the clacks are back");
    let build = line(&Reply::Done {
        text: "parade".into(),
    });
    let held = |view: &View| Answer::Follow(vec![whole(view)]);
    let old = || unknown("watch_summary");
    let news = and(r#"{"reply":"changed","version":1,"changes":[]}"#, NEW_KIND);
    for (name, answers, bad, asks) in [
        (
            "a whole view without what this app needs",
            vec![
                old(),
                held(&first),
                build,
                old(),
                held(&first),
                old(),
                held(&second),
            ],
            r#"{"reply":"view","view":{}}"#,
            [3, 5, 7],
        ),
        (
            "a line that is no reply",
            vec![follow(&[&first]), follow(&[&first]), follow(&[&second])],
            "fog",
            [1, 2, 3],
        ),
    ] {
        let socket = Socket::serve(answers);
        let daemon = start(cx, socket.path.clone());
        for (n, secs) in [(0, 1), (1, 2)] {
            until(cx, |cx| {
                state(cx, &daemon) == (Some(first.clone()), None, false) && socket.asks() == asks[n]
            });
            socket.say(bad);
            socket.say(&news);
            until(cx, |cx| state(cx, &daemon).2 && socket.ended() == n + 1);
            match state(cx, &daemon).1.expect(name) {
                Problem::DaemonTooOld => assert_eq!(asks[0], 3, "{name}"),
                Problem::Unreadable { .. } => assert_eq!(asks[0], 1, "{name}"),
                other => panic!("{name}: {other}"),
            }
            wait(cx, Duration::from_secs(secs) - TICK);
            assert!(state(cx, &daemon).2, "{name}: news does not heal it");
            assert_eq!(socket.asks(), asks[n], "{name}: not before {secs} s");
            wait(cx, TICK);
        }
        until(cx, |cx| {
            state(cx, &daemon) == (Some(second.clone()), None, false)
        });
        assert_eq!(socket.asks(), asks[2], "{name}");
    }
}

#[gpui::test]
fn a_workflow_read_in_part_is_not_written_back(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let workflow = |more: &str| {
        Answer::Line(format!(
            r#"{{"reply":"workflow","workflows":[{{"issue":{{"project":"watch","key":"14"}},"stages":null,"planned":false,"runs":true,"at_ms":5{more}}}]}}"#
        ))
    };
    let done = line(&Reply::Done { text: "set".into() });
    let socket = Socket::serve(vec![
        follow(&[&view("all quiet")]),
        workflow(r#","lantern":"lit""#),
        workflow(""),
        done,
    ]);
    let daemon = start(cx, socket.path.clone());
    until(cx, |cx| state(cx, &daemon).0.is_some());
    let issue = IssueId::new("watch", "14");
    let set = |stages| Command::SetWorkflow {
        force: false,
        issue: issue.clone(),
        stages,
        planned: false,
        runs: true,
        until: None,
        at_ms: 6,
        expect: Some(5),
    };
    let read = |cx: &mut TestAppContext| {
        let command = Command::Workflow {
            issue: Some(issue.clone()),
            project: None,
        };
        let got: Rc<Cell<bool>> = Rc::default();
        let into = got.clone();
        let task = daemon.update(cx, |d, cx| d.read(command, Some(Run::Unnamed), cx));
        cx.foreground_executor()
            .spawn(async move { into.set(task.await.is_ok()) })
            .detach();
        until(cx, |_| got.get());
    };
    let send = |cx: &mut TestAppContext, command| asked(cx, &daemon, command, Some(Run::Unnamed));

    read(cx);
    for stages in [None, Some(Vec::new())] {
        let why = send(cx, set(stages)).expect_err("kept from the daemon");
        assert!(why.contains("older than the daemon"), "{why}");
    }
    assert_eq!(socket.asks(), 2, "nothing was sent");
    read(cx);
    assert_eq!(send(cx, set(Some(Vec::new()))), Ok("set".into()));
}

#[gpui::test]
fn reconnects_back_off_from_one_second_to_thirty_and_a_view_starts_them_over(
    cx: &mut TestAppContext,
) {
    let first = view("the clacks are down");
    let second = view("the clacks are slow");
    let why = "the clacks are being repaired";
    let closed = Problem::Unreadable {
        why: "the socket closed without a reply".into(),
    };
    let refused = Problem::Refused { why: why.into() };
    let socket = Socket::serve(vec![
        Answer::Close,
        line(&Reply::Refused {
            conflict: None,
            why: why.into(),
        }),
        Answer::Close,
        follow(&[&first]),
        follow(&[&second]),
    ]);
    let daemon = start(cx, socket.path.clone());

    for (asks, secs, problem) in [(1, 1, &closed), (2, 2, &refused), (3, 4, &closed)] {
        until(cx, |cx| state(cx, &daemon).1.as_ref() == Some(problem));
        wait(cx, Duration::from_secs(secs) - TICK);
        assert_eq!(socket.asks(), asks, "not before {secs} s have passed");
        wait(cx, TICK);
        until(cx, |_| socket.asks() == asks + 1);
    }
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&first));
    socket.close_followers();
    until(cx, |cx| state(cx, &daemon).2);
    wait(cx, RECONNECT_FROM - TICK);
    assert_eq!(
        socket.asks(),
        4,
        "the wait after a view is one second again"
    );
    wait(cx, TICK);
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&second));
}

#[test]
fn the_backoff_doubles_to_the_limit_and_resets() {
    let mut backoff = temet_work_app::daemon::Backoff::new();
    let secs: Vec<u64> = (0..8).map(|_| backoff.wait().as_secs()).collect();
    assert_eq!(secs, [1, 2, 4, 8, 16, 30, 30, 30]);
    assert_eq!(RECONNECT_UP_TO.as_secs(), 30);
    backoff.reset();
    assert_eq!(backoff.wait(), RECONNECT_FROM);
}

#[gpui::test]
fn the_first_view_is_awaited_as_long_as_the_command_line_waits(cx: &mut TestAppContext) {
    let socket = Socket::serve(vec![Answer::Silent]);
    let daemon = start(cx, socket.path.clone());
    socket.heard(1);
    assert_eq!(FIRST_VIEW_DEADLINE, Duration::from_secs(60));

    wait(cx, FIRST_VIEW_DEADLINE - TICK);
    assert_eq!(state(cx, &daemon), (None, None, false), "still waiting");
    assert_eq!(socket.asks(), 1, "on the one connection");
    wait(cx, TICK);
    assert_eq!(
        state(cx, &daemon),
        (
            None,
            Some(Problem::NoAnswer {
                within: FIRST_VIEW_DEADLINE
            }),
            false
        )
    );
    assert_eq!(
        Problem::NoAnswer {
            within: FIRST_VIEW_DEADLINE
        }
        .to_string(),
        "no answer within 60 s"
    );
}

/// Sends `command` from a window that has `seen` a run, and waits for its answer.
fn asked(
    cx: &mut TestAppContext,
    daemon: &Entity<Daemon>,
    command: Command,
    seen: Option<Run>,
) -> Result<String, String> {
    let got: Rc<std::cell::RefCell<Option<Result<String, String>>>> = Rc::default();
    let into = got.clone();
    let task = daemon.update(cx, |d, cx| d.send(command, seen, cx));
    cx.foreground_executor()
        .spawn(async move { *into.borrow_mut() = Some(task.await) })
        .detach();
    until(cx, |_| got.borrow().is_some());
    got.borrow_mut().take().expect("an answer")
}

#[gpui::test]
fn an_ask_reaches_only_the_run_whose_board_the_window_drew(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (old, new) = (view("the old run"), view("the new run"));
    let done = line(&Reply::Done {
        text: "done".into(),
    });
    let socket = Socket::serve_runs(
        Folder::new(),
        vec![Some("one"), Some("one"), Some("two")],
        vec![
            follow(&[&old]),
            done.clone(),
            Answer::Close,
            follow(&[&new]),
            done,
        ],
    );
    let stop = || Command::Stop {
        agent: AgentId::new("reader-1"),
    };
    let run = |name: &str| Some(Run::Named(name.into()));
    let daemon = new_strict(cx, &socket);
    let why = asked(cx, &daemon, stop(), None).expect_err("before a board");
    assert!(why.contains("No board"), "{why}");
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&old));
    assert_eq!(daemon.read_with(cx, |d, _| d.run().cloned()), run("one"));
    assert_eq!(asked(cx, &daemon, stop(), run("one")), Ok("done".into()));
    assert_eq!(socket.asks(), 2, "the board and the stop");

    const STALE: &str = "The daemon started again after this board was read, so nothing was sent.";
    assert_eq!(asked(cx, &daemon, stop(), run("one")), Err(STALE.into()));
    until(cx, |cx| state(cx, &daemon).0.as_ref() == Some(&new));
    assert_eq!(socket.turned.load(Ordering::SeqCst), 1);
    assert_eq!(socket.asks(), 3, "the new run was asked its board alone");
    let old_board = asked(cx, &daemon, stop(), run("one"));
    assert_eq!(old_board, Err(STALE.into()), "a stop from the old board");
    let screen = Command::Screen {
        agent: AgentId::new("reader-1"),
    };
    let read = daemon.update(cx, |d, cx| d.read(screen, run("one"), cx));
    let read = cx.foreground_executor().block_on(read);
    assert_eq!(read, Err(STALE.into()), "a screen from the old board");
    assert_eq!(socket.asks(), 3, "neither went anywhere");
    assert_eq!(asked(cx, &daemon, stop(), run("two")), Ok("done".into()));

    let old = Socket::serve(vec![follow(&[&new])]);
    let daemon = new_strict(cx, &old);
    until(cx, |cx| state(cx, &daemon).0.is_some());
    let why = asked(cx, &daemon, stop(), Some(Run::Unnamed)).expect_err("a daemon with no name");
    assert!(why.contains("Update that daemon"), "{why}");
    assert_eq!(old.asks(), 1, "its board alone");
}

/// The entity of a window opened by name.
fn new_strict(cx: &mut TestAppContext, socket: &Socket) -> Entity<Daemon> {
    cx.new(|cx| Daemon::open(socket.path.clone(), Place::Custom, true, cx))
}

/// Sends `command` the way the window sends a person's command, with no person token, and
/// waits for its answer.
fn sent(cx: &mut TestAppContext, path: PathBuf, command: Command) -> Result<String, Problem> {
    sent_as(cx, path, command, None)
}

/// [`sent`], carrying `person` as the request's person token.
fn sent_as(
    cx: &mut TestAppContext,
    path: PathBuf,
    command: Command,
    person: Option<String>,
) -> Result<String, Problem> {
    cx.executor().allow_parking();
    let answer: Rc<std::cell::RefCell<Option<Result<String, Problem>>>> = Rc::default();
    let into = answer.clone();
    let executor = cx.executor();
    cx.foreground_executor()
        .spawn(async move {
            let got =
                temet_work_app::daemon::send_with(path, command, person, None, &executor).await;
            *into.borrow_mut() = Some(got);
        })
        .detach();
    until(cx, |_| answer.borrow().is_some());
    answer.borrow_mut().take().expect("answered")
}

#[gpui::test]
fn a_move_goes_as_a_persons_request_and_a_refusal_comes_back_as_its_reason(
    cx: &mut TestAppContext,
) {
    use temet_work_view::ids::IssueId;

    let why = "watch#12 is merging: the loop cannot undo a merge, so it moves no issue once its \
               merge has begun";
    let socket = Socket::serve(vec![
        line(&Reply::Refused {
            conflict: None,
            why: why.into(),
        }),
        line(&Reply::Done {
            text: "watch#12 is ready".into(),
        }),
    ]);
    let back = Command::Move {
        guard: temet_work_view::version::Guard::FORCE,
        issue: IssueId::new("watch", "12"),
        stage: "ready".into(),
    };
    let refused = sent(cx, socket.path.clone(), back.clone());
    let line = socket.next_request();
    let json: serde_json::Value = serde_json::from_str(&line).expect("json");
    assert_eq!(json["by"], serde_json::Value::Null, "a person's request");
    assert_eq!(json["command"]["command"], "move");
    assert_eq!(json["command"]["stage"], "ready");
    let request: Request = serde_json::from_str(&line).expect("a request");
    assert_eq!(request, Request::new(None, back.clone()));
    assert_eq!(
        refused.as_ref().map_err(Problem::reason),
        Err(why.to_string()),
        "the daemon's reason, word for word"
    );
    assert_eq!(
        sent(cx, socket.path.clone(), back),
        Ok("watch#12 is ready".into())
    );
}

#[gpui::test]
fn a_command_carries_the_person_token_read_from_the_daemons_file(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    use temet_work_app::daemon::person_token;
    use temet_work_view::ids::IssueId;

    let folder = Folder::new();
    let file = folder.join("temet-work/person-token");
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("folder");
    std::fs::write(&file, "nobby-nobbs-person-token\n").expect("written");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    let person = person_token(&file);
    assert_eq!(person.as_deref(), Some("nobby-nobbs-person-token"));
    let socket = Socket::serve(vec![line(&Reply::Done {
        text: "watch#12 is new".into(),
    })]);
    let back = Command::Move {
        guard: temet_work_view::version::Guard::FORCE,
        issue: IssueId::new("watch", "12"),
        stage: "new".into(),
    };
    let done = sent_as(cx, socket.path.clone(), back.clone(), person);
    let request: Request = serde_json::from_str(&socket.next_request()).expect("a request");
    assert_eq!(request.person.as_deref(), Some("nobby-nobbs-person-token"));
    assert_eq!(request.by, None);
    assert_eq!(done, Ok("watch#12 is new".into()));
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    assert_eq!(person_token(&file), None);
    assert_eq!(person_token(&folder.join("missing")), None);
}

#[gpui::test]
fn a_move_to_a_socket_that_does_not_answer_says_so(cx: &mut TestAppContext) {
    use temet_work_view::ids::IssueId;

    let folder = Folder::new();
    let path = folder.join("nobody.sock");
    let back = Command::Move {
        guard: temet_work_view::version::Guard::FORCE,
        issue: IssueId::new("watch", "12"),
        stage: "new".into(),
    };
    let problem = sent(cx, path.clone(), back).expect_err("no daemon");
    assert_eq!(problem, Problem::NoSocket { path: path.clone() });
    assert_eq!(problem.reason(), format!("no socket at {}", path.display()));
}

fn refine_command() -> Command {
    Command::Refine {
        issue: temet_work_view::ids::IssueId::new("watch", "WATCH-12"),
        title: Some("Sam Vimes keeps the night watch's keys".into()),
        checks: None,
        send: true,
    }
}

#[gpui::test]
fn a_command_is_sent_as_a_persons_request_and_done_is_its_answer(cx: &mut TestAppContext) {
    let socket = Socket::serve(vec![line(&Reply::Done {
        text: "refined watch#WATCH-12".into(),
    })]);
    let answer = sent(cx, socket.path.clone(), refine_command());
    assert_eq!(answer, Ok("refined watch#WATCH-12".into()));
    let request: Request = serde_json::from_str(&socket.next_request()).expect("a request");
    assert_eq!(request, Request::new(None, refine_command()));
    assert_eq!(
        socket.next_closed(),
        "",
        "the send wrote more than one line"
    );
}

#[gpui::test]
fn a_refused_command_gives_the_reason_word_for_word(cx: &mut TestAppContext) {
    let why = "watch#WATCH-12 is merging: a merge is not undone".to_string();
    let socket = Socket::serve(vec![line(&Reply::Refused {
        conflict: None,
        why: why.clone(),
    })]);
    let answer = sent(cx, socket.path.clone(), refine_command());
    assert_eq!(answer, Err(Problem::Refused { why: why.clone() }));
    assert_eq!(answer.unwrap_err().reason(), why);
}

#[gpui::test]
fn a_command_waits_the_command_deadline(cx: &mut TestAppContext) {
    let socket = Socket::serve(vec![Answer::Silent]);
    cx.executor().allow_parking();
    let answer: Rc<std::cell::RefCell<Option<Result<String, Problem>>>> = Rc::default();
    let into = answer.clone();
    let executor = cx.executor();
    let path = socket.path.clone();
    cx.foreground_executor()
        .spawn(async move {
            let got =
                temet_work_app::daemon::send_with(path, refine_command(), None, None, &executor)
                    .await;
            *into.borrow_mut() = Some(got);
        })
        .detach();
    cx.run_until_parked();
    socket.heard(1);
    wait(cx, Duration::from_secs(5));
    assert!(
        answer.borrow().is_none(),
        "a command outwaits the old five seconds for a view"
    );
    wait(cx, COMMAND_DEADLINE - Duration::from_secs(5) - TICK);
    assert!(answer.borrow().is_none(), "before the command's deadline");
    wait(cx, TICK);
    assert_eq!(
        answer.borrow_mut().take(),
        Some(Err(Problem::NoAnswer {
            within: COMMAND_DEADLINE
        }))
    );
}

#[gpui::test]
fn repo_and_write_answers_reach_the_window_as_json(cx: &mut TestAppContext) {
    let replies = [
        Reply::Repo {
            state: serde_json::json!({"labels":[{"name":"Watch","color":"339955"}]}),
        },
        Reply::Write {
            id: "labels-12".into(),
            progress: temet_work_view::write::Progress::Done {
                done: temet_work_view::write::Written::Labels {
                    issue: 12,
                    labels: vec!["Watch".into()],
                },
            },
        },
    ];
    let socket = Socket::serve(replies.iter().map(line).collect());
    let commands = [
        Command::Repo {
            repo: "ankh-morpork/watch".into(),
        },
        Command::Write {
            guard: Default::default(),
            repo: "ankh-morpork/watch".into(),
            id: "labels-12".into(),
            write: temet_work_view::write::Write::Labels {
                issue: 12,
                labels: vec!["Watch".into()],
            },
        },
    ];
    for (command, reply) in commands.into_iter().zip(replies) {
        let text = sent(cx, socket.path.clone(), command).unwrap();
        assert_eq!(serde_json::from_str::<Reply>(&text).unwrap(), reply);
        socket.next_closed();
    }
}
