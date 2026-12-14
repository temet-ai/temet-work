//! A person's schedules through the daemon's loop, with a counted machine file and store.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use store::Fake;
use temet_work::Keep;
use temet_work::daemon::{Daemon, Input, MachineFiles};
use temet_work::socket::{self, Pending};
use temet_work_core::ids::ProjectId;
use temet_work_core::repository_change::{Change, Detail, Source, Ticket};
use temet_work_core::schedule::{ResultOfRun, State};
use temet_work_core::version::Guard;
use temet_work_core::{
    Claims, Command, Effect, Event, Host, Outcome, Part, Peer, Reply, Request, World,
};

const HOUR: u64 = 3_600_000;
const AT_ONCE: Duration = Duration::from_secs(5);
const FLOW: &str = "[[schedule]]\nname='bells'\nevery='hour'\nrun='ring'";
const MINE: &str = "# The Watch's own machine.
[[project]]
id = \"watch\"
repo = \"fake:ankh-morpork/watch\"
path = \"/srv/watch\"

# Rings for the night shift.
[[schedule]]
project = \"watch\"
name = \"gong\"
every = \"day\"
at = \"02:00\"
run = \"strike\"
";

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

/// Keeps the schedule runs it is asked to start.
#[derive(Clone, Default)]
struct Starts(Arc<Mutex<Vec<temet_work_core::schedule::Run>>>);

impl Part for Starts {
    fn id(&self) -> &'static str {
        "bells"
    }
    fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
        let Effect::RunSchedule { run, .. } = effect else {
            return Outcome::NotMine;
        };
        self.0.lock().unwrap().push((**run).clone());
        Outcome::done()
    }
}

