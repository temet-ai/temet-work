//! The daemon's event loop over a real socket, with parts made here: work runs
//! away from the loop, so the socket answers while it runs; a part's service
//! wakes the loop when it has news; a follower gets the view once per change.

mod each;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use temet_work::daemon::{Daemon, now_ms};
use temet_work::socket;
use temet_work_core::follow::Change;
use temet_work_core::{
    Command, Due, Event, Host, Note, Outcome, Part, Reply, Request, Wake, Work, World,
};

/// What "at once" allows for a reply or a view that should not wait on a part's
/// work or a timer.
const AT_ONCE: Duration = Duration::from_secs(1);

/// How long a test waits to see that no view comes. The loop sends a view as
/// soon as its batch ends, so one that was coming would come well inside it;
/// each wait adds this much to the crate's time under the test budget.
const QUIET: Duration = Duration::from_millis(20);

mod short_dir;

/// A socket path in a [`short_dir::ShortDir`] of its own, removed with it.
struct Socket(
    PathBuf,
    #[expect(dead_code, reason = "removes the folder when dropped")] short_dir::ShortDir,
);

impl std::ops::Deref for Socket {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for Socket {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// A socket path of its own for one test.
fn path(name: &str) -> Socket {
    let dir = short_dir::ShortDir::new();
    Socket(dir.path().join(format!("{name}.sock")), dir)
}

/// The person token every request here carries.
const PERSON: &str = "carrot-ironfoundersson";

/// The person-token file beside the socket at `at`, holding [`PERSON`].
fn person_file(at: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = at.with_extension("person-token");
    std::fs::write(&file, PERSON).expect("person token");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    file
}

/// Starts the loop over `parts` at `at`, on a thread of its own.
fn start(at: &Path, parts: Vec<Box<dyn Part>>) {
    start_on(at, World::default(), parts);
}

/// Starts the loop over `parts` and `world` at `at`, on a thread of its own.
fn start_on(at: &Path, world: World, parts: Vec<Box<dyn Part>>) {
    start_kept(at, world, parts, temet_work::Keep::nothing());
}

/// Starts the loop as [`start_on`] does, keeping what it writes in `keep`.
fn start_kept(at: &Path, world: World, parts: Vec<Box<dyn Part>>, keep: temet_work::Keep) {
    start_every(at, world, parts, keep, 0);
}

/// Starts the loop as [`start_kept`] does, building the view at most once each
/// `every_ms`.
fn start_every(
    at: &Path,
    world: World,
    parts: Vec<Box<dyn Part>>,
    keep: temet_work::Keep,
    every_ms: u64,
) -> tokio::sync::mpsc::Sender<temet_work::daemon::Input> {
    let host = Host::new(world, parts);
    let mut daemon = Daemon::new(host, keep, now_ms);
    daemon.view_every(every_ms);
    let inbox = daemon.inbox();
    let listener = socket::bind(at).expect("bind");
    daemon.take_requests(socket::listen_on_with(
        listener,
        daemon.views(),
        &person_file(at),
    ));
    let (started, ready) = std::sync::mpsc::sync_channel(0);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .expect("runtime");
        started.send(()).expect("runtime started");
        let _ = runtime.block_on(daemon.run());
    });
    ready.recv().expect("runtime ready");
    inbox
}

fn request(command: Command) -> Request {
    Request {
        client_id: None,
        by: None,
        secret: None,
        person: Some(PERSON.into()),
        relayed: false,
        read_only: false,
        command,
    }
}

/// Sends `command` and returns the reply and how long it took.
fn timed(at: &Path, command: Command) -> (Reply, Duration) {
    let began = Instant::now();
    let reply = socket::send(at, &request(command)).expect("a reply");
    (reply, began.elapsed())
}

/// A part whose every read blocks until the test lets it go.
struct Stuck {
    /// Each read waits for one message here.
    go: Arc<Mutex<Receiver<()>>>,
    /// Whether a read is running, so only one is.
    reading: bool,
}

impl Part for Stuck {
    fn id(&self) -> &'static str {
        "stuck"
    }
    fn due(&mut self, _world: &World, _now_ms: u64) -> Due {
        if self.reading {
            return Due::nothing();
        }
        self.reading = true;
        let go = Arc::clone(&self.go);
        Due {
            work: vec![Work::blocking(move || {
                let _ = go.lock().expect("go").recv();
            })],
            ..Due::nothing()
        }
    }
    fn settled(&mut self, _note: Note, _world: &World, _now_ms: u64) -> Outcome {
        self.reading = false;
        Outcome::done()
    }
}

/// A part that takes every effect, so nothing is wrong and no notice begins.
#[cfg(feature = "store")]
struct Steady;

#[cfg(feature = "store")]
impl Part for Steady {
    fn id(&self) -> &'static str {
        "steady"
    }
    fn carry_out(&mut self, _: &temet_work_core::Effect, _: &World, _: u64) -> Outcome {
        Outcome::done()
    }
}

fn stuck() -> (Sender<()>, Box<dyn Part>) {
    let (tx, rx) = channel();
    (
        tx,
        Box::new(Stuck {
            go: Arc::new(Mutex::new(rx)),
            reading: false,
        }),
    )
}

fn the_first_request_is_answered_while_a_parts_first_read_has_not_finished() {
    let at = path("cold");
    let (go, part) = stuck();
    start(&at, vec![part]);
    let (reply, took) = timed(&at, Command::Status);
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    assert!(took < AT_ONCE, "took {took:?}");
    drop(go);
}

fn status_is_answered_at_once_while_a_parts_work_blocks() {
    let at = path("slow");
    let (go, part) = stuck();
    start(&at, vec![part]);
    for _ in 0..5 {
        let (reply, took) = timed(&at, Command::Status);
        assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
        assert!(took < AT_ONCE, "took {took:?}");
    }
    go.send(()).expect("let it go");
}

/// A part whose service brings news in from a thread of its own: it holds what
/// it saw until the loop asks, and wakes the loop when there is some.
struct Follower {
    seen: Arc<Mutex<Vec<Event>>>,
    wake: Arc<Mutex<Wake>>,
}

impl Part for Follower {
    fn id(&self) -> &'static str {
        "follower"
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

/// A part that counts the flushes that ask it what is due.
struct Counting(Arc<std::sync::atomic::AtomicUsize>);

impl Part for Counting {
    fn id(&self) -> &'static str {
        "counting"
    }
    fn due(&mut self, _world: &World, _now_ms: u64) -> Due {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Due::nothing()
    }
}

fn requests_that_only_read_are_answered_without_a_flush_and_a_change_flushes() {
    use std::sync::atomic::Ordering;
    let at = path("reads-only");
    let flushes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    start(&at, vec![Box::new(Counting(Arc::clone(&flushes)))]);
    timed(&at, Command::Status);
    let before = flushes.load(Ordering::SeqCst);
    for _ in 0..20 {
        let (reply, _) = timed(&at, Command::Status);
        assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    }
    assert_eq!(flushes.load(Ordering::SeqCst), before, "a read was flushed");
    let (reply, _) = timed(&at, Command::Hold);
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    assert_eq!(
        flushes.load(Ordering::SeqCst),
        before + 1,
        "the hold was not flushed once"
    );
}

fn news_a_part_is_woken_for_reaches_the_world_at_once_and_without_a_wake_waits() {
    let at = path("wake");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let wake = Arc::new(Mutex::new(Wake::none()));
    start(
        &at,
        vec![Box::new(Follower {
            seen: Arc::clone(&seen),
            wake: Arc::clone(&wake),
        })],
    );
    let mut follower = watch(&at);
    seen.lock().expect("seen").push(Event::Held);
    assert_eq!(
        line_within(&mut follower, QUIET),
        None,
        "news with no wake waits: nothing asks the part"
    );
    let began = Instant::now();
    wake.lock().expect("wake").wake();
    let next = line_within(&mut follower, Duration::from_secs(2)).expect("the view after the wake");
    let took = began.elapsed();
    let Reply::View { view } = serde_json::from_str::<Reply>(&next).expect("a reply") else {
        panic!("{next}")
    };
    assert!(view.held, "the part's news is in the world");
    assert!(took < AT_ONCE, "took {took:?}");
}

/// A connection following the view at `at`, past its first view.
fn watch(at: &Path) -> BufReader<UnixStream> {
    let stream = UnixStream::connect(at).expect("connect");
    let mut writer = stream.try_clone().expect("clone");
    let line = serde_json::to_string(&request(Command::Watch)).expect("json");
    writeln!(writer, "{line}").expect("send");
    let mut follower = BufReader::new(stream);
    let first = line_within(&mut follower, Duration::from_secs(2)).expect("the view at once");
    assert!(matches!(
        serde_json::from_str::<Reply>(&first).expect("a reply"),
        Reply::View { .. }
    ));
    follower
}

/// Reads one line from `follower` within `wait`, or `None`.
fn line_within(follower: &mut BufReader<UnixStream>, wait: Duration) -> Option<String> {
    loop {
        let line = raw_line(follower, wait)?;
        if !line.starts_with(r#"{"reply":"progress","#) {
            return Some(line);
        }
    }
}

/// One line within `wait`. macOS refuses a timeout on a socket whose peer has closed, and a
/// read of one never waits.
fn raw_line(follower: &mut BufReader<UnixStream>, wait: Duration) -> Option<String> {
    if let Err(e) = follower.get_ref().set_read_timeout(Some(wait)) {
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e}");
    }
    let mut line = String::new();
    match follower.read_line(&mut line) {
        Ok(n) if n > 0 => Some(line),
        _ => None,
    }
}

