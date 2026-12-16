//! The writer task, with the store part's fake: a reply leaves only once its batch is
//! committed, batches queued meanwhile go in one commit, and a commit that fails
//! answers why and starts none of its work.

#![cfg(feature = "store")]

use crate::each;
#[cfg(feature = "tracker")]
use crate::reports;
use crate::rota;
use temet_work_core::Commands as _;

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

/// A part that says at the end of each batch whether the world is held, asks for one
/// counted piece of work each time it becomes held, keeps each note it is given, and
/// gives the daemon's time zone, `offset_s` east of UTC, when it has one.
struct Watcher {
    seen: Sender<bool>,
    scheduled: Sender<u64>,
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
            Effect::RunSchedule { run, .. } if run.work.action.on_machine() => {
                let tx = self.scheduled.clone();
                let id = run.id;
                Outcome::later(Work::blocking(move || {
                    tx.send(id).expect("schedule observed");
                }))
            }
            Effect::StartAgent { .. } => {
                let ran = Arc::clone(&self.ran);
                Outcome::later(Work::blocking(move || *ran.lock().unwrap() += 1))
            }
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
    news: tokio::sync::broadcast::Receiver<Arc<str>>,
    progress: tokio::sync::broadcast::Receiver<Option<Arc<str>>>,
    inbox: tokio::sync::mpsc::Sender<Input>,
    seen: Receiver<bool>,
    scheduled: Receiver<u64>,
    ran: Arc<Mutex<usize>>,
    notes: Arc<Mutex<Vec<String>>>,
    stopper: tokio::sync::oneshot::Sender<()>,
    thread: std::thread::JoinHandle<()>,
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
        Self::with_clock(fake, world, offset_s, now_ms)
    }

    fn with_clock(fake: &Fake, world: World, offset_s: Option<i32>, clock: fn() -> u64) -> Self {
        Self::with_parts(fake, world, offset_s, clock, Vec::new())
    }

    fn with_parts(
        fake: &Fake,
        world: World,
        offset_s: Option<i32>,
        clock: fn() -> u64,
        more: Vec<Box<dyn Part>>,
    ) -> Self {
        let (tx, seen) = channel();
        let (starts, scheduled) = channel();
        let held = world.held;
        let ran = Arc::new(Mutex::new(0));
        let notes = Arc::new(Mutex::new(Vec::new()));
        let watcher = Watcher {
            seen: tx,
            scheduled: starts,
            held,
            ran: Arc::clone(&ran),
            notes: Arc::clone(&notes),
            offset_s,
        };
        let mut parts: Vec<Box<dyn Part>> =
            vec![Box::new(watcher), Box::new(rota::Rota::default())];
        parts.extend(more);
        let host = Host::new(world, parts);
        let daemon = Daemon::new(host, Keep::store(Arc::new(fake.clone())), clock);
        let inbox = daemon.inbox();
        let news = daemon.views().news();
        let progress = daemon.views().progress();
        let (stopper, stopped) = tokio::sync::oneshot::channel();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_time()
                .build()
                .expect("runtime");
            runtime.block_on(async {
                tokio::select! {
                    _ = daemon.run() => {}
                    Ok(()) = stopped => {}
                }
            });
        });
        let running = Self {
            news,
            progress,
            inbox,
            seen,
            scheduled,
            ran,
            notes,
            stopper,
            thread,
        };
        running.until(held);
        running
    }

    /// Ends the daemon, so it writes nothing beside the next one on its store.
    fn stop(self) {
        self.stopper.send(()).expect("the daemon runs");
        self.thread.join().expect("the daemon's thread ends");
    }

    /// Sends a person's `command`; its reply comes on the receiver.
    fn send(&self, command: Command) -> Receiver<Reply> {
        let request = Request {
            client_id: Some(command.name().replace(' ', "-")),
            by: None,
            secret: None,
            relayed: false,
            read_only: false,
            person: None,
            command,
        };
        let (pending, reply) = Pending::new(request, Peer::Person);
        self.inbox
            .blocking_send(Input::Request(Box::new(pending)))
            .expect("the loop takes it");
        reply
    }

    fn transition(&mut self, id: &str) -> temet_work_core::follow::CommandState {
        let line = self
            .progress
            .try_recv()
            .expect("progress is available")
            .expect("not lagged");
        let Reply::Progress { progress } = serde_json::from_str(&line).unwrap() else {
            panic!("{line}");
        };
        assert_eq!(progress.id, id);
        progress.state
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

/// Waits until a commit has kept an event that `is` picks, so that commit can no longer
/// take a failure set for the next one.
fn kept(fake: &Fake, is: impl Fn(&Event) -> bool) {
    let began = std::time::Instant::now();
    while !fake.events().iter().any(|(_, e)| is(e)) {
        assert!(began.elapsed() < AT_ONCE, "events: {:?}", fake.events());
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
        Reply::Refused { why, .. } => why,
        other => panic!("not refused: {other:?}"),
    }
}

fn a_reply_waits_for_its_commit() {
    let fake = Fake::default();
    use temet_work_core::follow::CommandState;
    let mut daemon = Running::new(&fake);
    fake.hold();
    let reply = daemon.send(Command::Hold);
    daemon.until(true);
    assert_eq!(daemon.transition("hold"), CommandState::Pending);
    assert!(daemon.progress.try_recv().is_err());
    assert_eq!(
        reply.recv_timeout(A_WHILE),
        Err(RecvTimeoutError::Timeout),
        "no reply while its commit is held"
    );
    fake.release();
    assert!(done(&reply).starts_with("held"));
    assert_eq!(daemon.transition("hold"), CommandState::Done);
    assert!(daemon.progress.try_recv().is_err());
    assert_eq!(fake.events().len(), 1, "{:?}", fake.events());
}

fn the_loop_applies_while_a_commit_is_out() {
    let fake = Fake::default();
    let daemon = Running::new(&fake);
    fake.hold();
    let held = daemon.send(Command::Hold);
    daemon.until(true);
    called(&fake, 1);
    assert_eq!(fake.commits(), [1], "the first commit is out");
    let resumed = daemon.send(Command::Resume);
    daemon.until(false);
    assert_eq!(fake.commits(), [1]);
    fake.release();
    assert!(done(&held).starts_with("held"));
    assert!(done(&resumed).starts_with("resumed"));
}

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
    let refused_resume = daemon.send(Command::Resume);
    daemon.until(false);
    let _status = daemon.send(Command::Status);
    fake.release();
    for reply in &replies {
        done(reply);
    }
    refused(&refused_resume);
    assert_eq!(fake.commits(), [1, 3], "the three queued batches in one");
    let events: Vec<_> = fake.events().into_iter().map(|(_, e)| e).collect();
    use temet_work_core::Event::{Held, Resumed};
    assert_eq!(events, [Held, Resumed, Held, Resumed], "in order");
}