impl Starts {
    fn take(&self) -> Vec<temet_work_core::schedule::Run> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn configured(text: &str) -> Host {
    let mut host = Host::new(World::default(), Vec::new());
    temet_work::config::prepare(host.world(), Path::new("config.toml"), text)
        .expect("a machine file")
        .apply(&mut host, Path::new("config.toml"), 0)
        .expect("applied");
    host
}

fn world() -> World {
    let mut world = configured(MINE).world().clone();
    world.apply(&Event::ProjectFileRead {
        project: watch(),
        commit: "abc123def4567890".into(),
        text: None,
        briefs: [(temet_work_core::flow::FILE.into(), FLOW.into())].into(),
    });
    world
}

/// Sends what `line` says as a person, counting each request that reaches the daemon.
fn say(host: &mut Host, now: u64, line: &str, sent: &mut Vec<Command>) -> Reply {
    let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
    let request = temet_work::cli::request(&words, None, |_| panic!("no files")).expect(line);
    socket::send_prepared(&request, |request| {
        sent.push(request.command.clone());
        socket::answer(host, now, request, &Peer::Person)
    })
    .expect("the host goes on")
}

fn text(reply: Reply) -> String {
    match reply {
        Reply::Done { text } | Reply::Applied { text, .. } => text,
        other => panic!("not done: {other:?}"),
    }
}

fn why(reply: Reply) -> String {
    match reply {
        Reply::Refused { why, .. } => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn schedule_lists_and_controls_schedules() {
    let starts = Starts::default();
    let mut host = Host::new(world(), vec![Box::new(starts.clone())]);
    host.flush(1).unwrap();
    let mut sent = Vec::new();
    let listed = text(say(&mut host, 1, "schedule watch", &mut sent));
    for line in [
        "bells (project, on): every 1h, starts a command",
        "next 1970-01-01 01:00, never run, decided by this daemon",
        "gong (personal, on): every day 02:00, starts a command",
        "next 1970-01-01 02:00, never run, decided by this daemon",
    ] {
        assert!(listed.contains(line), "{line:?} in {listed}");
    }
    assert_eq!(sent.len(), 1);

    let mut sent = Vec::new();
    let off = say(&mut host, 1, "schedule watch off bells", &mut sent);
    assert!(
        matches!(&off, Reply::Applied { text, .. } if text == "bells is off"),
        "{off:?}"
    );
    assert!(
        matches!(
            sent.as_slice(),
            [Command::Version { .. }, Command::Schedule { .. }]
        ),
        "{sent:?}"
    );
    host.flush(HOUR).unwrap();
    assert!(starts.take().is_empty(), "an hour passed while it was off");
    let applied = host.world().applied;
    host.flush(HOUR + 1).unwrap();
    assert_eq!(host.world().applied, applied, "an idle pass writes nothing");
    let listed = text(say(&mut host, HOUR, "schedule watch", &mut Vec::new()));
    assert!(listed.contains("bells (project, off)"), "{listed}");
    assert!(
        why(say(
            &mut host,
            HOUR,
            "schedule watch run bells",
            &mut Vec::new()
        ))
        .contains("bells is off")
    );

    let objects = host.world().objects();
    let mut host = Host::new(
        World::from_loaded(objects, Default::default()),
        vec![Box::new(starts.clone())],
    );
    assert_eq!(
        host.view().projects[0].schedules[0].state,
        State::Off,
        "it stays off over a restart"
    );

    let read = |host: &Host| host.view().projects[0].schedules[0].version.clone();
    let first = read(&host);
    let on = format!("schedule watch on bells --expect {first}");
    let mut sent = Vec::new();
    say(&mut host, HOUR + 2, &on, &mut sent);
    assert_eq!(sent.len(), 1, "a given version is not read again");
    let mut sent = Vec::new();
    let late = say(&mut host, HOUR + 3, &on, &mut sent);
    assert!(
        matches!(&late, Reply::Refused { conflict: Some(c), .. } if c.current == read(&host)),
        "{late:?}"
    );
    assert_eq!(sent.len(), 1, "a conflict is not sent again");
    let bare = Request::new(
        None,
        Command::Schedule {
            project: watch(),
            verb: temet_work_core::schedule::Verb::Switch {
                name: "bells".into(),
                on: false,
                guard: Guard::default(),
            },
        },
    );
    assert!(
        why(socket::answer(&mut host, HOUR + 3, &bare, &Peer::Person).unwrap())
            .contains("needs the version")
    );
    host.flush(HOUR + 3).unwrap();
    assert!(starts.take().is_empty(), "turning it on starts nothing old");
    host.flush(2 * HOUR).unwrap();
    let mut started = starts.take();
    started.sort_by(|a, b| a.name.cmp(&b.name));
    let [bells, gong] = started.as_slice() else {
        panic!("{started:?}");
    };
    assert_eq!([&bells.name, &gong.name], ["bells", "gong"]);
    let ring = "schedule watch run bells";
    let waits = format!("run {} has not ended", bells.id);
    let said = text(say(&mut host, 2 * HOUR, ring, &mut Vec::new()));
    assert!(said.contains(&waits), "{said}");
    let listed = text(say(&mut host, 2 * HOUR, "schedule watch", &mut Vec::new()));
    assert!(
        listed.contains(&format!("one run waits ({waits})")),
        "{listed}"
    );
    let mut run = host.world().execution(&watch(), bells, 2 * HOUR).unwrap();
    for event in run.finish(ResultOfRun::Passed, 2 * HOUR) {
        host.handle(2 * HOUR, event).unwrap();
    }
    host.flush(2 * HOUR).unwrap();
    assert_eq!(starts.take().len(), 1, "the waiting run starts");
    let listed = text(say(&mut host, 2 * HOUR, "schedule watch", &mut Vec::new()));
    assert!(
        listed.contains(&format!("last run {} passed 1970-01-01 02:00", bells.id)),
        "{listed}"
    );

    let before = read(&host);
    host.handle(
        2 * HOUR,
        Event::ProjectFileRead {
            project: watch(),
            commit: "def456abc1237890".into(),
            text: None,
            briefs: [(
                temet_work_core::flow::FILE.into(),
                FLOW.replace("ring", "peal"),
            )]
            .into(),
        },
    )
    .unwrap();
    assert_ne!(before, read(&host), "a new definition is a new version");
    let stale = format!("schedule watch off bells --expect {before}");
    assert!(
        why(say(&mut host, 2 * HOUR, &stale, &mut Vec::new()))
            .contains("changed since it was read")
    );
    let forced = "schedule watch off bells --force";
    assert_eq!(
        text(say(&mut host, 2 * HOUR, forced, &mut Vec::new())),
        "bells is off"
    );
    let applied = host.world().applied;
    assert_eq!(
        text(say(&mut host, 2 * HOUR, forced, &mut Vec::new())),
        "bells is already off"
    );
    assert_eq!(host.world().applied, applied);

    let mut claims = Claims {
        daemon: "tower".into(),
        global: true,
        ..Claims::default()
    };
    claims
        .others
        .insert(temet_work_core::Stream::Project(watch()), "yard".into());
    let shown = host.shown();
    host.set_claims(Some(claims.clone()));
    assert!(host.shown() > shown, "followers hear of the new holder");
    let shown = host.shown();
    host.set_claims(Some(claims));
    assert_eq!(host.shown(), shown);
    assert!(
        text(say(&mut host, 2 * HOUR, "schedule watch", &mut Vec::new()))
            .contains("decided by yard")
    );
    for line in ["schedule watch on bells --force", "schedule watch run gong"] {
        assert!(
            why(say(&mut host, 2 * HOUR, line, &mut Vec::new()))
                .contains("watch is worked by yard"),
            "{line}"
        );
    }
    assert_eq!(host.world().applied, applied);
}

/// A machine file kept in memory, counting each read and write.
#[derive(Clone, Default)]
struct File {
    text: Arc<Mutex<String>>,
    reads: Arc<AtomicUsize>,
    writes: Arc<AtomicUsize>,
    full: Arc<Mutex<bool>>,
}

impl MachineFiles for File {
    fn read(&self, _: &Path) -> Result<Option<String>, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(Some(self.text.lock().unwrap().clone()))
    }
    fn write(&self, _: &Path, text: &str) -> Result<(), String> {
        if *self.full.lock().unwrap() {
            return Err("the disk is full".into());
        }
        self.writes.fetch_add(1, Ordering::SeqCst);
        *self.text.lock().unwrap() = text.into();
        Ok(())
    }
}

/// A daemon on a thread of its own, over `fake` and `file`.
struct Running {
    inbox: tokio::sync::mpsc::Sender<Input>,
}

impl Running {
    fn new(fake: &Fake, file: &File, world: World) -> Self {
        let host = Host::new(world, vec![Box::new(Starts::default())]);
        let mut daemon = Daemon::new(host, Keep::store(Arc::new(fake.clone())), || 1);
        daemon.config_applied("config.toml".into(), MINE.into());
        daemon.machine_files(Box::new(file.clone()));
        let inbox = daemon.inbox();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_time()
                .build()
                .expect("runtime");
            let _ = runtime.block_on(daemon.run());
        });
        Self { inbox }
    }