fn both_quiet(
    whole: &mut BufReader<UnixStream>,
    summary: &mut BufReader<UnixStream>,
    read: fn(&mut BufReader<UnixStream>, Duration) -> Option<String>,
) {
    std::thread::scope(|scope| {
        let full = scope.spawn(|| read(whole, QUIET));
        assert_eq!(read(summary, QUIET), None, "unexpected summary update");
        assert_eq!(full.join().unwrap(), None, "unexpected watch update");
    });
}

/// A connection following the summary at `at`, with the writer it sends on and its first
/// answer's changes.
fn summary(at: &Path) -> (BufReader<UnixStream>, UnixStream, Vec<Change>) {
    let stream = UnixStream::connect(at).expect("connect");
    let writer = stream.try_clone().expect("clone");
    let mut follower = BufReader::new(stream);
    let first = ask_summary(&mut follower, &writer, Command::WatchSummary);
    (follower, writer, first)
}

/// Sends `command` on `writer` and reads the changes the answer holds.
fn ask_summary(
    follower: &mut BufReader<UnixStream>,
    mut writer: &UnixStream,
    command: Command,
) -> Vec<Change> {
    let line = serde_json::to_string(&request(command)).expect("json");
    writeln!(writer, "{line}").expect("send");
    let answer = line_within(follower, Duration::from_secs(2)).expect("an answer at once");
    let Reply::Changed { changes, .. } = serde_json::from_str::<Reply>(&answer).expect("a reply")
    else {
        panic!("{answer}")
    };
    changes
}

fn both_watch_forms_deliver_ordered_progress_without_waiting_for_a_view() {
    use temet_work_core::follow::{CommandProgress, CommandState};
    use temet_work_core::settings::Target;
    use temet_work_core::version::{Guard, Target as RecordTarget};
    let at = path("progress");
    let inbox = start_every(
        &at,
        World::default(),
        vec![],
        temet_work::Keep::nothing(),
        10_000,
    );
    let mut whole = watch(&at);
    let (mut brief, _, _) = summary(&at);
    let (reply, _) = timed(
        &at,
        Command::Version {
            target: RecordTarget::Setting {
                target: Target::Global,
                role: None,
                key: "sync_every".into(),
            },
        },
    );
    let Reply::Version { version: seen } = reply else {
        panic!("{reply:?}");
    };
    let set = |id: &str, value: &str| {
        let mut request = request(Command::Set {
            guard: Guard {
                expect: Some(seen.clone()),
                force: false,
            },
            target: Target::Global,
            role: None,
            key: "sync_every".into(),
            value: value.into(),
        });
        request.client_id = Some(id.into());
        socket::send(&at, &request).unwrap()
    };
    let Reply::Applied {
        version: current, ..
    } = set("vimes-7", "30")
    else {
        panic!("first set");
    };
    assert!(matches!(
        set("carrot-7", "60"),
        Reply::Refused {
            conflict: Some(_),
            ..
        }
    ));
    for follower in [&mut whole, &mut brief] {
        let mut progress = Vec::<CommandProgress>::new();
        for _ in 0..4 {
            let line = raw_line(follower, Duration::from_secs(1)).expect("ordered progress");
            let Reply::Progress {
                progress: transition,
            } = serde_json::from_str(&line).unwrap()
            else {
                panic!("an intervening frame: {line}");
            };
            progress.push(transition);
        }
        assert_eq!(
            progress.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["vimes-7", "vimes-7", "carrot-7", "carrot-7"]
        );
        assert_eq!(progress[0].state, CommandState::Pending);
        assert_eq!(progress[1].state, CommandState::Done);
        assert_eq!(progress[2].state, CommandState::Pending);
        assert!(matches!(&progress[3].state,
            CommandState::Refused { conflict: Some(conflict), .. } if conflict.current == current));
    }
    both_quiet(&mut whole, &mut brief, raw_line);
    #[cfg(feature = "store")]
    {
        for follower in [&whole, &brief] {
            follower.get_ref().set_read_timeout(Some(AT_ONCE)).unwrap();
        }
        inbox
            .blocking_send(temet_work::daemon::Input::Problem {
                key: "store-follow",
                why: Some("listener lost".into()),
            })
            .unwrap();
        for follower in [&mut whole, &mut brief] {
            let mut line = String::new();
            assert_eq!(
                follower
                    .read_line(&mut line)
                    .expect("a gap closes the connection"),
                0
            );
        }
    }
    drop(inbox);
}

#[cfg(feature = "store")]
fn watch_lamp(issue: &temet_work_core::ids::IssueId) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "Repair the watch house lamp".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    }
}

#[cfg(feature = "store")]
fn watch_refiner(
    agent: &temet_work_core::ids::AgentId,
    issue: &temet_work_core::ids::IssueId,
    secret: &str,
) -> Event {
    use temet_work_core::ids::{GroupId, MachineId};
    use temet_work_core::model::Role;
    Event::AgentStarted {
        agent: agent.clone(),
        issue: Some(issue.clone()),
        role: Role::Refiner,
        machine: MachineId::new("ankh"),
        group: GroupId::new("watch"),
        folder: None,
        fresh: None,
        secret_digest: Some(temet_work::token::digest(secret)),
        runtime: None,
        model: None,
        session_id: None,
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    }
}

#[cfg(feature = "store")]
fn both_watch_forms_omit_hear_and_report_heard() {
    use store::Store;
    use temet_work_core::follow::{CommandProgress, CommandState};
    use temet_work_core::ids::{AgentId, IssueId};
    use temet_work_core::model::{Message, Role};

    let at = path("hear-progress");
    let issue = IssueId::new("watch", "12");
    let agent = AgentId::new("carrot");
    let secret = "the watch house key";
    let world = World::replay(&[
        watch_lamp(&issue),
        watch_refiner(&agent, &issue, secret),
        Event::MessageSent {
            message: Message {
                issue: issue.clone(),
                n: 1,
                from: AgentId::new("vimes"),
                from_role: Role::Author,
                to: Role::Refiner,
                text: "Save the old wick.".into(),
                at: 0,
                heard_by: None,
                change: None,
                not_heard: None,
                peer: None,
            },
        },
    ])
    .0;
    let fake = store::Fake::default();
    start_every(
        &at,
        world,
        vec![Box::new(Steady)],
        temet_work::Keep::store(Arc::new(fake.clone())),
        10_000,
    );
    let mut whole = watch(&at);
    let (mut brief, _, _) = summary(&at);
    let ask = |command, secret: Option<&str>, client_id| {
        let mut request = Request::new(Some(agent.clone()), command);
        request.secret = secret.map(str::to_owned);
        request.client_id = Some(client_id);
        socket::send(&at, &request).unwrap()
    };
    assert!(matches!(ask(Command::Hear, None, "carrot-1".into()),
        Reply::Refused { why, .. } if why.contains("carries no secret")));
    assert!(
        matches!(ask(Command::Hear, Some(secret), "carrot-2".into()),
        Reply::Heard { messages, .. } if messages == [1])
    );
    let kept = || {
        store::block_on(fake.events_after(Default::default(), vec!["MessageHeard".into()], 10))
            .unwrap()
            .events
    };
    assert!(kept().is_empty());
    assert!(matches!(
        ask(
            Command::Heard { messages: vec![1] },
            Some(secret),
            "carrot-3".into()
        ),
        Reply::Done { .. }
    ));
    for follower in [&mut whole, &mut brief] {
        for state in [CommandState::Pending, CommandState::Done] {
            let line = raw_line(follower, AT_ONCE).expect("progress for the acknowledgement");
            assert_eq!(
                serde_json::from_str::<Reply>(&line).unwrap(),
                Reply::Progress {
                    progress: CommandProgress {
                        id: "carrot-3".into(),
                        state
                    }
                }
            );
        }
    }
    both_quiet(&mut whole, &mut brief, raw_line);
    assert!(
        matches!(kept().as_slice(), [event] if matches!(&event.event,
        Event::MessageHeard { issue: heard_on, message: 1, agent: who, .. }
            if heard_on == &issue && who == &agent))
    );
}