fn a_named_run_waits_for_commit() {
    use temet_work_core::follow::CommandState;
    use temet_work_core::ids::{GroupId, IssueId, MilestoneId, ProjectId};
    use temet_work_core::milestone_run::Action;
    use temet_work_core::version::{Guard, Version};
    let project = ProjectId::new("watch");
    let milestone = MilestoneId::new("2");
    let key = (project.clone(), milestone.clone());
    let change = |action, name: Option<&str>| Event::MilestoneRunSet {
        project: project.clone(),
        milestone: milestone.clone(),
        action,
        until: None,
        until_stage: name.map(str::to_owned),
    };
    let (world, _) = World::replay(&[
        Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Watch".into(),
            projects: vec![project.clone()],
            areas: vec![],
            milestones: vec![],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        change(Action::Run, Some("plan")),
        change(Action::Pause, None),
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("watch", "12"),
            title: "Light lamps".into(),
            milestone: Some(milestone.clone()),
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
    ]);
    let fake = Fake::holding(world.objects());
    let run = Command::RunMilestone {
        guard: Guard {
            expect: Some(Version::Revision(2)),
            force: false,
        },
        project,
        milestone,
        until: Some("plan-review".into()),
        at_ms: None,
    };
    let id = run.name().replace(' ', "-");
    let mut probe = world.clone();
    let accepted = world.versioned_events(None, &run).unwrap();
    assert!(matches!(
        probe.apply(&accepted[0]).as_slice(),
        [Effect::StartAgent { .. }]
    ));
    let mut daemon = Running::on(&fake, world);
    let mut follower = daemon.progress.resubscribe();
    let read = daemon.send(Command::Version {
        target: run.version_target().unwrap(),
    });
    assert!(matches!(
        read.recv_timeout(AT_ONCE)
            .expect("the opening batch is kept"),
        Reply::Version {
            version: Version::Revision(2)
        }
    ));
    let opened = fake.commits().len();
    fake.hold();
    let reply = daemon.send(run);
    called(&fake, opened + 1);
    assert_eq!(fake.commits()[opened..], [1], "only the run's batch is out");
    assert_eq!(daemon.transition(&id), CommandState::Pending);
    assert!(
        daemon.progress.try_recv().is_err(),
        "no end while its commit is held"
    );
    assert!(reply.try_recv().is_err());
    fake.fail_next("no room for the milestone");
    fake.release();
    assert_eq!(
        refused(&reply),
        "not done, because the store did not keep it: no room for the milestone",
        "its own commit failed, not one before it"
    );
    let final_state = daemon.transition(&id);
    assert!(matches!(final_state, CommandState::Refused { .. }));
    for expected in [CommandState::Pending, final_state] {
        let line = follower.try_recv().unwrap().unwrap();
        let Reply::Progress { progress } = serde_json::from_str(&line).unwrap() else {
            panic!("{line}")
        };
        assert_eq!(progress.id, id);
        assert_eq!(progress.state, expected);
    }
    for progress in [&mut daemon.progress, &mut follower] {
        assert!(progress.try_recv().is_err(), "the run ends once");
    }
    let stored = store::tests::loaded(&fake).unwrap();
    assert_eq!(
        stored.milestone_runs[&key].until_stage.as_deref(),
        Some("plan")
    );
    assert_eq!(stored.milestone_runs[&key].revision, 2);
    assert_eq!(*daemon.ran.lock().unwrap(), 0);
    let refused_kind = std::mem::discriminant(&accepted[0]);
    assert!(
        fake.events()
            .iter()
            .all(|(_, e)| std::mem::discriminant(e) != refused_kind),
        "the refused run is not kept; the reloaded daemon may keep what it finds itself"
    );
}