    fn line(&self, line: &str, block: Option<&str>) -> Reply {
        let words: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let request =
            temet_work::cli::request(&words, None, |_| Ok(block.unwrap().into())).expect(line);
        let (pending, reply) = Pending::new(request, Peer::Person);
        self.inbox
            .blocking_send(Input::Request(Box::new(pending)))
            .expect("the loop takes it");
        reply.recv_timeout(AT_ONCE).expect("a reply")
    }
}

fn opened(project: &str, id: u64, at: u64) -> Event {
    let number = id.to_string();
    Event::RepositoryChanged {
        change: Box::new(Change {
            project: ProjectId::new(project),
            id: format!("{project}-{id}"),
            at_ms: at,
            source: Source::Channel,
            detail: Detail::Opened(Ticket {
                number,
                milestone: None,
            }),
        }),
    }
}

#[test]
fn schedule_match_and_report_are_scoped_reads() {
    use store::Store;
    let mut world = world();
    let run = executed(&mut world);
    let fake = Fake::holding(world.objects());
    let mut events = vec![opened("yard", 7, 1)];
    events.extend((1..=45).map(|n| opened("watch", n, n)));
    let mut batch = temet_work_core::Batch::default();
    for event in events {
        batch.streams.push(world.stream(&event));
        batch.events.push((1, event));
    }
    batch.changes.put.insert(
        temet_work_core::ObjectKey::Text(watch(), run.log.clone().unwrap()),
        temet_work_core::Object::Text(temet_work_core::records::Text {
            project: watch(),
            key: run.log.clone().unwrap(),
            version: 1,
            at_ms: 0,
            text: Some("ding\ndong\n".into()),
        }),
    );
    temet_work_core::work::block_on(fake.commit(vec![batch])).expect("kept");
    let daemon = Running::new(&fake, &File::default(), world);

    let found = text(daemon.line(
        r#"schedule watch match opened number ["re:^4(?P<last>.)$","!42"]"#,
        None,
    ));
    let lines: Vec<_> = found.lines().collect();
    assert_eq!(lines[0], "5 of the last 40 opened changes match");
    assert_eq!(lines[1], "watch-45 number 45: matches, last=5");
    assert_eq!(lines[4], "watch-42 number 42: no, number 42 is excluded");
    assert_eq!(lines.len(), 41, "the newest forty, of this project alone");
    assert_eq!(fake.change_pages(), 1);
    assert!(
        text(daemon.line("schedule watch match closed number 4*", None))
            .contains("no closed change has been recorded")
    );
    assert_eq!(fake.change_pages(), 2);
    for line in [
        "schedule watch match opened branch main",
        "schedule watch match opened number re:(",
        "schedule lancre match opened number 4*",
    ] {
        assert!(
            matches!(daemon.line(line, None), Reply::Refused { .. }),
            "{line}"
        );
    }
    assert_eq!(fake.change_pages(), 2, "a bad filter reads nothing");

    let id = run.run.id;
    let report = text(daemon.line(&format!("schedule watch report bells {id}"), None));
    let outcome = format!("run {id} of bells: passed");
    for part in [outcome.as_str(), "its time", "ding\ndong"] {
        assert!(report.contains(part), "{part:?} in {report}");
    }
    assert!(
        why(daemon.line(&format!("schedule watch report gong {id}"), None))
            .contains("belongs to bells, not gong")
    );
    assert!(why(daemon.line("schedule watch report bells 99", None)).contains("keeps no run 99"));
    let gone = text(daemon.line(&format!("schedule watch report bells {}", id + 100), None));
    assert!(gone.contains("its log is no longer kept"), "{gone}");
    assert_eq!(fake.commits().len(), 1, "a read commits nothing");
}