fn a_summary_follower_gets_only_the_change_while_a_watch_follower_gets_the_whole_view() {
    use temet_work_core::follow::{Followed, Item, Key};
    use temet_work_core::ids::{IssueId, ProjectId};
    let at = path("summary");
    let twelve = IssueId::new("ankh", "12");
    let synced = Event::IssueSynced {
        labels: None,
        issue: twelve.clone(),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    };
    let (world, _) = World::replay([
        &Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        &synced,
        &Event::PersonalSchedulesSet {
            definitions: temet_work_core::schedule::personal(
                &"[[schedule]]\nproject='ankh'\nname='bells'\non='opened'\nrun='ring'"
                    .parse()
                    .expect("toml"),
            )
            .expect("a schedule"),
        },
    ]);
    start_on(&at, world, vec![]);
    let mut whole = watch(&at);
    let mut second = watch(&at);
    assert_eq!(
        line_within(&mut whole, QUIET),
        None,
        "nothing changed, nothing sent"
    );
    let (mut follower, writer, first) = summary(&at);
    let keys: Vec<Key> = first.iter().map(Change::key).collect();
    assert!(
        keys.contains(&Key::Project(ProjectId::new("ankh")))
            && !keys
                .iter()
                .any(|k| matches!(k, Key::Issue(_) | Key::Detail(_))),
        "{keys:?}"
    );
    let project = Followed::Project(ProjectId::new("ankh"));
    let issue = Followed::Issue(twelve.clone());
    for (command, hears) in [
        (
            Command::Follow { what: project },
            vec![Key::Issue("ankh#12".into())],
        ),
        (
            Command::Follow {
                what: issue.clone(),
            },
            vec![Key::Detail("ankh#12".into())],
        ),
        (
            Command::Unfollow { what: issue },
            vec![Key::Detail("ankh#12".into())],
        ),
    ] {
        let gone = matches!(command, Command::Unfollow { .. });
        let changes = ask_summary(&mut follower, &writer, command);
        let named: Vec<Key> = changes.iter().map(Change::key).collect();
        assert_eq!(named, hears, "{changes:?}");
        assert_eq!(matches!(changes[0], Change::Gone(_)), gone);
    }

    let (reply, _) = timed(&at, Command::Hold);
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    let next = line_within(&mut whole, Duration::from_secs(2)).expect("the whole view");
    assert_eq!(
        line_within(&mut second, Duration::from_secs(2)).expect("the second view"),
        next,
        "the same line, built once"
    );
    let Reply::View { view } = serde_json::from_str::<Reply>(&next).expect("a reply") else {
        panic!("{next}")
    };
    assert!(view.held && view.issues.len() == 1);
    let line = line_within(&mut follower, Duration::from_secs(2)).expect("the change");
    let Reply::Changed { changes, .. } = serde_json::from_str::<Reply>(&line).expect("a reply")
    else {
        panic!("{line}")
    };
    assert!(
        matches!(changes.as_slice(), [Change::Put(Item::Daemon(d)), Change::Put(Item::Project(p)), Change::Put(Item::Issue(row))]
            if d.held
                && p.project.schedules[0].blocked.as_deref() == Some("the daemon is held") && row.issue.id == "ankh#12"
                && row.issue.waits.iter().any(|w| w.kind == temet_work_core::view::WaitKind::Held)),
        "the hold changed the daemon, its schedule and the followed issue's waits: {changes:?}"
    );
    both_quiet(&mut whole, &mut follower, line_within);
    let off = Command::Schedule {
        project: ProjectId::new("ankh"),
        verb: temet_work_core::schedule::Verb::Switch {
            name: "bells".into(),
            on: false,
            guard: temet_work_core::version::Guard::FORCE,
        },
    };
    let (reply, _) = timed(&at, off);
    assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
    assert!(line_within(&mut whole, AT_ONCE).is_some(), "one whole view");
    let line = line_within(&mut follower, AT_ONCE).expect("the change");
    let Reply::Changed { changes, .. } = serde_json::from_str::<Reply>(&line).expect("a reply")
    else {
        panic!("{line}")
    };
    let projects: Vec<_> = changes
        .iter()
        .filter_map(|change| match change {
            Change::Put(Item::Project(p)) => Some(&p.project),
            _ => None,
        })
        .collect();
    assert!(
        matches!(projects.as_slice(), [p] if p.schedules.len() == 1
            && p.schedules[0].state == temet_work_core::schedule::State::Off),
        "{changes:?}"
    );
    both_quiet(&mut whole, &mut follower, line_within);
}

fn a_change_held_back_after_a_build_reaches_the_follower_with_nothing_else_sent() {
    let at = path("held-back");
    start_every(
        &at,
        World::default(),
        vec![],
        temet_work::Keep::nothing(),
        100,
    );
    let mut follower = watch(&at);
    let (reply, _) = timed(&at, Command::Hold);
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    let next = line_within(&mut follower, Duration::from_secs(2)).expect("the held-back view");
    let Reply::View { view } = serde_json::from_str::<Reply>(&next).expect("a reply") else {
        panic!("{next}")
    };
    assert!(
        view.held,
        "the view built once the wait passed shows the hold"
    );
    assert_eq!(line_within(&mut follower, QUIET), None);
}

fn a_saved_configuration_reaches_a_follower_without_a_restart() {
    let at = path("config");
    let file = at.with_extension("toml");
    let group = "[[group]]\nid = \"watch\"\nprojects = [\"ankh\"]\n\
                 does = [\"refine\"]\nagent = \"clerk\"\n";
    let one = format!(
        "[[project]]\nid = \"ankh\"\nrepo = \"fake:city/ankh\"\npath = \"/srv/ankh\"\n\n\
         [[agent]]\nid = \"clerk\"\nruntime = \"fake\"\nmodel = \"hex\"\n\n{group}"
    );
    std::fs::write(&file, &one).expect("write");
    let mut host = Host::new(World::default(), Vec::new());
    temet_work::config::prepare(host.world(), &file, &one)
        .expect("prepared")
        .apply(&mut host, &file, now_ms())
        .expect("applied");
    let mut daemon = Daemon::new(host, temet_work::Keep::nothing(), now_ms);
    daemon.view_every(0);
    daemon
        .watch_config(file.clone(), one.clone())
        .expect("watched");
    let listener = socket::bind(&at).expect("bind");
    daemon.take_requests(socket::listen_on_both(
        listener,
        None,
        daemon.views(),
        &person_file(&at),
        Some("night-watch"),
    ));
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let _ = runtime.block_on(daemon.run());
    });
    let mut asker = BufReader::new(UnixStream::connect(&at).expect("connect"));
    writeln!(asker.get_mut(), r#"{{"ask":"run"}}"#).expect("send");
    let run = line_within(&mut asker, AT_ONCE).expect("its run");
    assert_eq!(
        serde_json::from_str::<Reply>(&run).expect("a reply"),
        Reply::Done {
            text: "night-watch".into()
        }
    );
    let mut follower = watch(&at);
    let two = one.replace(group, "");
    std::fs::write(&file, two).expect("write");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let wait = deadline.saturating_duration_since(Instant::now());
        let next = line_within(&mut follower, wait).expect("the view after the save");
        let Reply::View { view } = serde_json::from_str::<Reply>(&next).expect("a reply") else {
            panic!("{next}")
        };
        if view.groups.is_empty() {
            break;
        }
    }
}

/// A part that reads one agent's session, as the runner part does: its latest
/// reading changes when the test says, and it wakes the loop, with no event. It
/// notes how many events the world had applied each time it was asked.
struct Reads {
    reading: Arc<Mutex<Option<temet_work_core::model::Reading>>>,
    wake: Arc<Mutex<Wake>>,
    applied: Arc<Mutex<Vec<u64>>>,
}

impl Part for Reads {
    fn id(&self) -> &'static str {
        "reads"
    }
    fn wake_with(&mut self, wake: Wake) {
        *self.wake.lock().expect("wake") = wake;
    }
    fn due(&mut self, world: &World, _now_ms: u64) -> Due {
        self.applied.lock().expect("applied").push(world.applied);
        Due::nothing()
    }
    fn readings(
        &self,
    ) -> std::collections::BTreeMap<temet_work_core::ids::AgentId, temet_work_core::model::Reading>
    {
        self.reading
            .lock()
            .expect("reading")
            .iter()
            .map(|r| (temet_work_core::ids::AgentId::new("author-1"), *r))
            .collect()
    }
}

fn a_changed_reading_sends_a_new_view_with_no_event() {
    use temet_work_core::ids::{AgentId, GroupId, MachineId};
    use temet_work_core::model::{Reading, Role};
    let at = path("reading");
    let mut world = World::default();
    world.apply_at(
        1_795_000_000_000,
        &Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("author-1"),
            group: GroupId::new("night-watch"),
            role: Role::Author,
            issue: None,
            machine: MachineId::new("lancre"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: Some("claude".into()),
            model: None,
            session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
        },
    );
    let reading = |context_tokens| Reading {
        context_tokens,
        context_window: Some(1_000_000),
        total_tokens: 2 * context_tokens,
        cost_cents: None,
        requests: None,
    };
    let latest = Arc::new(Mutex::new(Some(reading(10_000))));
    let wake = Arc::new(Mutex::new(Wake::none()));
    let applied = Arc::new(Mutex::new(Vec::new()));
    start_on(
        &at,
        world,
        vec![Box::new(Reads {
            reading: Arc::clone(&latest),
            wake: Arc::clone(&wake),
            applied: Arc::clone(&applied),
        })],
    );
    let context = |line: &str| {
        let Reply::View { view } = serde_json::from_str::<Reply>(line).expect("a reply") else {
            panic!("{line}")
        };
        view.agents[0].context.map(|c| c.tokens)
    };
    let stream = UnixStream::connect(&at).expect("connect");
    let mut writer = stream.try_clone().expect("clone");
    let line = serde_json::to_string(&request(Command::Watch)).expect("json");
    writeln!(writer, "{line}").expect("send");
    let mut follower = BufReader::new(stream);
    let first = line_within(&mut follower, Duration::from_secs(2)).expect("the view at once");
    assert_eq!(context(&first), Some(10_000));
    *latest.lock().expect("reading") = Some(reading(30_000));
    wake.lock().expect("wake").wake();
    let next = line_within(&mut follower, Duration::from_secs(2)).expect("a view for the reading");
    assert_eq!(context(&next), Some(30_000));
    assert_eq!(
        line_within(&mut follower, QUIET),
        None,
        "the same reading again sends nothing"
    );
    let applied = applied.lock().expect("applied");
    assert!(
        applied.iter().all(|n| *n == 1),
        "no event was applied for the reading: {applied:?}"
    );
}