fn a_failed_commit_answers_why_and_reloads() {
    let fake = Fake::default();
    use temet_work_core::follow::CommandState;
    let mut daemon = Running::new(&fake);
    fake.hold();
    let held = daemon.send(Command::Hold);
    daemon.until(true);
    called(&fake, 1);
    let while_held = daemon.send(rota::roster());
    let resumed = daemon.send(Command::Resume);
    daemon.until(false);
    let after_resume = daemon.send(rota::roster());
    assert_eq!(
        while_held.recv_timeout(A_WHILE),
        Err(RecvTimeoutError::Timeout)
    );
    assert_eq!(
        after_resume.recv_timeout(A_WHILE),
        Err(RecvTimeoutError::Timeout)
    );
    assert_eq!(daemon.transition("hold"), CommandState::Pending);
    assert_eq!(daemon.transition("resume"), CommandState::Pending);
    fake.fail_next("the disk is full");
    fake.release();
    let first = refused(&held);
    assert!(first.contains("the disk is full"), "{first}");
    let second = refused(&resumed);
    assert!(second.contains("the disk is full"), "{second}");
    for reply in [while_held, after_resume] {
        assert!(refused(&reply).contains("the disk is full"));
    }
    assert!(fake.events().is_empty(), "nothing kept");
    let Reply::Changed { changes, .. } = daemon.send(rota::roster()).recv_timeout(AT_ONCE).unwrap()
    else {
        panic!("no fresh list after reload");
    };
    assert_eq!(rota::only_title(&changes), "Dawn");
    assert_eq!(fake.commits(), [1]);

    for id in ["hold", "resume"] {
        assert!(
            matches!(daemon.transition(id), CommandState::Refused { why, conflict: None }
            if why == "the store did not keep the command")
        );
    }
    let status = done(&daemon.send(Command::Status));
    assert!(
        daemon.progress.try_recv().is_err(),
        "a read sends no progress"
    );
    assert!(!status.starts_with("Held"), "{status}");
    assert_eq!(*daemon.ran.lock().expect("ran"), 0);
    let notes = daemon.notes.lock().expect("notes").clone();
    assert!(
        notes.len() == 1
            && notes[0].contains("not started")
            && notes[0].contains("the disk is full"),
        "{notes:?}"
    );

    assert!(done(&daemon.send(Command::Hold)).starts_with("held"));
    let events: Vec<_> = fake.events().into_iter().map(|(_, e)| e).collect();
    assert_eq!(events, [temet_work_core::Event::Held]);
    let began = std::time::Instant::now();
    while *daemon.ran.lock().expect("ran") == 0 {
        assert!(began.elapsed() < AT_ONCE, "the work never ran");
        std::thread::yield_now();
    }
}

fn an_event_run_stays_behind_the_commit_of_its_notice() {
    use temet_work_core::{
        ids::ProjectId,
        repository_change::{Detail, Ticket},
    };
    let mut world = World::default();
    let project = ProjectId::new("watch");
    world.apply_at(
        1,
        &Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
    );
    world.apply_at(
        2,
        &Event::ProjectFileRead {
            project: project.clone(),
            commit: "abc123def4567890".into(),
            text: None,
            briefs: [(
                temet_work_core::flow::FILE.into(),
                "[[schedule]]\nname='bell'\non='closed'\nrun='ring'".into(),
            )]
            .into(),
        },
    );
    let fake = Fake::holding(world.objects());
    let daemon = Running::on(&fake, world);
    fake.hold();
    let emit = || Command::Emit {
        project: project.clone(),
        detail: Detail::Closed(Ticket {
            number: "12".into(),
            milestone: None,
        }),
    };
    let reply = daemon.send(emit());
    called(&fake, 1);
    assert!(daemon.scheduled.try_recv().is_err());
    fake.fail_next("the cellar is flooded");
    fake.release();
    assert!(refused(&reply).contains("the cellar is flooded"));
    assert!(fake.events().is_empty());
    done(&daemon.send(Command::Status));
    assert!(daemon.scheduled.try_recv().is_err());
    done(&daemon.send(emit()));
    one_scheduled_run(&daemon, &fake);
    let events = fake.events();
    assert_eq!(
        events
            .iter()
            .filter(|(_, e)| matches!(e, Event::RepositoryChanged { .. }))
            .count(),
        1
    );
}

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
            labels: None,
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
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
        store::block_on(keep.history(c.clone(), Default::default()))
            .expect("read")
            .expect("an answer")
    };
    let timeline = Command::Timeline {
        json: false,
        before: None,
        issue: temet_work_core::ids::IssueId::new("ankh", "1"),
        after: None,
    };
    store::block_on(keep.commit(vec![first])).expect("kept");
    assert!(read(&timeline).contains("watered"));
    assert!(read(&notes).contains("watered"));
    assert!(read(&search).contains("watered"));
    store::block_on(fake.commit(vec![behind])).expect("kept");
    assert!(!read(&notes).contains("wick"));
    assert!(!read(&search).contains("wick"));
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
    store::block_on(keep.commit(vec![through])).expect("kept");
    let again = read(&notes);
    assert!(
        again.contains("wick") && again.contains("cracked"),
        "{again}"
    );
    let before = read(&search);
    assert!(!before.contains("leans"), "{before}");
    store::block_on(keep.commit(vec![elsewhere])).expect("kept");
    assert!(read(&search).contains("leans"));
    assert_eq!(read(&notes), again);
}

