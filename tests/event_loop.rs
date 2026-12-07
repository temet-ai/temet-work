//! The daemon's event loop over a real socket, with parts made here: work runs
//! away from the loop, so the socket answers while it runs; a part's service
//! wakes the loop when it has news; a follower gets the view once per change.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use temet_work::daemon::{Daemon, now_ms};
use temet_work::socket;
use temet_work_core::{
    Command, Due, Event, Host, Note, Outcome, Part, Reply, Request, Wake, Work, World,
};

/// What "at once" allows: a reply or a view that waited on a part's work or on
/// a timer's tick (the old loop ticked every 2 s) takes longer, and a machine
/// busy with other builds still answers well inside it. The part's work in
/// these tests blocks until the test lets it go, so the answer coming at all
/// shows the loop did not wait on it.
const AT_ONCE: Duration = Duration::from_secs(1);

/// How long a test waits to see that no view comes. The loop sends a view as
/// soon as its batch ends, so one that was coming would come well inside it;
/// each wait adds this much to the crate's time under the test budget.
const QUIET: Duration = Duration::from_millis(20);

/// A socket path of its own for one test.
fn path(name: &str) -> PathBuf {
    // macOS holds a socket's path to 104 bytes and Linux to 108, which a
    // worktree's build folder alone can use up; one folder per test process
    // keeps /tmp shared safely.
    let near = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("event-loop");
    let long = near.join(format!("{name}.sock")).as_os_str().len() >= 104;
    let dir = if cfg!(target_os = "macos") || long {
        PathBuf::from(format!("/tmp/temet-work-{}-event-loop", std::process::id()))
    } else {
        near
    };
    std::fs::create_dir_all(&dir).expect("test folder");
    let p = dir.join(format!("{name}.sock"));
    let _ = std::fs::remove_file(&p);
    p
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
    let host = Host::new(world, parts);
    let daemon = Daemon::new(host, keep, now_ms);
    let listener = socket::bind(at).expect("bind");
    daemon.take_requests(socket::listen_on_with(
        listener,
        daemon.views(),
        &person_file(at),
    ));
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let _ = runtime.block_on(daemon.run());
    });
}

fn request(command: Command) -> Request {
    Request {
        by: None,
        secret: None,
        person: Some(PERSON.into()),
        relayed: false,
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

#[test]
fn the_first_request_is_answered_while_a_parts_first_read_has_not_finished() {
    let at = path("cold");
    let (go, part) = stuck();
    start(&at, vec![part]);
    let (reply, took) = timed(&at, Command::Status);
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    assert!(took < AT_ONCE, "took {took:?}");
    drop(go);
}

#[test]
fn status_is_answered_at_once_while_a_parts_work_blocks() {
    let at = path("slow");
    let (go, part) = stuck();
    start(&at, vec![part]);
    // Its work has started and blocks; every request is still answered at once.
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

#[test]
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
    // Only the follower's connection, which sends nothing after its first view:
    // nothing else starts a batch.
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
    line_within(&mut follower, Duration::from_secs(2)).expect("the view at once");
    follower
}

/// Reads one line from `follower` within `wait`, or `None`.
fn line_within(follower: &mut BufReader<UnixStream>, wait: Duration) -> Option<String> {
    follower
        .get_ref()
        .set_read_timeout(Some(wait))
        .expect("timeout");
    let mut line = String::new();
    match follower.read_line(&mut line) {
        Ok(n) if n > 0 => Some(line),
        _ => None,
    }
}

#[test]
fn a_follower_gets_the_view_at_once_then_one_per_change_and_none_while_nothing_changes() {
    let at = path("watch");
    start(&at, vec![]);
    let stream = UnixStream::connect(&at).expect("connect");
    let mut writer = stream.try_clone().expect("clone");
    let line = serde_json::to_string(&request(Command::Watch)).expect("json");
    writeln!(writer, "{line}").expect("send");
    let mut follower = BufReader::new(stream);
    let first = line_within(&mut follower, Duration::from_secs(2)).expect("the view at once");
    assert!(matches!(
        serde_json::from_str::<Reply>(&first).expect("a reply"),
        Reply::View { .. }
    ));
    assert_eq!(
        line_within(&mut follower, QUIET),
        None,
        "nothing changed, nothing sent"
    );
    let (reply, _) = timed(&at, Command::Hold);
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    let next = line_within(&mut follower, Duration::from_secs(2)).expect("the view after the hold");
    let Reply::View { view } = serde_json::from_str::<Reply>(&next).expect("a reply") else {
        panic!("{next}")
    };
    assert!(view.held, "the new view shows the hold");
    assert_eq!(line_within(&mut follower, QUIET), None);
}

#[test]
fn two_followers_share_the_one_view_built_for_the_change() {
    let at = path("two-followers");
    start(&at, vec![]);
    let (mut a, mut b) = (watch(&at), watch(&at));
    timed(&at, Command::Hold);
    let (x, y) = (
        line_within(&mut a, Duration::from_secs(2)).expect("a"),
        line_within(&mut b, Duration::from_secs(2)).expect("b"),
    );
    assert_eq!(x, y, "the same line, built once");
}

#[test]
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
    daemon
        .watch_config(file.clone(), one.clone())
        .expect("watched");
    let listener = socket::bind(&at).expect("bind");
    daemon.take_requests(socket::listen_on_with(
        listener,
        daemon.views(),
        &person_file(&at),
    ));
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let _ = runtime.block_on(daemon.run());
    });
    let mut follower = watch(&at);
    // The group goes from the file, and so from the view: it has nothing in
    // the loop, and as it only refines it started no investigation.
    let two = one.replace(group, "");
    std::fs::write(&file, two).expect("write");
    // The watch's first read may land while the file is half written, and its
    // view say so first; the save's own read follows it.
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