fn a_follower_hears_a_workflow_another_client_set() {
    use temet_work_core::ids::{IssueId, ProjectId};
    use temet_work_core::model::IssueWorkflow;
    let at = path("workflow");
    let six = IssueId::new("ankh", "6");
    let synced = Event::IssueSynced {
        labels: None,
        issue: six.clone(),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    };
    start_on(&at, World::replay([&synced]).0, vec![]);
    let mut follower = watch(&at);
    let stages = || {
        Some(vec![
            serde_json::json!({"name": "plan", "brief": "Sam Vimes plans"}),
        ])
    };
    let set = |runs: bool, at_ms: u64| Command::SetWorkflow {
        force: true,
        issue: six.clone(),
        stages: stages(),
        planned: true,
        runs,
        until: None,
        at_ms,
        expect: None,
    };
    let (reply, _) = timed(&at, set(true, 20));
    assert_eq!(
        reply,
        Reply::Applied {
            text: "the workflow of ankh#6 is kept".into(),
            version: temet_work_core::version::Version::Revision(20),
        }
    );
    let kept = IssueWorkflow {
        agents: Default::default(),
        agents_commit: None,
        issue: six.clone(),
        stages: stages().map(temet_work_core::model::WorkflowStages::from_values),
        planned: false,
        runs: true,
        until: None,
        at_ms: 20,
    };
    let heard: Vec<Reply> = (0..2)
        .filter_map(|_| line_within(&mut follower, Duration::from_secs(2)))
        .map(|l| serde_json::from_str(&l).expect("a reply"))
        .collect();
    assert!(
        heard.contains(&Reply::Workflow {
            workflows: vec![kept.clone()]
        }),
        "{heard:?}"
    );
    let mut stale = set(false, 30);
    stale
        .set_guard(temet_work_core::version::Guard {
            expect: Some(temet_work_core::version::Version::Revision(0)),
            force: false,
        })
        .unwrap();
    let (reply, _) = timed(&at, stale);
    assert!(
        matches!(
            reply,
            Reply::Refused {
                conflict: Some(_),
                ..
            }
        ),
        "{reply:?}"
    );
    assert_eq!(line_within(&mut follower, QUIET), None);
    let (read, _) = timed(
        &at,
        Command::Workflow {
            issue: None,
            project: Some(ProjectId::new("ankh")),
        },
    );
    assert_eq!(
        read,
        Reply::Workflow {
            workflows: vec![kept]
        }
    );
    use temet_work_core::follow::CommandState;
    use temet_work_core::workflow::{Edit, Member};
    let edit = Edit {
        issue: six.clone(),
        runs: false,
        chain: false,
        stop: Default::default(),
    };
    let (dry, _) = timed(&at, Command::PreviewWorkflow { edit: edit.clone() });
    assert!(
        matches!(dry, Reply::Workflow {workflows} if !workflows[0].runs && workflows[0].at_ms == 20)
    );
    assert_eq!(raw_line(&mut follower, QUIET), None);
    for (id, changed) in [("rota", true), ("stale", false)] {
        let mut req = request(Command::ApplyWorkflow {
            edit: edit.clone(),
            members: vec![Member {
                issue: six.clone(),
                expect: Some(20),
            }],
            force: false,
        });
        req.client_id = Some(id.into());
        let result = socket::send(&at, &req).unwrap();
        assert_eq!(matches!(result, Reply::Workflow { .. }), changed);
        let mut states = vec![];
        let mut news = vec![];
        while states.len() < 2 || news.len() < usize::from(changed) {
            let line = raw_line(&mut follower, AT_ONCE).expect("workflow progress or news");
            match serde_json::from_str::<Reply>(&line).unwrap() {
                Reply::Progress { progress } => {
                    assert_eq!(progress.id, id);
                    states.push(progress.state);
                }
                row @ Reply::Workflow { .. } => news.push(row),
                Reply::View { .. } | Reply::Changed { .. } => {}
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(states[0], CommandState::Pending);
        if changed {
            assert_eq!(states[1], CommandState::Done);
            assert_eq!(news, [result]);
        } else {
            assert!(matches!(
                states[1],
                CommandState::Refused {
                    conflict: Some(_),
                    ..
                }
            ));
            assert!(news.is_empty());
        }
        while let Some(line) = raw_line(&mut follower, QUIET) {
            assert!(matches!(
                serde_json::from_str::<Reply>(&line).unwrap(),
                Reply::View { .. } | Reply::Changed { .. }
            ));
        }
    }
}

fn a_follower_hears_a_step_another_client_started() {
    use temet_work_core::ids::{IssueId, MachineId};
    use temet_work_core::model::StepKind;
    let at = path("steps");
    let six = IssueId::new("ankh", "6");
    let synced = Event::IssueSynced {
        labels: None,
        issue: six.clone(),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    };
    start_on(&at, World::replay([&synced]).0, vec![]);
    let mut follower = watch(&at);
    let start = |machine: &str| Command::StartStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        agent: None,
        base: None,
        issue: six.clone(),
        stage: "plan".into(),
        seat: None,
        kind: StepKind::Session,
        machine: MachineId::new(machine),
        body: serde_json::Map::new(),
        again: false,
        expect: None,
    };
    let (reply, _) = timed(&at, start("morpork"));
    let Reply::Steps { steps } = &reply else {
        panic!("{reply:?}")
    };
    assert_eq!(steps.iter().map(|s| s.step).collect::<Vec<_>>(), vec![1]);
    let heard: Vec<Reply> = (0..2)
        .filter_map(|_| line_within(&mut follower, Duration::from_secs(2)))
        .map(|l| serde_json::from_str(&l).expect("a reply"))
        .collect();
    assert!(heard.contains(&reply), "{heard:?}");
    let (refused, _) = timed(&at, start("pseudopolis"));
    let Reply::Refused { why, .. } = refused else {
        panic!("{refused:?}")
    };
    assert!(why.contains("step 1"), "{why}");
    assert_eq!(line_within(&mut follower, QUIET), None);
}

fn a_follower_hears_a_note_another_client_wrote() {
    use temet_work_core::ids::{IssueId, MachineId};
    use temet_work_core::model::StepKind;
    let at = path("notes");
    let twelve = IssueId::new("ankh-morpork/watch", "12");
    let synced = Event::IssueSynced {
        labels: None,
        issue: twelve.clone(),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    };
    start_on(&at, World::replay([&synced]).0, vec![]);
    let mut follower = watch(&at);
    let (started, _) = timed(
        &at,
        Command::StartStep {
            issue: twelve.clone(),
            stage: "review".into(),
            seat: Some("reviewer-2".into()),
            kind: StepKind::Session,
            machine: MachineId::new("morpork"),
            body: serde_json::Map::new(),
            again: false,
            expect: None,
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            agent: None,
            base: None,
        },
    );
    assert!(matches!(started, Reply::Steps { .. }), "{started:?}");
    let id = "0193a1b2-7c3d-7e4f-8a5b-000000000353";
    let (written, _) = timed(
        &at,
        Command::Note {
            issue: twelve.clone(),
            id: id.into(),
            kind: "result".into(),
            text: "Vimes walked the beat and found the lamp lit".into(),
            replaces: None,
            step: Some(1),
        },
    );
    assert!(matches!(written, Reply::Done { .. }), "{written:?}");
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let mut heard = None;
    while heard.is_none() && std::time::Instant::now() < deadline {
        let Some(line) = line_within(&mut follower, Duration::from_millis(500)) else {
            continue;
        };
        if let Ok(Reply::Notes { notes }) = serde_json::from_str::<Reply>(&line) {
            heard = Some(notes);
        }
    }
    let notes = heard.expect("the follower heard the note");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_eq!(notes[0].id, id);
    assert_eq!(notes[0].issue, twelve);
    assert_eq!(notes[0].step, Some(1));
    assert_eq!(
        notes[0].text,
        "Vimes walked the beat and found the lamp lit"
    );
}

/// The project ankh, as a daemon that has it starts.
fn ankh_added() -> World {
    let added = Event::ProjectAdded {
        project: temet_work_core::ids::ProjectId::new("ankh"),
        tracker: "fake".into(),
        name: "city/ankh".into(),
        code_host: None,
        repo: None,
    };
    World::replay([&added]).0
}

/// A set of ankh's record order/milestones, at `version` read.
fn set_milestones(version: Option<u64>) -> Command {
    Command::SetRecord {
        project: temet_work_core::ids::ProjectId::new("ankh"),
        kind: "order".into(),
        key: "milestones".into(),
        body: serde_json::json!({"milestones": ["Hogswatch"]}),
        version,
    }
}

#[cfg(feature = "store")]
fn a_follower_hears_a_record_another_client_set() {
    use temet_work_core::ids::ProjectId;
    let at = path("records");
    start_kept(
        &at,
        ankh_added(),
        vec![],
        temet_work::Keep::store(Arc::new(store::Fake::default())),
    );
    let mut follower = watch(&at);
    let (reply, _) = timed(&at, set_milestones(Some(0)));
    let Reply::Records { records, next } = &reply else {
        panic!("{reply:?}")
    };
    assert_eq!(next, &None);
    assert_eq!(
        records
            .iter()
            .map(|r| (r.key.as_str(), r.version, r.body.clone()))
            .collect::<Vec<_>>(),
        vec![(
            "milestones",
            1,
            Some(serde_json::json!({"milestones": ["Hogswatch"]}))
        )]
    );
    let heard: Reply = serde_json::from_str(
        &line_within(&mut follower, Duration::from_secs(2)).expect("the record"),
    )
    .expect("a reply");
    assert_eq!(heard, reply);
    assert_eq!(line_within(&mut follower, QUIET), None);
    let (refused, _) = timed(&at, set_milestones(Some(0)));
    let Reply::Refused { why, .. } = refused else {
        panic!("{refused:?}")
    };
    assert!(why.contains("at version 1, not 0"), "{why}");
    assert_eq!(line_within(&mut follower, QUIET), None);
    let (read, _) = timed(
        &at,
        Command::Records {
            project: ProjectId::new("ankh"),
            kind: "order".into(),
            prefix: None,
            after: None,
        },
    );
    assert_eq!(read, reply);
}

fn a_daemon_with_no_store_refuses_a_record_it_could_not_read_back() {
    let at = path("records-no-store");
    start_on(&at, ankh_added(), vec![]);
    for command in [
        set_milestones(Some(0)),
        Command::Text {
            project: temet_work_core::ids::ProjectId::new("ankh"),
            key: "step/6/1/gathered".into(),
        },
    ] {
        let (reply, _) = timed(&at, command);
        let Reply::Refused { why, .. } = reply else {
            panic!("{reply:?}")
        };
        assert!(why.contains("keeps no store"), "{why}");
    }
}

fn a_follower_hears_a_lease_that_was_not_renewed_lapse() {
    use temet_work_core::ids::{MachineId, ProjectId};
    use temet_work_core::model::{ClientLease, LeaseHolder};
    let at = path("leases");
    let ankh = ProjectId::new("ankh");
    let added = Event::ProjectAdded {
        project: ankh.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    };
    start_on(&at, World::replay([&added]).0, vec![]);
    let mut follower = watch(&at);
    let (reply, _) = timed(
        &at,
        Command::TakeLease {
            project: ankh.clone(),
            kind: "drive".into(),
            key: "morpork".into(),
            holder: LeaseHolder {
                machine: MachineId::new("morpork"),
                pid: 4242,
            },
            for_ms: 50,
        },
    );
    let Reply::Leases { leases } = &reply else {
        panic!("{reply:?}")
    };
    let taken = leases[0].clone();
    assert_eq!(taken.epoch, 1);
    let lapsed = Reply::Leases {
        leases: vec![ClientLease {
            holder: None,
            ..taken.clone()
        }],
    };
    let until = Instant::now() + Duration::from_secs(2);
    let mut heard: Vec<Reply> = Vec::new();
    while !heard.contains(&lapsed) {
        let Some(line) = line_within(
            &mut follower,
            until.saturating_duration_since(Instant::now()),
        ) else {
            break;
        };
        heard.push(serde_json::from_str(&line).expect("a reply"));
    }
    let take_at = heard.iter().position(|r| *r == reply);
    let lapse_at = heard.iter().position(|r| *r == lapsed);
    assert!(
        matches!((take_at, lapse_at), (Some(t), Some(l)) if t < l),
        "{heard:?}"
    );
    let (now, _) = timed(&at, Command::Leases { project: ankh });
    assert_eq!(now, Reply::Leases { leases: vec![] });
}

#[cfg(feature = "store")]
fn an_archived_agents_issue_is_read_once_before_resume_is_validated() {
    use store::Store;
    use temet_work_core::ids::{AgentId, IssueId};
    use temet_work_core::model::AgentState;
    let mut events = store::tests::batches();
    events.push(vec![
        Event::AgentChanged {
            agent: AgentId::new("author-1"),
            state: AgentState::Ended,
            lost: false,
        },
        Event::AgentChanged {
            agent: AgentId::new("reviewer-1"),
            state: AgentState::Ended,
            lost: false,
        },
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "12"),
            title: "The Watch clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: true,
        },
    ]);
    let fake = store::Fake::default();
    store::block_on(fake.commit(store::tests::made(events).0)).unwrap();
    let world = store::tests::loaded(&fake).unwrap();
    assert!(!world.agents.contains_key(&AgentId::new("author-1")));
    let at = path("resume-archived");
    start_kept(
        &at,
        world,
        vec![],
        temet_work::Keep::store(Arc::new(fake.clone())),
    );
    for id in ["author-1", "author-1", "missing"] {
        let (reply, _) = timed(
            &at,
            Command::ResumeAgent {
                at: None,
                agent: AgentId::new(id),
            },
        );
        let Reply::Refused { why, .. } = reply else {
            panic!("{reply:?}")
        };
        assert!(
            if id == "missing" {
                why.contains("no such stored agent")
            } else {
                why.contains("runtime is unknown")
            },
            "{id}: {why}"
        );
    }
    assert_eq!(
        fake.agent_reads(),
        2,
        "one lookup for the archived agent, none once loaded, one for the unknown agent"
    );
}