fn scores_are_read_from_the_whole_stored_log_and_kept_from_a_day() {
    let fake = Fake::default();
    let keep = Keep::store(Arc::new(fake.clone()));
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
    let text = done(&daemon.send(scores(
        Some(temet_work_core::scores::By::Project),
        Some("2023-11-15"),
    )));
    assert!(text.contains("issues:\n  ankh  n=2"), "{text}");
    let text = done(&daemon.send(scores(None, Some("2023-11-16"))));
    assert!(text.contains("issues:\n  none\nsteps:\n  none"), "{text}");
    let why = refused(&daemon.send(scores(None, Some("16 Nov"))));
    assert!(why.contains("YYYY-MM-DD"), "{why}");
}

fn a_trend_read_folds_the_log_as_scores_does() {
    use temet_work_core::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
    use temet_work_core::model::Role;
    use temet_work_core::scores::Scorer;
    use temet_work_core::trend::{self, DAY_MS};
    let ankh = ProjectId::new("ankh");
    let issue = IssueId::new("ankh", "1");
    let (batches, _) = store::tests::made(vec![vec![
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ankh],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::AgentStarted {
            agent: AgentId::new("author-1"),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(issue),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: Some("fake".into()),
            model: Some("hex".into()),
            session_id: None,
            effort: Some("high".into()),
            brief: Some("brief-author".into()),
            base: None,
            issue_text: None,
        },
    ]]);
    let mut scorer = Scorer::new(Default::default());
    let mut last_ms = 0;
    for b in &batches {
        for (at, e) in &b.events {
            scorer.apply(*at, e);
            last_ms = *at;
        }
    }
    let (_, steps) = scorer.score();
    assert!(!steps.is_empty(), "the author's start is a step");
    let fake = Fake::default();
    let keep = Keep::store(Arc::new(fake));
    store::block_on(keep.commit(batches)).expect("kept");
    let now_ms = last_ms + DAY_MS;
    let since_ms = now_ms - 37 * DAY_MS;
    let read =
        store::block_on(keep.trends(Default::default(), since_ms, "rounds_after".into(), now_ms))
            .expect("read")
            .expect("a store gives a read");
    assert_eq!(read, trend::read(&steps, "rounds_after", now_ms));
    assert_eq!(read.at_ms, now_ms);
    assert_eq!(read.measure, "rounds_after");
    assert_eq!(read.groups.len(), 1, "{read:?}");
    assert_eq!(read.groups[0].stage, "author");
    assert_eq!(read.groups[0].count, 1);
    let later = store::block_on(keep.trends(
        Default::default(),
        last_ms + 1,
        "rounds_after".into(),
        now_ms,
    ))
    .expect("read")
    .expect("a read");
    assert!(later.groups.is_empty(), "{later:?}");
    let none = store::block_on(Keep::nothing().trends(
        Default::default(),
        since_ms,
        "rounds_after".into(),
        now_ms,
    ))
    .expect("no error");
    assert_eq!(none, None);
}

fn an_analysts_store_reads_leave_out_the_holdouts_notes_and_a_cases_hidden_test() {
    use temet_work::writer::Hidden;
    use temet_work_core::cases::{Case, CaseBody};
    use temet_work_core::ids::{IssueId, ProjectId};
    use temet_work_core::{Batch, Object, ObjectKey};
    let ankh = ProjectId::new("ankh");
    let fake = Fake::default();
    let keep = Keep::store(Arc::new(fake));
    let (mut batches, _) = store::tests::made(vec![vec![
        noted("1", 1, "The lamp of the working set"),
        noted("2", 2, "The lamp of the holdout"),
    ]]);
    let mut cases = Batch::default();
    let case = Case {
        tests: vec!["tests/bell.rs".into()],
        ..Case::listed(&ankh, "1", Some("57".into()), 0)
    };
    cases.changes.put.insert(
        ObjectKey::Case(ankh.clone(), "1".into()),
        Object::Case(case),
    );
    cases.changes.put.insert(
        ObjectKey::CaseBody(ankh.clone(), "1".into()),
        Object::CaseBody(CaseBody {
            diff: Some(
                "diff --git a/src/bell.rs b/src/bell.rs\n+ring\n\
                 diff --git a/tests/bell.rs b/tests/bell.rs\n+assert the bell rang\n"
                    .into(),
            ),
            text: None,
        }),
    );
    batches.push(cases);
    store::block_on(keep.commit(batches)).expect("kept");
    let analyst = Hidden {
        issues: [IssueId::new("ankh", "2")].into(),
        analyst: true,
    };
    let read = |c: Command, hidden: Hidden| {
        store::block_on(keep.history(c, hidden))
            .expect("read")
            .expect("an answer")
    };
    let search = Command::Notes {
        issue: None,
        kind: None,
        stage: None,
        search: Some("lamp".into()),
        project: None,
        after: None,
    };
    let theirs = read(search.clone(), analyst.clone());
    assert!(theirs.contains("of the working set"), "{theirs}");
    assert!(!theirs.contains("of the holdout"), "{theirs}");
    let a_persons = read(search, Hidden::default());
    assert!(a_persons.contains("of the holdout"), "{a_persons}");
    for json in [false, true] {
        let case = Command::Cases {
            project: ankh.clone(),
            holdout: false,
            case: Some("1".into()),
            json,
        };
        let theirs = read(case.clone(), analyst.clone());
        assert!(theirs.contains("src/bell.rs"), "{theirs}");
        assert!(!theirs.contains("tests/bell.rs"), "{theirs}");
        assert!(!theirs.contains("assert the bell rang"), "{theirs}");
        let a_persons = read(case, Hidden::default());
        assert!(a_persons.contains("assert the bell rang"), "{a_persons}");
    }
}

