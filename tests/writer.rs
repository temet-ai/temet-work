//! The writer task, with the store part's fake: a reply leaves only once its
//! batch is committed, the loop goes on applying while a commit is out, the
//! batches queued meanwhile go in one commit, and a commit that fails answers
//! why, starts none of its work and leaves the daemon on what the store holds.

#![cfg(feature = "store")]

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use store::Fake;
use temet_work::Keep;
use temet_work::daemon::{Daemon, Input, now_ms};
use temet_work::socket::Pending;
use temet_work_core::{
    Command, Due, Effect, Event, Host, Note, Outcome, Part, Peer, Reply, Request, Work, World,
};

/// What "at once" allows on a machine busy with other builds.
const AT_ONCE: Duration = Duration::from_secs(2);

/// How long a test waits to see that something does not come.
const A_WHILE: Duration = Duration::from_millis(20);

/// A part that says, at the end of each batch, whether the world it sees is
/// held, and asks for one piece of work each time the world becomes held. The
/// work counts its runs; the part keeps each note it is given. It gives the
/// daemon's time zone, `offset_s` east of UTC, when it has one.
struct Watcher {
    seen: Sender<bool>,
    held: bool,
    ran: Arc<Mutex<usize>>,
    notes: Arc<Mutex<Vec<String>>>,
    offset_s: Option<i32>,
}

impl Part for Watcher {
    fn id(&self) -> &'static str {
        "watcher"
    }
    fn utc_offset_s(&self, _now_ms: u64) -> Option<i32> {
        self.offset_s
    }
    fn due(&mut self, world: &World, _now_ms: u64) -> Due {
        let _ = self.seen.send(world.held);
        let became = world.held && !self.held;
        self.held = world.held;
        if !became {
            return Due::nothing();
        }
        let ran = Arc::clone(&self.ran);
        Due {
            work: vec![Work::blocking(move || {
                *ran.lock().expect("ran") += 1;
            })],
            ..Due::nothing()
        }
    }
    /// Takes a new title for the tracker as work, so a person's refine waits
    /// on it.
    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        match effect {
            Effect::Retitle { .. } => Outcome::later(Work::blocking(|| {})),
            _ => Outcome::NotMine,
        }
    }
    fn settled(&mut self, note: Note, _world: &World, _now_ms: u64) -> Outcome {
        let said = note
            .downcast_ref::<temet_work_core::work::Lost>()
            .map_or_else(|| "ran".to_string(), |lost| lost.0.clone());
        self.notes.lock().expect("notes").push(said);
        Outcome::done()
    }
}

/// A daemon over `fake`, running on a thread of its own, and what its part saw.
struct Running {
    inbox: tokio::sync::mpsc::Sender<Input>,
    seen: Receiver<bool>,
    ran: Arc<Mutex<usize>>,
    notes: Arc<Mutex<Vec<String>>>,
}

impl Running {
    fn new(fake: &Fake) -> Self {
        Self::on(fake, World::default())
    }

    /// A daemon that starts on `world`, which `fake` should hold.
    fn on(fake: &Fake, world: World) -> Self {
        Self::in_zone(fake, world, None)
    }

    /// A daemon that starts on `world`, in a time zone `offset_s` east of UTC
    /// when given: its part gives the zone, as the daemon's own part does.
    fn in_zone(fake: &Fake, world: World, offset_s: Option<i32>) -> Self {
        let (tx, seen) = channel();
        let ran = Arc::new(Mutex::new(0));
        let notes = Arc::new(Mutex::new(Vec::new()));
        let watcher = Watcher {
            seen: tx,
            held: false,
            ran: Arc::clone(&ran),
            notes: Arc::clone(&notes),
            offset_s,
        };
        let host = Host::new(world, vec![Box::new(watcher)]);
        let daemon = Daemon::new(host, Keep::store(Arc::new(fake.clone())), now_ms);
        let inbox = daemon.inbox();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_time()
                .build()
                .expect("runtime");
            let _ = runtime.block_on(daemon.run());
        });
        let running = Self {
            inbox,
            seen,
            ran,
            notes,
        };
        // The first batch, before any request, sees a world not held.
        running.until(false);
        running
    }

    /// Sends a person's `command`; its reply comes on the receiver.
    fn send(&self, command: Command) -> Receiver<Reply> {
        let request = Request {
            by: None,
            secret: None,
            relayed: false,
            person: None,
            command,
        };
        let (pending, reply) = Pending::new(request, Peer::Person);
        self.inbox
            .blocking_send(Input::Request(Box::new(pending)))
            .expect("the loop takes it");
        reply
    }

    /// Waits until a batch ends on a world whose hold is `held`.
    fn until(&self, held: bool) {
        loop {
            match self.seen.recv_timeout(AT_ONCE) {
                Ok(h) if h == held => return,
                Ok(_) => {}
                Err(e) => panic!("no batch ended with held = {held}: {e}"),
            }
        }
    }
}