#[test]
fn requests_are_answered_while_parts_work() {
    each::cases!(
        the_first_request_is_answered_while_a_parts_first_read_has_not_finished,
        status_is_answered_at_once_while_a_parts_work_blocks,
        requests_that_only_read_are_answered_without_a_flush_and_a_change_flushes,
        news_a_part_is_woken_for_reaches_the_world_at_once_and_without_a_wake_waits,
        a_daemon_with_no_store_refuses_a_record_it_could_not_read_back,
        #[cfg(feature = "store")]
        an_archived_agents_issue_is_read_once_before_resume_is_validated,
    );
}

mod rota;
use rota::{Rota, only_title, roster};

fn list_examples_round_trip() {
    use temet_work_core::follow::Snapshot;
    let examples = include_str!("../docs/commands.md")
        .split_once("To follow the rows from `list watch`")
        .unwrap()
        .1
        .split_once("`temet-work mcp")
        .unwrap()
        .0;
    let mut held = Snapshot::default();
    let mut requests = Vec::new();
    let mut replies = 0;
    for line in examples.lines().filter(|line| line.starts_with('{')) {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        if value.get("reply").is_some() {
            let reply: Reply = serde_json::from_str(line).unwrap();
            assert_eq!(serde_json::to_value(&reply).unwrap(), value);
            if let Reply::Changed { changes, .. } = reply {
                assert_eq!(held.apply(&changes).len(), 1);
            }
            replies += 1;
        } else {
            let request: Request = serde_json::from_str(line).unwrap();
            assert_eq!(serde_json::to_value(&request).unwrap(), value);
            requests.push(request.command.name());
        }
    }
    assert_eq!(requests, ["watch_summary", "follow", "unfollow"]);
    assert_eq!(replies, 5);
    assert!(held.items.is_empty());
}

fn a_racing_listing_is_delivered_once_and_reconnect_starts_fresh() {
    use std::sync::atomic::Ordering;
    use temet_work_core::{
        follow::{Followed, Key},
        ids::ProjectId,
    };
    let at = path("rota");
    let rota = Rota {
        race: true,
        ..Default::default()
    };
    let inbox = start_every(
        &at,
        ankh_added(),
        vec![Box::new(rota.clone())],
        temet_work::Keep::nothing(),
        0,
    );
    let (mut reader, mut writer, _) = summary(&at);
    let follow = roster();
    let command = serde_json::to_value(&follow).unwrap();
    assert_eq!(command["what"]["list"], "ankh");
    let first = ask_summary(&mut reader, &writer, follow.clone());
    assert_eq!(only_title(&first), "Dawn");
    let line = line_within(&mut reader, AT_ONCE).expect("the racing change");
    assert!(!line.contains("not on the wire"));
    let Reply::Changed { changes, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("{line}")
    };
    assert_eq!(only_title(&changes), "Dusk");
    assert!(ask_summary(&mut reader, &writer, follow.clone()).is_empty());
    let (mut other, out, _) = summary(&at);
    assert_eq!(
        only_title(&ask_summary(&mut other, &out, follow.clone())),
        "Dusk"
    );
    assert_eq!(rota.reads.load(Ordering::SeqCst), 2);
    let what = Followed::List(ProjectId::new("ankh"));
    let gone = ask_summary(&mut other, &out, Command::Unfollow { what: what.clone() });
    assert_eq!(gone, [Change::Gone(first[0].key())]);
    let refused = Command::Follow {
        what: Followed::List(ProjectId::new("guild")),
    };
    writeln!(
        writer,
        "{}",
        serde_json::to_string(&request(refused)).unwrap()
    )
    .unwrap();
    let line = line_within(&mut reader, AT_ONCE).unwrap();
    assert!(
        matches!(serde_json::from_str::<Reply>(&line).unwrap(),Reply::Refused{why,..} if why.contains("no local rota"))
    );
    let gone = ask_summary(&mut reader, &writer, Command::Unfollow { what });
    assert!(matches!(gone.as_slice(), [Change::Gone(Key::List(..))]));
    rota.generation.store(2, Ordering::SeqCst);
    inbox
        .blocking_send(temet_work::daemon::Input::Wake("rota"))
        .unwrap();
    assert!(line_within(&mut reader, QUIET).is_none());
    assert_eq!(rota.reads.load(Ordering::SeqCst), 2);
    let (mut back, tx, _) = summary(&at);
    assert_eq!(only_title(&ask_summary(&mut back, &tx, follow)), "Dusk");
    assert_eq!(rota.reads.load(Ordering::SeqCst), 3);
    back.get_ref().set_read_timeout(Some(AT_ONCE)).unwrap();
    tx.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(back.read_line(&mut String::new()).unwrap(), 0);
    let (mut fresh, tx, _) = summary(&at);
    assert_eq!(only_title(&ask_summary(&mut fresh, &tx, roster())), "Dusk");
    assert_eq!(rota.reads.load(Ordering::SeqCst), 4);
}