#[test]
fn the_writer_commits_in_batches_and_answers_after_the_commit() {
    each::cases!(
        workflow_news_waits_for_the_whole_commit,
        a_reply_waits_for_its_commit,
        ordering_waits_for_the_commit_and_does_not_lose_a_winning_move,
        the_loop_applies_while_a_commit_is_out,
        queued_batches_go_in_one_commit,
        a_failed_commit_answers_why_and_reloads,
        a_named_run_waits_for_commit,
        only_a_committed_schedule_starts,
        an_event_run_stays_behind_the_commit_of_its_notice,
        a_command_waiting_on_work_whose_commit_fails_is_answered_why,
    );
}

#[test]
fn runs_use_the_issues_steps_and_refuse_an_unknown_issue() {
    use temet_work_core::ids::IssueId;
    let fake = Fake::default();
    let keep = Keep::store(Arc::new(fake.clone()));
    let (batches, world) = store::tests::made(store::tests::batches());
    store::block_on(keep.commit(batches)).expect("kept");
    let daemon = Running::on(&fake, world);
    let runs = |key: &str| Command::Runs {
        issue: IssueId::new("ankh", key),
    };
    let stages = |reply: &Receiver<Reply>| match reply.recv_timeout(AT_ONCE).expect("a reply") {
        Reply::Runs { issue, stages } => (issue, stages),
        other => panic!("not runs: {other:?}"),
    };
    assert_eq!(fake.runs_reads(), 0);
    let (issue, first) = stages(&daemon.send(runs("12")));
    assert_eq!(issue, IssueId::new("ankh", "12"));
    assert_eq!(first.len(), 4, "{first:?}");
    let why = refused(&daemon.send(runs("99")));
    assert!(why.contains("ankh#99"), "{why}");
    assert_eq!(fake.runs_reads(), 0);
}

#[test]
fn the_writers_store_reads() {
    let mut calls = Vec::new();
    let fetch = |key: String| -> temet_work::writer::Kept<Option<Reply>> {
        calls.push(key.clone());
        Box::pin(async move {
            Ok(Some(Reply::Text {
                project: temet_work_core::ids::ProjectId::new("watch"),
                text: match key.as_str() {
                    "a" => Some("first last".into()),
                    "b" => Some("middle".into()),
                    _ => None,
                },
                key,
                version: 1,
                at_ms: 0,
            }))
        })
    };
    let reads = vec![("a".into(), 0..5), ("b".into(), 0..6), ("a".into(), 6..10)];
    assert_eq!(
        store::block_on(temet_work::writer::as_read(reads, fetch)).unwrap(),
        "first\nmiddle\nlast"
    );
    assert_eq!(calls, ["a", "b"]);
    let missing = store::block_on(temet_work::writer::as_read(
        vec![("missing".into(), 0..1)],
        |_| Box::pin(async { Ok(None) }),
    ))
    .unwrap_err();
    assert!(missing.contains("unavailable"));
    let fake = Fake::default();
    let daemon = Running::new(&fake);
    let denied = daemon.send(Command::NotesAsRead {
        issue: temet_work_core::ids::IssueId::new("watch", "12"),
        step: 2,
    });
    assert!(refused(&denied).contains("no step"));
    assert!(fake.commits().is_empty());
    each::cases!(
        a_repeated_history_read_comes_from_the_cache_until_a_commit_changes_its_issue,
        scores_are_read_from_the_whole_stored_log_and_kept_from_a_day,
        a_trend_read_folds_the_log_as_scores_does,
        an_analysts_store_reads_leave_out_the_holdouts_notes_and_a_cases_hidden_test,
    );
}