/// A finished run of `bells` in `world` whose log is kept, and a hundred later one whose
/// log has gone.
fn executed(world: &mut World) -> temet_work_core::schedule_run::Execution {
    let starts = Starts::default();
    let mut host = Host::new(world.clone(), vec![Box::new(starts.clone())]);
    host.flush(0).unwrap();
    host.flush(HOUR).unwrap();
    *world = host.world().clone();
    let run = starts.take().remove(0);
    let mut kept = world.execution(&watch(), &run, HOUR).unwrap();
    kept.log = Some(kept.log_key());
    let mut gone = kept.clone();
    gone.run.id += 100;
    gone.log = Some("schedule/gone/log".into());
    for e in [&mut kept, &mut gone] {
        for event in e.finish(ResultOfRun::Passed, HOUR + 5) {
            world.apply(&event);
        }
    }
    kept
}

#[test]
fn schedule_add_applies_personal_gallery_entry_live() {
    let world = world();
    let fake = Fake::holding(world.objects());
    let file = File::default();
    *file.text.lock().unwrap() = MINE.into();
    let daemon = Running::new(&fake, &file, world.clone());
    let counted = || {
        (
            file.reads.swap(0, Ordering::SeqCst),
            file.writes.swap(0, Ordering::SeqCst),
        )
    };
    counted();

    *file.full.lock().unwrap() = true;
    assert!(why(daemon.line("schedule watch add triage", None)).contains("the disk is full"));
    assert_eq!(counted(), (1, 0));
    *file.full.lock().unwrap() = false;
    assert!(!text(daemon.line("schedule watch", None)).contains("triage"));

    let added = text(daemon.line("schedule watch add triage", None));
    assert!(added.contains("added schedule triage"), "{added}");
    assert_eq!(counted(), (1, 1));
    let saved = file.text.lock().unwrap().clone();
    assert!(
        saved.starts_with(MINE),
        "the rest of the file stays: {saved}"
    );
    assert!(
        saved.contains("project = \"watch\"\nname = \"triage\""),
        "{saved}"
    );
    let listed = text(daemon.line("schedule watch", None));
    assert!(
        listed.contains("triage (personal, on): on opened, starts a session"),
        "{listed}"
    );
    let definitions = |fake: &Fake| {
        fake.events()
            .into_iter()
            .filter(|(_, e)| matches!(e, Event::PersonalSchedulesSet { .. }))
            .count()
    };
    assert_eq!(definitions(&fake), 1);

    daemon
        .inbox
        .blocking_send(Input::Config(Ok(saved.clone())))
        .expect("the watcher's echo");
    for (line, block, reason) in [
        (
            "schedule watch add triage",
            None,
            "already has triage in your personal",
        ),
        (
            "schedule watch add bells -",
            Some(FLOW),
            "already has bells in its flow file",
        ),
        (
            "schedule watch add rota",
            None,
            "the gallery has no entry rota",
        ),
        (
            "schedule watch add drum -",
            Some(FLOW),
            "give one [[schedule]] named drum",
        ),
        (
            "schedule watch add drum -",
            Some("[[schedule]]\nname='drum'\nevery='1m'\nrun='beat'"),
            "every needs an interval",
        ),
        (
            "schedule lancre add triage",
            None,
            "no configured project lancre",
        ),
    ] {
        let said = why(daemon.line(line, block));
        assert!(said.contains(reason), "{line}: {said}");
    }
    assert_eq!(counted().1, 0, "a refusal and the echo write nothing");
    assert_eq!(definitions(&fake), 1);

    fake.fail_next("the cellar is flooded");
    let refused = why(daemon.line("schedule watch add docs-check", None));
    assert!(refused.contains("the cellar is flooded"), "{refused}");
    let listed = text(daemon.line("schedule watch", None));
    assert!(
        listed.contains("docs-check (personal, on)"),
        "the saved entry is applied again: {listed}"
    );
    assert!(
        why(daemon.line("schedule watch add docs-check", None))
            .contains("already has docs-check in your personal")
    );
    assert_eq!(counted().1, 1, "it is saved once");
    assert_eq!(definitions(&fake), 2);
    let commits = fake.commits().len();
    fake.fail_next("the cellar is flooded");
    let refused = why(daemon.line("schedule watch off triage --force", None));
    assert!(refused.contains("the cellar is flooded"), "{refused}");
    text(daemon.line("schedule watch", None));
    assert_eq!(
        (definitions(&fake), counted().1, fake.commits().len()),
        (2, 0, commits + 1),
        "only the refused commit, as it lost nothing of the file"
    );

    let drum = "[[schedule]]\nname = \"drum\"\nevery = \"30m\"\nrun = \"beat\"";
    text(daemon.line("schedule watch add drum -", Some(drum)));
    assert_eq!(counted().1, 1);
    assert!(
        text(daemon.line("schedule watch", None))
            .contains("drum (personal, on): every 30m, starts a command")
    );
    let flow = fake
        .events()
        .iter()
        .any(|(_, e)| matches!(e, Event::ProjectFileRead { .. }));
    assert!(!flow, "the project's flow file is left alone");
}