#[cfg(feature = "store")]
fn failed_batches_send_no_list_and_the_next_window_gets_the_stored_rows() {
    let at = path("failed-rota");
    let world = ankh_added();
    let store = store::Fake::holding(world.objects());
    let rota = Rota::default();
    start_every(
        &at,
        world,
        vec![Box::new(rota.clone())],
        temet_work::Keep::store(Arc::new(store.clone())),
        0,
    );
    let (mut reader, tx, _) = summary(&at);
    assert_eq!(only_title(&ask_summary(&mut reader, &tx, roster())), "Dawn");
    store.hold();
    let address = at.to_path_buf();
    let request = std::thread::spawn(move || timed(&address, Command::Hold).0);
    let began = Instant::now();
    while store.commits().is_empty() {
        assert!(began.elapsed() < AT_ONCE);
        std::thread::yield_now();
    }
    let address = at.to_path_buf();
    let dependent = std::thread::spawn(move || timed(&address, Command::Resume).0);
    while rota.reads.load(std::sync::atomic::Ordering::SeqCst) < 3 {
        assert!(
            began.elapsed() < AT_ONCE,
            "the dependent batch reached its row projection"
        );
        std::thread::yield_now();
    }
    assert!(
        line_within(&mut reader, QUIET).is_none(),
        "no list before commit"
    );
    store.fail_next("no ink");
    store.release();
    assert!(matches!(request.join().unwrap(), Reply::Refused { .. }));
    assert!(matches!(dependent.join().unwrap(), Reply::Refused { .. }));
    assert!(line_within(&mut reader, AT_ONCE).is_none());
    let (mut back, tx, _) = summary(&at);
    assert_eq!(only_title(&ask_summary(&mut back, &tx, roster())), "Dawn");
    assert!(store.events().is_empty());
    assert_eq!(store.commits(), [1]);
    assert!(matches!(timed(&at, Command::Hold).0, Reply::Done { .. }));
    let line = line_within(&mut back, AT_ONCE).expect("committed change");
    let Reply::Changed { changes, .. } = serde_json::from_str(&line).unwrap() else {
        panic!("{line}")
    };
    assert_eq!(only_title(&changes), "Closed");
    assert_eq!(store.commits(), [1, 1]);
}

#[test]
fn a_follower_gets_one_view_per_change() {
    std::thread::scope(|lanes| {
        lanes.spawn(|| {
            each::cases!(
                a_change_held_back_after_a_build_reaches_the_follower_with_nothing_else_sent,
                list_examples_round_trip,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                a_racing_listing_is_delivered_once_and_reconnect_starts_fresh,
                #[cfg(feature = "store")]
                failed_batches_send_no_list_and_the_next_window_gets_the_stored_rows,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                both_watch_forms_deliver_ordered_progress_without_waiting_for_a_view,
                #[cfg(feature = "store")]
                both_watch_forms_omit_hear_and_report_heard,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                a_summary_follower_gets_only_the_change_while_a_watch_follower_gets_the_whole_view,
                a_saved_configuration_reaches_a_follower_without_a_restart,
                a_changed_reading_sends_a_new_view_with_no_event,
            );
        });
    });
}

#[cfg(feature = "store")]
#[test]
fn repository_changes_are_committed_followed_and_resumed() {
    use temet_work_core::{
        follow::Followed,
        ids::{AgentId, ProjectId},
        repository_change::{Detail, Kind, Page, Source, Ticket},
    };
    let watch = ProjectId::new("watch");
    let ankh = ProjectId::new("ankh");
    let mut world = ankh_added();
    world.apply(&Event::ProjectAdded {
        project: watch.clone(),
        tracker: "fake".into(),
        name: "city/watch".into(),
        code_host: None,
        repo: None,
    });
    let agent = AgentId::new("angua");
    let secret = "the watch house key";
    let lamp = temet_work_core::ids::IssueId::new("watch", "12");
    world.apply(&watch_lamp(&lamp));
    world.apply(&watch_refiner(&agent, &lamp, secret));
    let at = path("changes");
    let store = store::Fake::holding(world.objects());
    start_every(
        &at,
        world,
        vec![Box::new(Steady)],
        temet_work::Keep::store(Arc::new(store.clone())),
        10_000,
    );
    let (mut reader, writer, _) = summary(&at);
    let _ = ask_summary(
        &mut reader,
        &writer,
        Command::Follow {
            what: Followed::Project(watch.clone()),
        },
    );
    let emit = |project: &ProjectId, detail| Command::Emit {
        project: project.clone(),
        detail,
    };
    let issue = Ticket {
        number: "12".into(),
        milestone: None,
    };
    let opened = emit(&watch, Detail::Opened(issue.clone()));
    let mut by_agent = Request::new(Some(agent), opened.clone());
    by_agent.secret = Some(secret.into());
    assert!(matches!(
        socket::send(&at, &by_agent),
        Ok(Reply::Refused { why, .. }) if why.contains("only a person can emit")
    ));
    let mut forged = request(opened.clone());
    forged.person = None;
    assert!(matches!(
        socket::send(&at, &forged),
        Ok(Reply::Refused { .. })
    ));
    let read = |after, kind| {
        let cmd = Command::Changes {
            project: watch.clone(),
            after,
            kind,
        };
        let (out, _) = timed(&at, cmd);
        let Reply::Done { text } = out else {
            panic!("no history: {out:?}")
        };
        serde_json::from_str::<Page>(&text).expect("a changes page")
    };
    assert_eq!(store.change_pages(), 0);
    assert!(read(None, None).changes.is_empty());
    assert_eq!(store.change_pages(), 1);
    assert!(store.events().is_empty());
    store.fail_next("the disk is full");
    assert!(
        matches!(timed(&at, opened.clone()).0, Reply::Refused {why,..} if why.contains("disk is full"))
    );
    assert!(store.events().is_empty());
    let other = emit(&ankh, Detail::Closed(issue.clone()));
    assert!(matches!(timed(&at, other).0, Reply::Done { .. }));
    let foreign = store
        .events()
        .into_iter()
        .find_map(|(_, e)| match e {
            Event::RepositoryChanged { change } => Some(change.id),
            _ => None,
        })
        .expect("other project's change");
    let mut heard = vec![];
    for cmd in [
        opened,
        emit(&watch, Detail::Closed(issue.clone())),
        emit(&watch, Detail::Reopened(issue.clone())),
        emit(&watch, Detail::Closed(issue)),
    ] {
        let result = timed(&at, cmd).0;
        assert!(matches!(result, Reply::Done { .. }), "{result:?}");
    }
    for _ in 0..4 {
        let change = loop {
            let line =
                line_within(&mut reader, Duration::from_secs(2)).expect("a committed change");
            match serde_json::from_str(&line).expect("a reply") {
                Reply::RepositoryChange { change } => break change,
                Reply::Changed { .. } => continue,
                _ => panic!("{line}"),
            }
        };
        assert_eq!(change.project, watch);
        assert_eq!(change.source, Source::Person);
        assert!(change.at_ms > 0);
        heard.push(*change);
    }
    assert_eq!(heard[0].detail.kind(), Kind::Opened);
    assert_ne!(heard[1].id, heard[3].id);
    assert_eq!(read(None, None).changes, heard);
    let filtered = read(Some(heard[0].id.clone()), Some(Kind::Closed));
    assert_eq!(filtered.changes, [heard[1].clone(), heard[3].clone()]);
    assert_eq!(
        read(Some(heard[1].id.clone()), Some(Kind::Closed)).changes,
        heard[3..]
    );
    for id in [foreign, "unknown".into()] {
        assert!(matches!(
            timed(
                &at,
                Command::Changes {
                    project: watch.clone(),
                    after: Some(id),
                    kind: None
                }
            )
            .0,
            Reply::Refused { .. }
        ));
    }
    assert_eq!(store.change_pages(), 6);
    assert_eq!(
        store
            .events()
            .iter()
            .filter(|(_, e)| matches!(e, Event::RepositoryChanged { .. }))
            .count(),
        5
    );
    let _ = ask_summary(
        &mut reader,
        &writer,
        Command::Unfollow {
            what: Followed::Project(watch.clone()),
        },
    );
    assert!(matches!(
        timed(
            &at,
            emit(
                &watch,
                Detail::Merged {
                    branch: None,
                    number: "57".into()
                }
            )
        )
        .0,
        Reply::Done { .. }
    ));
    assert_eq!(line_within(&mut reader, QUIET), None);
}

#[test]
fn a_follower_hears_what_another_client_changed() {
    std::thread::scope(|lanes| {
        lanes.spawn(|| each::cases!(a_follower_hears_a_workflow_another_client_set));
        lanes.spawn(|| {
            each::cases!(
                a_follower_hears_a_step_another_client_started,
                a_follower_hears_a_note_another_client_wrote,
            );
        });
        lanes.spawn(|| {
            each::cases!(
                #[cfg(feature = "store")]
                a_follower_hears_a_record_another_client_set,
                a_follower_hears_a_lease_that_was_not_renewed_lapse,
            );
        });
    });
}