#[test]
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

#[test]
fn a_follower_hears_a_workflow_another_client_set() {
    use temet_work_core::ids::{IssueId, ProjectId};
    use temet_work_core::model::IssueWorkflow;
    let at = path("workflow");
    let six = IssueId::new("ankh", "6");
    let synced = Event::IssueSynced {
        issue: six.clone(),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        closed: false,
    };
    start_on(&at, World::replay([&synced]).0, vec![]);
    let mut follower = watch(&at);
    let stages = || {
        Some(vec![
            serde_json::json!({"key": "plan", "prompt": "Sam Vimes plans"}),
        ])
    };
    let set = |runs: bool, at_ms: u64| Command::SetWorkflow {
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
        Reply::Done {
            text: "the workflow of ankh#6 is kept".into()
        }
    );
    let kept = IssueWorkflow {
        issue: six.clone(),
        stages: stages(),
        planned: true,
        runs: true,
        until: None,
        at_ms: 20,
    };
    // The view of the change and the set itself, in either order.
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
    // An older set changes nothing, says so, and is not heard.
    let (reply, _) = timed(&at, set(false, 10));
    let Reply::Done { text } = reply else {
        panic!("{reply:?}")
    };
    assert!(text.contains("nothing changed"), "{text}");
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
}

#[test]
fn a_follower_hears_a_step_another_client_started() {
    use temet_work_core::ids::{IssueId, MachineId};
    use temet_work_core::model::StepKind;
    let at = path("steps");
    let six = IssueId::new("ankh", "6");
    let synced = Event::IssueSynced {
        issue: six.clone(),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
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
    // The view of the change and the step itself, in either order.
    let heard: Vec<Reply> = (0..2)
        .filter_map(|_| line_within(&mut follower, Duration::from_secs(2)))
        .map(|l| serde_json::from_str(&l).expect("a reply"))
        .collect();
    assert!(heard.contains(&reply), "{heard:?}");
    // A second machine's start of the stage is refused, names the step, and
    // is not heard.
    let (refused, _) = timed(&at, start("pseudopolis"));
    let Reply::Refused { why } = refused else {
        panic!("{refused:?}")
    };
    assert!(why.contains("step 1"), "{why}");
    assert_eq!(line_within(&mut follower, QUIET), None);
}

#[test]
fn a_follower_hears_a_note_another_client_wrote() {
    use temet_work_core::ids::{IssueId, MachineId};
    use temet_work_core::model::StepKind;
    let at = path("notes");
    let twelve = IssueId::new("ankh-morpork/watch", "12");
    let synced = Event::IssueSynced {
        issue: twelve.clone(),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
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
    // The view and the step come first; read on until the note is heard.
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
#[test]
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
    // The view of the change and the record itself, in either order.
    let heard: Vec<Reply> = (0..2)
        .filter_map(|_| line_within(&mut follower, Duration::from_secs(2)))
        .map(|l| serde_json::from_str(&l).expect("a reply"))
        .collect();
    assert!(heard.contains(&reply), "{heard:?}");
    // A set at the version read before it is refused and is not heard.
    let (refused, _) = timed(&at, set_milestones(Some(0)));
    let Reply::Refused { why } = refused else {
        panic!("{refused:?}")
    };
    assert!(why.contains("at version 1, not 0"), "{why}");
    assert_eq!(line_within(&mut follower, QUIET), None);
    // The record reads back from the store, with its body.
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

#[test]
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
        let Reply::Refused { why } = reply else {
            panic!("{reply:?}")
        };
        assert!(why.contains("keeps no store"), "{why}");
    }
}

#[test]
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
    // Taken for 50 ms, and never renewed.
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
    // The follower hears the take, then, once its term passes, the lapse:
    // the lease with no holder, at the term it passed.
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