/// A project whose bells ring each hour.
fn bells() -> World {
    let mut world = World::default();
    world.apply(&Event::ProjectAdded {
        project: temet_work_core::ids::ProjectId::new("watch"),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    world.apply(&Event::PersonalSchedulesSet {
        definitions: temet_work_core::schedule::personal(
            &"[[schedule]]\nproject='watch'\nname='bells'\nevery='hour'\nrun='ring'"
                .parse()
                .unwrap(),
        )
        .unwrap(),
    });
    world
}

fn only_a_committed_schedule_starts() {
    let mut world = bells();
    world.apply(&Event::Held);
    let fake = Fake::holding(world.objects());
    let daemon = Running::with_clock(&fake, world, None, || 3_600_000);
    fake.fail_next("the disk is full");
    assert!(refused(&daemon.send(Command::Resume)).contains("disk is full"));
    daemon.until(true);
    assert!(daemon.scheduled.try_recv().is_err());
    assert!(fake.events().is_empty());
    fake.hold();
    let resumed = daemon.send(Command::Resume);
    daemon.until(false);
    assert!(daemon.scheduled.try_recv().is_err());
    fake.release();
    done(&resumed);
    one_scheduled_run(&daemon, &fake);
}

#[test]
fn schedule_run_now_uses_the_queue() {
    use temet_work_core::{ids::ProjectId, schedule::Verb};
    let run_now = || Command::Schedule {
        project: ProjectId::new("watch"),
        verb: Verb::Run {
            name: "bells".into(),
        },
    };
    let world = bells();
    let fake = Fake::holding(world.objects());
    let daemon = Running::with_clock(&fake, world, None, || 1);
    kept(&fake, |e| {
        matches!(e, Event::ScheduleChanged { change, .. }
            if matches!(**change, temet_work_core::schedule::Change::Enabled { .. }))
    });
    fake.fail_next("the disk is full");
    assert!(refused(&daemon.send(run_now())).contains("the disk is full"));
    assert!(daemon.scheduled.try_recv().is_err());
    let commits = fake.commits().len();
    fake.hold();
    let asked = daemon.send(run_now());
    called(&fake, commits + 1);
    assert!(daemon.scheduled.try_recv().is_err());
    assert!(asked.try_recv().is_err(), "the answer waits for the commit");
    fake.release();
    let said = done(&asked);
    assert!(said.ends_with("of bells is starting"), "{said}");
    one_scheduled_run(&daemon, &fake);
    let again = done(&daemon.send(run_now()));
    assert!(again.starts_with("one run of bells waits"), "{again}");
    assert!(daemon.scheduled.recv_timeout(A_WHILE).is_err());
}

fn one_scheduled_run(daemon: &Running, fake: &Fake) {
    let started = daemon.scheduled.recv_timeout(AT_ONCE).unwrap();
    let requests: Vec<_> = fake
        .events()
        .into_iter()
        .filter_map(|(_, e)| {
            if let Event::ScheduleChanged { change, .. } = e
                && let temet_work_core::schedule::Change::Requested { id } = *change
            {
                return Some(id);
            }
            None
        })
        .collect();
    assert_eq!(requests, [started]);
    assert_eq!(fake.events().iter().filter(|(_,e)|matches!(e,Event::ScheduleChanged{change,..} if matches!(**change,temet_work_core::schedule::Change::Placed{..}))).count(),1);
    done(&daemon.send(Command::Status));
    assert!(daemon.scheduled.try_recv().is_err());
}

fn ordering_waits_for_the_commit_and_does_not_lose_a_winning_move() {
    use store::Store;
    use temet_work_core::follow::CommandState;
    use temet_work_core::ids::ProjectId;
    use temet_work_core::records::{Order, Position};
    use temet_work_core::version::Version;
    let project = ProjectId::new("watch");
    let fake = Fake::default();
    let (initial, world) = store::tests::made(vec![vec![Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: "city/watch".into(),
        code_host: Some("other".into()),
        repo: Some("city/code".into()),
    }]]);
    store::block_on(fake.commit(initial)).unwrap();
    let mut daemon = Running::on(&fake, world);
    let movement = |position, version| Command::Order {
        project: project.clone(),
        edit: Order {
            milestone: 2,
            issue: Some(12),
            position,
            members: vec![9, 12],
        },
        expect: Some(version),
    };
    let first = movement(Position::Before(9), 0);
    let read = Command::Version {
        target: first.version_target().unwrap(),
    };
    let version = |daemon: &Running| match daemon.send(read.clone()).recv_timeout(AT_ONCE).unwrap()
    {
        Reply::Version {
            version: Version::Order { revision, repo },
        } => {
            assert_eq!(repo, "fake:city/watch");
            revision
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(version(&daemon), 0);
    fake.hold();
    let reply = daemon.send(first);
    called(&fake, 2);
    assert_eq!(daemon.transition("order"), CommandState::Pending);
    assert!(daemon.progress.try_recv().is_err());
    assert!(reply.try_recv().is_err());
    fake.release();
    assert!(
        matches!(reply.recv_timeout(AT_ONCE).unwrap(),Reply::Records{records,..} if records[0].body==Some(serde_json::json!([12,9])))
    );
    assert_eq!(daemon.transition("order"), CommandState::Done);
    let stale = daemon.send(movement(Position::End, 0));
    assert!(
        matches!(stale.recv_timeout(AT_ONCE).unwrap(),Reply::Refused{conflict:Some(c),..} if c.current==Version::Revision(1))
    );
    assert_eq!(daemon.transition("order"), CommandState::Pending);
    assert!(
        matches!(daemon.transition("order"),CommandState::Refused{conflict:Some(c),..} if c.current==Version::Revision(1))
    );
    fake.hold();
    let failed = daemon.send(movement(Position::End, 1));
    called(&fake, 3);
    assert_eq!(daemon.transition("order"), CommandState::Pending);
    fake.fail_next("no space for order");
    fake.release();
    assert!(refused(&failed).contains("no space for order"));
    assert!(matches!(
        daemon.transition("order"),
        CommandState::Refused { why, conflict: None } if why == "the store did not keep the command"
    ));
    assert_eq!(version(&daemon), 1);
    assert_eq!(
        fake.events()
            .iter()
            .filter(|(_, e)| matches!(e, Event::RecordSet { .. }))
            .count(),
        1
    );
}

fn workflow_news_waits_for_the_whole_commit() {
    use store::Store;
    use temet_work_core::follow::CommandState;
    use temet_work_core::ids::IssueId;
    use temet_work_core::workflow::{Edit, Member};
    let root = IssueId::new("watch", "12");
    let blocker = IssueId::new("watch", "7");
    for fail in [false, true] {
        let fake = Fake::default();
        let issues = [&root, &blocker].map(|id| Event::IssueSynced {
            issue: id.clone(),
            title: "Patrol the gate".into(),
            labels: None,
            milestone: None,
            depends_on: if id == &root {
                vec![blocker.clone()]
            } else {
                vec![]
            },
            order: 1,
            from_outside: false,
            closed: false,
        });
        let (initial, world) = store::tests::made(vec![issues.into()]);
        store::block_on(fake.commit(initial)).unwrap();
        let mut daemon = Running::on(&fake, world);
        let edit = Edit {
            issue: root.clone(),
            runs: false,
            chain: true,
            stop: Default::default(),
        };
        let preview = daemon
            .send(Command::PreviewWorkflow { edit: edit.clone() })
            .recv_timeout(AT_ONCE)
            .unwrap();
        let Reply::Workflow { workflows } = preview else {
            panic!("{preview:?}")
        };
        assert_eq!(workflows.len(), 2);
        assert_eq!(fake.commits(), [1]);
        assert!(daemon.news.try_recv().is_err() && daemon.progress.try_recv().is_err());
        fake.hold();
        let reply = daemon.send(Command::ApplyWorkflow {
            edit,
            members: workflows
                .into_iter()
                .map(|w| Member {
                    issue: w.issue,
                    expect: Some(w.at_ms),
                })
                .collect(),
            force: false,
        });
        called(&fake, 2);
        assert_eq!(daemon.transition("apply_workflow"), CommandState::Pending);
        assert!(reply.try_recv().is_err());
        assert!(daemon.news.try_recv().is_err() && daemon.progress.try_recv().is_err());
        if fail {
            fake.fail_next("the disk is full");
        }
        fake.release();
        if fail {
            assert!(refused(&reply).contains("disk is full"));
            assert!(matches!(
                daemon.transition("apply_workflow"),
                CommandState::Refused { .. }
            ));
            let read = daemon.send(Command::Workflow {
                issue: None,
                project: Some(root.project.clone()),
            });
            assert!(
                matches!(read.recv_timeout(AT_ONCE), Ok(Reply::Workflow {workflows}) if workflows.is_empty())
            );
        } else {
            let Reply::Workflow { workflows } = reply.recv_timeout(AT_ONCE).unwrap() else {
                panic!("apply")
            };
            assert_eq!(daemon.transition("apply_workflow"), CommandState::Done);
            assert_eq!(workflows.len(), 2);
            for row in workflows {
                let line = daemon.news.try_recv().unwrap();
                assert_eq!(
                    serde_json::from_str::<Reply>(&line).unwrap(),
                    Reply::Workflow {
                        workflows: vec![row]
                    }
                );
            }
        }
        assert_eq!(fake.commits(), [1, 1]);
        assert_eq!(
            fake.events()
                .iter()
                .filter(|(_, e)| matches!(e, Event::WorkflowSet { .. }))
                .count(),
            if fail { 0 } else { 2 }
        );
        assert!(daemon.news.try_recv().is_err() && daemon.progress.try_recv().is_err());
    }
}

#[cfg(feature = "tracker")]
#[test]
fn scheduled_issue_creation_survives_pruning_and_handover() {
    use temet_work_core::ids::ProjectId;
    use temet_work_core::schedule::Verb;
    const NOW: u64 = 1_700_000_000_000;
    let tracker = reports::shared_tracker();
    let creates = || tracker.look(|t| t.drafts.len());
    let mut before = Host::new(World::default(), vec![]);
    for e in reports::rota("") {
        before.handle(NOW, e).unwrap();
    }
    before.flush(NOW).unwrap();
    let fake = Fake::holding(before.world().objects());
    let start = |world| {
        let desk = reports::issue_desk(&tracker);
        Running::with_parts(&fake, world, None, || NOW + 1, vec![desk])
    };
    let run = || Command::Schedule {
        project: ProjectId::new("watch"),
        verb: Verb::Run {
            name: "rota".into(),
        },
    };
    let ended = |n: usize| {
        let began = std::time::Instant::now();
        loop {
            let h = Host::new(store::tests::loaded(&fake).unwrap(), vec![]);
            let said = reports::ended(&h);
            if said.len() >= n {
                return said;
            }
            assert!(began.elapsed() < AT_ONCE, "{said:?}");
            std::thread::yield_now();
        }
    };
    let daemon = start(before.world().clone());
    done(&daemon.send(Command::Status));
    let commits = fake.commits().len();
    fake.hold();
    let asked = daemon.send(run());
    called(&fake, commits + 1);
    std::thread::sleep(A_WHILE);
    assert_eq!(creates(), 0, "not before its commit");
    fake.fail_next("the cellar is flooded");
    fake.release();
    assert!(refused(&asked).contains("flooded"));
    done(&daemon.send(Command::Status));
    assert_eq!(creates(), 0, "nor for the commit that failed");
    tracker.look(|_| {
        done(&daemon.send(run()));
        fake.fail_next("the cellar is flooded");
    });
    assert_eq!(ended(1), ["opened watch#1"]);
    assert_eq!(
        creates(),
        1,
        "its end is kept again, and it is not sent again"
    );
    drop(daemon);
    let daemon = start(store::tests::loaded(&fake).unwrap());
    done(&daemon.send(run()));
    let said = ended(2);
    assert_eq!(said[0], "opened watch#1");
    assert!(said[1].contains("is still open"), "{said:?}");
    assert_eq!(creates(), 1);
}

#[cfg(feature = "tracker")]
#[test]
fn schedule_report_delivery() {
    use store::Store;
    use temet_work_core::schedule::Change;
    use temet_work_core::schedule_report::SENT_MS;
    const NOW: u64 = 1_700_000_000_000;
    let threads = reports::Threads::default();
    let fake = Fake::default();
    let mut before = Host::new(World::default(), vec![Box::new(reports::Bells)]);
    for e in reports::project() {
        before.handle(NOW, e).unwrap();
    }
    let first = reports::ran(&mut before, NOW);
    store::block_on(fake.commit(vec![before.take_batch()])).unwrap();
    let start = |clock: fn() -> u64| {
        let texts = Keep::store(Arc::new(fake.clone())).schedule_texts();
        let world = store::tests::loaded(&fake).unwrap();
        let desk = reports::desk(&threads, texts);
        Running::with_parts(&fake, world, None, clock, vec![desk])
    };
    let kept = |wanted: fn(&Change) -> bool| {
        fake.events()
            .iter()
            .filter(|(_, e)| matches!(e, Event::ScheduleChanged { change, .. } if wanted(change)))
            .count()
    };
    let until = |what: &str, seen: &dyn Fn() -> bool| {
        let began = std::time::Instant::now();
        while !seen() {
            assert!(began.elapsed() < AT_ONCE, "{what}");
            std::thread::yield_now();
        }
    };
    let sending = |c: &Change| matches!(c, Change::Sending { .. });
    let sent = |c: &Change| matches!(c, Change::Sent { .. });

    threads.lock().unwrap().lose = 1;
    let commits = fake.commits().len();
    fake.hold();
    let daemon = start(|| NOW + 1);
    called(&fake, commits + 1);
    std::thread::sleep(A_WHILE);
    assert!(reports::calls(&threads).is_empty(), "not before its commit");
    fake.fail_next("the cellar is flooded");
    fake.release();
    until("the delivery's end is kept", &|| kept(sent) == 1);
    assert_eq!(kept(sending), 1);
    assert_eq!(
        reports::calls(&threads),
        ["create"],
        "once, and not for the commit that failed"
    );
    assert!(reports::holds(&threads, &first));
    daemon.stop();

    let mut between = Host::new(
        store::tests::loaded(&fake).unwrap(),
        vec![Box::new(reports::Bells)],
    );
    let second = reports::ran(&mut between, NOW + 2);
    store::block_on(fake.commit(vec![between.take_batch()])).unwrap();
    let daemon = start(|| NOW + 3);
    done(&daemon.send(Command::Status));
    assert!(
        reports::calls(&threads).is_empty(),
        "the write whose answer was lost may still be under way"
    );
    daemon.stop();
    let daemon = start(|| NOW + 4 + SENT_MS);
    until("the newer report is kept", &|| kept(sent) == 2);
    assert_eq!(
        reports::calls(&threads),
        ["find", "edit"],
        "the comment is found again and takes the newest report"
    );
    assert!(reports::holds(&threads, &second));
    daemon.stop();
    let daemon = start(|| NOW + 5 + 3 * SENT_MS);
    done(&daemon.send(Command::Status));
    assert!(
        reports::calls(&threads).is_empty(),
        "nothing is left to send"
    );
}