#[cfg(all(
    feature = "store",
    feature = "runner",
    feature = "harness-codex",
    feature = "harness-gemini",
    feature = "harness-opencode"
))]
#[test]
fn step_session_read_rates_and_point_resume() {
    use runner::fake::{Call, FakeRunner};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use store::contract::{Cursor, Page};
    use store::{Store, StoreError};
    use temet_work_core::ids::{AgentId, IssueId, MachineId};
    use temet_work_core::model::{AgentState, Stage, StepKind, StepRef, StepResult};
    use temet_work_core::transcript::Row;
    use temet_work_core::{Effect, Loaded};
    struct Archive {
        rows: Loaded,
        reads: Arc<AtomicUsize>,
        owners: std::sync::Mutex<Vec<IssueId>>,
        fake: store::Fake,
    }
    impl Store for Archive {
        fn load(&self) -> store::Call<'_, Result<Loaded, StoreError>> {
            self.fake.load()
        }
        fn issue(&self, id: IssueId) -> store::Call<'_, Result<Loaded, StoreError>> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            assert_eq!(Some(id), self.owners.lock().unwrap().pop());
            Box::pin(async { Ok(self.rows.clone()) })
        }
        fn commit(&self, batches: Vec<store::Batch>) -> store::Call<'_, Result<(), StoreError>> {
            self.fake.commit(batches)
        }
        fn events_after(
            &self,
            after: Cursor,
            kinds: Vec<String>,
            limit: usize,
        ) -> store::Call<'_, Result<Page, StoreError>> {
            self.fake.events_after(after, kinds, limit)
        }
    }
    let issue = IssueId::new("ankh", "12");
    let agent = AgentId::new("author-1");
    let machine = MachineId::new("pseudopolis");
    let session = "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55";
    let mut events = store::tests::batches();
    events.truncate(3);
    for event in events.iter_mut().flatten() {
        match event {
            Event::AgentStarted {
                agent: id,
                machine: m,
                runtime,
                session_id,
                ..
            } if id == &agent => {
                *m = machine.clone();
                *runtime = Some("codex".into());
                *session_id = Some(session.into());
            }
            Event::FolderAdded { machine: m, .. } => *m = machine.clone(),
            _ => {}
        }
    }
    let mut world = World::replay(events.iter().flatten()).0;
    world.apply(&Event::AgentAccount {
        agent: agent.clone(),
        account: harness::AgentAccount {
            name: "watch".into(),
            folder: "/srv/watch-login".into(),
        },
    });
    world.apply(&Event::AgentChanged {
        agent: agent.clone(),
        state: AgentState::Ended,
        lost: false,
    });
    let source = world
        .steps
        .values()
        .find(|s| s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(&agent))
        .unwrap()
        .clone();
    let step = StepRef {
        issue: issue.clone(),
        step: source.step,
    };
    let mut harnesses = harness::Harnesses::default();
    harnesses.add(Box::new(codex::harness::Codex));
    harnesses.add(Box::new(gemini::harness::Gemini));
    harnesses.add(Box::new(opencode::harness::Opencode));
    let at = format!("{}-{}", step.step, "a".repeat(64));
    let effect = Effect::ResumeAgent {
        agent: agent.clone(),
        at: Some(at),
    };
    let result = harnesses.carry_out(&effect, &world, 1);
    let Outcome::Done { effects, .. } = &result else {
        panic!("{result:?}")
    };
    let Effect::Run {
        resume: Some(run),
        launch,
        ..
    } = &effects[0]
    else {
        panic!("no run")
    };
    let harness::ResumeRun::Try {
        check,
        program,
        session_id,
        from,
    } = run.as_ref()
    else {
        panic!("no cut")
    };
    assert_eq!(from, &agent);
    assert_ne!(launch.agent, agent);
    assert_eq!(launch.machine, machine);
    assert_ne!(session_id, session);
    assert!(program.argv.contains(session_id));
    assert_eq!(check.argv[1], "step-session");
    assert!(check.argv[2].contains(session) && check.argv[2].contains(session_id));
    assert!(
        check
            .env
            .contains(&("CODEX_HOME".into(), "/srv/watch-login".into()))
    );
    for (n, runtime) in [
        (10, "gemini"),
        (11, "opencode"),
        (12, "codex"),
        (13, "codex"),
    ] {
        let mut s = source.clone();
        s.step = n;
        s.by_loop = None;
        s.runtime = Some(runtime.into());
        s.body.insert("folder".into(), "/srv/watch".into());
        if n == 12 {
            s.session = None;
        }
        if n == 13 {
            s.kind = StepKind::Command;
            s.result = Some(StepResult::Failed("\n Bell stopped\nMore".into()));
        }
        world.steps.insert((issue.clone(), n), s);
    }
    let reader = AgentId::new("refiner-2");
    let next = IssueId::new("ankh", "14");
    let reader_session = "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d56";
    let mut sync = events[1][0].clone();
    let Event::IssueSynced { issue: target, .. } = &mut sync else {
        panic!()
    };
    *target = next.clone();
    world.apply_at(10, &sync);
    let mut started = events[1][1].clone();
    let Event::AgentStarted {
        agent: id,
        machine: m,
        runtime,
        session_id,
        ..
    } = &mut started
    else {
        panic!()
    };
    *id = reader.clone();
    *m = machine.clone();
    *runtime = Some("codex".into());
    *session_id = Some(reader_session.into());
    world.apply_at(20, &started);
    world.apply_at(
        20,
        &Event::AgentStage {
            agent: reader.clone(),
            location: Some(temet_work_core::transcript::Location {
                cwd: "/srv/readers/watch".into(),
                home: Some("/srv/reader-login".into()),
            }),
            stage: "plan".into(),
            execution: 1,
            seat: None,
        },
    );
    world.apply_at(
        30,
        &Event::Assigned {
            agent: reader.clone(),
            from: issue.clone(),
            issue: next.clone(),
        },
    );
    assert_eq!(world.agents[&reader].issue.as_ref(), Some(&next));
    let original = world
        .steps
        .values()
        .find(|s| {
            s.issue == issue && s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(&reader)
        })
        .unwrap();
    let previous = StepRef {
        issue: issue.clone(),
        step: original.step,
    };
    assert_eq!((original.started_ms, original.ended_ms), (20, Some(30)));
    assert!(
        world
            .point_source(&reader, &format!("{}-{}", previous.step, "b".repeat(64)))
            .is_err()
    );
    world.held = true;
    for (archived, moved_archived) in [(true, false), (false, true), (true, true)] {
        let mut w = world.clone();
        if archived {
            w.issues.get_mut(&issue).unwrap().stage = Stage::Done;
        }
        if moved_archived {
            w.apply_at(
                40,
                &Event::AgentChanged {
                    agent: reader.clone(),
                    state: AgentState::Ended,
                    lost: false,
                },
            );
            w.issues.get_mut(&next).unwrap().stage = Stage::Done;
        }
        let rows = w.objects();
        if archived || moved_archived {
            w = World::from_loaded(rows.clone().without_done_plans(), Default::default());
        }
        assert_eq!(w.agents.contains_key(&agent), !archived);
        assert_eq!(w.agents.contains_key(&reader), !moved_archived);
        let reads = Arc::new(AtomicUsize::new(0));
        let keep = temet_work::Keep::store(Arc::new(Archive {
            rows,
            owners: std::sync::Mutex::new(
                std::iter::repeat_n(next.clone(), 2 * usize::from(moved_archived))
                    .chain(std::iter::repeat_n(
                        issue.clone(),
                        2 * usize::from(archived),
                    ))
                    .collect(),
            ),
            reads: reads.clone(),
            fake: Default::default(),
        }));
        let fake = FakeRunner::default().prints("step-session", "[]");
        let calls = fake.calls();
        let count = || {
            calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| {
                    let Call::Exec { machine, program } = call else {
                        return false;
                    };
                    if program.argv.get(1).is_none_or(|s| s != "step-session") {
                        return false;
                    }
                    assert_eq!(machine.as_deref(), Some("pseudopolis"));
                    let request: serde_json::Value =
                        serde_json::from_str(&program.argv[2]).unwrap();
                    let record = &request["source"];
                    if record["step"]["step"] == previous.step {
                        assert_eq!(record["step"], serde_json::to_value(&previous).unwrap());
                        assert_eq!(record["session"], reader_session);
                        assert_eq!(record["started_ms"], 20);
                        assert_eq!(record["ended_ms"], 30);
                        assert_eq!(record["location"]["cwd"], "/srv/readers/watch");
                        assert!(
                            program
                                .env
                                .contains(&("CODEX_HOME".into(), "/srv/reader-login".into()))
                        );
                    } else {
                        assert_eq!(record["step"], serde_json::to_value(&step).unwrap());
                    }
                    true
                })
                .count()
        };
        let mut runners = runner::Runners::default();
        runners.add(Box::new(fake));
        let mut part = harness::Harnesses::default();
        part.add(Box::new(codex::harness::Codex));
        part.add(Box::new(gemini::harness::Gemini));
        part.add(Box::new(opencode::harness::Opencode));
        let socket = path("step-session");
        start_kept(&socket, w, vec![Box::new(part), Box::new(runners)], keep);
        let _ = timed(&socket, Command::Status);
        let called = |step| Command::Called {
            step: StepRef {
                issue: issue.clone(),
                step,
            },
        };
        let mut denied = request(called(step.step));
        denied.person = None;
        assert!(
            matches!(socket::send(&socket,&denied).unwrap(),Reply::Refused{why,..} if why.contains("person token"))
        );
        for n in [0, 10, 11, 12, 99] {
            assert!(
                matches!(timed(&socket, called(n)).0, Reply::Refused { .. }),
                "{n}"
            );
        }
        assert_eq!(
            timed(&socket, called(13)).0,
            Reply::StepSession {
                rows: vec![Row::Result {
                    text: "Bell stopped".into()
                }]
            }
        );
        assert!(
            matches!(timed(&socket,Command::Points{step:StepRef{issue:issue.clone(),step:13}}).0,Reply::Refused{why,..} if why.contains("command step"))
        );
        assert_eq!((count(), reads.load(Ordering::Relaxed)), (0, 0));
        for (i, c) in [
            called(step.step),
            Command::Points { step: step.clone() },
            called(previous.step),
            Command::Points {
                step: previous.clone(),
            },
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(timed(&socket, c).0, Reply::StepSession { rows: vec![] });
            let _ = timed(&socket, Command::View);
            assert_eq!(count(), i + 1);
            assert_eq!(
                reads.load(Ordering::Relaxed),
                (i + 1).min(2) * usize::from(archived)
                    + (i + 1).saturating_sub(2) * usize::from(moved_archived)
            );
        }
    }
}