/// Waits until the writer has called `fake`'s commit `n` times: the part sees
/// a batch end a moment before the writer takes it.
fn called(fake: &Fake, n: usize) {
    let began = std::time::Instant::now();
    while fake.commits().len() < n {
        assert!(began.elapsed() < AT_ONCE, "commits: {:?}", fake.commits());
        std::thread::yield_now();
    }
}

fn done(reply: &Receiver<Reply>) -> String {
    match reply.recv_timeout(AT_ONCE).expect("a reply") {
        Reply::Done { text } => text,
        other => panic!("not done: {other:?}"),
    }
}

fn refused(reply: &Receiver<Reply>) -> String {
    match reply.recv_timeout(AT_ONCE).expect("a reply") {
        Reply::Refused { why } => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_reply_waits_for_its_commit() {
    let fake = Fake::default();
    let daemon = Running::new(&fake);
    fake.hold();
    let reply = daemon.send(Command::Hold);
    daemon.until(true);
    assert_eq!(
        reply.recv_timeout(A_WHILE),
        Err(RecvTimeoutError::Timeout),
        "no reply while its commit is held"
    );
    fake.release();
    assert!(done(&reply).starts_with("held"));
    assert_eq!(fake.events().len(), 1, "{:?}", fake.events());
}

#[test]
fn the_loop_applies_while_a_commit_is_out() {
    let fake = Fake::default();
    let daemon = Running::new(&fake);
    fake.hold();
    let held = daemon.send(Command::Hold);
    daemon.until(true);
    called(&fake, 1);
    assert_eq!(fake.commits(), [1], "the first commit is out");
    let resumed = daemon.send(Command::Resume);
    // The resume is applied while the hold's commit is still out.
    daemon.until(false);
    assert_eq!(fake.commits(), [1]);
    fake.release();
    assert!(done(&held).starts_with("held"));
    assert!(done(&resumed).starts_with("resumed"));
}

#[test]
fn queued_batches_go_in_one_commit() {
    let fake = Fake::default();
    let daemon = Running::new(&fake);
    fake.hold();
    let mut replies = vec![daemon.send(Command::Hold)];
    daemon.until(true);
    called(&fake, 1);
    for (command, held) in [
        (Command::Resume, false),
        (Command::Hold, true),
        (Command::Resume, false),
    ] {
        replies.push(daemon.send(command));
        daemon.until(held);
    }
    // The part sees a batch end a moment before the loop sends it to the
    // writer, so the last one may not be queued yet. The loop ends its
    // batches in turn: once the next has ended, the last was sent.
    let _status = daemon.send(Command::Status);
    daemon.until(false);
    fake.release();
    for reply in &replies {
        done(reply);
    }
    assert_eq!(fake.commits(), [1, 3], "the three queued batches in one");
    let events: Vec<_> = fake.events().into_iter().map(|(_, e)| e).collect();
    use temet_work_core::Event::{Held, Resumed};
    assert_eq!(events, [Held, Resumed, Held, Resumed], "in order");
}

#[test]
fn a_failed_commit_answers_why_and_reloads() {
    let fake = Fake::default();
    let daemon = Running::new(&fake);
    fake.hold();
    let held = daemon.send(Command::Hold);
    daemon.until(true);
    called(&fake, 1);
    // A second batch queues behind the first; it rests on it.
    let resumed = daemon.send(Command::Resume);
    daemon.until(false);
    fake.fail_next("the disk is full");
    fake.release();
    let first = refused(&held);
    assert!(first.contains("the disk is full"), "{first}");
    let second = refused(&resumed);
    assert!(second.contains("the disk is full"), "{second}");
    assert!(fake.events().is_empty(), "nothing kept");

    // The daemon goes on from what the store holds: a world never held. The
    // work the failed batch decided on never ran, and its part heard why.
    let status = done(&daemon.send(Command::Status));
    assert!(!status.starts_with("Held"), "{status}");
    assert_eq!(*daemon.ran.lock().expect("ran"), 0);
    let notes = daemon.notes.lock().expect("notes").clone();
    assert!(
        notes.len() == 1
            && notes[0].contains("not started")
            && notes[0].contains("the disk is full"),
        "{notes:?}"
    );

    // What comes next is kept, and its work runs.
    assert!(done(&daemon.send(Command::Hold)).starts_with("held"));
    let events: Vec<_> = fake.events().into_iter().map(|(_, e)| e).collect();
    assert_eq!(events, [temet_work_core::Event::Held]);
    let began = std::time::Instant::now();
    while *daemon.ran.lock().expect("ran") == 0 {
        assert!(began.elapsed() < AT_ONCE, "the work never ran");
        std::thread::yield_now();
    }
}

#[test]
fn a_command_waiting_on_work_whose_commit_fails_is_answered_why() {
    use temet_work_core::ids::{IssueId, ProjectId};
    let issue = IssueId::new("ankh", "1");
    let mut world = World::default();
    for event in [
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::IssueSynced {
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            closed: false,
        },
    ] {
        world.apply_at(1, &event);
    }
    let fake = Fake::holding(world.objects());
    let daemon = Running::on(&fake, world);
    fake.hold();
    let held = daemon.send(Command::Hold);
    daemon.until(true);
    called(&fake, 1);
    // A person's refine waits on the tracker taking the new title: its work
    // goes out in the next batch, which rests on the hold.
    let refined = daemon.send(Command::Refine {
        issue,
        title: Some("Mend the clock by dusk".into()),
        checks: None,
        send: false,
    });
    daemon.until(true);
    fake.fail_next("the disk is full");
    fake.release();
    let why = refused(&held);
    assert!(why.contains("the disk is full"), "{why}");
    let why = refused(&refined);
    assert!(
        why.contains("the store did not keep") && why.contains("the disk is full"),
        "{why}"
    );
    assert!(
        fake.events().is_empty(),
        "nothing kept: {:?}",
        fake.events()
    );
}

/// A person's finding `n` on `key`, with `text`.
fn noted(key: &str, n: u32, text: &str) -> Event {
    Event::NoteWritten {
        note: temet_work_core::model::Note {
            id: format!("0193a1b2-7c3d-7e4f-8a5b-{n:012x}"),
            issue: temet_work_core::ids::IssueId::new("ankh", key),
            kind: temet_work_core::model::NoteKind::Finding,
            by: None,
            stage: None,
            round: None,
            step: None,
            session: None,
            heads: Default::default(),
            replaces: None,
            at: 0,
            at_ms: 0,
            text: text.into(),
        },
    }
}

#[test]
fn a_repeated_history_read_comes_from_the_cache_until_a_commit_changes_its_issue() {
    use store::Store;
    let fake = Fake::default();
    let keep = Keep::store(Arc::new(fake.clone()));
    let (batches, _) = store::tests::made(vec![
        vec![noted("1", 1, "The lamp oil is watered")],
        vec![noted("1", 2, "The lamp wick is short")],
        vec![noted("1", 3, "The glass is cracked")],
        vec![noted("2", 4, "The lamp post leans")],
    ]);
    let [first, behind, through, elsewhere] = <[_; 4]>::try_from(batches).expect("four");
    let notes = Command::Notes {
        issue: Some(temet_work_core::ids::IssueId::new("ankh", "1")),
        kind: None,
        stage: None,
        search: None,
        project: None,
        after: None,
    };
    let search = Command::Notes {
        issue: None,
        kind: None,
        stage: None,
        search: Some("lamp".into()),
        project: None,
        after: None,
    };
    let read = |c: &Command| {
        store::block_on(keep.history(c.clone()))
            .expect("read")
            .expect("an answer")
    };
    let timeline = Command::Timeline {
        issue: temet_work_core::ids::IssueId::new("ankh", "1"),
        after: None,
    };
    store::block_on(keep.commit(vec![first])).expect("kept");
    assert!(read(&timeline).contains("watered"));
    assert!(read(&notes).contains("watered"));
    assert!(read(&search).contains("watered"));
    // Written behind the daemon's back: the repeats send nothing to the store,
    // so they do not see it.
    store::block_on(fake.commit(vec![behind])).expect("kept");
    assert!(!read(&notes).contains("wick"));
    assert!(!read(&search).contains("wick"));
    // The follower hears the other daemon's issue stream. Its history and
    // every note search must refresh without waiting for a local write.
    keep.followed(&store::contract::Page {
        events: vec![store::contract::Followed {
            cursor: Default::default(),
            at_ms: 2,
            stream: temet_work_core::Stream::Issue(temet_work_core::ids::IssueId::new("ankh", "1")),
            seq: 2,
            daemon: "lancre".into(),
            event: noted("1", 2, "The lamp wick is short"),
        }],
        ..Default::default()
    });
    assert!(read(&timeline).contains("wick"));
    assert!(read(&notes).contains("wick"));
    assert!(read(&search).contains("wick"));
    // A commit through the daemon on the issue drops its answers and every
    // search, so the next reads go to the store.
    store::block_on(keep.commit(vec![through])).expect("kept");
    let again = read(&notes);
    assert!(
        again.contains("wick") && again.contains("cracked"),
        "{again}"
    );
    // A note on another issue drops every search, and not this issue's notes.
    let before = read(&search);
    assert!(!before.contains("leans"), "{before}");
    store::block_on(keep.commit(vec![elsewhere])).expect("kept");
    assert!(read(&search).contains("leans"));
    assert_eq!(read(&notes), again);
}

#[test]
fn scores_are_read_from_the_whole_stored_log_and_kept_from_a_day() {
    let fake = Fake::default();
    let keep = Keep::store(Arc::new(fake.clone()));
    // Logged a second apart from 14 Nov 2023, 22:13:21 UTC, which is 15 Nov,
    // 00:13:21 in the daemon's zone, two hours east of UTC.
    let (batches, world) = store::tests::made(vec![
        vec![noted("1", 1, "The lamp oil is watered")],
        vec![noted("2", 2, "The lamp post leans")],
    ]);
    store::block_on(keep.commit(batches)).expect("kept");
    let daemon = Running::in_zone(&fake, world, Some(7_200));
    let scores = |by, since: Option<&str>| Command::Scores {
        by,
        since: since.map(Into::into),
    };
    let text = done(&daemon.send(scores(None, None)));
    assert!(
        text.starts_with("scores by stage\nissues:\n  all  n=2"),
        "{text}"
    );
    // 15 Nov starts at 14 Nov, 22:00 UTC in the daemon's zone, before both
    // events; in UTC it would start after them.
    let text = done(&daemon.send(scores(
        Some(temet_work_core::scores::By::Project),
        Some("2023-11-15"),
    )));
    assert!(text.contains("issues:\n  ankh  n=2"), "{text}");
    // 16 Nov starts after both, in the daemon's zone and in UTC.
    let text = done(&daemon.send(scores(None, Some("2023-11-16"))));
    assert!(text.contains("issues:\n  none\nsteps:\n  none"), "{text}");
    let why = refused(&daemon.send(scores(None, Some("16 Nov"))));
    assert!(why.contains("YYYY-MM-DD"), "{why}");
}