/// Lists the problem it is set to when the loop is woken for it.
#[derive(Clone, Default)]
struct Lamp(Arc<Mutex<Option<String>>>);

impl Part for Lamp {
    fn id(&self) -> &'static str {
        "lamp"
    }
    fn problem(&self) -> Option<String> {
        self.0.lock().unwrap().clone()
    }
}

/// A poster whose first post waits until the test lets it go.
#[cfg(all(feature = "store", feature = "notify"))]
struct SlowPost {
    go: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    sent: Arc<Mutex<Vec<(String, String)>>>,
}

#[cfg(all(feature = "store", feature = "notify"))]
impl notify::Poster for SlowPost {
    fn id(&self) -> &'static str {
        "slow"
    }
    fn post<'a>(
        &'a self,
        reference: &'a str,
        text: &'a str,
    ) -> notify::Call<'a, Result<(), notify::PostError>> {
        let wait = self.go.lock().unwrap().take();
        self.sent
            .lock()
            .unwrap()
            .push((reference.into(), text.into()));
        Box::pin(async move {
            if let Some(wait) = wait {
                let _ = wait.await;
            }
            Ok(())
        })
    }
}

#[cfg(all(feature = "store", feature = "notify"))]
#[test]
fn notice_followers() {
    use temet_work_core::follow::{Item, Key};
    use temet_work_core::notice::Record;
    use temet_work_core::settings::{Scope, Value};
    use temet_work_core::version::{Guard, Version};

    let at = path("notices");
    let mut world = ankh_added();
    world.apply(&Event::SettingSet {
        scope: Scope::Project(temet_work_core::ids::ProjectId::new("ankh")),
        role: None,
        key: "notify".into(),
        value: Value::Text("env:WATCH_HOOK".into()),
        by: "person".into(),
    });
    let store = store::Fake::holding(world.objects());
    let lamp = Lamp::default();
    let (go, wait) = tokio::sync::oneshot::channel();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let mut posts = notify::Notices::default();
    posts.add(Arc::new(SlowPost {
        go: Mutex::new(Some(wait)),
        sent: Arc::clone(&sent),
    }));
    let inbox = start_every(
        &at,
        world,
        vec![Box::new(lamp.clone()), Box::new(posts)],
        temet_work::Keep::store(Arc::new(store.clone())),
        3_600_000,
    );
    let mut whole = watch(&at);
    let (mut brief, _, first) = summary(&at);
    let listed = |changes: &[Change]| -> Vec<Record> {
        let records = changes.iter().filter_map(|c| match c {
            Change::Put(Item::Notice(r)) => Some(r.clone()),
            _ => None,
        });
        records.collect()
    };
    assert_eq!(listed(&first), [], "nothing is wrong yet");
    let say = |what: Option<&str>| {
        *lamp.0.lock().unwrap() = what.map(String::from);
        inbox
            .blocking_send(temet_work::daemon::Input::Wake("lamp"))
            .unwrap();
    };
    let change = |follower: &mut BufReader<UnixStream>| -> (u64, Change) {
        let line = raw_line(follower, AT_ONCE).expect("a notice change");
        let Ok(Reply::Changed {
            version,
            mut changes,
        }) = serde_json::from_str(&line)
        else {
            panic!("only notice changes are sent: {line}");
        };
        assert_eq!(changes.len(), 1, "{line}");
        (version, changes.remove(0))
    };
    let put = |c: &Change| listed(std::slice::from_ref(c)).pop().expect("a put");

    say(Some("out"));
    let (cursor, began) = change(&mut whole);
    assert_eq!(
        change(&mut brief),
        (cursor, began.clone()),
        "one line for both"
    );
    let out = put(&began);
    assert_eq!((out.text.as_str(), out.version), ("lamp: out", 1));
    say(None);
    let gone = Change::Gone(Key::Notice(out.id.clone()));
    assert_eq!(change(&mut whole), (cursor + 1, gone.clone()));
    assert_eq!(
        change(&mut brief),
        (cursor + 1, gone),
        "within one view interval"
    );
    say(Some("smoking"));
    let smoking = put(&change(&mut whole).1);
    assert_eq!(put(&change(&mut brief).1), smoking);
    assert_ne!(smoking.id, out.id);

    let stream = UnixStream::connect(&*at).expect("connect");
    let mut late = BufReader::new(stream);
    let ask = serde_json::to_string(&request(Command::Watch)).unwrap();
    writeln!(late.get_mut(), "{ask}").unwrap();
    let view = raw_line(&mut late, AT_ONCE).expect("the view");
    assert!(view.starts_with(r#"{"reply":"view","#));
    let (at_cursor, held) = change(&mut late);
    assert_eq!((at_cursor, put(&held)), (cursor + 2, smoking.clone()));
    let (mut late_brief, _, first) = summary(&at);
    assert_eq!(listed(&first), std::slice::from_ref(&smoking));
    say(Some("burning"));
    for follower in [&mut whole, &mut brief, &mut late, &mut late_brief] {
        let (version, told) = change(follower);
        assert_eq!(version, cursor + 3, "the first change after each start");
        assert_eq!((put(&told).id, put(&told).version), (smoking.id.clone(), 2));
    }
    drop((late, late_brief));

    let dismiss = |expect: Option<u64>, client: &str| {
        let mut request = request(Command::DismissNotice {
            id: smoking.id.clone(),
            guard: Guard {
                expect: expect.map(Version::Revision),
                force: false,
            },
        });
        request.client_id = Some(client.into());
        socket::send_prepared(&request, |r| socket::send(&at, r)).unwrap()
    };
    let Reply::Refused {
        conflict: Some(conflict),
        ..
    } = dismiss(Some(1), "vimes-1")
    else {
        panic!("a stale dismissal");
    };
    assert_eq!(conflict.current, Version::Revision(2));
    assert!(
        matches!(dismiss(None, "vimes-2"), Reply::Applied { version, .. }
        if version == Version::Revision(3))
    );
    assert!(matches!(dismiss(Some(3), "vimes-3"), Reply::Refused { .. }));
    let words = |line: String| -> String {
        match serde_json::from_str::<Reply>(&line).expect("a reply") {
            Reply::Progress { progress } => {
                let state = serde_json::to_value(&progress).unwrap()["state"].clone();
                format!("{} {}", progress.id, state.as_str().unwrap())
            }
            Reply::Changed { changes, .. } => {
                assert_eq!(changes, [Change::Gone(Key::Notice(smoking.id.clone()))]);
                "gone".into()
            }
            other => panic!("{other:?}"),
        }
    };
    for follower in [&mut whole, &mut brief] {
        let mut heard: Vec<String> = (0..7)
            .map(|_| words(raw_line(follower, AT_ONCE).expect("a line")))
            .collect();
        let gone = heard.iter().position(|w| w == "gone").expect("dismissed");
        assert!(heard[..gone].contains(&"vimes-2 pending".to_string()));
        heard.remove(gone);
        assert_eq!(
            heard,
            [
                "vimes-1 pending",
                "vimes-1 refused",
                "vimes-2 pending",
                "vimes-2 done",
                "vimes-3 pending",
                "vimes-3 refused",
            ]
        );
    }
    let Reply::Done { text } = timed(&at, Command::Notices { json: false }).0 else {
        panic!("a list");
    };
    assert_eq!(text, "no notices\n");

    let ended = |(_, e): &(u64, Event)| {
        matches!(e, Event::NoticeChanged { change, .. }
            if matches!(&**change, temet_work_core::notice::Change::Ended { id, .. } if *id == smoking.id))
    };
    say(None);
    let began = Instant::now();
    while !store.events().iter().any(ended) {
        assert!(began.elapsed() < AT_ONCE, "a hidden notice ends too");
        std::thread::yield_now();
    }
    store.hold();
    let commits = store.commits().len();
    say(Some("never kept"));
    let began = Instant::now();
    while store.commits().len() == commits {
        assert!(began.elapsed() < AT_ONCE, "a commit that waits");
        std::thread::yield_now();
    }
    *lamp.0.lock().unwrap() = None;
    store.fail_next("no ink");
    store.release();
    while store.loads() == 0 {
        assert!(began.elapsed() < AT_ONCE, "the store is loaded again");
        std::thread::yield_now();
    }
    say(Some("lit"));
    for follower in [&mut whole, &mut brief] {
        let told = change(follower).1;
        assert_eq!(
            put(&told).text,
            "lamp: lit",
            "and nothing of the refused one"
        );
    }
    go.send(()).unwrap();
    let posted = || sent.lock().unwrap().clone();
    while posted().len() < 3 {
        assert!(began.elapsed() < 2 * AT_ONCE, "{:?}", posted());
        std::thread::yield_now();
    }
    let hook = |text: &str| ("env:WATCH_HOOK".to_string(), text.to_string());
    assert_eq!(
        posted(),
        [hook("lamp: out"), hook("lamp: smoking"), hook("lamp: lit")],
        "one post each, and none for an edit, a dismissal or a refused commit"
    );
    both_quiet(&mut whole, &mut brief, raw_line);
}
