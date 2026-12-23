//! The daemon's loop with every part's fake: a configured project's issue is
//! synced, a group takes it, and a refiner starts in a labelled terminal.

#![cfg(all(
    feature = "tracker",
    feature = "runner",
    feature = "harness",
    feature = "codehost"
))]

use temet_work_core::Commands as _;

use codehost::{Checks, FakeCodeHost, Pull, PullState};
use harness::FakeHarness;
use runner::fake::{FakeRunner, Starts};
use temet_work::config::Config;
use temet_work_core::ids::{AgentId, IssueId};
use temet_work_core::launch::{PERSON_VAR, SECRET_VAR};
use temet_work_core::model::Stage;
use temet_work_core::{Command, Host, Peer, Request, World};
use tracker::{FakeTracker, TrackedIssue};

#[path = "common/git_history.rs"]
mod git_history;
mod short_dir;
use temet_work_core as schedule_core;
#[path = "common/scheduled.rs"]
mod scheduled;

#[path = "daemon/routing.rs"]
mod routing;

#[path = "common/mod.rs"]
mod common;

/// Runs each check in turn inside one test, naming it on standard error
/// first, so a failure says which check it was.
macro_rules! checks {
    ($($(#[$attr:meta])* $check:path),+ $(,)?) => {
        $(
            $(#[$attr])*
            {
                eprintln!("check: {}", stringify!($check));
                let began = std::time::Instant::now();
                $check();
                eprintln!("check: {} took {} ms", stringify!($check), began.elapsed().as_millis());
            }
        )+
    };
}

/// Runs lists of checks ([`checks`]) side by side, each list in order on a thread of its
/// own and to its end. Checks in different lists share no file, and none takes a file lock
/// twice: a program another list starts holds it until it runs.
macro_rules! lanes {
    ($([$($checks:tt)+]),+ $(,)?) => {
        std::thread::scope(|lanes| {
            $(
                lanes.spawn(|| {
                    checks![$($checks)+];
                });
            )+
        })
    };
}

/// A folder of one test's own for its sockets: [`short_dir::ShortDir`].
fn socket_folder() -> short_dir::ShortDir {
    short_dir::ShortDir::new()
}

/// The machine file: ankh on the fake code host, one author at a time in a
/// worktree of its checkout, and a group that does every stage as the fake
/// runtime's agent. The group comes last, so a test can add a key to it.
const CONFIG: &str = r#"
[[project]]
id = "ankh"
repo = "fake:city/ankh"
path = "/srv/ankh"

[[agent]]
id = "clerk"
runtime = "fake"
model = "hex"
effort = "high"

[[group]]
id = "watch"
name = "Night watch"
projects = ["ankh"]
does = ["refine", "author", "review", "arbitrate", "investigate"]
agent = "clerk"
"#;

/// The daemon's worktrees folder in these tests: ankh's one author works in
/// `<this>/ankh/1`, folder `ankh/1`.
const WORKTREES: &str = "/srv/worktrees";

/// The work folder of ankh's one author.
const ANKH_1: &str = "ankh/1";

/// A world before any event, whose worktrees folder is [`WORKTREES`], as the
/// daemon puts one in at start.
fn world() -> World {
    World {
        worktrees: Some(WORKTREES.into()),
        ..World::default()
    }
}

/// A fake runner whose every `exec` prints `done`, as the runner part's
/// programs print once a worktree is made ready: an author starts in it.
fn fake_runner() -> FakeRunner {
    FakeRunner::default()
        .prints("-c", "done\n")
        .composer("claude", "──────\n❯\n──────")
        .composer("codex", "› Ask Codex to do anything")
}

/// [`CONFIG`] with the group's agent on Claude Code, running opus.
#[cfg(feature = "harness-claude")]
fn on_claude() -> String {
    CONFIG.replace(
        "runtime = \"fake\"\nmodel = \"hex\"",
        "runtime = \"claude\"\nmodel = \"opus\"",
    )
}

/// Every event `host` applied since it was made, which the writer would
/// commit: these tests end no batch, so the host still holds them all.
fn kept(host: &Host) -> Vec<temet_work_core::Event> {
    host.logged().iter().map(|(_, e)| e.clone()).collect()
}

/// The world `host`'s events replay to, each at its time, with what the
/// build's parts put in and no event holds (`host`'s catalog and addresses).
fn replayed(host: &Host) -> World {
    let mut world = World::default()
        .replay_at(host.logged().iter().map(|(at, e)| (*at, e)))
        .0;
    world.catalog = host.world().catalog.clone();
    world.addresses = host.world().addresses.clone();
    world.terminals.clone_from(&host.world().terminals);
    world.worktrees = host.world().worktrees.clone();
    world.clock = host.world().clock;
    parts_put_in(&mut world, host.world());
    world
}

/// What the build's parts put in a world at start and no event holds: the runtimes'
/// instruction paths and running costs, and whether a part takes lessons and replays.
fn parts_put_in(world: &mut World, from: &World) {
    world.instruction_rules = from.instruction_rules.clone();
    world.cost_runtimes = from.cost_runtimes.clone();
    world.fork_runtimes = from.fork_runtimes.clone();
    world.small_models = from.small_models.clone();
    world.reads_issue_branches = from.reads_issue_branches;
    world.takes_lessons = from.takes_lessons;
    world.takes_replays = from.takes_replays;
}

/// The world a daemon started again after `host` starts from: the objects a
/// store keeps of it, with what the build's parts put in and no object holds.
fn restarted(host: &Host) -> World {
    let now = host.world();
    let mut world = World::from_loaded(now.objects(), now.catalog.clone());
    world.addresses = now.addresses.clone();
    world.worktrees = now.worktrees.clone();
    world.clock = now.clock;
    parts_put_in(&mut world, now);
    world
}

fn fake_runtimes() -> harness::Harnesses {
    let mut runtimes = harness::Harnesses::default();
    runtimes.add(Box::new(FakeHarness));
    runtimes
}

/// A host with every part's fake, and what its runner was asked to start.
fn host() -> (Host, Starts) {
    host_with()
}

fn host_with() -> (Host, Starts) {
    let mut runtimes = harness::Harnesses::default();
    runtimes.add(Box::new(FakeHarness));
    host_with_runtimes(runtimes)
}

fn host_with_runtimes(runtimes: harness::Harnesses) -> (Host, Starts) {
    host_on(runtimes, CONFIG, None)
}

/// The secret the runner started `agent` with, from the environment it got.
fn secret(starts: &Starts, agent: &str) -> String {
    starts
        .lock()
        .expect("starts")
        .iter()
        .rev()
        .find(|s| s.labels.get("agent").map(String::as_str) == Some(agent))
        .and_then(|s| {
            s.program
                .env
                .iter()
                .find(|(k, _)| k == SECRET_VAR)
                .map(|(_, v)| v.clone())
        })
        .unwrap_or_else(|| panic!("{agent} was not started"))
}

/// A request from the agent `by`, carrying the secret it was started with, or
/// from a person.
fn from(starts: &Starts, by: Option<&str>, command: Command) -> Request {
    Request {
        client_id: None,
        by: by.map(AgentId::new),
        secret: by.map(|a| secret(starts, a)),
        person: None,
        relayed: false,
        read_only: false,
        command,
    }
}

/// The person token the person's requests here carry, in
/// [`temet_work_core::launch::PERSON_VAR`] for the command line.
const PERSON: &str = "sam-vimes-person-token";

/// The person-token file beside the socket at `sock`, holding [`PERSON`], mode
/// 0600, for the daemon listening there.
fn person_file(sock: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = sock.with_extension("person-token");
    std::fs::write(&file, PERSON).expect("person token");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    file
}

fn host_on(
    runtimes: harness::Harnesses,
    config: &str,
    daemon_host: Option<&str>,
) -> (Host, Starts) {
    host_from(
        world(),
        runtimes,
        config,
        daemon_host,
        vec![tracked("city/ankh", "1", 1)],
    )
}

/// An open issue `key` of the tracker's project `name`, `order`th oldest.
fn tracked(name: &str, key: &str, order: u64) -> (String, TrackedIssue) {
    (
        name.into(),
        TrackedIssue {
            meta: None,
            key: key.into(),
            title: "Mend the clock".into(),
            body: String::new(),
            milestone: None,
            depends_on: vec![],
            order,
            from_outside: false,
            closed: false,
        },
    )
}

/// A host on `world`, with every part's fake and the tracker's `issues`.
fn host_from(
    world: World,
    runtimes: harness::Harnesses,
    config: &str,
    daemon_host: Option<&str>,
    issues: Vec<(String, TrackedIssue)>,
) -> (Host, Starts) {
    host_tracking(
        world,
        runtimes,
        config,
        daemon_host,
        FakeTracker {
            issues,
            ..FakeTracker::default()
        },
    )
}

/// A host on `world`, with every part's fake and `tracker` as its tracker.
fn host_tracking(
    world: World,
    runtimes: harness::Harnesses,
    config: &str,
    daemon_host: Option<&str>,
    tracker: FakeTracker,
) -> (Host, Starts) {
    host_with_tracker(world, runtimes, config, daemon_host, Box::new(tracker))
}

/// A host on `world`, with every part's fake but the tracker, which is
/// `tracker`.
fn host_with_tracker(
    world: World,
    runtimes: harness::Harnesses,
    config: &str,
    daemon_host: Option<&str>,
    tracker: Box<dyn tracker::BlockingTracker>,
) -> (Host, Starts) {
    host_running(
        world,
        runtimes,
        config,
        daemon_host,
        tracker,
        runner::Runners::default(),
        fake_runner(),
    )
}

/// A host on `world`, with every part's fake but the tracker, which is
/// `tracker`, and the runner part, which is `runners` running `fake`. A clone
/// of `fake` kept by the test shares its terminals.
fn host_running(
    world: World,
    runtimes: harness::Harnesses,
    config: &str,
    daemon_host: Option<&str>,
    tracker: Box<dyn tracker::BlockingTracker>,
    runners: runner::Runners,
    fake: FakeRunner,
) -> (Host, Starts) {
    let mut trackers = tracker::Trackers::default();
    trackers.add(tracker);
    host_on_trackers(
        world,
        runtimes,
        config,
        daemon_host,
        trackers,
        runners,
        fake,
    )
}

/// [`host_running`], with `trackers` as the tracker part, and a code host with one
/// open pull request, 57 of city/ankh, whose checks passed.
fn host_on_trackers(
    world: World,
    runtimes: harness::Harnesses,
    config: &str,
    daemon_host: Option<&str>,
    trackers: tracker::Trackers,
    runners: runner::Runners,
    fake: FakeRunner,
) -> (Host, Starts) {
    common::host::host_on_trackers(
        world,
        runtimes,
        config,
        daemon_host,
        trackers,
        runners,
        fake,
        FakeCodeHost {
            pulls: vec![(
                "city/ankh".into(),
                Pull {
                    title: None,
                    base: None,
                    number: "57".into(),
                    state: PullState::Open,
                    checks: Some(Checks::Passed),
                    conflicting: false,
                    draft: false,
                    from_fork: false,
                    branch: String::new(),
                    head: String::new(),
                    runs: None,
                },
            )],
            ..FakeCodeHost::default()
        },
    )
}

fn staged_document() -> &'static str {
    include_str!("../docs/commands.md")
        .split_once("temet-work plan ankh#1 --stages - <<'PLAN'\n")
        .unwrap()
        .1
        .split_once("PLAN\n")
        .unwrap()
        .0
}

fn plan_request(starts: &Starts, staged: bool, yaml: &str) -> Result<Request, String> {
    let args = if staged {
        "plan ankh#1 --stages -"
    } else {
        "plan ankh#1 -"
    };
    let input = args
        .split_whitespace()
        .map(String::from)
        .collect::<Vec<_>>();
    let mut request = temet_work::cli::request(&input, Some("refiner-1".into()), |path| {
        assert_eq!(path, std::path::Path::new("-"));
        Ok(yaml.into())
    })?;
    request.secret = Some(secret(starts, "refiner-1"));
    Ok(request)
}

fn persons_stages() -> Request {
    Request::new(
        None,
        Command::SetWorkflow {
            issue: IssueId::new("ankh", "1"),
            stages: Some(vec![
                serde_json::json!({"name":"plan","brief":"Keep the rota"}),
            ]),
            planned: true,
            runs: true,
            until: None,
            at_ms: 8,
            expect: Some(0),
            force: false,
        },
    )
}

fn staged_plan_uses_the_workflow_version_and_starts_the_saved_stage() {
    use std::cell::RefCell;
    use temet_work::socket::{self, Reply, Transport};
    use temet_work_core::Event;
    use temet_work_core::version::{Target, Version};

    struct Wire {
        host: RefCell<Host>,
        sent: RefCell<Vec<Request>>,
        case: &'static str,
    }
    impl Transport for Wire {
        fn describe(&self) -> (String, Option<String>) {
            ("local:watch".into(), None)
        }
        fn send(&self, r: &Request) -> Result<Reply, String> {
            self.sent.borrow_mut().push(r.clone());
            let mut host = self.host.borrow_mut();
            if self.case == "workflow" {
                assert_eq!(r.person.as_deref(), Some(PERSON));
                return socket::answer(&mut host, 9, r, &Peer::Person);
            }
            if matches!(r.command, Command::Version { .. }) {
                if self.case == "lost read" {
                    return Err("connection closed".into());
                }
                let version = socket::answer(&mut host, 1, r, &Peer::NONE)?;
                if self.case == "changed" {
                    let reply = socket::answer(&mut host, 1, &persons_stages(), &Peer::Person)?;
                    assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
                }
                return Ok(version);
            }
            socket::answer(&mut host, 1, r, &Peer::NONE)
        }
    }
    {
        let (mut host, _) = host();
        host.advance(0).unwrap();
        socket::answer(&mut host, 8, &persons_stages(), &Peer::Person).unwrap();
        let wire = Wire {
            host: RefCell::new(host),
            sent: RefCell::default(),
            case: "workflow",
        };
        let args = ["workflow", "ankh#1", "wait"].map(String::from);
        let mut req = temet_work::cli::request(&args, None, |_| unreachable!()).unwrap();
        req.person = Some(PERSON.into());
        let reply = socket::send_request(&wire, &req).unwrap();
        assert!(
            matches!(reply, Reply::Workflow {ref workflows} if workflows.len()==1 && !workflows[0].runs && workflows[0].at_ms==9 && workflows[0].stages.is_some()),
            "{reply:?}"
        );
        let sent = wire.sent.into_inner();
        assert_eq!(sent.len(), 2);
        assert!(
            matches!(&sent[1].command, Command::ApplyWorkflow {members,..} if members[0].expect == Some(8))
        );
    }
    for case in ["staged", "changed", "lost read", "malformed", "plain"] {
        eprintln!("case: {case}");
        let (mut host, starts) = host();
        host.advance(0).unwrap();
        code_review_only(&mut host, 1);
        host.handle(0, Event::IssueFlowsEnabled).unwrap();
        let before = kept(&host).len();
        let initial = starts.lock().unwrap().len();
        let id = IssueId::new("ankh", "1");
        let staged = case != "plain";
        let yaml = match case {
            "plain" => ONE_CHECK,
            "malformed" => "checks: []\nstages: [null]\n",
            _ => staged_document(),
        };
        let wire = Wire {
            host: RefCell::new(host),
            sent: RefCell::default(),
            case,
        };
        let result = plan_request(&starts, staged, yaml)
            .and_then(|request| socket::send_request(&wire, &request));
        let mut host = wire.host.into_inner();
        let sent = wire.sent.into_inner();
        let proof = secret(&starts, "refiner-1");
        assert!(
            sent.iter()
                .all(|r| r.by == Some(AgentId::new("refiner-1"))
                    && r.secret.as_ref() == Some(&proof))
        );
        if case == "malformed" {
            assert!(result.is_err() && sent.is_empty());
            continue;
        }
        if staged {
            assert!(
                matches!(&sent[0].command, Command::Version { target: Target::Workflow { issue } } if *issue == id)
            );
            if case == "lost read" {
                assert_eq!(sent.len(), 1);
                assert!(result.is_err());
                continue;
            }
            assert_eq!(sent.len(), 2);
            assert!(sent[0].client_id.is_none() && sent[1].client_id.is_some());
            assert!(
                matches!(&sent[1].command, Command::PlanStages { expect: Some(0), issue, .. } if *issue == id)
            );
        } else {
            assert_eq!(sent.len(), 1);
            assert!(matches!(sent[0].command, Command::Plan { .. }));
        }
        let reply = result.unwrap();
        let log = kept(&host);
        let effects = log[before..]
            .iter()
            .filter_map(|e| match e {
                Event::WorkflowSet { workflow } if workflow.planned => Some("workflow"),
                Event::SettingSet { .. } => Some("setting"),
                Event::PlanWritten { .. } => Some("plan"),
                _ => None,
            })
            .collect::<Vec<_>>();
        if case == "changed" {
            let Reply::Refused {
                why,
                conflict: Some(conflict),
            } = reply
            else {
                panic!("{reply:?}")
            };
            assert_eq!(conflict.current, Version::Revision(8));
            assert!(socket::refusal_text(&why, Some(&conflict)).contains("current version 8"));
            assert!(effects.is_empty());
            assert!(!host.world().workflows[&id].planned);
            assert_eq!(starts.lock().unwrap().len(), initial);
            continue;
        }
        assert!(
            matches!(reply, Reply::Done { .. } | Reply::Applied { .. }),
            "{reply:?}"
        );
        if staged {
            assert_eq!(effects, ["workflow", "plan"]);
            let saved = &host.world().workflows[&id];
            assert!(saved.planned);
            assert_eq!(replayed(&host).workflows[&id], *saved);
            assert_eq!(restarted(&host).workflows[&id], *saved);
        } else {
            assert_eq!(effects, ["plan"]);
            assert!(!host.world().workflows.contains_key(&id));
        }
        host.advance(2).unwrap();
        host.advance(3).unwrap();
        let actual = starts.lock().unwrap();
        assert_eq!(actual.len(), initial + 1);
        let author = &actual[initial];
        assert_eq!(
            author.labels.get("agent").map(String::as_str),
            Some("author-1")
        );
        assert_eq!(
            author
                .program
                .argv
                .iter()
                .map(|arg| arg.matches("Mend the clock at Pseudopolis Yard").count())
                .sum::<usize>(),
            usize::from(staged)
        );
    }
}

#[cfg(feature = "store")]
fn staged_plan_settles_roles_before_committing_the_plan() {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;
    use temet_work::Keep;
    use temet_work::daemon::{Daemon, Input};
    use temet_work::socket::{Pending, Reply};
    use temet_work_core::host::Finish;
    use temet_work_core::workflow::RoleRead;
    use temet_work_core::{Effect, Event, Note, Outcome, Part, Work};

    const WAIT: Duration = Duration::from_secs(2);
    type Roles = Result<String, String>;
    struct Resolver {
        reads: mpsc::Sender<mpsc::Sender<Roles>>,
        started: mpsc::Sender<String>,
        store: store::Fake,
        launching: bool,
    }
    impl Part for Resolver {
        fn id(&self) -> &'static str {
            "roles"
        }
        fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
            match effect {
                Effect::CheckWorkflow(read) => {
                    assert_eq!(read.commit, "c0ffee");
                    assert_eq!(read.files.len(), 1);
                    assert!(read.files["vimes"].path.ends_with("/vimes.md"));
                    let reads = self.reads.clone();
                    let read = read.clone();
                    Outcome::later(Work::blocking(move || {
                        let (send, receive) = mpsc::channel();
                        reads.send(send).unwrap();
                        (read, receive.recv_timeout(WAIT).unwrap())
                    }))
                }
                Effect::Prepare { issue, folder } => Outcome::Done {
                    events: vec![Event::FolderPrepared {
                        issue: issue.clone(),
                        folder: folder.clone(),
                        commit: None,
                    }],
                    effects: Vec::new(),
                },
                Effect::Run { program, .. } => {
                    if self.launching {
                        return Outcome::done();
                    }
                    self.launching = true;
                    let started = self.started.clone();
                    let store = self.store.clone();
                    let argv = program.argv.join(" ");
                    Outcome::later(Work::blocking(move || {
                        assert!(
                            store
                                .events()
                                .iter()
                                .any(|(_, e)| matches!(e, Event::PlanWritten { .. }))
                        );
                        started.send(argv).unwrap();
                    }))
                }
                _ => Outcome::NotMine,
            }
        }
        fn settled(&mut self, note: Note, _: &World, _: u64) -> Outcome {
            let Ok(result) = note.downcast::<(Box<RoleRead>, Roles)>() else {
                return Outcome::done();
            };
            let (read, role) = *result;
            match role {
                Ok(text) => Outcome::Finish(Finish::Roles {
                    read,
                    texts: [("vimes".into(), text)].into(),
                }),
                Err(why) => Outcome::Failed(why),
            }
        }
    }

    for case in ["lost", "changed", "commit", "accepted"] {
        eprintln!("case: {case}");
        let (mut seed, starts) = host();
        seed.advance(0).unwrap();
        code_review_only(&mut seed, 1);
        seed.handle(0, Event::IssueFlowsEnabled).unwrap();
        let yaml = staged_document().replace("    checkout:", "    agent: vimes\n    checkout:");
        let mut request = plan_request(&starts, true, &yaml).unwrap();
        let Command::PlanStages { expect, plan, .. } = &mut request.command else {
            unreachable!()
        };
        *expect = Some(0);
        plan.settings
            .insert("starts".into(), temet_work_core::settings::Value::Number(5));
        let mut world = restarted(&seed);
        world.apply(&Event::SettingSet {
            scope: temet_work_core::settings::Scope::Global,
            role: None,
            key: "summaries_per_hour".into(),
            value: temet_work_core::settings::Value::Number(0),
            by: "person".into(),
        });
        let store = store::Fake::holding(world.objects());
        let (reads, reading) = mpsc::channel();
        let (started, launches) = mpsc::channel();
        let resolver = Resolver {
            reads,
            started,
            store: store.clone(),
            launching: false,
        };
        let host = Host::new(world, vec![Box::new(resolver), Box::new(fake_runtimes())]);
        let daemon = Daemon::new(host, Keep::store(Arc::new(store.clone())), || 1);
        let inbox = daemon.inbox();
        let server = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let _ = runtime.block_on(daemon.run());
        });
        let send = |request, peer| {
            let (pending, reply) = Pending::new(request, peer);
            inbox
                .blocking_send(Input::Request(Box::new(pending)))
                .unwrap();
            reply
        };
        let reply = send(request, Peer::NONE);
        let release = reading
            .recv_timeout(WAIT)
            .unwrap_or_else(|err| panic!("{case}: {err}, {:?}", reply.try_recv()));
        assert!(reply.try_recv().is_err());
        assert!(launches.try_recv().is_err());
        if case == "changed" {
            let edit = send(persons_stages(), Peer::Person)
                .recv_timeout(WAIT)
                .unwrap();
            assert!(matches!(edit, Reply::Applied { .. }), "{edit:?}");
        }
        if case == "commit" {
            store.fail_next("the disk is full");
        }
        let before = store.events().len();
        release
            .send(if case == "lost" {
                Err("lost role lookup".into())
            } else {
                Ok("Inspect the rota".into())
            })
            .unwrap();
        let reply = reply.recv_timeout(WAIT).unwrap();
        if case == "accepted" {
            assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
            let argv = launches.recv_timeout(WAIT).unwrap();
            assert!(
                argv.contains("Mend the clock at Pseudopolis Yard"),
                "{argv}"
            );
        } else {
            let Reply::Refused { why, .. } = reply else {
                panic!("{case}: {reply:?}")
            };
            assert!(
                why.contains(match case {
                    "lost" => "lost role lookup",
                    "changed" => "changed",
                    _ => "disk is full",
                }),
                "{case}: {why}"
            );
        }
        inbox.blocking_send(Input::Closed).unwrap();
        server.join().unwrap();
        assert!(reading.try_recv().is_err() && launches.try_recv().is_err());
        let events = store.events();
        let submitted = events[before..]
            .iter()
            .filter_map(|(_, event)| match event {
                Event::WorkflowSet { workflow } => {
                    assert!(workflow.planned);
                    assert_eq!(workflow.agents["vimes"], "Inspect the rota");
                    Some("workflow")
                }
                Event::SettingSet { .. } => Some("setting"),
                Event::PlanWritten { .. } => Some("plan"),
                _ => None,
            })
            .collect::<Vec<_>>();
        if case == "accepted" {
            assert_eq!(submitted, ["setting", "workflow", "plan"]);
        } else {
            assert!(submitted.is_empty(), "{case}: {submitted:?}");
        }
    }
}

fn a_synced_issue_gets_a_refiner_in_a_labelled_terminal() {
    let (mut host, _) = host();
    assert_eq!(
        host.advance(0),
        Ok(3),
        "one issue synced, its body observed and its baseline recorded"
    );
    let issue = IssueId::new("ankh", "1");
    assert_eq!(host.world().issues[&issue].stage, Stage::Refining);
    let refiner = &host.world().agents[&AgentId::new("refiner-1")];
    assert_eq!(refiner.issue.as_ref(), Some(&issue));
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    assert_eq!(
        host.advance(1),
        Ok(0),
        "the terminal's first update changes nothing"
    );
    let text = temet_work_core::text::text(host.world(), host.problems());
    assert!(
        text.contains("ankh#1  plan, round 1  Mend the clock"),
        "{text}"
    );
    assert!(
        text.contains("refiner-1 on ankh#1: idle (on local)"),
        "{text}"
    );
}

/// An older log's plain models, a person's for ankh's reviewers and a refiner's for
/// ankh#1: once the group has its agent, the project's model is named as replaced and
/// the reviewer runs its agent's model, while the one issue's model still applies.
#[cfg(feature = "store-jsonl")]
fn a_start_over_an_older_log_names_a_persons_project_model_as_replaced_and_runs_the_agents() {
    use temet_work_core::event::Event;
    use temet_work_core::ids::{GroupId, ProjectId};
    use temet_work_core::model::Role;
    use temet_work_core::settings::{Scope, Value};
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("plain-model-start");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    let log = dir.join("events.jsonl");
    let ankh = ProjectId::new("ankh");
    let issue = IssueId::new("ankh", "1");
    let model = |scope: Scope, role: Option<Role>, value: &str, by: &str| Event::SettingSet {
        scope,
        role,
        key: "model".into(),
        value: Value::Text(value.into()),
        by: by.into(),
    };
    {
        let (mut written, _) = jsonl::store::Log::open(&log).expect("log");
        for event in [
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
                projects: vec![ankh.clone()],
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
            model(Scope::Task(issue.clone()), None, "opus", "refiner-1"),
            model(
                Scope::Project(ankh.clone()),
                Some(Role::Reviewer),
                "haiku",
                "person",
            ),
        ] {
            written.append(0, &event).expect("logged");
        }
    }
    let (mut host, _) = temet_work::start(&log, vec![Box::new(fake_runtimes())]).expect("start");
    let kept: Vec<(Option<Role>, &str, String)> = host
        .world()
        .settings
        .iter()
        .map(|((_, role, key), e)| (*role, key.as_str(), e.value.to_string()))
        .collect();
    assert_eq!(
        kept,
        [
            (Some(Role::Reviewer), "model.fake", "haiku".to_string()),
            (Some(Role::Author), "model.fake", "opus".to_string()),
        ]
    );
    for event in Config::parse(CONFIG).expect("config").events(host.world()) {
        host.handle(0, event).expect("config event");
    }
    let w = host.world();
    assert_eq!(
        temet_work::config::replaced(w),
        ["model.fake = haiku at ankh for reviewers, set by person"],
        "named once, the task's model not among them"
    );
    let brief = |role| {
        w.launch(&GroupId::new("watch"), role, &issue, None)
            .expect("known")
            .brief
            .model
    };
    assert_eq!(brief(Role::Author).as_deref(), Some("opus"));
    assert_eq!(brief(Role::Reviewer).as_deref(), Some("hex"), "the agent's");
}

/// A group whose reviewers' agent runs Codex starts its reviewer as the Codex
/// program, with that agent's model and effort, in a labelled terminal; the
/// author of the same issue runs the group's other agent, on the fake runtime.
#[cfg(feature = "harness-codex")]
fn a_reviewer_whose_agent_runs_codex_starts_the_codex_program() {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::model::{Check, Plan};

    let mut runtimes = harness::Harnesses::default();
    runtimes.add(Box::new(FakeHarness));
    runtimes.add(Box::new(codex::harness::Codex));
    let config = CONFIG.replace(
        "agent = \"clerk\"\n",
        "agent = \"clerk\"\nagents = { reviewer = \"scribe\" }\n",
    ) + "\n[[agent]]\nid = \"scribe\"\nruntime = \"codex\"\nmodel = \"gpt-5-codex\"\neffort = \"medium\"\n";
    let (mut host, starts) = host_on(runtimes, &config, None);
    let run = |host: &mut Host, by: Option<&str>, command: Command| {
        let request = from(&starts, by, command);
        match answer(host, 1, &request, &Peer::Person).expect("answer") {
            Reply::Done { text } | Reply::Applied { text, .. } => text,
            Reply::Refused { why, .. } => panic!("refused: {why}"),
            other => panic!("not text: {other:?}"),
        }
    };
    host.advance(0).expect("sync");
    let issue = IssueId::new("ankh", "1");
    let plan = Plan {
        repos: Vec::new(),
        settings: Default::default(),
        checks: vec![Check {
            done_when: "the clock strikes thirteen".into(),
            proven_by: "listening at midnight".into(),
            state: None,
        }],
        ..Default::default()
    };
    run(
        &mut host,
        Some("refiner-1"),
        Command::Plan {
            issue: issue.clone(),
            plan,
        },
    );
    run(
        &mut host,
        Some("author-1"),
        Command::Ready {
            issue,
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: Vec::new(),
        },
    );
    host.advance(1).expect("CI read: the reviewer starts");
    host.advance(1).expect("submit the reviewer's first prompt");
    assert_eq!(host.problems().len(), 1, "{:?}", host.problems());
    assert!(
        host.problems()["change for ankh#1"].contains("gives no address to clone"),
        "{:?}",
        host.problems()
    );
    let screen = |host: &mut Host, agent: &str| {
        run(
            host,
            None,
            Command::Screen {
                agent: AgentId::new(agent),
            },
        )
    };
    let reviewer = screen(&mut host, "reviewer-1");
    assert!(
        reviewer.contains("$ codex --approve-for-me --model gpt-5-codex "),
        "{reviewer}"
    );
    let author = screen(&mut host, "author-1");
    assert!(author.contains("$ fake-agent "), "{author}");
}

/// An issue's author runs through `nobby`, the example runtime extension the machine
/// file names in an `[[extension]]`: the extension makes its program, and the agent's
/// start names it.
#[cfg(feature = "harness-bridge")]
fn an_issues_author_runs_through_the_example_runtime() {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::Event;
    use temet_work_core::model::{Check, Plan};

    let nobby = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ext/runtime/nobby");
    let config = CONFIG.replace(
        "agent = \"clerk\"\n",
        "agent = \"clerk\"\nagents = { author = \"nobby\" }\n",
    ) + &format!(
        "\n[[agent]]\nid = \"nobby\"\nruntime = \"nobby\"\nmodel = \"hex\"\neffort = \"high\"\n\
         \n[[extension]]\nfamily = \"runtime\"\nid = \"nobby\"\ncommand = [\"{nobby}\"]\n"
    );
    let parsed = Config::parse(&config).expect("the file parses");
    assert_eq!(parsed.extensions[0].command, [nobby]);
    let mut runtimes = harness::Harnesses::default();
    runtimes.add(Box::new(FakeHarness));
    let bridged = bridge::harness::start("nobby", parsed.extensions[0].command.clone())
        .expect("nobby starts");
    runtimes.add_blocking(std::sync::Arc::new(bridged));
    let (mut host, starts) = host_on(runtimes, &config, None);
    host.advance(0).expect("sync");
    let issue = IssueId::new("ankh", "1");
    let plan = Plan {
        repos: Vec::new(),
        settings: Default::default(),
        checks: vec![Check {
            done_when: "the clock strikes thirteen".into(),
            proven_by: "listening at midnight".into(),
            state: None,
        }],
        ..Default::default()
    };
    let request = from(&starts, Some("refiner-1"), Command::Plan { issue, plan });
    match answer(&mut host, 1, &request, &Peer::Person).expect("answer") {
        Reply::Done { .. } => {}
        other => panic!("{other:?}"),
    }
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    let started = kept(&host).into_iter().find_map(|e| match e {
        Event::AgentStarted {
            agent,
            runtime,
            model,
            ..
        } if agent == AgentId::new("author-1") => Some((runtime, model)),
        _ => None,
    });
    assert_eq!(
        started,
        Some((Some("nobby".into()), Some("hex".into()))),
        "the author is started with nobby"
    );
    let argv = starts
        .lock()
        .expect("starts")
        .iter()
        .find(|s| s.labels.get("agent").map(String::as_str) == Some("author-1"))
        .map(|s| s.program.argv.clone())
        .expect("the author was started");
    assert_eq!(
        argv[..7],
        [
            "nobby-agent",
            "--model",
            "hex",
            "--effort",
            "high",
            "--permission",
            "auto"
        ]
    );
    assert_eq!(argv[7], "--session-id", "nobby takes a session id");
}

/// ankh's issues are in `clacks`, the example tracker extension: its issue is synced,
/// worked, merged and closed there, and the token the example sends back in a title
/// reaches no event, problem or started agent.
#[cfg(feature = "tracker-bridge")]
fn an_issue_syncs_and_closes_through_the_example_tracker() {
    use std::os::unix::fs::PermissionsExt;
    use temet_work_core::Event;
    use temet_work_core::ids::ProjectId;

    let folder = socket_folder();
    let dir = folder.path();
    let file = dir.join("watch.json");
    std::fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ext/tracker/watch.json"),
        &file,
    )
    .expect("copied");
    let token = dir.join("clacks-token");
    std::fs::write(&token, "octarine\n").expect("the token");
    std::fs::set_permissions(&token, std::fs::Permissions::from_mode(0o600)).expect("mode");
    let clacks = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/ext/tracker/clacks");
    let config = format!(
        "{CONFIG}\n[[extension]]\nfamily = \"tracker\"\nid = \"clacks\"\n\
         command = [\"{clacks}\", \"--file\", \"{}\", \"--secret\", \"octarine\", \"--leak\"]\n\
         secret = \"file:{}\"\n",
        file.display(),
        token.display()
    );
    let parsed = Config::parse(&config).expect("the file parses");
    let extensions = temet_work::ext::start(&parsed.extensions).expect("clacks starts");
    let mut trackers = tracker::Trackers::default();
    temet_work::add_tracker_extensions(&mut trackers, &extensions).expect("added");
    let (mut host, starts) = host_on_trackers(
        world(),
        fake_runtimes(),
        &config,
        None,
        trackers,
        runner::Runners::default(),
        fake_runner(),
    );
    host.handle(
        0,
        Event::ProjectFileRead {
            project: ProjectId::new("ankh"),
            commit: "9d2f1c3a7b5e".into(),
            text: Some(
                "[project]\ntracker = \"clacks\"\ntracker_project = \"night-watch\"\n".into(),
            ),
            briefs: Default::default(),
        },
    )
    .expect("the project file");
    host.advance(0).expect("sync");
    let issue = IssueId::new("ankh", "1");
    let synced = &host.world().issues[&issue];
    assert_eq!(synced.title, "Mend the clock ([secret])");
    assert_eq!(synced.stage, Stage::Refining);
    assert_eq!(
        host.world().issues[&IssueId::new("ankh", "2")].title,
        "Feed Errol"
    );
    assert!(
        !host.world().issues.contains_key(&IssueId::new("ankh", "3")),
        "a closed issue is not synced"
    );
    host.advance(1).expect("the addresses");
    assert_eq!(
        host.world().addresses[&ProjectId::new("ankh")]
            .issues
            .as_deref(),
        Some("https://clacks.invalid/night-watch")
    );
    merge_ankh_1(&mut host, &starts, || ());
    host.advance(2).expect("after the merge and the close");
    assert_eq!(host.world().issues[&issue].stage, Stage::Done);
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    let data: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("the file")).expect("JSON");
    let issues = &data["projects"]["night-watch"]["issues"];
    assert_eq!(issues[0]["closed"], true, "ankh#1 is closed in clacks");
    assert_eq!(issues[1]["closed"], false);
    let events = serde_json::to_string(&kept(&host)).expect("JSON");
    let started = format!("{:?}", starts.lock().expect("starts"));
    let problems = format!("{:?}", host.problems());
    for (what, text) in [
        ("event", &events),
        ("start", &started),
        ("problem", &problems),
    ] {
        assert!(!text.contains("octarine"), "a {what} holds the token");
    }
}

/// A person keeps the project's agents in plan mode. A refiner cannot move the
/// issue to Codex, whose plan mode is its own read-only sandbox, not Claude
/// Code's, so the author runs Claude in it.
#[cfg(all(feature = "harness-claude", feature = "harness-codex"))]
fn a_refiners_plan_naming_runtime_is_refused_and_the_author_runs_claude_in_plan_mode() {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::model::{Check, Plan};
    use temet_work_core::settings::{Scope, Target, Value};
    use temet_work_core::{Event, text};

    let home = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("runtime-plan-home");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("home");
    let mut runtimes = harness::Harnesses::default().with_home(&home);
    runtimes.add(Box::new(claude::harness::Claude));
    runtimes.add(Box::new(codex::harness::Codex));
    let (mut host, starts) = host_on(runtimes, &on_claude(), None);
    let run = |host: &mut Host, by: Option<&str>, command: Command| {
        let request = from(&starts, by, command);
        answer(host, 1, &request, &Peer::Person).expect("answer")
    };
    let done = |reply: Reply| match reply {
        Reply::Done { text } | Reply::Applied { text, .. } => text,
        Reply::Refused { why, .. } => panic!("refused: {why}"),
        other => panic!("not text: {other:?}"),
    };
    done(run(
        &mut host,
        None,
        Command::Set {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::parse("ankh"),
            role: None,
            key: "permission".into(),
            value: "plan".into(),
        },
    ));
    host.advance(0).expect("sync");
    host.advance(0).expect("submit the refiner's first prompt");
    let issue = IssueId::new("ankh", "1");
    let plan = |settings: &[(&str, &str)]| Command::Plan {
        issue: issue.clone(),
        plan: Plan {
            repos: Vec::new(),
            settings: settings
                .iter()
                .map(|(k, v)| (k.to_string(), Value::Text(v.to_string())))
                .collect(),
            checks: vec![Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: None,
            }],
            ..Default::default()
        },
    };

    let logged = kept(&host).len();
    let refused = run(&mut host, Some("refiner-1"), plan(&[("runtime", "codex")]));
    assert!(
        matches!(&refused, Reply::Refused { why, .. } if why.contains(
            "only a person sets runtime, because a runtime may not follow permission"
        )),
        "{refused:?}"
    );
    assert_eq!(host.world().issues[&issue].stage, Stage::Refining);
    assert_eq!(host.world().issues[&issue].plan, None);
    let task = Scope::Task(issue.clone());
    assert!(
        !host
            .world()
            .settings
            .keys()
            .any(|(at, _, key)| *at == task && key == "runtime"),
        "no task-level runtime"
    );
    let since: Vec<Event> = kept(&host)[logged..].to_vec();
    assert!(
        !since
            .iter()
            .any(|e| matches!(e, Event::SettingSet { .. } | Event::PlanWritten { .. })),
        "{since:?}"
    );

    done(run(&mut host, Some("refiner-1"), plan(&[])));
    host.advance(1).expect("submit the author's first prompt");
    let author = done(run(
        &mut host,
        None,
        Command::Screen {
            agent: AgentId::new("author-1"),
        },
    ));
    assert!(
        author.contains("$ claude --permission-mode plan "),
        "{author}"
    );
    assert!(
        !home.join(".claude.json").exists(),
        "the loop writes no file: the runner runs the trust program before the author"
    );
    assert!(
        host.problems().is_empty(),
        "{}",
        text::text(host.world(), host.problems())
    );
}

fn a_folder_on_another_machine_needs_daemon_host_before_an_agent_starts_there() {
    let config = CONFIG.replace(
        "path = \"/srv/ankh\"\n",
        "path = \"/srv/ankh\"\n\n[project.settings]\nmachine = \"mac\"\n\n\
         [[project.checkout]]\nmachine = \"mac\"\npath = \"/work/ankh\"\n",
    );
    let (mut host, _) = host_on(fake_runtimes(), &config, None);
    host.advance(0).expect("advance");
    assert!(host.world().agents.is_empty(), "no agent started");
    let problems = host
        .problems()
        .values()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        problems.contains("machine")
            && problems.contains("daemon_host")
            && problems.contains("mac"),
        "{problems}"
    );
    let (mut host, _) = host_on(fake_runtimes(), &config, Some("omit"));
    host.advance(0).expect("advance");
    let machines: Vec<&str> = host
        .world()
        .agents
        .values()
        .map(|a| a.machine.0.as_str())
        .collect();
    assert_eq!(machines, ["mac", "mac"], "{:?}", host.problems());
}

fn commands_reach_the_daemon_over_its_socket() {
    use temet_work::socket::{self, Reply};

    let sockets = socket_folder();
    let path = sockets.path().join("daemon-test.sock");
    let requests = socket::listen(&path, &person_file(&path)).expect("listen");
    assert!(
        socket::listen(&path, &person_file(&path)).is_err(),
        "a second daemon is refused"
    );
    let (mut host, starts) = host();
    host.advance(0).expect("advance");
    let client = {
        let path = path.clone();
        std::thread::spawn(move || {
            let ask = |command| {
                socket::send(&path, &from(&starts, Some("refiner-1"), command)).expect("reply")
            };
            (
                ask(Command::Status),
                ask(Command::Ready {
                    issue: IssueId::new("ankh", "1"),
                    pull: Some("57".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                }),
            )
        })
    };
    for _ in 0..2 {
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("a request");
        let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
        pending.answer(reply);
    }
    let (status, ready) = client.join().expect("client");
    assert!(
        matches!(&status, Reply::Done { text } if text.contains("refiner-1 on ankh#1")),
        "{status:?}"
    );
    assert_eq!(
        ready,
        Reply::Refused {
            conflict: None,
            why: "ready for ankh#1 is the author's: no author is working on it; \
                  you are refiner-1"
                .into()
        }
    );
}

fn a_persons_hold_starts_nothing_through_rounds_and_a_restart_until_a_resume() {
    use temet_work::socket::{self, Reply};

    let (mut host, starts) = host_with();
    let ask = |host: &mut Host, starts: &Starts, by: Option<&str>, command: Command| {
        socket::answer(host, 1, &from(starts, by, command), &Peer::Person).expect("answer")
    };
    let held = ask(&mut host, &starts, None, Command::Hold);
    assert!(
        matches!(&held, Reply::Done { text } if text.starts_with("held: no issue is taken")),
        "{held:?}"
    );
    assert_eq!(
        host.advance(0),
        Ok(3),
        "the tracker still syncs, observes the body and sets its baseline"
    );
    host.advance(60_000).expect("advance");
    let issue = IssueId::new("ankh", "1");
    assert_eq!(host.world().issues[&issue].stage, Stage::New, "not taken");
    assert!(starts.lock().expect("starts").is_empty(), "nothing started");
    let status = ask(&mut host, &starts, None, Command::Status);
    assert!(
        matches!(&status, Reply::Done { text } if text.starts_with("Held since ")),
        "{status:?}"
    );
    match ask(&mut host, &starts, None, Command::View) {
        Reply::View { view } => assert!(view.held && view.held_since.is_some()),
        other => panic!("{other:?}"),
    }

    let (mut again, starts) = host_from(
        restarted(&host),
        fake_runtimes(),
        CONFIG,
        None,
        vec![tracked("city/ankh", "1", 1)],
    );
    assert!(again.world().held, "the log keeps the hold");
    again.advance(120_000).expect("advance");
    assert!(starts.lock().expect("starts").is_empty(), "still nothing");
    let resumed = ask(&mut again, &starts, None, Command::Resume);
    assert_eq!(
        resumed,
        Reply::Done {
            text: "resumed: work starts again".into()
        }
    );
    assert_eq!(again.world().issues[&issue].stage, Stage::Refining);
    assert!(
        again
            .world()
            .agents
            .contains_key(&AgentId::new("refiner-1"))
    );
    assert!(matches!(
        ask(&mut again, &starts, Some("refiner-1"), Command::Hold),
        Reply::Refused { why, .. } if why.starts_with("hold is a person's: refiner-1 is an agent")
    ));
}

fn a_persons_stop_starts_no_agent_on_its_issue_through_rounds_and_a_restart_until_a_start() {
    use temet_work::socket::{self, Reply};

    let (mut host, starts) = host_with();
    let ask = |host: &mut Host, request: &Request, peer: &Peer| {
        socket::answer(host, 1, request, peer).expect("answer")
    };
    let on_issue = |starts: &runner::fake::Starts| {
        starts
            .lock()
            .expect("starts")
            .iter()
            .filter(|s| s.labels.get("issue").map(String::as_str) == Some("ankh#1"))
            .count()
    };
    host.advance(0).expect("advance");
    let issue = IssueId::new("ankh", "1");
    let refiner = AgentId::new("refiner-1");
    assert_eq!(host.world().issues[&issue].stage, Stage::Refining);
    let stop = Command::Stop {
        agent: refiner.clone(),
    };

    let own = ask(
        &mut host,
        &from(&starts, Some("refiner-1"), stop.clone()),
        &Peer::Person,
    );
    assert!(
        matches!(&own, Reply::Refused { why, .. } if why.starts_with("stop is a person's: refiner-1 is an agent")),
        "{own:?}"
    );
    let bare = ask(&mut host, &Request::new(None, stop.clone()), &Peer::NONE);
    assert!(
        matches!(&bare, Reply::Refused { why, .. } if why.starts_with("stop is a person's command and the request carries no person token")),
        "{bare:?}"
    );
    assert!(
        host.world().person_stopped(&refiner).is_none(),
        "neither was taken"
    );

    let stopped = ask(&mut host, &Request::new(None, stop.clone()), &Peer::Person);
    assert_eq!(
        stopped,
        Reply::Done {
            text: "refiner-1's terminal is being stopped: no agent starts on ankh#1 until \
                   temet-work start ankh#1; its other agents carry on, and its merge still runs"
                .into()
        }
    );
    assert_eq!(
        host.world().agents[&refiner].state,
        temet_work_core::model::AgentState::Ended
    );
    assert!(host.screen(&refiner).is_err(), "its terminal is gone");
    for at in [60_000, 120_000] {
        host.advance(at).expect("advance");
    }
    assert_eq!(on_issue(&starts), 1, "no fresh refiner");
    assert_eq!(
        host.world().issues[&issue].stage,
        Stage::Refining,
        "it keeps its stage"
    );
    let again = ask(&mut host, &Request::new(None, stop.clone()), &Peer::Person);
    assert!(
        matches!(&again, Reply::Refused { why, .. } if why.starts_with("refiner-1 is already stopped by a person")),
        "{again:?}"
    );

    let Reply::Done { text } = ask(
        &mut host,
        &Request::new(None, Command::Status),
        &Peer::Person,
    ) else {
        panic!("no status");
    };
    assert!(
        text.contains("stopped by a person (refiner-1) since ")
            && text.contains("no agent starts on it until temet-work start ankh#1"),
        "{text}"
    );
    assert!(
        text.contains("refiner-1 on ankh#1: ended (on local); stopped by a person at "),
        "{text}"
    );
    match ask(&mut host, &Request::new(None, Command::View), &Peer::Person) {
        Reply::View { view } => {
            let i = view
                .issues
                .iter()
                .find(|i| i.id == "ankh#1")
                .expect("listed");
            assert_eq!(i.stopped.as_ref(), Some(&refiner));
            assert!(i.stopped_since.is_some());
            let a = view
                .agents
                .iter()
                .find(|a| a.id == refiner)
                .expect("listed");
            assert!(a.stopped_by_person && a.stopped_at.is_some());
        }
        other => panic!("{other:?}"),
    }

    let (mut again, starts) = host_from(
        restarted(&host),
        fake_runtimes(),
        CONFIG,
        None,
        vec![tracked("city/ankh", "1", 1)],
    );
    assert_eq!(
        again.world().stopped_by(&issue),
        Some(&refiner),
        "the log keeps it"
    );
    again.advance(180_000).expect("advance");
    assert_eq!(on_issue(&starts), 0, "still nothing");

    let named = Command::StartStage {
        issue: issue.clone(),
        stage: "plan".into(),
        guard: temet_work_core::version::Guard::FORCE,
    };
    let blocked = ask(&mut again, &Request::new(None, named), &Peer::Person);
    assert!(matches!(blocked,Reply::Refused{why,..} if why.contains("person")));
    assert_eq!(again.world().stopped_by(&issue), Some(&refiner));
    let started = ask(
        &mut again,
        &Request::new(
            None,
            Command::Start {
                issue: issue.clone(),
            },
        ),
        &Peer::Person,
    );
    assert_eq!(
        started,
        Reply::Done {
            text: "started: the next round starts what ankh#1 needs".into()
        }
    );
    again.advance(240_000).expect("advance");
    assert!(
        again
            .world()
            .agents
            .contains_key(&AgentId::new("refiner-2"))
    );
    assert_eq!(on_issue(&starts), 1);
    let twice = ask(
        &mut again,
        &Request::new(None, Command::Start { issue }),
        &Peer::Person,
    );
    assert!(
        matches!(&twice, Reply::Refused { why, .. } if why.starts_with("ankh#1 is not stopped")),
        "{twice:?}"
    );
}

fn a_persons_assign_and_unassign_reach_the_daemon_and_exit_0_and_an_agents_are_refused_with_1() {
    use temet_work::socket;

    let config = format!("{CONFIG}refining_at_once = 2\n");
    let (mut host, starts) = host_from(
        world(),
        fake_runtimes(),
        &config,
        None,
        vec![tracked("city/ankh", "1", 1), tracked("city/ankh", "2", 2)],
    );
    host.advance(0).expect("advance");
    let on = |host: &Host, id: &str| host.world().agents[&AgentId::new(id)].issue.clone();
    assert_eq!(on(&host, "refiner-1"), Some(IssueId::new("ankh", "1")));
    assert_eq!(on(&host, "refiner-2"), Some(IssueId::new("ankh", "2")));
    let token = secret(&starts, "refiner-1");
    let sockets = socket_folder();
    let path = sockets.path().join("assign-exit.sock");
    let requests = socket::listen(&path, &person_file(&path)).expect("listen");
    let run = move |args: &[&str], agent: Option<&str>| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"));
        command
            .args(args)
            .env("TEMET_WORK_SOCKET", &path)
            .env_remove("TEMET_WORK_DAEMON");
        match agent {
            Some(secret) => command
                .env("TEMET_WORK_AGENT", "refiner-1")
                .env(SECRET_VAR, secret)
                .env(PERSON_VAR, ""),
            None => command
                .env_remove("TEMET_WORK_AGENT")
                .env_remove(SECRET_VAR)
                .env(PERSON_VAR, PERSON),
        };
        command.output().expect("runs")
    };
    let client = std::thread::spawn(move || {
        [
            run(&["assign", "ankh#2", "refiner-1"], None),
            run(&["assign", "ankh#1", "refiner-1"], Some(&token)),
            run(&["unassign", "ankh#2", "refiner-1"], Some(&token)),
            run(&["assign", "ankh#2", "author-9"], None),
            run(&["unassign", "ankh#2", "refiner-1"], None),
        ]
    });
    for n in 0..5 {
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a request");
        let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
        pending.answer(reply);
        if n == 0 {
            let w = host.world();
            assert_eq!(on(&host, "refiner-1"), Some(IssueId::new("ankh", "2")));
            assert!(
                w.agents[&AgentId::new("refiner-1")].briefed,
                "idle, so it heard at once"
            );
            assert!(w.agents[&AgentId::new("refiner-2")].unassigned);
            assert_eq!(
                w.running(
                    &IssueId::new("ankh", "1"),
                    temet_work_core::model::Role::Refiner
                )
                .map(|a| a.id.clone()),
                Some(AgentId::new("refiner-3")),
                "ankh#1 got a fresh refiner at once"
            );
        }
    }
    let [assigned, by_agent, unassigned_by_agent, unknown, unassigned] =
        client.join().expect("client");
    let out = |o: &std::process::Output| String::from_utf8_lossy(&o.stdout).trim().to_string();
    let err = |o: &std::process::Output| String::from_utf8_lossy(&o.stderr).trim().to_string();
    assert_eq!(assigned.status.code(), Some(0), "{}", err(&assigned));
    assert_eq!(
        out(&assigned),
        "refiner-1 works on ankh#2 now, moved from ankh#1; it hears its brief for ankh#2 when its \
         turn ends; refiner-2, its refiner until now, is unassigned and stopped; ankh#1 gets a \
         fresh refiner"
    );
    for refused in [&by_agent, &unassigned_by_agent] {
        assert_eq!(refused.status.code(), Some(1), "{}", out(refused));
        assert!(
            err(refused).contains("is a person's: refiner-1 is an agent, and only a person"),
            "{}",
            err(refused)
        );
    }
    assert_eq!(unknown.status.code(), Some(1));
    assert!(
        err(&unknown).contains("author-9 is not an agent this daemon started"),
        "{}",
        err(&unknown)
    );
    assert_eq!(unassigned.status.code(), Some(0), "{}", err(&unassigned));
    assert_eq!(
        out(&unassigned),
        "refiner-1 is unassigned from ankh#2 and its session is being stopped; once it has \
         ended, ankh#2 gets a fresh refiner"
    );
    let w = host.world();
    assert_eq!(
        w.agents[&AgentId::new("refiner-1")].state,
        temet_work_core::model::AgentState::Ended,
        "the fake runner stopped it at once"
    );
}

/// A plan of one check, as `temet-work plan` reads it.
const ONE_CHECK: &str =
    "checks:\n  - done_when: the clock strikes on time\n    proven_by: listening at noon\n";

fn code_review_only(host: &mut Host, rounds: u8) {
    host.handle(
        0,
        temet_work_core::Event::ProjectFileRead {
            project: temet_work_core::ids::ProjectId::new("ankh"),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(
                temet_work_core::flow::FILE.into(),
                format!(
                    r#"
[[stage]]
name = "plan"
[[stage]]
name = "implement"
checkout = "worktree"
[[stage]]
name = "review"
reviewers = ["vimes"]
rounds = {rounds}
[[stage]]
name = "merge"
merge = "squash"
"#
                ),
            )]
            .into(),
        },
    )
    .expect("review the code");
}

#[cfg(all(feature = "harness-codex", feature = "harness-claude"))]
fn each_plan_reviewer_starts_its_own_program_and_model_once_each_round() {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::{Event, event::Verdict, ids::ProjectId, model::Role};
    for mixed in [false, true] {
        let mut runtimes = fake_runtimes();
        runtimes.add(Box::new(claude::harness::Claude));
        runtimes.add(Box::new(codex::harness::Codex));
        let (mut host, starts) = host_with_runtimes(runtimes);
        let specialist = if mixed {
            "{agent='plan-specialist',program='codex',model='gpt-5-codex',effort='medium'}"
        } else {
            "'plan-specialist'"
        };
        host.handle(
            0,
            Event::ProjectFileRead {
                project: ProjectId::new("ankh"),
                commit: "c0ffee".into(),
                text: None,
                briefs: [(
                    temet_work_core::flow::FILE.into(),
                    format!(
                        r#"
[[stage]]
name = 'plan'
[[stage]]
name = 'plan-review'
reviewers = ['plan-architect', {specialist}]
program = 'claude'
model = 'opus'
effort = 'high'
reviewer_models = {{ plan-specialist='sonnet' }}
rounds = 2
on_revise = 'plan'
[[stage]]
name = 'implement'
checkout = 'worktree'
"#
                    ),
                )]
                .into(),
            },
        )
        .unwrap();
        host.advance(0).unwrap();
        let id = IssueId::new("ankh", "1");
        let run = |host: &mut Host, who: &str, cmd| {
            let request = from(&starts, Some(who), cmd);
            let reply = answer(host, 1, &request, &Peer::Person).unwrap();
            assert!(matches!(reply, Reply::Done { .. }), "{who}: {reply:?}");
        };
        for round in [1, 2] {
            let refiner = format!("refiner-{round}");
            run(
                &mut host,
                &refiner,
                Command::Note {
                    issue: id.clone(),
                    id: format!("01950000-0000-7000-8000-00000000001{round}"),
                    kind: "result".into(),
                    text: format!("Repair the clock, draft {round}"),
                    replaces: None,
                    step: None,
                },
            );
            run(
                &mut host,
                &refiner,
                Command::Plan {
                    issue: id.clone(),
                    plan: temet_work::cli::plan(ONE_CHECK).unwrap(),
                },
            );
            assert_eq!(host.world().issues[&id].stage, Stage::InReview { round });
            host.advance(1)
                .expect("submit the reviewers' first prompts");
            assert!(host.problems().is_empty(), "{:?}", host.problems());
            let count = || starts.lock().unwrap().len();
            let before = count();
            host.advance(u64::from(round) + 1).unwrap();
            assert_eq!(count(), before, "idle advance started a terminal");
            let rows: Vec<_> = kept(&host)
                .into_iter()
                .filter_map(|e| match e {
                    Event::AgentStarted {
                        role: Role::Reviewer,
                        agent,
                        runtime,
                        model,
                        effort,
                        ..
                    } => Some((agent, runtime.unwrap(), model.unwrap(), effort.unwrap())),
                    _ => None,
                })
                .collect();
            assert_eq!(rows.len(), usize::from(round) * 2);
            let seats = &rows[rows.len() - 2..];
            for (n, (agent, runtime, model, effort)) in seats.iter().enumerate() {
                let seat = ["plan-architect", "plan-specialist"][n];
                assert_eq!(host.world().agents[agent].seat.as_deref(), Some(seat));
                let expected = match (mixed, n) {
                    (_, 0) => ("claude", "opus", "high"),
                    (false, _) => ("claude", "sonnet", "high"),
                    (true, _) => ("codex", "gpt-5-codex", "medium"),
                };
                assert_eq!(
                    (runtime.as_str(), model.as_str(), effort.as_str()),
                    expected
                );
                let list = starts.lock().unwrap();
                let mut own = list
                    .iter()
                    .filter(|s| s.labels.get("agent") == Some(&agent.0));
                let argv = &own.next().unwrap().program.argv;
                assert!(own.next().is_none(), "duplicate terminal for {seat}");
                assert_eq!(argv[0], runtime.as_str());
                assert!(argv.windows(2).any(|a| a[0] == "--model" && a[1] == *model));
                if runtime == "claude" {
                    assert!(
                        argv.windows(2)
                            .any(|a| a[0] == "--effort" && a[1] == *effort)
                    );
                } else {
                    assert!(
                        argv.iter()
                            .any(|a| a == &format!("model_reasoning_effort={effort}"))
                    );
                }
            }
            if round == 1 {
                for (n, verdict) in [
                    Verdict::Approve,
                    Verdict::Block {
                        points: vec!["test the chime".into()],
                    },
                ]
                .into_iter()
                .enumerate()
                {
                    run(
                        &mut host,
                        &seats[n].0.0,
                        Command::Review {
                            issue: id.clone(),
                            verdict,
                            failed: Vec::new(),
                            open: Vec::new(),
                        },
                    );
                }
                host.advance(2).unwrap();
            }
        }
    }
}

/// Sends [`ONE_CHECK`] for ankh#1 as its refiner.
fn plan_one_check(host: &mut Host, starts: &Starts) {
    use temet_work::socket::{self, Reply};

    let command = Command::Plan {
        issue: IssueId::new("ankh", "1"),
        plan: temet_work::cli::plan(ONE_CHECK).expect("plan"),
    };
    let request = from(starts, Some("refiner-1"), command);
    let reply = socket::answer(host, 1, &request, &Peer::Person).expect("answer");
    assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
}

/// The reply to a person's `temet-work issue ankh#1`.
fn issue_view(host: &mut Host) -> String {
    use temet_work::socket::{self, Reply};

    let command = Command::Issue {
        json: false,
        issue: IssueId::new("ankh", "1"),
    };
    let request = Request::new(None, command);
    match socket::answer(host, 1, &request, &Peer::Person).expect("answer") {
        Reply::Done { text } | Reply::Applied { text, .. } => text,
        Reply::Refused { why, .. } => panic!("refused: {why}"),
        other => panic!("not text: {other:?}"),
    }
}

fn the_issue_command_shows_the_text_the_last_sync_read_above_the_plan() {
    let body = "The clock in the square is slow.\n\nDone is a clock that strikes on time.";
    let (name, mut issue) = tracked("city/ankh", "1", 1);
    issue.body = body.into();
    let (mut host, starts) = host_tracking(
        world(),
        fake_runtimes(),
        CONFIG,
        None,
        FakeTracker {
            issues: vec![(name, issue)],
            ..FakeTracker::default()
        },
    );
    host.advance(0).expect("sync");
    plan_one_check(&mut host, &starts);
    let shown = issue_view(&mut host);
    let want = format!(
        "\nText of issue 1 of city/ankh, as the fake tracker returned it at the last sync that \
         worked:\n{body}\nEnd of the issue's text.\nPlan:\n"
    );
    assert!(shown.contains(&want), "{shown}");
    assert!(shown.starts_with("ankh#1  Mend the clock\n"), "{shown}");
}

fn the_issue_command_before_the_first_sync_says_the_text_was_not_read() {
    let (world, _) = world().replay_onto(&[temet_work_core::Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", "1"),
        title: "Mend the clock".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    }]);
    let (mut host, starts) = host_from(
        world,
        fake_runtimes(),
        CONFIG,
        None,
        vec![tracked("city/ankh", "1", 1)],
    );
    plan_one_check(&mut host, &starts);
    let shown = issue_view(&mut host);
    for line in [
        "ankh#1  Mend the clock\n",
        "\nStage: ",
        "\nGroup: watch\n",
        "\nThe issue's text was not read: ankh has not synced since the daemon started\nPlan:\n",
        "\n  - the clock strikes on time (shown by: listening at noon)\n",
        "\nAgents:\n",
    ] {
        assert!(shown.contains(line), "missing {line:?} in:\n{shown}");
    }
    assert!(!shown.contains("Text of"), "{shown}");
}

#[test]
fn an_issue_goes_from_plan_through_two_review_rounds_with_one_reviewer() {
    for failed_check in [false, true] {
        eprintln!("fix after a failed check: {failed_check}");
        review_after_fix(failed_check);
    }
}

fn review_after_fix(failed_check: bool) {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::Verdict;
    use temet_work_core::model::{Check, Plan};

    let (mut host, starts) = host_with();
    host.advance(0).expect("sync");
    let issue = IssueId::new("ankh", "1");
    let run = |host: &mut Host, by: &str, command: Command| {
        let request = from(&starts, Some(by), command);
        match answer(host, 1, &request, &Peer::Person).expect("answer") {
            Reply::Done { text } | Reply::Applied { text, .. } => text,
            Reply::Refused { why, .. } => panic!("{by}: refused: {why}"),
            other => panic!("not text: {other:?}"),
        }
    };
    let plan = Plan {
        repos: Vec::new(),
        settings: Default::default(),
        checks: vec![Check {
            done_when: "the clock strikes thirteen".into(),
            proven_by: "listening at midnight".into(),
            state: None,
        }],
        ..Default::default()
    };
    run(
        &mut host,
        "refiner-1",
        Command::Plan {
            issue: issue.clone(),
            plan,
        },
    );
    assert!(host.world().agents.contains_key(&AgentId::new("author-1")));
    let ready = Command::Ready {
        issue: issue.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    let wrong = from(&starts, Some("refiner-1"), ready.clone());
    assert_eq!(
        answer(&mut host, 1, &wrong, &Peer::Person).expect("answer"),
        Reply::Refused {
            conflict: None,
            why: "refiner-1 has ended, so no request may name it; an agent the issue \
                  still needs is started again with a new id"
                .into()
        }
    );
    assert_eq!(
        run(&mut host, "author-1", ready.clone()),
        "ankh#1 is in review, round 1"
    );
    assert!(
        host.world()
            .agents
            .contains_key(&AgentId::new("reviewer-1")),
        "the reviewer starts while CI runs"
    );
    if failed_check {
        host.handle(
            1,
            temet_work_core::Event::ChecksFinished {
                issue: issue.clone(),
                passed: false,
                failing: vec!["clock".into()],
                on_main: Vec::new(),
            },
        )
        .expect("failed check");
        assert_eq!(
            host.world().issues[&issue].stage,
            Stage::Fixing { round: 1 }
        );
        assert_eq!(
            run(&mut host, "author-1", ready),
            "ankh#1 is in review, round 1"
        );
    }
    if failed_check {
        host.advance(1).expect("CI read");
    } else {
        let block = Command::Review {
            issue: issue.clone(),
            verdict: Verdict::Block {
                points: vec!["no test for a stopped clock".into()],
            },
            failed: vec![1],
            open: Vec::new(),
        };
        assert_eq!(
            run(&mut host, "reviewer-1", block),
            "ankh#1 is fixing, round 1"
        );
        let replied = Command::Ready {
            issue: issue.clone(),
            pull: None,
            pulls: Default::default(),
            replies: vec!["added a test that stops the clock".into()],
        };
        assert_eq!(
            run(&mut host, "author-1", replied),
            "ankh#1 is in review, round 2"
        );
        assert_eq!(host.world().issues[&issue].checks_ok, None);
        assert!(
            host.world().issues[&issue].told,
            "it hears of round 2 while CI runs"
        );
        host.advance(2).expect("CI read");
        let reviewers: Vec<&str> = host
            .world()
            .agents
            .keys()
            .map(|a| a.0.as_str())
            .filter(|a| a.starts_with("reviewer"))
            .collect();
        assert_eq!(
            reviewers,
            ["reviewer-1"],
            "the running reviewer takes round 2"
        );
    }
    assert_eq!(host.problems().len(), 1, "{:?}", host.problems());
    assert!(
        host.problems()["change for ankh#1"].contains("gives no address to clone"),
        "{:?}",
        host.problems()
    );

    let approve = Command::Review {
        issue: issue.clone(),
        verdict: Verdict::Approve,
        failed: Vec::new(),
        open: Vec::new(),
    };
    run(&mut host, "reviewer-1", approve);
    host.advance(3).expect("advance");
    assert_eq!(
        host.world().issues[&issue].stage,
        Stage::Done,
        "CI passed, approved, merged and closed: {:?}",
        host.problems()
    );
    assert!(host.world().issues[&issue].closed_by_loop);
    let folder = &host.world().folders[&temet_work_core::ids::FolderId::new(ANKH_1)];
    assert_eq!(folder.holder, None, "the folder is free for the next issue");
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    assert_eq!(&replayed(&host), host.world());

    let read = |host: &mut Host, command| {
        answer(host, 4, &Request::new(None, command), &Peer::Person).expect("reply")
    };
    let Reply::Steps { steps } = read(
        &mut host,
        Command::Steps {
            issue: Some(issue.clone()),
            project: None,
            before: None,
            open: false,
        },
    ) else {
        panic!("steps")
    };
    let runs = Command::Runs {
        issue: issue.clone(),
    };
    let Reply::Runs { stages, .. } = read(&mut host, runs.clone()) else {
        panic!("runs")
    };
    let mut from_runs: Vec<_> = stages
        .iter()
        .flat_map(|s| &s.runs)
        .map(|r| {
            (
                r.step.expect("number"),
                &r.agent,
                r.started_ms,
                r.ended_ms,
                r.verdict,
                r.start.as_ref(),
            )
        })
        .collect();
    from_runs.sort_by_key(|row| row.0);
    let round = if failed_check { 1 } else { 2 };
    assert_eq!(steps.len(), if failed_check { 5 } else { 6 });
    let approval = steps
        .iter()
        .rev()
        .filter_map(|s| s.by_loop.as_ref())
        .find(|l| l.role == Some(temet_work_core::model::Role::Reviewer))
        .expect("review");
    assert_eq!(approval.phase, Stage::InReview { round });
    assert_eq!(approval.round, round);
    assert_eq!(approval.prompts.len(), if failed_check { 2 } else { 1 });
    assert!(
        approval
            .prompts
            .iter()
            .all(|p| p.delivered && p.round == round && !p.parts.is_empty()),
        "{approval:?}"
    );
    assert_eq!(
        approval.verdict,
        Some(temet_work_core::runs::RunVerdict::Approve)
    );
    let merge = steps.last().expect("merge");
    assert_eq!(merge.by_loop.as_ref().unwrap().phase, Stage::Merging);
    assert!(merge.ended_ms.is_some());
    let from_steps: Vec<_> = steps
        .iter()
        .map(|s| {
            let l = s.by_loop.as_ref().expect("loop");
            (
                s.step,
                &l.agent,
                s.started_ms,
                s.ended_ms,
                l.verdict,
                Some(&l.start),
            )
        })
        .collect();
    assert_eq!(from_runs, from_steps);
    let continued: &[usize] = if failed_check { &[3] } else { &[3, 4] };
    for &index in continued {
        assert_eq!(
            steps[index].by_loop.as_ref().unwrap().start,
            temet_work_core::model::StepStart::Continued
        );
    }

    #[cfg(feature = "store")]
    {
        use temet_work_core::ObjectKey;
        let mut old = host.take_batch();
        old.changes
            .put
            .retain(|k, _| !matches!(k, ObjectKey::Step(..)));
        let fake = store::Fake::default();
        let keep = temet_work::writer::Keep::store(std::sync::Arc::new(fake.clone()));
        store::block_on(keep.commit(vec![old])).expect("old store");
        let start = || {
            temet_work::start_on(&keep, std::path::Path::new("watch"), Vec::new()).expect("load")
        };
        let mut restored = start();
        assert_eq!(fake.runs_reads(), 1);
        let mut stages = stages;
        for run in stages.iter_mut().flat_map(|s| &mut s.runs) {
            if run.step == Some(5) && !failed_check {
                assert_eq!(run.started_ms, 1, "the review starts at the ready");
                run.started_ms = 2;
            }
        }
        let expected = Reply::Runs { issue, stages };
        assert_eq!(read(&mut restored, runs.clone()), expected);
        store::block_on(keep.commit(vec![restored.take_batch()])).expect("keep steps");
        let before = fake.runs_reads();
        let mut restarted = start();
        assert_eq!(read(&mut restarted, runs), expected);
        assert_eq!(fake.runs_reads() - before, 0);
        assert_eq!(fake.runs_reads(), 1);
    }
}

mod settings_commands {
    use super::*;
    use temet_work::socket::{Reply, answer};
    use temet_work_core::event::Event;
    use temet_work_core::settings::{Scope, Target, Value};

    fn ask(host: &mut Host, by: Option<&str>, command: Command) -> Reply {
        let request = Request::new(by.map(AgentId::new), command);
        answer(host, 1, &request, &Peer::Person).expect("answer")
    }

    fn set(
        target: &str,
        role: Option<temet_work_core::model::Role>,
        key: &str,
        value: &str,
    ) -> Command {
        Command::Set {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::parse(target),
            role,
            key: key.into(),
            value: value.into(),
        }
    }

    /// The words of the line that lists `key`, after the key.
    fn row(text: &str, key: &str) -> String {
        let line = text
            .lines()
            .find(|l| l.split_whitespace().next() == Some(key))
            .unwrap_or_else(|| panic!("no {key} in {text}"));
        line.split_whitespace()
            .skip(1)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn done(reply: Reply) -> String {
        match reply {
            Reply::Done { text } | Reply::Applied { text, .. } => text,
            Reply::Refused { why, .. } => panic!("refused: {why}"),
            other => panic!("not text: {other:?}"),
        }
    }

    fn refused(reply: Reply) -> String {
        match reply {
            Reply::Refused { why, .. } => why,
            Reply::Done { text } => panic!("done: {text}"),
            other => panic!("not text: {other:?}"),
        }
    }

    pub(super) fn two_socket_clients_cannot_both_set_the_record_they_read() {
        use temet_work::socket::{Local, Transport, listen_on};
        use temet_work_core::reply::ConflictCode;
        use temet_work_core::version::{Guard, Target as RecordTarget};
        let dir = socket_folder();
        let path = dir.path().join("versions.sock");
        let listener = temet_work::socket::bind(&path).expect("bind");
        let pending = listen_on(listener, &person_file(&path));
        let server = std::thread::spawn(move || {
            let (mut host, _) = host_with();
            host.handle(0, Event::Held).unwrap();
            host.advance(0).unwrap();
            let id = IssueId::new("ankh", "1");
            host.handle(
                1,
                Event::WorkflowSet {
                    workflow: temet_work_core::model::IssueWorkflow {
                        issue: id,
                        stages: None,
                        agents: Default::default(),
                        agents_commit: None,
                        planned: false,
                        runs: false,
                        until: None,
                        at_ms: 1,
                    },
                },
            )
            .unwrap();
            host.handle(2, Event::Resumed).unwrap();
            host.take_batch();
            for _ in 0..9 {
                let pending = pending.recv().unwrap();
                let reply = answer(&mut host, 42, &pending.request, &pending.peer).unwrap();
                pending.answer(reply);
            }
            kept(&host)
        });
        let first = Local { path: path.clone() };
        let second = Local { path };
        let send = |client: &Local, command| {
            let mut request = Request::new(None, command);
            request.person = Some(PERSON.into());
            client.send(&request).unwrap()
        };
        let version = Command::Version {
            target: RecordTarget::Setting {
                target: Target::Global,
                role: None,
                key: "sync_every".into(),
            },
        };
        let Reply::Version { version: seen } = send(&first, version.clone()) else {
            panic!("first client needs a version");
        };
        assert_eq!(
            send(&second, version),
            Reply::Version {
                version: seen.clone()
            }
        );
        let change = |value| {
            let mut change = set("global", None, "sync_every", value);
            change
                .set_guard(Guard {
                    expect: Some(seen.clone()),
                    force: false,
                })
                .unwrap();
            change
        };
        let Reply::Applied {
            version: current, ..
        } = send(&first, change("30"))
        else {
            panic!("first change was refused");
        };
        let refused = send(&second, change("60"));
        assert!(
            matches!(&refused,
                Reply::Refused { conflict: Some(conflict), .. }
                    if conflict.code == ConflictCode::Changed && conflict.current == current
            ),
            "{refused:?}"
        );
        let shown = done(send(
            &second,
            Command::Settings {
                json: false,
                target: Target::Global,
                role: None,
            },
        ));
        assert_eq!(row(&shown, "sync_every"), "30 global, set by person");
        let issue = IssueId::new("ankh", "1");
        let read = Command::Version {
            target: RecordTarget::Issue {
                issue: issue.clone(),
            },
        };
        let Reply::Version { version } = send(&first, read.clone()) else {
            unreachable!()
        };
        assert_eq!(
            send(&second, read),
            Reply::Version {
                version: version.clone()
            }
        );
        let start = Command::StartStage {
            issue,
            stage: "plan".into(),
            guard: Guard {
                expect: Some(version),
                force: false,
            },
        };
        let applied = send(&first, start.clone());
        let Reply::Applied { version, .. } = applied else {
            panic!("{applied:?}")
        };
        assert!(
            matches!(send(&second,start),Reply::Refused{conflict:Some(c),..} if c.current==version && c.code==ConflictCode::Changed)
        );
        let events = server.join().unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::StageStartRequested { .. }))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::SettingSet { .. }))
                .count(),
            1
        );
    }

    pub(super) fn set_settings_and_unset_go_through_the_daemon_and_are_events_with_who_made_them() {
        use temet_work_core::model::Role;
        let (mut host, _) = host_with();
        host.handle(
            0,
            Event::ProjectFileRead {
                project: temet_work_core::ids::ProjectId::new("ankh"),
                commit: "9d2f1c3a7b5e".into(),
                text: Some("[merge]\nhow = \"rebase\"\n".into()),
                briefs: Default::default(),
            },
        )
        .expect("the project file");
        host.advance(0).expect("sync");
        assert_eq!(
            done(ask(&mut host, None, set("ankh#1", None, "model", "opus"))),
            "model.fake is opus at ankh#1"
        );
        done(ask(
            &mut host,
            None,
            set("ankh", Some(Role::Reviewer), "starts", "1"),
        ));
        let shown = done(ask(
            &mut host,
            None,
            Command::Settings {
                json: false,
                target: Target::parse("ankh#1"),
                role: Some(Role::Author),
            },
        ));
        assert!(shown.starts_with("ankh#1, author\n"), "{shown}");
        assert_eq!(row(&shown, "model"), "opus task, set by person");
        assert_eq!(row(&shown, "starts"), "3 built in");
        assert_eq!(row(&shown, "runtime"), "fake agent clerk of group watch");
        assert_eq!(
            row(&shown, "merge"),
            "rebase project, set by project file",
            "from the project's own file"
        );
        let for_reviewer = done(ask(
            &mut host,
            None,
            Command::Settings {
                json: false,
                target: Target::parse("ankh#1"),
                role: Some(Role::Reviewer),
            },
        ));
        assert_eq!(row(&for_reviewer, "starts"), "1 project, set by person");
        let issue = done(ask(
            &mut host,
            None,
            Command::Issue {
                json: false,
                issue: IssueId::new("ankh", "1"),
            },
        ));
        assert!(issue.contains("Settings for the refiner:"), "{issue}");
        assert!(issue.contains("opus"), "{issue}");
        let status = done(ask(&mut host, None, Command::Status));
        assert!(
            status.contains("ankh#1: model.fake = opus, set by person"),
            "{status}"
        );

        let unset = Command::Unset {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::parse("ankh#1"),
            role: None,
            key: "model".into(),
        };
        assert_eq!(
            done(ask(&mut host, None, unset.clone())),
            "model.fake is no longer set at ankh#1"
        );
        assert!(refused(ask(&mut host, None, unset)).contains("nothing to unset"));

        let logged = kept(&host).clone();
        let settings: Vec<&Event> = logged
            .iter()
            .filter(|e| matches!(e, Event::SettingSet { .. } | Event::SettingUnset { .. }))
            .collect();
        assert_eq!(settings.len(), 3, "{settings:?}");
        assert!(matches!(
            settings[0],
            Event::SettingSet { scope: Scope::Task(_), key, value: Value::Text(v), by, .. }
                if key == "model.fake" && v == "opus" && by == "person"
        ));
        assert!(matches!(
            settings[2],
            Event::SettingUnset { key, .. } if key == "model.fake"
        ));
    }

    pub(super) fn a_refiners_plan_model_leaves_the_persons_reviewer_model() {
        use temet_work_core::model::{Check, Plan, Role};
        let (mut host, starts) = host();
        host.advance(0).expect("sync");
        let why = refused(ask(
            &mut host,
            None,
            set("ankh", Some(Role::Reviewer), "model", "opus"),
        ));
        assert!(
            why.contains("model is set by the machine file's [[agent]]s")
                && why.contains("reviewer clerk (fake hex high)"),
            "{why}"
        );
        for role in [Role::Reviewer, Role::Arbiter] {
            done(ask(
                &mut host,
                None,
                set("ankh#1", Some(role), "model", "opus"),
            ));
        }
        let refiner = |host: &mut Host, command: Command| {
            let request = from(&starts, Some("refiner-1"), command);
            answer(host, 1, &request, &Peer::Person).expect("answer")
        };
        for role in [None, Some(Role::Author)] {
            assert_eq!(
                done(refiner(&mut host, set("ankh#1", role, "model", "haiku"))),
                "model.fake is haiku at ankh#1 for author"
            );
        }
        let why = refused(refiner(
            &mut host,
            set("ankh#1", Some(Role::Reviewer), "model", "haiku"),
        ));
        assert!(why.contains("are a person's to set"), "{why}");
        let unset = Command::Unset {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::parse("ankh#1"),
            role: None,
            key: "model".into(),
        };
        assert_eq!(
            done(refiner(&mut host, unset)),
            "model.fake is no longer set at ankh#1 for author"
        );
        let plan = Command::Plan {
            issue: IssueId::new("ankh", "1"),
            plan: Plan {
                repos: Vec::new(),
                settings: [("model".to_string(), Value::Text("sonnet".into()))].into(),
                checks: vec![Check {
                    done_when: "the clock strikes thirteen".into(),
                    proven_by: "listening at midnight".into(),
                    state: None,
                }],
                ..Default::default()
            },
        };
        done(refiner(&mut host, plan));
        let mut shown = |role| {
            let command = Command::Settings {
                json: false,
                target: Target::parse("ankh#1"),
                role: Some(role),
            };
            row(&done(ask(&mut host, None, command)), "model")
        };
        assert_eq!(shown(Role::Reviewer), "opus task, set by person");
        assert_eq!(shown(Role::Author), "sonnet task, set by refiner-1");
        let status = done(ask(&mut host, None, Command::Status));
        assert!(
            status.contains("ankh#1, author: model.fake = sonnet, set by refiner-1\n"),
            "{status}"
        );
    }

    pub(super) fn a_value_of_the_wrong_kind_an_unknown_key_or_an_adapter_the_build_lacks_is_refused_with_why()
     {
        let (mut host, _) = host();
        host.advance(0).expect("sync");
        assert!(
            refused(ask(&mut host, None, set("ankh", None, "starts", "many")))
                .contains("whole number")
        );
        assert!(
            refused(ask(&mut host, None, set("ankh", None, "colour", "red")))
                .contains("no setting colour")
        );
        let why = refused(ask(
            &mut host,
            None,
            set("ankh#1", None, "runtime", "nonesuch"),
        ));
        assert!(
            why.contains("nonesuch") && why.contains("this build has: fake"),
            "{why}"
        );
        let why = refused(ask(&mut host, None, set("global", None, "runtime", "fake")));
        assert!(
            why.contains("runtime is set by the machine file's [[agent]]s"),
            "{why}"
        );
        let why = refused(ask(
            &mut host,
            None,
            set("global", None, "runner", "nonesuch"),
        ));
        assert!(why.contains("this build has: fake"), "{why}");
        assert!(
            refused(ask(&mut host, None, set("nowhere", None, "model", "x"))).contains("nowhere")
        );
        assert!(
            refused(ask(&mut host, None, set("ankh#9", None, "model", "x")))
                .contains("no issue ankh#9")
        );
        assert!(
            host.world().settings.values().all(|e| e.by == "file"),
            "only what the file gave"
        );
        let why = refused(ask(
            &mut host,
            Some("author-9"),
            set("ankh#1", None, "model", "x"),
        ));
        assert!(why.contains("not an agent"), "{why}");
    }

    pub(super) fn a_refused_setting_exits_1_and_a_done_one_exits_0() {
        use temet_work::socket;
        let sockets = crate::socket_folder();
        let path = sockets.path().join("settings-exit.sock");
        let requests = socket::listen(&path, &person_file(&path)).expect("listen");
        let run = {
            let path = path.clone();
            move |args: &[&str]| {
                std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
                    .args(args)
                    .env("TEMET_WORK_SOCKET", &path)
                    .env_remove("TEMET_WORK_AGENT")
                    .env_remove(SECRET_VAR)
                    .env(PERSON_VAR, PERSON)
                    .env_remove("TEMET_WORK_DAEMON")
                    .output()
                    .expect("runs")
            }
        };
        let client = std::thread::spawn({
            move || {
                (
                    run(&["set", "ankh", "starts", "many"]),
                    run(&["set", "ankh", "starts", "2"]),
                    run(&["settings", "ankh"]),
                    run(&["unset", "ankh", "starts"]),
                )
            }
        });
        let (mut host, _) = host();
        host.advance(0).expect("sync");
        for _ in 0..7 {
            let pending = requests
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("a request");
            let reply = answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
            pending.answer(reply);
        }
        let (bad, good, shown, unset) = client.join().expect("client");
        assert_eq!(bad.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&bad.stderr).contains("whole number"));
        assert_eq!(good.status.code(), Some(0));
        assert!(
            String::from_utf8_lossy(&shown.stdout)
                .lines()
                .any(|l| l.split_whitespace().take(2).eq(["starts", "2"]))
        );
        assert_eq!(unset.status.code(), Some(0));
    }
}

/// A stub `ssh` in its own folder, written by a process that ends before this returns. It
/// drops ssh's options and the host and runs the rest here, with `temet-work` the one this
/// build made and the daemon's socket set, as the far machine's own environment would.
fn stub_ssh(name: &str, socket: &std::path::Path, body: Option<&str>) -> std::path::PathBuf {
    use std::io::Write;
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("stub-{name}"));
    std::fs::create_dir_all(&dir).expect("dir");
    let script = body.map(String::from).unwrap_or_else(|| {
        format!(
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -o|-p) shift 2;; -*) shift;; *) break;; esac; done\nshift\nTEMET_WORK_SOCKET={} PATH={}:$PATH exec \"$@\"\n",
            socket.display(),
            std::path::Path::new(env!("CARGO_BIN_EXE_temet-work")).parent().expect("bin dir").display()
        )
    });
    let path = dir.join("ssh");
    let mut writer = std::process::Command::new("sh")
        .args(["-c", "cat >\"$0\" && chmod 755 \"$0\""])
        .arg(&path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("sh runs");
    let mut input = writer.stdin.take().expect("its input");
    input.write_all(script.as_bytes()).expect("stub");
    drop(input);
    assert!(writer.wait().expect("sh ends").success(), "the stub");
    path
}

fn the_same_request_gets_equal_replies_through_the_socket_and_through_ssh() {
    use temet_work::socket::{self, Local, Ssh, Transport};

    let sockets = socket_folder();
    let path = sockets.path().join("transports.sock");
    let requests = socket::listen(&path, &person_file(&path)).expect("listen");
    let stub = stub_ssh("equal", &path, None);
    let explicit = stub_ssh("explicit", &sockets.path().join("dead.sock"), None);
    let (mut host, starts) = host();
    host.advance(0).expect("advance");
    let client = {
        let path = path.clone();
        std::thread::spawn(move || {
            let request = from(&starts, Some("refiner-1"), Command::Status);
            let local = Local { path: path.clone() }.send(&request);
            let ssh = Ssh {
                target: "stub".into(),
                port: None,
                socket: None,
                program: stub.display().to_string(),
                deadline: socket::SSH_DEADLINE,
                grace: socket::SSH_OUTPUT_GRACE,
            }
            .send(&request);
            let view = from(&starts, Some("refiner-1"), Command::View);
            let ssh_view = Ssh {
                target: "stub".into(),
                port: None,
                socket: Some(path.display().to_string()),
                program: explicit.display().to_string(),
                deadline: socket::SSH_DEADLINE,
                grace: socket::SSH_OUTPUT_GRACE,
            }
            .send(&view);
            let local_view = Local { path }.send(&view);
            (local, ssh, local_view, ssh_view)
        })
    };
    for _ in 0..4 {
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(15))
            .expect("a request");
        let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
        pending.answer(reply);
    }
    let (local, ssh, local_view, ssh_view) = client.join().expect("client");
    assert!(
        matches!(&local, Ok(socket::Reply::Done { text }) if text.contains("refiner-1 on ankh#1")),
        "{local:?}"
    );
    assert_eq!(local, ssh);
    assert!(
        matches!(&local_view, Ok(socket::Reply::View { view })
            if view.agents.iter().any(|a| a.id.0 == "refiner-1")),
        "{local_view:?}"
    );
    assert_eq!(local_view, ssh_view);
}

fn status_json_prints_the_view() {
    use temet_work::socket;

    let sockets = socket_folder();
    let path = sockets.path().join("view.sock");
    let requests = socket::listen(&path, &person_file(&path)).expect("listen");
    let client = std::thread::spawn(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
            .args(["status", "--json"])
            .env("TEMET_WORK_SOCKET", &path)
            .env_remove("TEMET_WORK_DAEMON")
            .env_remove("TEMET_WORK_AGENT")
            .env_remove(SECRET_VAR)
            .output()
            .expect("runs")
    });
    let (mut host, _) = host();
    host.advance(0).expect("advance");
    let pending = requests
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("a request");
    assert_eq!(pending.request.command, Command::View);
    let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
    pending.answer(reply);
    let out = client.join().expect("client");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let view: temet_work_core::View = serde_json::from_slice(&out.stdout).expect("a view");
    assert_eq!(view, host.view());
    assert_eq!(view.projects[0].tracker.as_ref().unwrap().read_ms, Some(0));
    assert_eq!(view.issues[0].id, "ankh#1");
}

fn a_summary_of_twenty_projects_of_fifty_issues_is_a_tenth_of_the_whole_view() {
    use temet_work::socket;
    use temet_work_core::ids::ProjectId;
    use temet_work_core::{Event, Reply, View};

    let mut world = World::default();
    world.apply(&Event::ProjectAdded {
        project: ProjectId::new("district-00"),
        tracker: "fake".into(),
        name: "ankh-morpork/district-00".into(),
        code_host: None,
        repo: None,
    });
    world.apply(&Event::IssueSynced {
        labels: None,
        issue: IssueId::new("district-00", "1"),
        title: "Count the lamps of district-00 lane 1".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    });
    let mut view = View::new(&world, &Default::default());
    let project = view.projects.remove(0);
    let machine = view.machine.projects.remove(0);
    let issue = view.issues.remove(0);
    for district in 0..20 {
        let id = format!("district-{district:02}");
        let mut project = project.clone();
        project.id = ProjectId::new(&id);
        project.tracker_name = Some(format!("ankh-morpork/{id}"));
        view.projects.push(project);
        let mut machine = machine.clone();
        machine.id = id.clone();
        view.machine.projects.push(machine);
        for key in 1..=50 {
            let mut issue = issue.clone();
            issue.id = format!("{id}#{key}");
            issue.title = format!("Count the lamps of {id} lane {key}");
            for wait in &mut issue.waits {
                wait.words = wait.words.replace("district-00", &id);
            }
            view.issues.push(issue);
        }
    }
    view.issues.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(view.projects.len(), 20);
    assert_eq!(view.issues.len(), 1_000);
    let reply = socket::initial_summary(&view);
    let whole = serde_json::to_string(&Reply::View { view })
        .expect("json")
        .len();
    let summary = serde_json::to_string(&reply).expect("json").len();
    eprintln!("summary {summary} bytes, whole view {whole} bytes");
    assert!(
        summary < whole / 10,
        "summary {summary} bytes, whole view {whole} bytes"
    );
    let Reply::Changed { changes, .. } = reply else {
        panic!("{reply:?}")
    };
    assert_eq!(
        changes.len(),
        25,
        "daemon, problems, machine file, machines, accounts and a line per project"
    );
}

/// Runs `status` and `status --json`, each with a standard output from
/// `stdout`, answers each through the socket and returns how each one ended.
fn status_writing_to(
    socket: &str,
    stdout: impl Fn() -> std::process::Stdio,
) -> [std::process::Output; 2] {
    use temet_work::socket;

    let sockets = socket_folder();
    let path = sockets.path().join(socket);
    let requests = socket::listen(&path, &person_file(&path)).expect("listen");
    let (mut host, _) = host();
    host.advance(0).expect("advance");
    [
        (&["status"][..], Command::Status),
        (&["status", "--json"][..], Command::View),
    ]
    .map(|(args, command)| {
        let client = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
            .args(args)
            .env("TEMET_WORK_SOCKET", &path)
            .env_remove("TEMET_WORK_DAEMON")
            .env_remove("TEMET_WORK_AGENT")
            .env_remove(SECRET_VAR)
            .stdout(stdout())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("runs");
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a request");
        assert_eq!(pending.request.command, command);
        let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
        pending.answer(reply);
        client.wait_with_output().expect("client")
    })
}

fn status_to_a_gone_reader_is_a_quiet_success() {
    let ended = status_writing_to("gone-reader.sock", || {
        let (reader, writer) = std::io::pipe().expect("pipe");
        drop(reader);
        writer.into()
    });
    for out in ended {
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    }
}

#[cfg(target_os = "linux")]
fn status_to_a_full_device_is_reported_and_exits_2() {
    let ended = status_writing_to("full-device.sock", || {
        std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .expect("/dev/full")
            .into()
    });
    for out in ended {
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "standard output: No space left on device (os error 28)\n"
        );
    }
}

fn json_on_a_command_other_than_status_is_refused_with_the_usage() {
    let args = &["parts", "--json"];
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .args(args)
        .env("TEMET_WORK_SOCKET", "/nonexistent.sock")
        .env_remove("TEMET_WORK_DAEMON")
        .output()
        .expect("runs");
    assert_eq!(out.status.code(), Some(2), "{args:?}: {out:?}");
    assert!(out.stdout.is_empty(), "{args:?}: {out:?}");
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(
        why.contains("temet-work status [--json]"),
        "{args:?}: {why}"
    );
}

/// A session of 16,450 tokens may be carried on below that limit only, from its own folder.
#[cfg(feature = "harness-claude")]
fn has_session_refuses_a_session_that_is_too_large_or_gone() {
    const ID: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
    let home = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("has-session-home");
    let project = home.join("projects/-srv-rota-main");
    std::fs::create_dir_all(&project).expect("project folder");
    let turn = r#"{"type":"assistant","message":{"id":"msg_01vimes","model":"claude-luggage-1","role":"assistant","content":[],"usage":{"input_tokens":5,"cache_creation_input_tokens":300,"cache_read_input_tokens":16103,"output_tokens":42}}}"#;
    std::fs::write(project.join(format!("{ID}.jsonl")), format!("{turn}\n")).expect("transcript");
    for (folder, more, code, says) in [
        ("/srv/rota/main", &[][..], 0, ""),
        ("/srv/rota/main", &["--too-large", "16451"], 0, ""),
        (
            "/srv/rota/main",
            &["--too-large", "16450"],
            1,
            "holds 16450 tokens",
        ),
        (
            "/srv/rota/w1",
            &["--too-large", "16451"],
            1,
            "no transcript at",
        ),
        (
            "/srv/rota/main",
            &["--too-large", "big"],
            2,
            "[--too-large TOKENS]",
        ),
    ] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
            .args(["has-session", "claude", folder, ID])
            .args(more)
            .env("CLAUDE_CONFIG_DIR", &home)
            .output()
            .expect("runs");
        let why = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(code), "{folder} {more:?}: {why}");
        assert!(why.contains(says), "{folder} {more:?}: {why}");
        assert_eq!(why.is_empty(), code == 0, "{folder} {more:?}: {why}");
    }
}

fn an_agent_commands_arrive_over_ssh_as_its_own() {
    use temet_work::socket;

    let sockets = socket_folder();
    let sock = sockets.path().join("ssh-agent.sock");
    let requests = socket::listen(&sock, &person_file(&sock)).expect("listen");
    let stub = stub_ssh("agent", &sock, None);
    let plan = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ssh-plan.yaml");
    std::fs::write(
        &plan,
        "checks:\n  - done_when: the clock strikes thirteen\n    proven_by: listening at midnight\n",
    )
    .expect("plan");
    let (mut host, starts) = host();
    host.advance(0).expect("advance");
    let client = std::thread::spawn(move || {
        let run = |by: &str, args: &[&str]| {
            let path = format!(
                "{}:{}",
                stub.parent().expect("dir").display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
                .args(args)
                .env("PATH", path)
                .env("TEMET_WORK_DAEMON", "ssh://stub")
                .env_remove("TEMET_WORK_SOCKET")
                .env("TEMET_WORK_AGENT", by)
                .env(SECRET_VAR, secret(&starts, by))
                .output()
                .expect("run");
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            )
        };
        let plan_arg = plan.display().to_string();
        vec![
            run("refiner-1", &["plan", "ankh#1", &plan_arg]),
            run("author-1", &["ready", "ankh#1", "57"]),
            run("reviewer-1", &["review", "ankh#1", "approve"]),
        ]
    });
    let mut by = Vec::new();
    for n in 0..3 {
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("a request");
        by.push(pending.request.by.clone().map(|a| a.0));
        assert!(pending.request.relayed, "marked by the relay");
        assert_eq!(pending.request.person, None);
        assert_eq!(pending.peer, Peer::NONE);
        let reply = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
        if n == 1 {
            host.advance(1).expect("CI read: the reviewer starts");
        }
        pending.answer(reply);
    }
    assert_eq!(
        by,
        [
            Some("refiner-1".to_string()),
            Some("author-1".to_string()),
            Some("reviewer-1".to_string())
        ]
    );
    let got = client.join().expect("client");
    assert_eq!(got[0].0, Some(0), "{got:?}");
    assert_eq!(got[1].1, "ankh#1 is in review, round 1", "{got:?}");
    assert_eq!(got[2].0, Some(0), "{got:?}");
}

/// A stub `ssh` whose far end is the real `temet-work relay`, told that the
/// caller is build `build` on the machine `lancre`.
fn relay_stub(name: &str, socket: &std::path::Path, build: &str) -> std::path::PathBuf {
    let body = format!(
        "#!/bin/sh\nTEMET_WORK_SOCKET={} exec {} relay --build {build} --host lancre\n",
        socket.display(),
        env!("CARGO_BIN_EXE_temet-work")
    );
    stub_ssh(name, socket, Some(&body))
}

fn other_build_refusal() -> String {
    format!(
        "temet-work on lancre is build other, the daemon is build {}: update it",
        temet_work::BUILD
    )
}

fn a_person_at_a_different_build_reads_one_line_and_exit_code_1() {
    let sockets = socket_folder();
    let sock = sockets.path().join("other-build-cli.sock");
    let requests = temet_work::socket::listen(&sock, &person_file(&sock)).expect("listen");
    let stub = relay_stub("other-build-cli", &sock, "other");
    let path = format!(
        "{}:{}",
        stub.parent().expect("dir").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .arg("status")
        .env("PATH", path)
        .env("TEMET_WORK_DAEMON", "ssh://stub")
        .env_remove("TEMET_WORK_AGENT")
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!("refused: {}\n", other_build_refusal())
    );
    assert!(out.stdout.is_empty());
    assert!(requests.try_recv().is_err(), "the request was forwarded");
}

fn the_relay_compares_the_client_with_the_daemons_build_not_its_own() {
    use temet_work::socket::{self, Caller, Reply};

    assert_ne!("octarine", temet_work::BUILD);
    let sockets = socket_folder();
    let path = sockets.path().join("daemon-build.sock");
    let requests = socket::listen_as(&path, "octarine", &person_file(&path)).expect("listen");
    let relay_as = |build: &'static str| {
        let path = path.clone();
        std::thread::spawn(move || {
            let caller = Caller {
                build: Some(build),
                host: Some("lancre"),
            };
            let request = serde_json::to_string(&Request::new(None, Command::Status))
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            socket::relay(&path, caller, format!("{request}\n").as_bytes(), &mut out)?;
            serde_json::from_slice::<Reply>(&out).map_err(|e| e.to_string())
        })
    };

    let client = relay_as("octarine");
    let pending = loop {
        if let Ok(pending) = requests.recv_timeout(std::time::Duration::from_millis(2)) {
            break pending;
        }
        if client.is_finished() {
            panic!("the relay sent no request: {:?}", client.join());
        }
    };
    let (mut host, _) = host();
    host.advance(0).expect("advance");
    let answer = socket::answer(&mut host, 1, &pending.request, &pending.peer).expect("answer");
    pending.answer(answer.clone());
    assert!(matches!(answer, Reply::Done { .. }), "{answer:?}");
    assert_eq!(client.join().expect("client"), Ok(answer));

    let client = relay_as(temet_work::BUILD);
    assert_eq!(
        client.join().expect("client"),
        Ok(Reply::Refused {
            conflict: None,
            why: format!(
                "temet-work on lancre is build {}, the daemon is build octarine: update it",
                temet_work::BUILD
            )
        })
    );
    assert!(requests.try_recv().is_err(), "the request was forwarded");
}

fn relay_with_no_daemon_exits_non_zero_saying_so() {
    let sockets = socket_folder();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .args(["relay", "--build", temet_work::BUILD])
        .env("TEMET_WORK_SOCKET", sockets.path().join("none.sock"))
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(4));
    let why = String::from_utf8_lossy(&out.stderr);
    assert!(
        why.contains("no temet-work daemon answers at ") && why.contains("none.sock"),
        "{why}"
    );
}

fn an_overturn_and_a_keep_go_through_the_daemon_and_reach_the_next_brief() {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::Event;
    use temet_work_core::ids::GroupId;
    use temet_work_core::model::{Decision, DecisionKind, Role};

    let (mut host, starts) = host_with();
    host.advance(0).expect("sync");
    let issue = IssueId::new("ankh", "1");
    host.handle(
        0,
        Event::DecisionMade {
            decision: Decision {
                id: temet_work_core::ids::DecisionId(1),
                issue: issue.clone(),
                by: AgentId::new("refiner-1"),
                kind: DecisionKind::Choice,
                question: "Which connection?".into(),
                options: vec!["second".into(), "legacy".into()],
                chosen: 1,
                reason: "easiest to undo".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        },
    )
    .expect("decision");
    let mut ask = |by: Option<&str>, command| {
        let request = from(&starts, by, command);
        answer(&mut host, 1, &request, &Peer::Person).expect("answer")
    };
    let overturn = Command::Overturn {
        decision: temet_work_core::ids::DecisionId(1),
        option: 1,
        reason: "legacy breaks channels".into(),
    };
    assert!(matches!(
        ask(Some("refiner-1"), overturn.clone()),
        Reply::Refused { why, .. } if why.contains("a person's")
    ));
    assert!(matches!(ask(None, overturn), Reply::Done { .. }));
    let Reply::Done { text } = ask(None, Command::Status) else {
        panic!("status refused");
    };
    assert!(
        text.contains("overturned to option 1 (second): legacy breaks channels"),
        "{text}"
    );
    assert!(
        text.contains("1 proposed: Which connection? Prefer: second."),
        "{text}"
    );
    let keep = Command::Proposal {
        rule: temet_work_core::ids::RuleId(1),
        keep: true,
    };
    assert!(matches!(ask(None, keep), Reply::Done { .. }));
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    let brief = host
        .world()
        .launch(&GroupId::new("watch"), Role::Author, &issue, None)
        .expect("launch")
        .brief
        .task;
    assert!(
        brief.contains("Rules from overturned decisions:\n- Which connection? Prefer: second."),
        "{brief}"
    );
    let events = kept(&host).clone();
    let (replayed, _) = temet_work_core::World::replay(&events);
    assert_eq!(replayed.rules, host.world().rules);
}

/// An area of two repositories, ui and svc, whose issue changes both.
mod two_repositories {
    use super::*;
    use std::sync::{Arc, Mutex};
    use temet_work::socket::{Reply, answer};
    use temet_work_core::ids::{FolderId, ProjectId};
    use temet_work_core::model::{Check, Plan};
    use temet_work_core::{Event, Verdict};

    /// The area's tracker holds its issues; each repository has one author's
    /// worktree.
    const AREA: &str = r#"
[[area]]
id = "guild"
projects = ["ui", "svc"]
tracker = "fake"
tracker_project = "GLD"

[[project]]
id = "ui"
repo = "fake:group/ui"
path = "/srv/ui"

[[project]]
id = "svc"
repo = "fake:group/svc"
path = "/srv/svc"

[[agent]]
id = "clerk"
runtime = "fake"
model = "hex"
effort = "high"

[[group]]
id = "watch"
name = "Night watch"
areas = ["guild"]
does = ["refine", "author", "review", "arbitrate", "investigate"]
agent = "clerk"
"#;

    struct Fixture {
        host: Host,
        starts: Starts,
        merges: Arc<Mutex<Vec<String>>>,
        mains: Arc<Mutex<std::collections::BTreeMap<String, Checks>>>,
        runner: FakeRunner,
    }

    fn pull(number: &str, checks: Checks) -> Pull {
        Pull {
            title: None,
            base: None,
            number: number.into(),
            state: PullState::Open,
            checks: Some(checks),
            conflicting: false,
            draft: false,
            from_fork: false,
            branch: String::new(),
            head: String::new(),
            runs: None,
        }
    }

    fn fixture(ui: Checks, svc: Checks) -> Fixture {
        fixture_at("", ui, svc)
    }

    /// A fixture whose pull requests are both at `head`.
    fn fixture_at(head: &str, ui: Checks, svc: Checks) -> Fixture {
        let mut trackers = tracker::Trackers::default();
        trackers.add(Box::new(FakeTracker {
            issues: vec![(
                "GLD".into(),
                TrackedIssue {
                    meta: None,
                    key: "GLD-1".into(),
                    title: "Show the guild on both".into(),
                    body: String::new(),
                    milestone: None,
                    depends_on: vec![],
                    order: 1,
                    from_outside: false,
                    closed: false,
                },
            )],
            ..FakeTracker::default()
        }));
        let mut runners = runner::Runners::default();
        let runner = fake_runner();
        let starts = runner.starts();
        runners.add(Box::new(runner.clone()));
        let mut fake = FakeCodeHost {
            pulls: vec![
                ("group/ui".into(), pull("12", ui)),
                ("group/svc".into(), pull("34", svc)),
            ],
            ..FakeCodeHost::default()
        };
        for (_, pull) in &mut fake.pulls {
            pull.head = head.into();
        }
        let merges = fake.merged_repos.clone();
        let mains = fake.mains.clone();
        let mut code_hosts = codehost::CodeHosts::default().every(0);
        code_hosts.add(Box::new(fake));
        let mut host = Host::new(
            world(),
            vec![
                Box::new(trackers),
                Box::new(runners),
                Box::new(fake_runtimes()),
                Box::new(code_hosts),
            ],
        );
        for event in Config::parse(AREA).expect("config").events(host.world()) {
            host.handle(0, event).expect("config event");
        }
        Fixture {
            host,
            starts,
            merges,
            mains,
            runner,
        }
    }

    fn run(f: &mut Fixture, by: &str, command: Command) -> Reply {
        let request = from(&f.starts, Some(by), command);
        answer(&mut f.host, 1, &request, &Peer::Person).expect("answer")
    }

    fn done(reply: Reply) -> String {
        match reply {
            Reply::Done { text } | Reply::Applied { text, .. } => text,
            Reply::Refused { why, .. } => panic!("refused: {why}"),
            other => panic!("not text: {other:?}"),
        }
    }

    /// Takes GLD-1 to the author's `ready` naming both pull requests.
    fn in_review(f: &mut Fixture) -> IssueId {
        f.host.advance(0).expect("sync");
        let issue = IssueId::new("guild", "GLD-1");
        done(run(
            f,
            "refiner-1",
            Command::Plan {
                issue: issue.clone(),
                plan: Plan {
                    repos: vec![ProjectId::new("ui"), ProjectId::new("svc")],
                    settings: Default::default(),
                    checks: vec![Check {
                        done_when: "both show the guild".into(),
                        proven_by: "looking".into(),
                        state: None,
                    }],
                    ..Default::default()
                },
            },
        ));
        let i = &f.host.world().issues[&issue];
        assert_eq!(i.folder, Some(FolderId::new("ui/1")));
        assert_eq!(i.other_folders, vec![FolderId::new("svc/1")]);
        let ready = Command::Ready {
            issue: issue.clone(),
            pull: None,
            pulls: [
                (ProjectId::new("ui"), "12".to_string()),
                (ProjectId::new("svc"), "34".to_string()),
            ]
            .into(),
            replies: Vec::new(),
        };
        done(run(f, "author-1", ready));
        issue
    }

    pub(super) fn both_merge_in_order_after_uis_main_pipeline_and_the_issue_is_closed() {
        let mut f = fixture(Checks::Passed, Checks::Passed);
        f.mains
            .lock()
            .expect("lock")
            .insert("group/ui".into(), Checks::Pending);
        let issue = in_review(&mut f);
        f.host.advance(1).expect("CI read: the reviewer starts");
        done(run(
            &mut f,
            "reviewer-1",
            Command::Review {
                issue: issue.clone(),
                verdict: Verdict::Approve,
                failed: Vec::new(),
                open: Vec::new(),
            },
        ));
        f.host
            .advance(2)
            .expect("ui merges, and svc waits for ui's main pipeline");
        assert_eq!(*f.merges.lock().expect("lock"), ["group/ui"]);
        assert_eq!(f.host.world().issues[&issue].stage, Stage::Merging);
        assert!(f.host.problems().is_empty(), "{:?}", f.host.problems());
        f.mains
            .lock()
            .expect("lock")
            .insert("group/ui".into(), Checks::Passed);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut now = 3;
        while f.host.world().issues[&issue].stage != Stage::Done
            && std::time::Instant::now() < deadline
        {
            f.host.advance(now).expect("advance");
            now += 1;
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(
            *f.merges.lock().expect("lock"),
            ["group/ui", "group/svc"],
            "the plan's order"
        );
        assert_eq!(f.host.world().issues[&issue].stage, Stage::Done);
        assert!(
            f.host.world().issues[&issue].closed_by_loop,
            "after the last merge"
        );
        assert!(f.host.world().folders.values().all(|f| f.holder.is_none()));
        assert_eq!(&replayed(&f.host), f.host.world());
    }

    pub(super) fn ci_failing_on_the_second_repository_sends_the_author_back_naming_it() {
        let mut f = fixture(
            Checks::Passed,
            Checks::Failed {
                failing: vec!["rust".into()],
            },
        );
        let issue = in_review(&mut f);
        f.host.advance(1).expect("CI read");
        let i = &f.host.world().issues[&issue];
        assert_eq!(i.checks_ok, Some(false));
        assert!(i.fix.iter().any(|p| p.contains("svc")), "{:?}", i.fix);
        assert!(f.merges.lock().expect("lock").is_empty());
    }

    pub(super) fn a_named_merge_checks_and_merges_each_repository_or_goes_back() {
        use super::merges::{accepted, by_person, checked, detail, merge_checks, refusal};
        for exit in [0, 1] {
            let mut f = fixture_at(&"cafe".repeat(10), Checks::Passed, Checks::Passed);
            let calls = f.runner.calls();
            let issue = in_review(&mut f);
            f.host.handle(0, Event::IssueFlowsEnabled).unwrap();
            for repo in ["ui", "svc"] {
                let text = "[[stage]]\nname='merge'\nmerge=true\ncheck='make bell'\n";
                let read = Event::ProjectFileRead {
                    project: ProjectId::new(repo),
                    commit: "c0".into(),
                    text: None,
                    briefs: [(temet_work_core::flow::FILE.into(), text.into())].into(),
                };
                f.host.handle(0, read).unwrap();
            }
            f.mains
                .lock()
                .unwrap()
                .insert("group/ui".into(), Checks::Pending);
            f.host.advance(1).unwrap();
            by_person(&mut f.host, "workflow guild#GLD-1 wait");
            let approve = Command::Review {
                issue: issue.clone(),
                verdict: Verdict::Approve,
                failed: Vec::new(),
                open: Vec::new(),
            };
            done(run(&mut f, "reviewer-1", approve));
            f.host.advance(2).unwrap();
            f.host.advance(3).unwrap();
            assert_eq!(detail(&mut f.host, &issue, "merge").0, None);
            assert_eq!(merge_checks(&calls), 0);
            assert!(f.merges.lock().unwrap().is_empty());

            f.runner.print_next(&checked(exit));
            if exit == 0 {
                f.runner.print_next(&checked(exit));
            }
            let start = "start guild#GLD-1 --stage merge";
            let reply = by_person(&mut f.host, start);
            assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
            assert_eq!(accepted(&f.host), 1);
            if exit == 1 {
                f.host.advance(10).unwrap();
                assert!(f.merges.lock().unwrap().is_empty());
                assert_eq!(merge_checks(&calls), 1);
                let w = f.host.world();
                let notes = w.notes_on(&issue);
                assert_eq!(notes.len(), 1);
                assert!(notes[0].text.ends_with("the bell rings"));
                assert!(w.issues[&issue].fix[0].contains("make bell"));
                let (why, waits) = detail(&mut f.host, &issue, "merge");
                assert_eq!(refusal(by_person(&mut f.host, start)), why.unwrap());
                assert!(waits.iter().any(|w| w == "paused"));
                continue;
            }
            assert_eq!(*f.merges.lock().unwrap(), ["group/ui"]);
            let pending = detail(&mut f.host, &issue, "merge").0.unwrap();
            assert_eq!(pending, "a stage start is already pending");
            assert_eq!(refusal(by_person(&mut f.host, start)), pending);
            f.mains
                .lock()
                .unwrap()
                .insert("group/ui".into(), Checks::Passed);
            for now in 10..60 {
                f.host.advance(now).unwrap();
                if f.host.world().issues[&issue].stage == Stage::Done {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert_eq!(f.host.world().issues[&issue].stage, Stage::Done);
            assert_eq!(*f.merges.lock().unwrap(), ["group/ui", "group/svc"]);
            assert_eq!((merge_checks(&calls), accepted(&f.host)), (2, 1));
            assert!(!f.host.world().workflows[&issue].runs);
            assert_eq!(&replayed(&f.host), f.host.world());
        }
    }
}

/// author-1's choice on ankh#1, at `cost`: the clacks, the pigeon or the Post Office.
fn clacks_choice(cost: Option<&str>) -> Command {
    Command::Choose {
        issue: IssueId::new("ankh", "1"),
        question: "Which way does the clacks message go?".into(),
        options: vec!["clacks".into(), "pigeon".into(), "Post Office".into()],
        took: "pigeon".into(),
        why: "the towers are down past Sto Lat".into(),
        cost: cost.map(String::from),
    }
}

/// A host whose ankh#1 is being worked on by author-1, after author-1 has
/// recorded [`clacks_choice`] at medium cost through the socket's answer; the
/// log it kept, and the reply to the choice.
fn chosen() -> (Host, Starts, String) {
    use temet_work::socket::{Reply, answer};

    let (mut host, starts) = host_with();
    host.advance(0).expect("sync");
    plan_one_check(&mut host, &starts);
    let author = AgentId::new("author-1");
    let issue = IssueId::new("ankh", "1");
    assert_eq!(host.world().issues[&issue].stage, Stage::Working);
    let before = host.world().agents[&author].clone();
    let request = from(&starts, Some("author-1"), clacks_choice(Some("medium")));
    let reply = answer(&mut host, 1, &request, &Peer::Person).expect("answer");
    let Reply::Done { text } = reply else {
        panic!("the choice is refused: {reply:?}");
    };
    assert_eq!(host.world().agents[&author], before);
    assert_eq!(host.world().issues[&issue].stage, Stage::Working);
    (host, starts, text)
}

fn an_authors_choice_is_listed_by_status_and_the_view_and_kept_in_the_log() {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::Event;
    use temet_work_core::model::{Cost, DecisionKind, Point};

    let (mut host, starts, reply) = chosen();
    assert_eq!(reply, "decision 1 is recorded");
    let mut ask = |by: Option<&str>, command| {
        let request = from(&starts, by, command);
        answer(&mut host, 1, &request, &Peer::Person).expect("answer")
    };
    let Reply::Done { text } = ask(None, Command::Status) else {
        panic!("status refused");
    };
    assert!(
        text.contains(
            "Decisions\n  1 ankh#1: Which way does the clacks message go? [1=clacks, 2=pigeon, \
             3=Post Office] chose pigeon, by author-1: the towers are down past Sto Lat; cost \
             medium, point merge\nRules\n"
        ),
        "{text}"
    );
    let Reply::View { view } = ask(None, Command::View) else {
        panic!("view refused");
    };
    let json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string_pretty(&view).expect("json")).expect("reads");
    assert_eq!(
        json["decisions"],
        serde_json::json!([{
            "id": 1,
            "issue": "ankh#1",
            "by": "author-1",
            "question": "Which way does the clacks message go?",
            "options": ["clacks", "pigeon", "Post Office"],
            "chosen": 2,
            "reason": "the towers are down past Sto Lat",
            "overturned_to": null,
            "overturn_reason": "",
            "cost": "medium",
            "point": {"at": "merge", "passed": false}
        }])
    );
    let raw = r#"{"by":"author-1","command":{"command":"choose","issue":{"project":"ankh","key":"1"},"question":"Which way?","options":["clacks","pigeon"],"took":"pigeon","why":"it flies"}}"#;
    let mut bare: Request = serde_json::from_str(raw).expect("a request without a cost reads");
    bare.secret = from(&starts, Some("author-1"), Command::Status).secret;
    assert!(matches!(
        answer(&mut host, 1, &bare, &Peer::Person).expect("answer"),
        Reply::Refused { why, .. } if why.contains("cost to undo: low, medium or high")
    ));
    assert_eq!(host.world().decisions.len(), 1);
    let events = kept(&host).clone();
    let made: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::DecisionMade { decision } => Some(decision),
            _ => None,
        })
        .collect();
    let [decision] = made.as_slice() else {
        panic!("{made:?}");
    };
    assert_eq!(
        (
            decision.id.0,
            &decision.kind,
            decision.by.0.as_str(),
            decision.chosen,
            decision.cost,
            decision.point
        ),
        (
            1,
            &DecisionKind::Choice,
            "author-1",
            1,
            Some(Cost::Medium),
            Some(Point::Merge)
        )
    );
    let (replayed, _) = World::replay(&events);
    assert_eq!(replayed.decisions, host.world().decisions);
    let ready = Command::Ready {
        issue: IssueId::new("ankh", "1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    assert_eq!(
        answer(
            &mut host,
            1,
            &from(&starts, Some("author-1"), ready),
            &Peer::Person
        )
        .expect("answer"),
        Reply::Done {
            text: "ankh#1 is in review, round 1".into()
        }
    );
}

fn a_person_overturns_an_agents_recorded_choice_through_the_daemon() {
    use temet_work::socket::{Reply, answer};

    let (mut host, starts, _) = chosen();
    let issue = IssueId::new("ankh", "1");
    let mut ask = |by: Option<&str>, command| {
        let request = from(&starts, by, command);
        answer(&mut host, 1, &request, &Peer::Person).expect("answer")
    };
    let overturn = Command::Overturn {
        decision: temet_work_core::ids::DecisionId(1),
        option: 3,
        reason: "the Post Office delivers in the rain".into(),
    };
    assert!(matches!(
        ask(Some("author-1"), overturn.clone()),
        Reply::Refused { why, .. } if why.contains("overturn is a person's")
    ));
    assert_eq!(
        ask(None, overturn),
        Reply::Done {
            text: "decision 1 is overturned to option 3".into()
        }
    );
    let Reply::Done { text } = ask(None, Command::Status) else {
        panic!("status refused");
    };
    assert!(text.contains("ankh#1  implement, round 1  "), "{text}");
    assert!(
        text.contains(
            "chose pigeon, by author-1: the towers are down past Sto Lat; cost medium, point \
             merge; overturned to option 3 (Post Office): the Post Office delivers in the rain\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "1 proposed: Which way does the clacks message go? Prefer: Post Office. Why: the Post \
             Office delivers in the rain"
        ),
        "{text}"
    );
    assert_eq!(host.world().issues[&issue].stage, Stage::Working);
}

/// Who may send what (issues 28 and 304): every agent's own secret, and the
/// person token a person's command carries, on the socket, through the relay
/// from another machine and over TCP, with no process read.
mod senders {
    use super::*;
    use std::path::Path;
    use std::process::Output;
    use std::sync::mpsc::Receiver;
    use temet_work::socket::{self, Pending, Reply, answer};
    use temet_work_core::event::Event;
    use temet_work_core::ids::{DecisionId, GroupId, MachineId, RuleId};
    use temet_work_core::model::{Decision, DecisionKind, Role, Rule, RuleState};

    const PLAN: &str = "checks:\n  - done_when: the clock strikes thirteen\n    proven_by: listening at midnight\n";

    /// Answers what reaches `requests`, with the peer the socket read, until
    /// `client` ends; returns what it returned.
    fn serve<T>(
        host: &mut Host,
        requests: &Receiver<Pending>,
        client: std::thread::JoinHandle<T>,
    ) -> T {
        serve_seeing(host, requests, client).0
    }

    /// [`serve`], also returning the peer the socket read for each request.
    fn serve_seeing<T>(
        host: &mut Host,
        requests: &Receiver<Pending>,
        client: std::thread::JoinHandle<T>,
    ) -> (T, Vec<Peer>) {
        let mut seen = Vec::new();
        while !client.is_finished() {
            if let Ok(p) = requests.recv_timeout(std::time::Duration::from_millis(2)) {
                let reply = answer(host, 1, &p.request, &p.peer).expect("answer");
                if matches!(p.request.command, Command::Ready { .. }) {
                    host.advance(1).expect("CI read");
                }
                seen.push(p.peer.clone());
                p.answer(reply);
            }
        }
        (client.join().expect("client"), seen)
    }

    /// The exit code and both outputs, trimmed.
    fn outcome(out: Output) -> (Option<i32>, String, String) {
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).trim().to_string(),
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        )
    }

    /// The built `temet-work` with `args`, reaching the daemon at `socket`, with
    /// neither agent variable set and no person token.
    fn temet_work(socket: &Path, args: &[&str]) -> std::process::Command {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"));
        cmd.args(args)
            .env("TEMET_WORK_SOCKET", socket)
            .env_remove("TEMET_WORK_DAEMON")
            .env_remove("TEMET_WORK_AGENT")
            .env_remove(SECRET_VAR)
            .env_remove(PERSON_VAR);
        cmd
    }

    /// `temet-work` run as the agent `by` with `secret`, as the daemon starts it.
    fn as_agent(
        socket: &Path,
        by: &str,
        secret: Option<&str>,
        args: &[&str],
    ) -> (Option<i32>, String, String) {
        let mut cmd = temet_work(socket, args);
        cmd.env("TEMET_WORK_AGENT", by);
        if let Some(s) = secret {
            cmd.env(SECRET_VAR, s);
        }
        outcome(cmd.output().expect("runs"))
    }

    /// Two projects, ankh here and klatch on the machine mac, refined at once.
    /// klatch's `machine` sends its refiner to mac too.
    const TWO: &str = r#"
daemon_host = "omit"

[[project]]
id = "ankh"
repo = "fake:city/ankh"
path = "/srv/ankh"

[[project]]
id = "klatch"
repo = "fake:city/klatch"
path = "/srv/klatch"

[project.settings]
machine = "mac"

[[project.checkout]]
machine = "mac"
path = "/work/klatch"

[[agent]]
id = "clerk"
runtime = "fake"
model = "hex"
effort = "high"

[[group]]
id = "watch"
name = "Night watch"
projects = ["ankh", "klatch"]
refining_at_once = 2
does = ["refine", "author", "review", "arbitrate", "investigate"]
agent = "clerk"
"#;

    #[cfg(feature = "store-jsonl")]
    pub(super) fn every_agent_gets_a_secret_of_its_own_and_none_is_logged_or_shown() {
        let dir = crate::socket_folder();
        let log = dir.path().join("events.jsonl");
        let _ = std::fs::remove_file(&log);
        let keep = temet_work::keep(&log, Default::default()).expect("log");
        let (mut host, starts) = host_from(
            world(),
            fake_runtimes(),
            TWO,
            Some("omit"),
            vec![tracked("city/ankh", "1", 1), tracked("city/klatch", "1", 2)],
        );
        host.advance(0).expect("sync");
        let ankh = IssueId::new("ankh", "1");
        let plan = Command::Plan {
            issue: ankh.clone(),
            plan: temet_work::cli::plan(PLAN).expect("plan"),
        };
        let mut shown = Vec::new();
        let mut ask = |host: &mut Host, request: Request| {
            let reply = answer(host, 1, &request, &Peer::Person).expect("answer");
            shown.push(format!("{reply:?}"));
            reply
        };
        let wrong = Request {
            secret: Some("0".repeat(64)),
            ..from(&starts, Some("refiner-1"), plan.clone())
        };
        assert!(matches!(ask(&mut host, wrong), Reply::Refused { .. }));
        assert!(matches!(
            ask(&mut host, from(&starts, Some("refiner-1"), plan)),
            Reply::Done { .. }
        ));
        for command in [
            Command::Status,
            Command::Issue {
                json: false,
                issue: ankh.clone(),
            },
            Command::Issue {
                json: false,
                issue: IssueId::new("klatch", "1"),
            },
            Command::Screen {
                agent: AgentId::new("author-1"),
            },
        ] {
            ask(&mut host, Request::new(None, command));
        }
        let started = starts.lock().expect("starts").clone();
        let machines: Vec<Option<&str>> = started.iter().map(|s| s.machine.as_deref()).collect();
        assert_eq!(machines.len(), 4, "{machines:?}");
        assert_eq!(machines.iter().filter(|m| m.is_none()).count(), 3);
        assert!(machines.contains(&Some("mac")), "{machines:?}");
        let secrets: Vec<String> = ["refiner-1", "refiner-2", "author-1", "investigator-1"]
            .iter()
            .map(|a| secret(&starts, a))
            .collect();
        let mut distinct = secrets.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 4);
        temet_work_core::work::block_on(keep.commit(vec![host.take_batch()])).expect("committed");
        drop((host, keep));
        let written = std::fs::read_to_string(&log).expect("log");
        shown.push(temet_work_core::text::text(
            &jsonl::store::replay(&jsonl::store::Log::read(&log).expect("read")),
            &Default::default(),
        ));
        for secret in &secrets {
            assert!(!written.contains(secret.as_str()), "the log holds a secret");
            for text in &shown {
                assert!(!text.contains(secret.as_str()), "{text}");
            }
            let digest = temet_work::token::digest(secret);
            assert!(written.contains(&digest.0), "{written}");
        }
    }

    pub(super) fn a_request_naming_an_agent_needs_that_agents_own_secret_through_the_command_line()
    {
        let dir = crate::socket_folder();
        let sock = dir.path().join("daemon.sock");
        let plan = dir.path().join("plan.yaml");
        std::fs::write(&plan, PLAN).expect("plan");
        let requests = socket::listen(&sock, &person_file(&sock)).expect("listen");
        let (mut host, starts) = host();
        host.advance(0).expect("sync");
        host.handle(0, temet_work_core::Event::LoopRulesChanged)
            .expect("the rules");
        code_review_only(&mut host, 1);
        let client = std::thread::spawn({
            let sock = sock.clone();
            move || {
                let run = |by: &str, secret: Option<&str>, args: &[&str]| {
                    as_agent(&sock, by, secret, args)
                };
                let refiner = secret(&starts, "refiner-1");
                let plan = plan.display().to_string();
                let set = ["set", "ankh#1", "starts", "5"];
                let mut got = vec![
                    run("refiner-1", None, &set),
                    run("refiner-1", None, &["status"]),
                    run("refiner-1", Some(&"0".repeat(64)), &set),
                    run("refiner-9", Some(&refiner), &set),
                    run("refiner-1", Some(&refiner), &set),
                    run("refiner-1", Some(&refiner), &["plan", "ankh#1", &plan]),
                ];
                let author = secret(&starts, "author-1");
                got.push(run("author-1", Some(&refiner), &["ready", "ankh#1", "57"]));
                got.push(run("author-1", Some(&author), &["ready", "ankh#1", "57"]));
                let reviewer = secret(&starts, "reviewer-1");
                got.push(run(
                    "reviewer-1",
                    Some(&reviewer),
                    &[
                        "review",
                        "ankh#1",
                        "block",
                        "no test for a stopped clock",
                        "--failed",
                        "1",
                    ],
                ));
                let arbiter = secret(&starts, "arbiter-1");
                got.push(run(
                    "arbiter-1",
                    Some(&arbiter),
                    &["rule", "ankh#1", "approve", "the", "test", "can", "follow"],
                ));
                got
            }
        });
        let got = serve(&mut host, &requests, client);
        let refused = |i: usize, what: &str| {
            assert_eq!(got[i].0, Some(1), "{i}: {:?}", got[i]);
            assert!(got[i].2.contains(what), "{i}: {:?}", got[i]);
        };
        refused(0, "names refiner-1 but carries no secret");
        refused(1, "names refiner-1 but carries no secret");
        refused(2, "names refiner-1 but its secret is wrong");
        refused(3, "refiner-9 is not an agent this daemon started");
        assert_eq!(got[4].0, Some(0), "{:?}", got[4]);
        assert_eq!(got[5].0, Some(0), "{:?}", got[5]);
        refused(
            6,
            "names author-1 but carries refiner-1's secret, not author-1's",
        );
        assert_eq!(got[7].1, "ankh#1 is in review, round 1", "{:?}", got[7]);
        assert!(got[8].1.contains("arbiter"), "{:?}", got[8]);
        assert_eq!(got[9].0, Some(0), "{:?}", got[9]);
        let decision = host.world().decisions.values().next().expect("a ruling");
        assert_eq!(decision.by, AgentId::new("arbiter-1"));
    }

    pub(super) fn an_agent_acts_through_mcp_with_its_secret_and_is_refused_without_it() {
        use std::io::Write;
        let dir = crate::socket_folder();
        let sock = dir.path().join("daemon.sock");
        let requests = socket::listen(&sock, &person_file(&sock)).expect("listen");
        let (mut host, starts) = host();
        host.advance(0).expect("sync");
        let refiner = secret(&starts, "refiner-1");
        let client = std::thread::spawn({
            let sock = sock.clone();
            move || {
                let mcp = |secret: Option<&str>| {
                    let mut cmd = temet_work(&sock, &["mcp", "--allow", "act"]);
                    cmd.env("TEMET_WORK_AGENT", "refiner-1")
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::piped());
                    if let Some(s) = secret {
                        cmd.env(SECRET_VAR, s);
                    }
                    let mut child = cmd.spawn().expect("mcp runs");
                    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"plan","arguments":{"issue":"ankh#1","checks":[{"done_when":"the clock strikes thirteen","proven_by":"listening at midnight"}]}}}"#;
                    writeln!(child.stdin.take().expect("stdin"), "{call}").expect("write");
                    let out = child.wait_with_output().expect("mcp ends");
                    let answer: serde_json::Value =
                        serde_json::from_slice(&out.stdout).expect("one answer");
                    (
                        answer["result"]["isError"].as_bool(),
                        answer["result"]["content"][0]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    )
                };
                (mcp(None), mcp(Some(&refiner)))
            }
        });
        let (without, with) = serve(&mut host, &requests, client);
        assert_eq!(without.0, Some(true), "{without:?}");
        assert!(without.1.contains("carries no secret"), "{without:?}");
        assert_eq!(with, (Some(false), "ankh#1 is working".to_string()));
    }

    #[cfg(feature = "store-jsonl")]
    pub(super) fn after_a_restart_running_agents_keep_their_secrets_and_older_ones_their_ids() {
        let config = CONFIG.replace(
            "projects = [\"ankh\"]",
            "projects = [\"ankh\"]\nrefining_at_once = 2",
        );
        let issues = || vec![tracked("city/ankh", "1", 1), tracked("city/ankh", "2", 2)];
        let (mut first, starts) = host_from(world(), fake_runtimes(), &config, None, issues());
        first.advance(0).expect("sync");
        let earlier = secret(&starts, "refiner-1");
        let mut lines: Vec<String> = kept(&first)
            .iter()
            .enumerate()
            .map(|(i, event)| {
                serde_json::to_string(&jsonl::store::Entry {
                    seq: i as u64 + 1,
                    at_ms: 0,
                    event: event.clone(),
                })
                .expect("line")
            })
            .collect();
        for agent in ["refiner-0", "refiner-9"] {
            lines.push(format!(
                r#"{{"seq":{},"at_ms":0,"event":{{"AgentStarted":{{"agent":"{agent}","group":"watch","role":"Refiner","issue":{{"project":"ankh","key":"2"}},"machine":"local","folder":null}}}}}}"#,
                lines.len() + 1
            ));
        }
        lines.push(format!(
            r#"{{"seq":{},"at_ms":0,"event":{{"AgentChanged":{{"agent":"refiner-9","state":"Ended"}}}}}}"#,
            lines.len() + 1
        ));
        drop(first);
        let entries: Vec<jsonl::store::Entry> = lines
            .iter()
            .map(|l| serde_json::from_str(l).expect("a log line"))
            .collect();

        let mut replayed = jsonl::store::replay(&entries);
        replayed.worktrees = Some(WORKTREES.into());
        let (mut second, _) = host_from(replayed, fake_runtimes(), &config, None, issues());
        assert_eq!(
            second.world().agents[&AgentId::new("refiner-1")].secret_digest,
            Some(temet_work::token::digest(&earlier))
        );
        let plan = |key: &str| Command::Plan {
            issue: IssueId::new("ankh", key),
            plan: temet_work::cli::plan(PLAN).expect("plan"),
        };
        let mut ask = |by: &str, secret: Option<String>, command| {
            let request = Request {
                secret,
                ..Request::new(Some(AgentId::new(by)), command)
            };
            answer(&mut second, 1, &request, &Peer::Person).expect("answer")
        };
        assert!(matches!(
            ask("refiner-1", Some("0".repeat(64)), plan("1")),
            Reply::Refused { why, .. } if why.contains("secret is wrong")
        ));
        assert_eq!(
            ask("refiner-1", Some(earlier), plan("1")),
            Reply::Done {
                text: "ankh#1 is working".into()
            }
        );
        assert!(matches!(
            ask("refiner-9", None, plan("2")),
            Reply::Refused { why, .. } if why.starts_with("refiner-9 has ended")
        ));
        assert_eq!(
            ask("refiner-0", None, plan("2")),
            Reply::Done {
                text: "ankh#2 is ready".into()
            }
        );
    }

    /// A world with ankh#1 at `stage`, ankh#2 ready, decisions 1 and 2 with a
    /// rule proposed from each, and the agents `(id, role, secret)` on ankh#1. The host has
    /// no parts: what the commands lead to is not under test.
    fn tree_host(agents: &[(&str, Role, &str)], stage: Stage) -> Host {
        let mut w = world();
        for event in Config::parse(CONFIG).expect("config").events(&w) {
            w.apply(&event);
        }
        for key in ["1", "2"] {
            w.apply(&Event::IssueSynced {
                labels: None,
                issue: IssueId::new("ankh", key),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
        }
        for (id, role, secret) in agents {
            w.apply(&Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: AgentId::new(*id),
                group: GroupId::new("watch"),
                role: *role,
                issue: Some(IssueId::new("ankh", "1")),
                machine: MachineId::new("local"),
                folder: None,
                fresh: None,
                secret_digest: Some(temet_work::token::digest(secret)),
                runtime: None,
                model: None,
                session_id: None,
            });
        }
        for id in [1, 2] {
            let decision = Decision {
                id: DecisionId(id),
                issue: IssueId::new("ankh", "1"),
                by: AgentId::new("author-1"),
                kind: DecisionKind::Choice,
                question: "Which bell?".into(),
                options: vec!["the big one".into(), "the small one".into()],
                chosen: 1,
                reason: "quieter".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            };
            w.apply(&Event::DecisionMade { decision });
            w.apply(&Event::RuleProposed {
                rule: Rule {
                    id: RuleId(id),
                    text: "Ring the big bell.".into(),
                    decision: DecisionId(id),
                    issue: IssueId::new("ankh", "1"),
                    decided_by: AgentId::new("author-1"),
                    overturned_by: "person".into(),
                    state: RuleState::Proposed,
                    trial: None,
                },
            });
        }
        let one = w
            .issues
            .get_mut(&IssueId::new("ankh", "1"))
            .expect("ankh#1");
        one.stage = stage;
        one.told = true;
        w.issues
            .get_mut(&IssueId::new("ankh", "2"))
            .expect("ankh#2")
            .stage = Stage::Ready;
        Host::new(w, Vec::new())
    }

    /// The commands a person may run and an agent may not.
    const PERSONS: [&[&str]; 7] = [
        &["rule", "ankh#1", "approve", "the", "bell", "is", "fine"],
        &["overturn", "1", "1", "the", "big", "one", "is", "heard"],
        &["move", "ankh#2", "new"],
        &["proposal", "1", "keep"],
        &["proposal", "2", "drop"],
        &["set", "ankh", "starts", "2"],
        &["unset", "ankh", "starts"],
    ];

    /// What the daemon says to a person's command that carries no person token.
    const NO_TOKEN: &str = "is a person's command and the request carries no person token";

    /// How the person-token variable is left for a command.
    #[derive(Clone, Copy, Debug)]
    enum Token<'a> {
        /// Set and empty, as the runner leaves it in every agent's environment.
        Empty,
        /// Not set at all.
        Unset,
        /// Set to a token.
        Is(&'a str),
    }

    /// `cmd` with the person-token variable left as `token` says.
    fn with(mut cmd: std::process::Command, token: Token) -> std::process::Command {
        match token {
            Token::Empty => cmd.env(PERSON_VAR, ""),
            Token::Unset => cmd.env_remove(PERSON_VAR),
            Token::Is(t) => cmd.env(PERSON_VAR, t),
        };
        cmd
    }

    pub(super) fn a_person_command_from_an_agent_with_its_variables_unset_is_refused_and_a_persons_is_done()
     {
        let dir = crate::socket_folder();
        let sock = dir.path().join("daemon.sock");
        let requests = socket::listen(&sock, &person_file(&sock)).expect("listen");
        let mut host = tree_host(
            &[("author-1", Role::Author, "carrot-secret")],
            Stage::Arbitration { round: 3 },
        );
        let client = std::thread::spawn({
            let sock = sock.clone();
            move || {
                let run = |args: &[&str], token| {
                    outcome(with(temet_work(&sock, args), token).output().expect("runs"))
                };
                let agent: Vec<_> = PERSONS
                    .iter()
                    .flat_map(|args| [run(args, Token::Empty), run(args, Token::Unset)])
                    .collect();
                let reads: Vec<_> = [&["status"][..], &["issue", "ankh#1"], &["settings", "ankh"]]
                    .iter()
                    .map(|args| run(args, Token::Empty))
                    .collect();
                let person: Vec<_> = PERSONS
                    .iter()
                    .map(|args| run(args, Token::Is(PERSON)))
                    .collect();
                (agent, reads, person)
            }
        });
        let (agent, reads, person) = serve(&mut host, &requests, client);
        for got in &agent {
            assert_eq!(got.0, Some(1), "{got:?}");
            assert!(got.2.contains(NO_TOKEN), "{got:?}");
        }
        for got in &reads {
            assert_eq!(got.0, Some(0), "{got:?}");
        }
        for (args, got) in PERSONS.iter().zip(&person) {
            assert_eq!(got.0, Some(0), "{args:?}: {got:?}");
        }
        assert!(
            host.world()
                .rules
                .values()
                .all(|r| r.state != RuleState::Proposed)
        );
    }

    /// The person's commands that issue 304 names, which an agent may not run
    /// on any transport.
    const NAMED: [&[&str]; 6] = [
        &["hold"],
        &["resume"],
        &["move", "ankh#2", "new"],
        &["overturn", "1", "1", "the", "big", "one", "is", "heard"],
        &["set", "ankh", "starts", "2"],
        &["proposal", "1", "keep"],
    ];

    pub(super) fn an_agent_without_its_variables_is_refused_a_persons_commands_on_every_transport()
    {
        let dir = crate::socket_folder();
        let sock = dir.path().join("daemon.sock");
        let xdg = dir.path().join("xdg");
        let file = xdg.join("temet-work/person-token");
        temet_work::token::make_person(&file, false).expect("person token");
        let person = temet_work::token::read_as(&file, temet_work::token::Kind::Person)
            .expect("person token");
        let tcp_file = xdg.join("temet-work/token");
        temet_work::token::make(&tcp_file, false).expect("tcp token");
        let tcp_token = temet_work::token::read(&tcp_file).expect("tcp token");
        let local = socket::listen(&sock, &file).expect("listen");
        let tcp = socket::listen_tcp("127.0.0.1:0".parse().expect("an address"), &tcp_file, None)
            .expect("it listens");
        let at = tcp.listener.local_addr().expect("bound");
        let over_tcp = socket::listen_tcp_on(tcp, temet_work::BUILD, &file);
        let stub = stub_ssh("senders-every", &sock, None);
        let mut host = tree_host(
            &[("author-1", Role::Author, "carrot-secret")],
            Stage::Arbitration { round: 3 },
        );
        let client = std::thread::spawn(move || {
            let path = format!(
                "{}:{}",
                stub.parent().expect("dir").display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let run = |via: &str, args: &[&str], token| {
                let mut cmd = temet_work(&sock, args);
                cmd.env("XDG_CONFIG_HOME", &xdg);
                match via {
                    "ssh" => {
                        cmd.env_remove("TEMET_WORK_SOCKET")
                            .env("TEMET_WORK_DAEMON", "ssh://stub")
                            .env("PATH", &path);
                    }
                    "tcp" => {
                        cmd.env_remove("TEMET_WORK_SOCKET")
                            .env("TEMET_WORK_DAEMON", format!("tcp://{at}"))
                            .env(temet_work::token::TOKEN_VAR, &tcp_token);
                    }
                    _ => {}
                }
                outcome(with(cmd, token).output().expect("runs"))
            };
            let mut refused = Vec::new();
            let mut done = Vec::new();
            for via in ["socket", "ssh", "tcp"] {
                let named = if via == "socket" {
                    &NAMED[..]
                } else {
                    &NAMED[..1]
                };
                for &args in named {
                    refused.push((via, args, Token::Empty, run(via, args, Token::Empty)));
                }
                let args = NAMED[0];
                refused.push((via, args, Token::Unset, run(via, args, Token::Unset)));
                for args in [&["hold"][..], &["resume"]] {
                    done.push((via, args, run(via, args, Token::Is(&person))));
                }
            }
            (refused, done)
        });
        while !client.is_finished() {
            for requests in [&local, &over_tcp] {
                if let Ok(p) = requests.recv_timeout(std::time::Duration::from_millis(1)) {
                    let reply = answer(&mut host, 1, &p.request, &p.peer).expect("answer");
                    p.answer(reply);
                }
            }
        }
        let (refused, done) = client.join().expect("client");
        assert_eq!(refused.len(), NAMED.len() + 5);
        for (via, args, token, got) in &refused {
            let name = args[0];
            assert_eq!(got.0, Some(1), "{via} {args:?} {token:?}: {got:?}");
            assert!(
                got.2.contains(&format!("{name} {NO_TOKEN}")),
                "{via} {args:?} {token:?}: {got:?}"
            );
        }
        for (via, args, got) in &done {
            assert_eq!(got.0, Some(0), "{via} {args:?}: {got:?}");
        }
        let w = host.world();
        assert!(!w.held, "the person's last resume");
        assert_ne!(w.issues[&IssueId::new("ankh", "2")].stage, Stage::New);
        assert!(w.rules.values().all(|r| r.state == RuleState::Proposed));
        assert!(w.decisions.values().all(|d| d.overturned_to.is_none()));
    }

    pub(super) fn a_person_command_through_the_relay_needs_the_person_token_and_reads_pass() {
        let dir = crate::socket_folder();
        let sock = dir.path().join("daemon.sock");
        let requests = socket::listen(&sock, &person_file(&sock)).expect("listen");
        let stub = stub_ssh("senders-relay", &sock, None);
        let mut host = tree_host(&[], Stage::Arbitration { round: 3 });
        let client = std::thread::spawn(move || {
            let path = format!(
                "{}:{}",
                stub.parent().expect("dir").display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let run = |args: &[&str], token| {
                let mut cmd = temet_work(Path::new("/nonexistent.sock"), args);
                cmd.env_remove("TEMET_WORK_SOCKET")
                    .env("TEMET_WORK_DAEMON", "ssh://stub")
                    .env("PATH", &path);
                outcome(with(cmd, token).output().expect("runs"))
            };
            (
                run(PERSONS[0], Token::Unset),
                run(PERSONS[5], Token::Unset),
                run(&["status"], Token::Unset),
                run(PERSONS[5], Token::Is(PERSON)),
            )
        });
        let (rule, set, status, person) = serve(&mut host, &requests, client);
        for got in [&rule, &set] {
            assert_eq!(got.0, Some(1), "{got:?}");
            assert!(got.2.contains(NO_TOKEN), "{got:?}");
        }
        assert_eq!(status.0, Some(0), "{status:?}");
        assert_eq!(person.0, Some(0), "{person:?}");
    }

    /// A daemon that answers each request itself and counts them, or cannot be reached.
    struct Counting {
        host: std::cell::RefCell<Host>,
        sent: std::cell::Cell<u32>,
        down: bool,
        refuse_heard: std::cell::Cell<bool>,
        log: std::cell::RefCell<Vec<String>>,
    }

    /// An output that notes in the daemon's log each write and flush, so the order of the hook's
    /// output and its requests can be read back.
    struct Ordered<'a> {
        log: &'a std::cell::RefCell<Vec<String>>,
        bytes: Vec<u8>,
    }

    impl std::io::Write for Ordered<'_> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.log.borrow_mut().push("write".into());
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.log.borrow_mut().push("flush".into());
            Ok(())
        }
    }

    impl socket::Transport for Counting {
        fn describe(&self) -> (String, Option<String>) {
            ("counting".into(), None)
        }

        fn send(&self, request: &Request) -> Result<Reply, String> {
            self.sent.set(self.sent.get() + 1);
            self.log.borrow_mut().push(request.command.name().into());
            if self.down || (self.refuse_heard.get() && request.command.name() == "heard") {
                return Err("no daemon answers".into());
            }
            answer(&mut self.host.borrow_mut(), 1, request, &Peer::Person)
        }
    }

    impl Counting {
        fn tell(&self, text: &str) {
            let request = Request {
                secret: Some("badge".into()),
                ..Request::new(
                    Some(AgentId::new("reviewer-1")),
                    Command::Tell {
                        issue: IssueId::new("ankh", "1"),
                        role: "author".into(),
                        text: text.into(),
                    },
                )
            };
            let reply = socket::Transport::send(self, &request).expect("tell");
            assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
            self.sent.set(0);
        }

        fn applied(&self) -> u64 {
            self.host.borrow().world().applied
        }

        fn unheard(&self) -> usize {
            let host = self.host.borrow();
            host.world()
                .unheard(&IssueId::new("ankh", "1"), Role::Author)
                .len()
        }
    }

    #[test]
    fn the_hook_prints_a_told_message_once_and_nothing_else_asks_the_daemon_or_changes_it() {
        const BATCH: &[u8] = br#"{"hook_event_name":"PostToolBatch","tool_calls":[]}"#;
        const SUBAGENT: &[u8] =
            br#"{"hook_event_name":"PostToolBatch","agent_id":"a1","tool_calls":[]}"#;
        let daemon = |down| Counting {
            host: std::cell::RefCell::new(tree_host(
                &[
                    ("author-1", Role::Author, "carrot-secret"),
                    ("reviewer-1", Role::Reviewer, "badge"),
                ],
                Stage::Working,
            )),
            sent: std::cell::Cell::new(0),
            down,
            refuse_heard: std::cell::Cell::new(false),
            log: std::cell::RefCell::new(Vec::new()),
        };
        let run = |t: &Counting, input: &[u8], by: Option<&str>| {
            let mut out = Ordered {
                log: &t.log,
                bytes: Vec::new(),
            };
            temet_work::hook(
                "claude",
                input,
                by,
                Some("carrot-secret".into()),
                t,
                &mut out,
            )
            .expect("hook");
            String::from_utf8(out.bytes).expect("text")
        };
        let rules = br#"[{"tool":"Bash","match":"sleep","why":"Use the check result"}]"#;
        let pre = |t: &Counting, command: &str, secret: &str| {
            let mut out = Ordered {
                log: &t.log,
                bytes: vec![],
            };
            let input = serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":command}});
            let report = temet_work::pre_tool(
                "claude",
                input.to_string().as_bytes(),
                rules,
                &mut out,
                || temet_work::report_refusal(t, Some("author-1".into()), Some(secret.into())),
            );
            (out.bytes, report)
        };
        for down in [false, true] {
            let t = daemon(down);
            assert!(pre(&t, "gh pr view", "carrot-secret").0.is_empty());
            assert_eq!(t.sent.get(), 0);
            let (bytes, report) = pre(&t, "sleep 30 && gh pr view", "carrot-secret");
            assert_eq!(report.is_err(), down);
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["hookSpecificOutput"]
                    ["permissionDecisionReason"],
                "Use the check result"
            );
            assert_eq!(*t.log.borrow(), ["write", "flush", "refusal"]);
            assert_eq!(t.sent.get(), 1);
            assert!(pre(&t, "sleep 30", "badge").1.is_err());
            t.host
                .borrow_mut()
                .handle(
                    2,
                    temet_work_core::Event::AgentChanged {
                        agent: AgentId::new("author-1"),
                        state: temet_work_core::model::AgentState::Ended,
                        lost: false,
                    },
                )
                .unwrap();
            assert!(pre(&t, "sleep 30", "carrot-secret").1.is_err());
            assert_eq!(
                t.host.borrow().world().agents[&AgentId::new("author-1")].refusals,
                u32::from(!down)
            );
            assert_eq!(
                t.host.borrow().world().agents[&AgentId::new("reviewer-1")].refusals,
                0
            );
        }
        let daemon_up = daemon(false);
        daemon_up.tell("Mend the Hogswatch rota");
        daemon_up.log.borrow_mut().clear();
        let silent = [
            (SUBAGENT, Some("author-1")),
            (BATCH, None),
            (b"not json".as_slice(), Some("author-1")),
        ];
        for (input, by) in silent {
            assert_eq!(run(&daemon_up, input, by), "");
            assert_eq!((daemon_up.sent.get(), daemon_up.unheard()), (0, 1));
        }
        daemon_up.refuse_heard.set(true);
        let lost = run(&daemon_up, BATCH, Some("author-1"));
        assert!(lost.contains("Hogswatch"), "{lost}");
        assert_eq!(
            (daemon_up.sent.get(), daemon_up.unheard()),
            (2, 1),
            "a failed confirmation leaves the message unheard"
        );
        daemon_up.refuse_heard.set(false);
        daemon_up.sent.set(0);
        daemon_up.log.borrow_mut().clear();
        let out: serde_json::Value =
            serde_json::from_str(&run(&daemon_up, BATCH, Some("author-1"))).expect("JSON");
        let context = out["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .expect("context");
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PostToolBatch");
        assert!(
            context.contains("Message 1 on ankh#1 from reviewer-1")
                && context.contains("Hogswatch"),
            "{context}"
        );
        assert_eq!((daemon_up.sent.get(), daemon_up.unheard()), (2, 0));
        assert_eq!(
            *daemon_up.log.borrow(),
            ["hear", "write", "flush", "heard"],
            "the confirmation follows the written and flushed text"
        );
        let applied = daemon_up.applied();
        daemon_up.log.borrow_mut().clear();
        assert_eq!(run(&daemon_up, BATCH, Some("author-1")), "");
        assert_eq!(daemon_up.sent.get(), 3, "one request when nothing waits");
        assert_eq!(*daemon_up.log.borrow(), ["hear"]);
        assert_eq!(
            daemon_up.applied(),
            applied,
            "nothing waits, nothing is recorded"
        );
        let wrong = Some("reviewer-1");
        assert_eq!(
            run(&daemon_up, BATCH, wrong),
            "",
            "a refused request is silent"
        );
        let daemon_down = daemon(true);
        assert_eq!(run(&daemon_down, BATCH, Some("author-1")), "");
        assert_eq!(daemon_down.sent.get(), 1);
    }
}

mod investigations {
    use super::*;
    use temet_work::socket::{Reply, answer};
    use temet_work_core::Event;
    use temet_work_core::ids::GroupId;
    use temet_work_core::model::{Plan, Role};
    use tracker::TrackedMilestone;

    const SHORT: &str = r#"
[[project]]
id = "ankh"
repo = "fake:city/ankh"
path = "/srv/ankh"

[[agent]]
id = "clerk"
runtime = "fake"
model = "hex"
effort = "high"

[[group]]
id = "watch"
name = "Night watch"
projects = ["ankh"]
milestones = ["First"]
refining_at_once = 2
does = ["refine", "author", "review", "arbitrate", "investigate"]
agent = "clerk"
"#;

    /// A host whose group, with one issue to refine and a free slot, is short of work.
    fn short() -> (Host, Starts) {
        let mut one = tracked("city/ankh", "1", 1);
        one.1.milestone = Some("First".into());
        let (host, starts) = host_tracking(
            world(),
            fake_runtimes(),
            SHORT,
            None,
            FakeTracker {
                issues: vec![one],
                milestones: vec![(
                    "city/ankh".into(),
                    TrackedMilestone {
                        title: "First".into(),
                        open: 1,
                        due: None,
                        number: None,
                    },
                )],
                ..FakeTracker::default()
            },
        );
        (host, starts)
    }

    fn ask(host: &mut Host, request: Request) -> Reply {
        answer(host, 1_000, &request, &Peer::Person).expect("answer")
    }

    fn file(title: &str) -> Command {
        Command::File {
            labels: Vec::new(),
            part_of: None,
            project: temet_work_core::ids::ProjectId::new("ankh"),
            title: format!("fix: {title}"),
            body: "Filed by session watch-12.\n## What it is for\n## What changes\n## Done when\n## Out of scope\nWind it nightly.".into(),
            milestone: None,
            depends_on: vec![IssueId::new("ankh", "1")],
        }
    }

    fn starts_on(host: &Host, issue: &IssueId) -> usize {
        kept(host)
            .iter()
            .filter(|e| matches!(e, Event::AgentStarted { issue: Some(i), .. } if i == issue))
            .count()
    }

    pub(super) fn a_refiner_files_pieces_in_its_project_and_records_them_on_the_parent() {
        let (mut host, starts) = short();
        host.advance(0).expect("advance");
        let parent = IssueId::new("ankh", "1");
        let refiner = host
            .world()
            .running(&parent, Role::Refiner)
            .unwrap()
            .id
            .0
            .clone();
        let piece = |title: &str, parent: Option<IssueId>, project: &str, deps: Vec<IssueId>| {
            Command::File {
            labels: Vec::new(),
            project: temet_work_core::ids::ProjectId::new(project),
            title: format!("fix: {title}"),
            body: "Filed by session watch-12.\n## What it is for\nThe watch needs a clock.\n\n## What changes\nWind it.\n\n\
                   ## Done when\nIt strikes on time.\n\n## Out of scope\nBells.".into(),
            milestone: None,
            depends_on: deps,
            part_of: parent,
        }
        };
        for (project, part_of, why) in [
            ("ankh", None, "--part-of"),
            ("klatch", Some(parent.clone()), "must be filed in ankh"),
            ("ankh", Some(IssueId::new("ankh", "9")), "refiner"),
        ] {
            let reply = ask(
                &mut host,
                from(
                    &starts,
                    Some(&refiner),
                    piece("Wind the clock", part_of, project, vec![]),
                ),
            );
            assert!(
                matches!(reply, Reply::Refused { why: ref reason, .. } if reason.contains(why)),
                "{reply:?}"
            );
        }
        let reply = ask(
            &mut host,
            from(
                &starts,
                Some(&refiner),
                piece("Wind the clock", Some(parent.clone()), "ankh", vec![]),
            ),
        );
        assert!(
            matches!(&reply, Reply::Done { text } if text.starts_with("filed ankh#2 in milestone First, part of ankh#1;")),
            "{reply:?}"
        );
        let two = IssueId::new("ankh", "2");
        let reply = ask(
            &mut host,
            from(
                &starts,
                Some(&refiner),
                piece(
                    "Set the clock",
                    Some(parent.clone()),
                    "ankh",
                    vec![two.clone()],
                ),
            ),
        );
        assert!(
            matches!(&reply, Reply::Done { text } if text.contains("part of ankh#1, blocked by ankh#2")),
            "{reply:?}"
        );
        assert_eq!(
            host.world().issues[&parent].pieces,
            [two.clone(), IssueId::new("ankh", "3")]
        );
        assert_eq!(host.world().issues[&two].group, Some(GroupId::new("watch")));
        assert_eq!(
            host.world().issues[&IssueId::new("ankh", "3")]
                .depends_on
                .as_slice(),
            std::slice::from_ref(&two)
        );
        host.advance(60_000).expect("sync the filed pieces");
        let read = ask(
            &mut host,
            Request::new(
                None,
                Command::Issue {
                    issue: two.clone(),
                    json: false,
                },
            ),
        );
        assert!(
            matches!(&read, Reply::Done { text } if text.contains("The watch needs a clock.")),
            "{read:?}"
        );
        assert!(issue_view(&mut host).contains("Pieces: ankh#2, ankh#3"));
        assert_eq!(
            replayed(&host).issues[&parent].pieces,
            host.world().issues[&parent].pieces
        );
        assert_eq!(
            restarted(&host).issues[&parent].pieces,
            host.world().issues[&parent].pieces
        );
        let refiner_two = host
            .world()
            .running(&two, Role::Refiner)
            .unwrap()
            .id
            .0
            .clone();
        let plan = Command::Plan {
            issue: two.clone(),
            plan: Plan {
                checks: vec![temet_work_core::model::Check::new(
                    "It strikes",
                    "clock test",
                )],
                ..Plan::default()
            },
        };
        assert!(matches!(
            ask(&mut host, from(&starts, Some(&refiner_two), plan)),
            Reply::Done { .. }
        ));
        let author = host
            .world()
            .running(&two, Role::Author)
            .unwrap()
            .id
            .0
            .clone();
        let reply = ask(
            &mut host,
            from(
                &starts,
                Some(&author),
                piece("Oil the clock", Some(parent.clone()), "ankh", vec![]),
            ),
        );
        assert!(matches!(reply, Reply::Refused { .. }), "{reply:?}");
        assert_eq!(host.world().issues[&parent].pieces.len(), 2);
    }

    pub(super) fn a_persons_depend_links_the_issue_in_its_tracker_and_the_world_has_it_at_once() {
        let (mut host, starts) = short();
        host.advance(0).expect("advance");
        let mut alone = file("Wind the clock");
        if let Command::File { depends_on, .. } = &mut alone {
            depends_on.clear();
        }
        let reply = ask(&mut host, from(&starts, Some("investigator-1"), alone));
        assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
        let two = IssueId::new("ankh", "2");
        assert_eq!(host.world().issues[&two].depends_on, []);
        let depend = |on: &[&str]| {
            Request::new(
                None,
                Command::Depend {
                    issue: two.clone(),
                    on: on.iter().map(|k| IssueId::new("ankh", *k)).collect(),
                },
            )
        };
        assert_eq!(
            ask(&mut host, depend(&["1"])),
            Reply::Done {
                text: "ankh#2 is linked in its tracker as blocked by ankh#1".into()
            }
        );
        assert_eq!(
            host.world().issues[&two].depends_on,
            [IssueId::new("ankh", "1")],
            "at once, before any sync"
        );
        let before = kept(&host).len();
        assert_eq!(host.advance(60_000), Ok(1), "the next sync finds the link");
        assert!(
            matches!(&kept(&host)[before..], [Event::RepositoryObserved { .. }]),
            "only the new issue's baseline"
        );
        assert_eq!(
            ask(&mut host, depend(&["1"])),
            Reply::Done {
                text: "nothing changed: ankh#2 waits for each of them already".into()
            }
        );
        assert_eq!(
            ask(&mut host, depend(&["9"])),
            Reply::Refused {
                conflict: None,
                why: "ankh#2 was not linked; its tracker did not link it as blocked by ankh#9: \
                      the fake tracker did not link issue 2 of city/ankh as blocked by ankh#9: \
                      not found: city/ankh#9"
                    .into()
            }
        );
        let mine = ask(
            &mut host,
            from(
                &starts,
                Some("investigator-1"),
                Command::Depend {
                    issue: two.clone(),
                    on: vec![IssueId::new("ankh", "1")],
                },
            ),
        );
        assert!(
            matches!(&mine, Reply::Done { text } if text.starts_with("nothing changed")),
            "{mine:?}"
        );
        let refused = ask(
            &mut host,
            from(
                &starts,
                Some("investigator-1"),
                Command::Depend {
                    issue: IssueId::new("ankh", "1"),
                    on: vec![two.clone()],
                },
            ),
        );
        assert!(
            matches!(&refused, Reply::Refused { why, .. } if why.contains("investigator-1 is the investigator")),
            "{refused:?}"
        );
        let mut failing = file("Oil the gate");
        if let Command::File { depends_on, .. } = &mut failing {
            *depends_on = vec![IssueId::new("ankh", "9")];
        }
        let reply = ask(&mut host, from(&starts, Some("investigator-1"), failing));
        assert!(
            matches!(&reply, Reply::Done { text } if text.contains(
                "it stays filed, and its tracker did not link it as blocked by ankh#9 (not found: \
                 city/ankh#9); retry: temet-work depend ankh#3 ankh#9"
            )),
            "{reply:?}"
        );
    }

    pub(super) fn an_issue_the_investigator_files_gets_a_refiner_at_once_and_the_next_sync_adds_nothing()
     {
        let (mut host, starts) = short();
        host.advance(0).expect("advance");
        let investigator = &host.world().agents[&AgentId::new("investigator-1")];
        assert_eq!(
            (investigator.issue.as_ref(), investigator.folder.as_ref()),
            (None, None),
            "{:?}",
            host.problems()
        );
        let labels = starts.lock().expect("starts")[1].labels.clone();
        assert_eq!(labels.get("role").map(String::as_str), Some("investigator"));
        assert_eq!(labels.get("issue"), None);

        let reply = ask(
            &mut host,
            from(&starts, Some("investigator-1"), file("Wind the clock")),
        );
        let Reply::Done { text } = reply else {
            panic!("{reply:?}");
        };
        assert_eq!(
            text,
            "filed ankh#2 in milestone First, blocked by ankh#1; an issue that waits for it is \
             filed with --depends-on ankh#2"
        );
        let filed = IssueId::new("ankh", "2");
        let issue = &host.world().issues[&filed];
        assert_eq!(issue.stage, Stage::Refining, "in the loop at once");
        assert_eq!(issue.depends_on, [IssueId::new("ankh", "1")]);
        assert_eq!(starts_on(&host, &filed), 1, "a refiner on it");
        let g = host.world().groups[&GroupId::new("watch")].clone();
        assert_eq!(
            host.world().queue(&g),
            2,
            "it counts toward the queue at once"
        );
        assert!(kept(&host).contains(&Event::IssueFiled {
            unlabelled: Vec::new(),
            part_of: None,
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            issue: filed.clone(),
            title: "fix: Wind the clock".into(),
            milestone: Some(temet_work_core::ids::MilestoneId::new("First")),
            unlinked: Vec::new(),
        }));

        let before = kept(&host).len();
        assert_eq!(host.advance(60_000), Ok(1), "one observation from the sync");
        assert_eq!(starts_on(&host, &filed), 1);
        assert!(
            matches!(&kept(&host)[before..], [Event::RepositoryObserved { .. }]),
            "no second filing"
        );

        let again = ask(
            &mut host,
            from(&starts, Some("investigator-1"), file("Wind the clock")),
        );
        assert!(
            matches!(&again, Reply::Refused { why, .. } if why.contains("ankh#2 is open with the title")),
            "{again:?}"
        );
        let mut ringing = file("Ring the bell");
        if let Command::File { labels, .. } = &mut ringing {
            labels.push("boots".into());
        }
        let person = ask(&mut host, Request::new(None, ringing));
        assert!(
            matches!(&person, Reply::Done { text } if text.contains("filed ankh#3 with no milestone") && text.contains("without labels (boots)")),
            "{person:?}"
        );

        let done = ask(
            &mut host,
            from(
                &starts,
                Some("investigator-1"),
                Command::Investigated {
                    group: GroupId::new("watch"),
                },
            ),
        );
        assert!(
            matches!(&done, Reply::Done { text } if text.contains("ended with 1 issue filed")),
            "{done:?}"
        );
        assert_eq!(
            host.world().agents[&AgentId::new("investigator-1")].state,
            temet_work_core::model::AgentState::Ended
        );
        assert_eq!(
            kept(&host).last(),
            Some(&Event::InvestigationEnded {
                group: GroupId::new("watch"),
                at_ms: 1_000,
                filed: 1,
            })
        );
        let Reply::Done { text } = ask(&mut host, Request::new(None, Command::Status)) else {
            panic!("status");
        };
        assert!(
            text.contains("; last investigated 1970-01-01 00:00 UTC, filed 1 issue"),
            "{text}"
        );
    }
}

/// `change`, `show`, `search` and `ci` reach the daemon over its socket, as a JSON
/// request and through the command line, and read a repository the test makes on
/// disk as the code host's origin.
mod reads {
    use std::io::{BufRead, BufReader, Write};
    use std::path::{Path, PathBuf};

    use codehost::{CheckRun, Checks, CodeHosts, FakeCodeHost, Pull, PullState, RunState};
    use temet_work::socket::{self, Answered, Reply};
    use temet_work_core::ids::{IssueId, ProjectId};
    use temet_work_core::launch::SECRET_VAR;
    use temet_work_core::model::Stage;
    use temet_work_core::{Event, Host, World};

    /// A bare origin for ankh-morpork/watch: main with a README, and pull request 57
    /// adding a clock. Gives the origin and the first commit's id.
    fn origin(dir: &Path) -> (PathBuf, String) {
        let bare = dir.join("ankh.git");
        let mut stream = String::new();
        crate::git_history::commit(
            &mut stream,
            1,
            "refs/heads/main",
            None,
            "The city",
            &[("README.md", "Ankh-Morpork\n")],
        );
        crate::git_history::commit(
            &mut stream,
            2,
            "refs/pull/57/head",
            Some(1),
            "Mend the clock",
            &[("clock.rs", "pub fn strike() -> u8 { 13 }\n")],
        );
        let ids = crate::git_history::bare(&bare, &stream);
        (bare, ids[&1].clone())
    }

    /// A host whose tracker and code-host fakes serve one issue on pull request 57,
    /// with a failed check and code copies under `dir`.
    fn host_named(
        dir: &Path,
        bare: &Path,
        project: &str,
        repo: &str,
        key: &str,
    ) -> (Host, super::Starts, std::sync::Arc<codehost::copy::Copies>) {
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: "fake".into(),
            name: repo.into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new(project, key),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let i = w
            .issues
            .get_mut(&IssueId::new(project, key))
            .expect("issue");
        i.stage = Stage::InReview { round: 1 };
        i.round = 1;
        i.checks_ok = Some(true);
        i.group = Some(temet_work_core::ids::GroupId::new("watch"));
        i.pulls.insert(ProjectId::new(project), "57".into());
        let key_for_current = key;
        let repo_id = ProjectId::new(project);
        for (key, label, file, at) in [("9", "lamps", "clock.rs", 9), ("8", "night", "rota.rs", 8)]
        {
            let mut prior = w.issues[&IssueId::new(project, key_for_current)].clone();
            prior.id = IssueId::new(project, key);
            prior.title = format!("Watch {key}");
            prior.labels = Some(vec![label.into()]);
            prior.plan = Some(Default::default());
            prior.stage = Stage::Merging;
            prior.pulls.insert(repo_id.clone(), key.into());
            let record = w.snapshot_merge(&prior, &repo_id, key, "feed", Some(vec![file.into()]));
            let issue = prior.id.clone();
            w.issues.insert(issue.clone(), prior);
            w.apply_at(
                at,
                &Event::Merged {
                    issue,
                    repo: Some(repo_id.clone()),
                    commit: None,
                    snapshot: Some(Box::new(record)),
                },
            );
        }
        let mut fake = FakeCodeHost {
            pulls: vec![(
                repo.into(),
                Pull {
                    title: None,
                    base: None,
                    number: "57".into(),
                    state: PullState::Open,
                    checks: Some(Checks::Failed {
                        failing: vec!["rust".into()],
                    }),
                    conflicting: false,
                    draft: false,
                    from_fork: false,
                    branch: "ankh-1-clock".into(),
                    head: String::new(),
                    runs: None,
                },
            )],
            ..FakeCodeHost::default()
        };
        fake.clones
            .insert(repo.into(), bare.to_string_lossy().into_owned());
        fake.runs.push((
            repo.into(),
            "57".into(),
            vec![CheckRun {
                name: "rust".into(),
                state: RunState::Failed,
                log: Some("test clock::strikes_twelve ... FAILED\n".into()),
                summary: String::new(),
                address: None,
            }],
        ));
        let mut part = CodeHosts::default().copies(dir.join("copies"));
        part.add(Box::new(fake));
        let mut tracker = tracker::Trackers::default();
        let (_, mut tracked) = super::tracked(repo, key, 1);
        tracked.body = "Inspect the night watch lamps".into();
        tracked.meta = Some(tracker::IssueMeta {
            labels: vec![tracker::Label {
                name: "Watch".into(),
                colour: "339955".into(),
            }],
            assignees: vec!["Carrot".into()],
            author: Some("Vimes".into()),
            opened_ms: Some(1),
            closed_ms: None,
            comments: Some(4),
        });
        tracker.add(Box::new(tracker::FakeTracker {
            issues: vec![(repo.into(), tracked)],
            ..Default::default()
        }));
        temet_work_core::host::due_here(&mut tracker, &w, 0);
        w.apply(&Event::Held);
        let fake = super::fake_runner();
        let starts = fake.starts();
        let copies = part.copies_kept().unwrap();
        let mut runners = runner::Runners::default();
        runners.add(Box::new(fake));
        (
            Host::new(
                w,
                vec![
                    Box::new(part),
                    Box::new(tracker),
                    Box::new(runners),
                    Box::new(super::fake_runtimes()),
                ],
            ),
            starts,
            copies,
        )
    }

    /// A test's own folder, removed when the test ends. Its git repositories
    /// live on tmpfs (`/dev/shm`) where the machine has it: on a disk other
    /// tests are writing to, as on CI, each git command can wait seconds.
    struct Scratch(
        PathBuf,
        #[expect(dead_code, reason = "removes the folder when dropped")]
        Option<crate::short_dir::ShortDir>,
    );

    impl std::ops::Deref for Scratch {
        type Target = PathBuf;
        fn deref(&self) -> &PathBuf {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let shm = Path::new("/dev/shm");
        if !shm.is_dir() {
            let short = crate::socket_folder();
            return Scratch(short.path().to_path_buf(), Some(short));
        }
        let dir = shm.join(format!(
            "temet-work-daemon-reads-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        Scratch(dir, None)
    }

    /// Answers `n` requests from `requests` as the daemon does: a read of code
    /// on a thread of its own.
    fn serve(host: &mut Host, requests: &std::sync::mpsc::Receiver<socket::Pending>, n: usize) {
        let mut threads = Vec::new();
        for _ in 0..n {
            let pending = requests
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("a request");
            match socket::answer_or_defer(host, 1, &pending.request, &pending.peer).expect("answer")
            {
                Answered::Now(reply) => pending.answer(*reply),
                Answered::Later(work) => {
                    threads.push(std::thread::spawn(move || pending.answer(work())));
                }
                future @ Answered::Future(_) => {
                    threads.push(std::thread::spawn(move || pending.answer(future.wait())));
                }
                waiting @ Answered::Waiting { .. } => pending.answer(waiting.wait()),
            }
        }
        for t in threads {
            t.join().expect("read thread");
        }
    }

    #[test]
    fn reads_answer_on_the_socket_and_through_the_command_line_from_one_origin() {
        let root = scratch("reads");
        let (bare, first) = origin(&root);
        let (mut host, starts, copies) = host_named(
            &root,
            &bare,
            "ankh-morpork/watch",
            "ankh-morpork/watch",
            "12",
        );
        let path = root.join("daemon.sock");
        let requests = socket::listen(&path, &super::person_file(&path)).expect("listen");
        let before = copies.ran.lock().unwrap().len();
        let asked = [
            ("ankh-morpork/watch", vec![], vec!["9", "8"]),
            ("ankh-morpork/watch", vec!["--label", "night"], vec!["8"]),
            ("ankh-morpork/watch", vec!["--file", "clock.rs"], vec!["9"]),
            (
                "ankh-morpork/watch",
                vec!["--label", "lamps", "--file", "clock.rs"],
                vec!["9"],
            ),
            (
                "ankh-morpork/watch",
                vec!["--label", "night", "--file", "clock.rs"],
                vec![],
            ),
            ("guild", vec![], vec![]),
        ]
        .map(|(project, flags, expected)| {
            let socket = path.clone();
            let client = std::thread::spawn(move || {
                std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
                    .args(["merged", project])
                    .args(flags)
                    .env("TEMET_WORK_SOCKET", socket)
                    .env(temet_work_core::launch::PERSON_VAR, super::PERSON)
                    .env_remove("TEMET_WORK_AGENT")
                    .env_remove(SECRET_VAR)
                    .env_remove("TEMET_WORK_DAEMON")
                    .output()
                    .unwrap()
            });
            (project, expected, client)
        });
        serve(&mut host, &requests, asked.len());
        for (project, expected, client) in asked {
            let output = client.join().unwrap();
            let error = String::from_utf8_lossy(&output.stderr);
            if project == "guild" {
                assert!(
                    !output.status.success() && error.contains("unknown project"),
                    "{error}"
                );
                continue;
            }
            assert!(output.status.success(), "{error}");
            let rows: Vec<temet_work_core::history::Record> =
                serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(
                rows.iter()
                    .map(|r| r.issue.key.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
            for row in rows {
                assert_eq!(row.pull, row.issue.key);
                assert!(
                    row.plan.is_some()
                        && row.files.is_some()
                        && row.labels.is_some()
                        && row.review.is_none()
                );
            }
        }
        assert_eq!(copies.ran.lock().unwrap().len(), before);
        assert!(
            host.logged().is_empty()
                && host
                    .take_batch()
                    .changes
                    .put
                    .keys()
                    .all(|k| !matches!(k, temet_work_core::ObjectKey::Merge(_)))
        );
        let preview = || {
            let path = path.clone();
            std::thread::spawn(move || {
                std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
                    .args(["brief", "#12", "--stage", "review", "--json"])
                    .env("TEMET_WORK_SOCKET", path)
                    .env(temet_work_core::launch::PERSON_VAR, super::PERSON)
                    .env_remove("TEMET_WORK_AGENT")
                    .env_remove(SECRET_VAR)
                    .env_remove("TEMET_WORK_DAEMON")
                    .output()
                    .unwrap()
            })
        };
        let client = preview();
        serve(&mut host, &requests, 1);
        let output = client.join().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let data: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let parts = data["parts"].as_array().unwrap();
        let prompt: String = parts
            .iter()
            .map(|p| {
                let text = p["text"].as_str().unwrap();
                assert!(!p["source"].as_str().unwrap().is_empty());
                assert_eq!(p["bytes"], text.len());
                assert_eq!(p["tokens"], text.len().div_ceil(4));
                text
            })
            .collect();
        assert_eq!(data["bytes"], prompt.len());
        assert!(
            prompt.contains("ankh-morpork/watch#9 — Watch 9 (ankh-morpork/watch:clock.rs)"),
            "{prompt}"
        );
        assert!(
            prompt.contains("Mend the clock") && prompt.contains("added clock.rs:1-1 strike"),
            "{prompt}"
        );
        assert_eq!(
            copies
                .ran
                .lock()
                .unwrap()
                .iter()
                .filter(|args| args[0] == "log")
                .count(),
            1
        );
        assert!(host.world().held && starts.lock().unwrap().is_empty());
        assert!(host.world().steps.is_empty() && host.logged().is_empty());
        assert!(
            host.take_batch()
                .changes
                .put
                .keys()
                .all(|k| !matches!(k, temet_work_core::ObjectKey::Text(..)))
        );
        for (stage, peer, allowed) in [
            ("review", temet_work_core::Peer::NONE, false),
            ("review (arbiter)", temet_work_core::Peer::Person, true),
            ("unknown", temet_work_core::Peer::Person, false),
        ] {
            let req = temet_work_core::Request::new(
                None,
                temet_work_core::Command::Preview {
                    issue: "#12".into(),
                    stage: stage.into(),
                    json: false,
                },
            );
            let reply = socket::answer(&mut host, 1, &req, &peer).unwrap();
            assert_eq!(
                matches!(reply,Reply::Done{ref text} if text.contains("changed functions")),
                allowed,
                "{reply:?}"
            );
        }
        host.handle(1, Event::Resumed).unwrap();
        host.recover(1).unwrap();
        {
            let sent = starts.lock().unwrap();
            assert_eq!(sent.len(), 1, "{:?}", host.problems());
            assert_eq!(sent[0].program.argv.last(), Some(&prompt));
        }
        host.handle(2, Event::Held).unwrap();
        eprintln!("check: each_read_answers_a_json_request_on_the_socket");
        each_read_answers_a_json_request_on_the_socket(&mut host, &path, &requests, &first);
        eprintln!("check: the_command_line_prints_each_read_and_exits_1_on_a_refusal");
        the_command_line_prints_each_read_and_exits_1_on_a_refusal(&mut host, &path, &requests);
        eprintln!("check: a_note_sent_twice_with_one_id_is_recorded_once_and_read_back");
        a_note_sent_twice_with_one_id_is_recorded_once_and_read_back(&mut host, &path, &requests);
        eprintln!("check: pane_reads_answer_json");
        pane_reads_answer_json(host);
    }

    fn pane_reads_answer_json(mut host: Host) {
        use store::Store;
        use temet_work_core::{Command, Peer, Request};
        let issue = IssueId::new("ankh-morpork/watch", "12");
        let fake = store::Fake::default();
        for n in 0..60 {
            let _ = host.handle(
                n + 1,
                Event::NoteWritten {
                    note: temet_work_core::model::Note {
                        id: format!("0193a1b2-7c3d-4e4f-8a5b-{n:012x}"),
                        issue: issue.clone(),
                        kind: temet_work_core::model::NoteKind::Finding,
                        by: None,
                        stage: None,
                        round: None,
                        step: None,
                        session: None,
                        heads: Default::default(),
                        replaces: None,
                        at: n + 1,
                        at_ms: n + 1,
                        text: format!("Lamp {n} inspected"),
                    },
                },
            );
        }
        store::block_on(fake.commit(vec![host.take_batch()])).unwrap();
        let daemon = temet_work::daemon::Daemon::new(
            host,
            temet_work::Keep::store(std::sync::Arc::new(fake)),
            || 1,
        );
        let inbox = daemon.inbox();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let task = tokio::spawn(daemon.run());
            let commands = [
                Command::Issue {
                    issue: issue.clone(),
                    json: true,
                },
                Command::Ci {
                    issue: issue.clone(),
                    json: true,
                },
                Command::Change {
                    issue: issue.clone(),
                    json: true,
                    project: None,
                    by_commit: false,
                    hide: vec![],
                },
                Command::Timeline {
                    issue: issue.clone(),
                    json: true,
                    before: None,
                    after: None,
                },
            ];
            let mut data = Vec::new();
            for command in commands {
                let (pending, answer) =
                    socket::Pending::new(Request::new(None, command), Peer::Person);
                inbox
                    .send(temet_work::daemon::Input::Request(Box::new(pending)))
                    .await
                    .unwrap();
                let Reply::Done { text } = answer
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .unwrap()
                else {
                    panic!("data reply")
                };
                data.push(serde_json::from_str::<serde_json::Value>(&text).unwrap());
            }
            assert_eq!(data[0]["text"], "Inspect the night watch lamps");
            assert_eq!(data[0]["assignees"][0], "Carrot");
            assert_eq!(data[0]["labels"][0]["name"], "Watch");
            assert_eq!(data[1][0]["checks"][0]["state"], "failed");
            assert!(
                data[1][0]["checks"][0]["output"]
                    .as_str()
                    .unwrap()
                    .contains("FAILED")
            );
            assert_eq!(data[2]["pulls"][0]["files"][0]["path"], "clock.rs");
            assert_eq!(data[3]["entries"].as_array().unwrap().len(), 48);
            assert!(data[3]["earlier"].as_u64().unwrap() >= 12);
            let (pending, answer) = socket::Pending::new(
                Request::new(
                    None,
                    Command::Timeline {
                        issue,
                        json: true,
                        after: None,
                        before: Some(data[3]["before"].as_str().unwrap().into()),
                    },
                ),
                Peer::Person,
            );
            inbox
                .send(temet_work::daemon::Input::Request(Box::new(pending)))
                .await
                .unwrap();
            let Reply::Done { text } = answer
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap()
            else {
                panic!("next page")
            };
            let next: temet_work_core::pane::TimelineRead = serde_json::from_str(&text).unwrap();
            assert_eq!(
                next.entries.len() as u64,
                data[3]["earlier"].as_u64().unwrap()
            );
            assert_eq!(next.earlier, 0);
            task.abort();
        });
    }

    fn each_read_answers_a_json_request_on_the_socket(
        host: &mut Host,
        path: &Path,
        requests: &std::sync::mpsc::Receiver<socket::Pending>,
        first: &str,
    ) {
        let applied = host.world().applied;
        let lines = [
            r#"{"by":null,"command":{"command":"change","issue":{"project":"ankh-morpork/watch","key":"12"}}}"#.to_string(),
            r#"{"by":null,"command":{"command":"show","project":"ankh-morpork/watch","path":"clock.rs","at":{"issue":{"project":"ankh-morpork/watch","key":"12"}}}}"#.into(),
            format!(
                r#"{{"by":null,"command":{{"command":"search","project":"ankh-morpork/watch","pattern":"Ankh","at":{{"commit":"{first}"}}}}}}"#
            ),
            r#"{"by":null,"command":{"command":"ci","issue":{"project":"ankh-morpork/watch","key":"12"}}}"#.into(),
            r#"{"by":null,"command":{"command":"show","project":"ankh-morpork/watch","path":"clock.rs"}}"#.into(),
        ];
        let client = {
            let path = path.to_path_buf();
            std::thread::spawn(move || {
                lines
                    .iter()
                    .map(|line| {
                        let mut stream =
                            std::os::unix::net::UnixStream::connect(&path).expect("connect");
                        writeln!(stream, "{line}").expect("send");
                        let mut reply = String::new();
                        BufReader::new(stream).read_line(&mut reply).expect("reply");
                        serde_json::from_str::<Reply>(&reply).expect("a reply")
                    })
                    .collect::<Vec<_>>()
            })
        };
        serve(host, requests, 5);
        let replies = client.join().expect("client");
        let done = |r: &Reply| match r {
            Reply::Done { text } => text.clone(),
            other => panic!("not done: {other:?}"),
        };
        let change = done(&replies[0]);
        assert!(
            change.starts_with(
                "ankh-morpork/watch (ankh-morpork/watch): pull request 57, 1 commit from"
            ),
            "{change}"
        );
        assert!(change.contains("+pub fn strike() -> u8 { 13 }"), "{change}");
        assert_eq!(done(&replies[1]), "pub fn strike() -> u8 { 13 }\n");
        assert_eq!(done(&replies[2]), "README.md:1:Ankh-Morpork\n");
        let ci = done(&replies[3]);
        assert!(
            ci.contains("  rust: failed\n") && ci.contains("strikes_twelve ... FAILED"),
            "{ci}"
        );
        assert_eq!(
            replies[4],
            Reply::Refused { conflict: None,
                why: "ankh-morpork/watch (ankh-morpork/watch) has no clock.rs at the default branch's head".into()
            }
        );
        assert_eq!(host.world().applied, applied);
    }

    fn a_note_sent_twice_with_one_id_is_recorded_once_and_read_back(
        host: &mut Host,
        path: &Path,
        requests: &std::sync::mpsc::Receiver<socket::Pending>,
    ) {
        let (mut w, mut active) = super::scheduled::live();
        let secret = "secret-of-the-yard";
        active.secret = Some(temet_work::token::digest(secret));
        w.apply(&active.event());
        let mut runs = Host::new(w, vec![]);
        let mut submit = |id: &str, proof: Option<&str>, text: &str| {
            let mut request = super::Request::new(
                None,
                super::Command::RunNote {
                    run: id.into(),
                    text: text.into(),
                },
            );
            request.secret = proof.map(String::from);
            let reply = socket::answer(&mut runs, 2, &request, &super::Peer::NONE).unwrap();
            assert!(!format!("{reply:?}").contains(secret));
            reply
        };
        for (id, proof, text) in [
            ("wrong", Some(secret), "late"),
            (&active.id, None, "late"),
            (&active.id, Some("stale"), "late"),
            (&active.id, Some(secret), secret),
        ] {
            assert!(matches!(submit(id, proof, text), Reply::Refused { .. }));
        }
        assert!(matches!(
            submit(&active.id, Some(secret), "lit"),
            Reply::Done { .. }
        ));
        assert!(matches!(
            submit(&active.id, Some(secret), "changed"),
            Reply::Refused { .. }
        ));
        assert!(runs.world().notes.is_empty());
        let batch = runs.take_batch();
        assert!(!format!("{batch:?}").contains(secret));
        assert!(
            matches!(batch.changes.put.get(&temet_work_core::ObjectKey::Text(active.window.project.clone(),active.report_key())),Some(temet_work_core::Object::Text(t)) if t.text.as_deref()==Some("lit"))
        );
        let note = r#"{"by":null,"person":"PERSON","command":{"command":"note","issue":{"project":"ankh-morpork/watch","key":"12"},"id":"0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b","kind":"finding","text":"The clock strikes thirteen"}}"#
            .replace("PERSON", super::PERSON);
        let notes = r#"{"by":null,"command":{"command":"notes","issue":{"project":"ankh-morpork/watch","key":"12"}}}"#;
        let applied = host.world().applied;
        let client = {
            let path = path.to_path_buf();
            std::thread::spawn(move || {
                let run = r#"{"by":null,"secret":"wrong-run-credential","command":{"command":"run_note","run":"watch","text":"late result"}}"#;
                [note.as_str(), note.as_str(), notes, run]
                    .iter()
                    .map(|line| {
                        let mut stream =
                            std::os::unix::net::UnixStream::connect(&path).expect("connect");
                        writeln!(stream, "{line}").expect("send");
                        let mut reply = String::new();
                        BufReader::new(stream).read_line(&mut reply).expect("reply");
                        serde_json::from_str::<Reply>(&reply).expect("a reply")
                    })
                    .collect::<Vec<_>>()
            })
        };
        serve(host, requests, 4);
        let mut replies = client.join().expect("client");
        assert!(
            matches!(replies.pop(),Some(Reply::Refused{why,..}) if !why.contains("wrong-run-credential"))
        );
        let recorded = Reply::Done {
            text: "note 0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b is recorded on ankh-morpork/watch#12"
                .into(),
        };
        assert_eq!(replies[..2], [recorded.clone(), recorded]);
        assert_eq!(host.world().applied, applied + 1, "one event, not two");
        let Reply::Done { text } = &replies[2] else {
            panic!("{:?}", replies[2]);
        };
        assert!(
            text.contains("0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b finding on ankh-morpork/watch#12")
                && text.contains("  The clock strikes thirteen"),
            "{text}"
        );
    }

    fn the_command_line_prints_each_read_and_exits_1_on_a_refusal(
        host: &mut Host,
        path: &Path,
        requests: &std::sync::mpsc::Receiver<socket::Pending>,
    ) {
        let cases: Vec<Vec<&str>> = vec![
            vec!["change", "ankh-morpork/watch#12", "--by-commit"],
            vec![
                "show",
                "ankh-morpork/watch",
                "",
                "--at",
                "ankh-morpork/watch#12",
            ],
            vec![
                "search",
                "ankh-morpork/watch",
                "strike|Ankh",
                "--at",
                "ankh-morpork/watch#12",
            ],
            vec!["search", "ankh-morpork/watch", "strike"],
            vec!["ci", "ankh-morpork/watch#12"],
            vec!["show", "ankh-morpork/watch", "clock.rs"],
            vec![
                "show",
                "ankh-morpork/watch",
                "README.md",
                "--at",
                "deadbeef",
            ],
            vec!["show", "lancre", "README.md"],
            vec!["change", "ankh-morpork/watch#2"],
        ];
        let clients: Vec<_> = cases
            .into_iter()
            .map(|args| {
                let path = path.to_path_buf();
                std::thread::spawn(move || {
                    std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
                        .args(&args)
                        .env("TEMET_WORK_SOCKET", &path)
                        .env_remove("TEMET_WORK_AGENT")
                        .env_remove(SECRET_VAR)
                        .env_remove("TEMET_WORK_DAEMON")
                        .output()
                        .expect("runs")
                })
            })
            .collect();
        serve(host, requests, clients.len());
        let out: Vec<_> = clients
            .into_iter()
            .map(|client| client.join().expect("client"))
            .collect();
        let printed = |i: usize| {
            assert_eq!(
                out[i].status.code(),
                Some(0),
                "{i}: {}",
                String::from_utf8_lossy(&out[i].stderr)
            );
            String::from_utf8_lossy(&out[i].stdout).into_owned()
        };
        let refused = |i: usize| {
            assert_eq!(
                out[i].status.code(),
                Some(1),
                "{i}: {}",
                String::from_utf8_lossy(&out[i].stdout)
            );
            String::from_utf8_lossy(&out[i].stderr).into_owned()
        };
        let each = printed(0);
        assert!(
            each.contains("Mend the clock") && each.contains("each commit:"),
            "{each}"
        );
        assert_eq!(printed(1), "README.md\nclock.rs\n");
        assert_eq!(
            printed(2),
            "README.md:1:Ankh-Morpork\nclock.rs:1:pub fn strike() -> u8 { 13 }\n"
        );
        assert_eq!(
            printed(3),
            "no line matches strike in ankh-morpork/watch (ankh-morpork/watch) at the default branch's head\n"
        );
        assert!(printed(4).contains("The output of rust's failed steps:"));
        assert!(refused(5).contains(
            "ankh-morpork/watch (ankh-morpork/watch) has no clock.rs at the default branch's head"
        ));
        assert!(
            refused(6).contains("ankh-morpork/watch (ankh-morpork/watch) has no commit deadbeef")
        );
        assert!(refused(7).contains("there is no project lancre"));
        assert!(refused(8).contains("there is no issue ankh-morpork/watch#2"));
    }
}

/// A person's move through the daemon: its reply, and a second `temet-workd`
/// that keeps it through a restart.
mod moves {
    use super::*;
    use temet_work::socket::{Reply, answer};
    use temet_work_core::view::StageWord;

    pub(super) fn a_moves_reply_says_the_stage_and_names_the_pull_request_left_open() {
        let (mut host, starts) = host();
        host.advance(0).expect("sync");
        let issue = IssueId::new("ankh", "1");
        let ask = |host: &mut Host, by: Option<&str>, command: Command| match answer(
            host,
            1,
            &from(&starts, by, command),
            &Peer::Person,
        )
        .expect("answer")
        {
            Reply::Done { text } | Reply::Applied { text, .. } => text,
            Reply::Refused { why, .. } => panic!("refused: {why}"),
            other => panic!("not text: {other:?}"),
        };
        plan_one_check(&mut host, &starts);
        {
            use temet_work_core::Event;
            let mut parallel = host.world().clone();
            parallel.apply(&Event::ProjectFileRead {
                project: issue.project.clone(),
                commit: "cafe".into(),
                text: None,
                briefs: [(
                    temet_work_core::flow::FILE.into(),
                    r#"
[[stage]]
name = "plan"
[[stage]]
name = "implement"
checkout = "worktree"
[[stage]]
name = "inspect"
after = ["implement"]
reviewers = ["vimes"]
[[stage]]
name = "integration"
after = ["implement"]
run = "make test"
[[stage]]
name = "merge"
after = ["inspect", "integration"]
merge = "squash"
"#
                    .into(),
                )]
                .into(),
            });
            parallel.apply(&Event::PullRequestReady {
                issue: issue.clone(),
                pull: Some("57".into()),
                pulls: Default::default(),
                replies: vec![],
                tests: None,
            });
            let review = parallel.issues[&issue].active_review().unwrap();
            parallel.apply(&Event::SeatReviewRecorded {
                issue: issue.clone(),
                stage: "inspect".into(),
                generation: review.generation,
                round: review.round,
                seat: "vimes".into(),
                agent: None,
                verdict: temet_work_core::event::Verdict::Approve,
                failed: vec![],
                open: vec![],
                dispute: false,
                report: None,
            });
            let command = parallel.issues[&issue].pending_command().unwrap().clone();
            assert_eq!(command.stage, "integration");
            let mut alongside = Host::new(parallel, vec![]);
            let reply = ask(
                &mut alongside,
                None,
                Command::Move {
                    issue: issue.clone(),
                    stage: "inspect".into(),
                    guard: temet_work_core::version::Guard::FORCE,
                },
            );
            assert_eq!(reply, "ankh#1 is at inspect, round 2");
            let item = &alongside.world().issues[&issue];
            assert_eq!(item.pending_command(), Some(&command));
            assert_eq!(item.pulls[&issue.project], "57");
        }
        let ready = Command::Ready {
            issue: issue.clone(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: Vec::new(),
        };
        ask(&mut host, Some("author-1"), ready);
        let back = |stage: StageWord| Command::Move {
            guard: temet_work_core::version::Guard::FORCE,
            issue: issue.clone(),
            stage: stage.name().into(),
        };
        assert_eq!(
            ask(&mut host, None, back(StageWord::Ready)),
            "ankh#1 is at implement, round 2; the move dropped its pull request 57, which is left open on \
             the code host for you to close or reuse"
        );
        assert_eq!(
            host.world().agents[&AgentId::new("author-1")].state,
            temet_work_core::model::AgentState::Ended
        );
        assert!(host.world().agents.contains_key(&AgentId::new("author-2")));
        assert_eq!(
            ask(&mut host, None, back(StageWord::New)),
            "ankh#1 is at plan, round 2"
        );
        assert!(host.world().agents.contains_key(&AgentId::new("refiner-2")));
        let refused = answer(
            &mut host,
            1,
            &from(&starts, None, back(StageWord::Merging)),
            &Peer::Person,
        )
        .expect("answer");
        assert!(
            matches!(&refused, Reply::Refused { why, .. } if why.contains("no stage merging")),
            "{refused:?}"
        );
        let refused = answer(
            &mut host,
            1,
            &from(&starts, Some("refiner-2"), back(StageWord::New)),
            &Peer::Person,
        )
        .expect("answer");
        assert!(
            matches!(&refused, Reply::Refused { why, .. } if why.starts_with("move is a person's: refiner-2 is an agent")),
            "{refused:?}"
        );
        let review = |version| Command::Move {
            issue: issue.clone(),
            stage: "review".into(),
            guard: temet_work_core::version::Guard {
                expect: Some(temet_work_core::version::Version::Revision(version)),
                force: false,
            },
        };
        let version = host.world().updated.revision(&issue);
        let stale = answer(
            &mut host,
            1,
            &from(&starts, None, review(version + 1)),
            &Peer::Person,
        )
        .unwrap();
        assert!(matches!(stale, Reply::Refused { .. }));
        let reply = ask(&mut host, None, review(version));
        assert_eq!(
            reply,
            "ankh#1 is at review, round 2, waiting for a pull request"
        );
    }

    /// A `temet-workd` on the configuration in `dir` and the database `db`,
    /// answering on its own socket in `dir`, once that socket answers.
    #[cfg(feature = "store-postgres")]
    fn daemon(db: &crate::with_database::Database, dir: &std::path::Path) -> std::process::Child {
        let socket = dir.join("d.sock");
        let child = db
            .on(&mut std::process::Command::new(env!(
                "CARGO_BIN_EXE_temet-workd"
            )))
            .arg("--config")
            .arg(dir.join("config.toml"))
            .arg("--log")
            .arg(dir.join("events.jsonl"))
            .env("TEMET_WORK_SOCKET", &socket)
            .env("TEMET_WORK_SANDBOX", "1")
            .env("XDG_CONFIG_HOME", dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("the daemon runs");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::os::unix::net::UnixStream::connect(&socket).is_err() {
            assert!(
                std::time::Instant::now() < deadline,
                "the daemon did not answer"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        child
    }

    /// `temet-work ARGS` against the daemon in `dir`, as a person, with the
    /// person token that daemon made.
    fn cli(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
        let person = std::fs::read_to_string(dir.join("temet-work/person-token"))
            .expect("the daemon made its person token");
        std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
            .args(args)
            .env("TEMET_WORK_SOCKET", dir.join("d.sock"))
            .env_remove("TEMET_WORK_DAEMON")
            .env_remove("TEMET_WORK_AGENT")
            .env_remove(SECRET_VAR)
            .env(PERSON_VAR, person.trim())
            .output()
            .expect("runs")
    }

    #[cfg(all(
        feature = "store-jsonl",
        feature = "store-postgres",
        feature = "tracker-github"
    ))]
    #[test]
    fn a_move_through_a_second_daemon_outlasts_its_restart() {
        use temet_work_core::Event;
        use temet_work_core::ids::{GroupId, ProjectId};
        use temet_work_core::model::{Check, Plan};

        let db = crate::with_database::Database::new();
        let run = crate::socket_folder();
        let dir = run.path();
        let old = dir.join("old.jsonl");
        let (mut log, _) = jsonl::store::Log::open(&old).expect("a log");
        let reader = temet_work_core::ids::AgentId::new("carrot");
        let issue = IssueId::new("ankh", "2");
        let key = temet_work_core::records::text_key("Plan A");
        let note_id = |n| format!("0193a0c4-5b6e-7f00-8000-{n:012}");
        let synced = |key: &str, order| Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", key),
            title: format!("Mend clock {key}"),
            milestone: None,
            depends_on: vec![],
            order,
            from_outside: false,
            closed: false,
        };
        for event in [
            Event::LogStarted { id: "lamp".into() },
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "github".into(),
                name: "ankh-morpork/watch".into(),
                code_host: Some("github".into()),
                repo: Some("ankh-morpork/watch".into()),
            },
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: vec![],
                milestones: vec![],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            synced("1", 1),
            Event::PlanWritten {
                issue: IssueId::new("ankh", "1"),
                plan: Plan {
                    checks: vec![Check::new("it strikes on time", "listening at noon")],
                    ..Plan::default()
                },
            },
            synced("2", 2),
            Event::NoteWritten {
                note: temet_work_core::model::Note {
                    id: note_id(1),
                    issue: issue.clone(),
                    kind: temet_work_core::model::NoteKind::Result,
                    by: None,
                    stage: None,
                    round: None,
                    step: None,
                    session: None,
                    heads: Default::default(),
                    replaces: None,
                    at: 0,
                    at_ms: 1,
                    text: "Plan A".into(),
                },
            },
            Event::AgentStarted {
                agent: reader.clone(),
                issue: Some(issue.clone()),
                group: GroupId::new("watch"),
                role: temet_work_core::model::Role::Author,
                machine: temet_work_core::ids::MachineId::new("local"),
                folder: None,
                secret_digest: None,
                fresh: None,
                runtime: None,
                model: None,
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                session_id: None,
            },
            Event::PromptRecorded {
                agent: reader.clone(),
                issue: issue.clone(),
                receipt: Box::new(temet_work_core::prompt::Receipt {
                    round: 1,
                    heads: Default::default(),
                    delivered: true,
                    alternative: None,
                    parts: vec![temet_work_core::prompt::Reference {
                        key: key.clone(),
                        source: "issue notes".into(),
                        bytes: 6,
                        results: vec![temet_work_core::prompt::ResultRead {
                            note: note_id(1),
                            producer: None,
                            bytes: 0..6,
                        }],
                    }],
                }),
            },
            Event::AgentChanged {
                agent: reader,
                state: temet_work_core::model::AgentState::Ended,
                lost: false,
            },
        ] {
            log.append(1, &event).expect("logged");
        }
        drop(log);
        db.import(&old);
        std::fs::write(
            dir.join("config.toml"),
            crate::with_database::with_store(
                "[[project]]\nid = \"ankh\"\nrepo = \"github:ankh-morpork/watch\"\npath = \"/srv/ankh\"\n\
                 [[agent]]\nid = \"deep\"\nruntime = \"claude\"\nmodel = \"opus\"\neffort = \"high\"\n\
                 [[group]]\nid = \"watch\"\nname = \"Night watch\"\nprojects = [\"ankh\"]\n\
                 does = [\"refine\"]\nagent = \"deep\"\n",
            ),
        )
        .expect("a config");

        let mut first = daemon(&db, dir);
        let moved = cli(dir, &["move", "ankh#1", "new"]);
        for (n, text) in [(2, "Plan B"), (3, "Plan C")] {
            let file = dir.join("plan");
            std::fs::write(&file, text).unwrap();
            let reply = cli(
                dir,
                &[
                    "note",
                    "ankh#2",
                    "--kind",
                    "result",
                    "--id",
                    &note_id(n),
                    "--replaces",
                    &note_id(n - 1),
                    file.to_str().unwrap(),
                ],
            );
            assert!(reply.status.success(), "{reply:?}");
        }
        let refused = cli(dir, &["move", "ankh#1", "sideways"]);
        first.kill().expect("stopped");
        first.wait().expect("ended");
        assert!(moved.status.success(), "{moved:?}");
        assert_eq!(
            String::from_utf8_lossy(&moved.stdout).trim_end(),
            "ankh#1 is at plan, round 2, waiting to start"
        );
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr)
                .contains("no stage sideways for move on ankh#1; use plan, plan-review, implement"),
            "{refused:?}"
        );
        assert_eq!(db.events_of("StageMoved"), 1);
        {
            use store::Store;
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let pg = postgres::store::PgStore::open(db.url(), "vimes").unwrap();
                let mut batch = temet_work_core::Batch::default();
                batch.changes.put.insert(
                    temet_work_core::ObjectKey::Text(issue.project.clone(), key.clone()),
                    temet_work_core::Object::Text(temet_work_core::records::Text {
                        project: issue.project,
                        key,
                        version: 1,
                        at_ms: 0,
                        text: Some("Plan A".into()),
                    }),
                );
                pg.commit(vec![batch]).await.unwrap();
            });
        }
        std::fs::remove_file(dir.join("d.sock")).ok();
        let mut second = daemon(&db, dir);
        let original = cli(dir, &["notes", "ankh#2", "--step", "1", "--as-read"]);
        let current = cli(dir, &["notes", "ankh#2"]);
        second.kill().unwrap();
        second.wait().unwrap();
        assert!(original.status.success(), "{original:?}");
        assert_eq!(String::from_utf8_lossy(&original.stdout).trim(), "Plan A");
        let current = String::from_utf8_lossy(&current.stdout);
        assert!(
            current.contains("Plan C")
                && !current.contains("Plan A")
                && !current.contains("Plan B"),
            "{current}"
        );
        let world = db.world();
        let one = &world.issues[&IssueId::new("ankh", "1")];
        assert_eq!(
            StageWord::from(one.stage),
            StageWord::New,
            "{:?}",
            one.stage
        );
    }
}

/// The fake tracker, still in the test's reach once the host has it, which refuses
/// retitles with `refuse` and closes with `refuse_close` while they hold a reason,
/// and counts the closes it is sent.
#[derive(Clone, Default)]
struct Titled {
    fake: std::sync::Arc<std::sync::Mutex<FakeTracker>>,
    refuse: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    refuse_close: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    closes: std::sync::Arc<std::sync::Mutex<usize>>,
}

impl Titled {
    fn title(&self, key: &str) -> String {
        let fake = self.fake.lock().expect("fake");
        let found = fake.issues.iter().find(|(_, i)| i.key == key);
        found.map(|(_, i)| i.title.clone()).unwrap_or_default()
    }
}

impl tracker::BlockingTracker for Titled {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, tracker::TrackerError> {
        self.fake.lock().expect("fake").issues(project)
    }
    fn milestones(
        &mut self,
        project: &str,
    ) -> Result<Vec<tracker::TrackedMilestone>, tracker::TrackerError> {
        self.fake.lock().expect("fake").milestones(project)
    }
    fn address(&self, project: &str) -> Option<String> {
        self.fake.lock().expect("fake").address(project)
    }
    fn closed(&mut self, project: &str, key: &str) -> Result<bool, tracker::TrackerError> {
        self.fake.lock().expect("fake").closed(project, key)
    }
    fn comment(
        &mut self,
        project: &str,
        key: &str,
        text: &str,
    ) -> Result<(), tracker::TrackerError> {
        self.fake.lock().expect("fake").comment(project, key, text)
    }
    fn close(&mut self, project: &str, key: &str) -> Result<(), tracker::TrackerError> {
        *self.closes.lock().expect("closes") += 1;
        if let Some(why) = self.refuse_close.lock().expect("refuse_close").clone() {
            return Err(tracker::TrackerError::Other(why));
        }
        self.fake.lock().expect("fake").close(project, key)
    }
    fn reopen(&mut self, project: &str, key: &str) -> Result<(), tracker::TrackerError> {
        self.fake.lock().expect("fake").reopen(project, key)
    }
    fn retitle(
        &mut self,
        project: &str,
        key: &str,
        title: &str,
    ) -> Result<(), tracker::TrackerError> {
        if let Some(why) = self.refuse.lock().expect("refuse").clone() {
            return Err(tracker::TrackerError::Denied(why));
        }
        self.fake.lock().expect("fake").retitle(project, key, title)
    }
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, tracker::TrackerError> {
        self.fake
            .lock()
            .expect("fake")
            .create(project, title, body, milestone)
    }
}

/// A host whose tracker is a [`Titled`] fake listing ankh#1, synced once so a
/// refiner works on ankh#1; the log it keeps, and the fake.
fn titled() -> (Host, Starts, Titled) {
    let titled = Titled::default();
    titled.fake.lock().expect("fake").issues = vec![tracked("city/ankh", "1", 1)];
    let (mut host, starts) = host_with_tracker(
        world(),
        fake_runtimes(),
        CONFIG,
        None,
        Box::new(titled.clone()),
    );
    host.advance(0).expect("sync");
    assert_eq!(
        host.world().issues[&IssueId::new("ankh", "1")].stage,
        Stage::Refining
    );
    (host, starts, titled)
}

fn refine_ankh_1(title: Option<&str>, checks: &[(&str, &str)], send: bool) -> Command {
    Command::Refine {
        issue: IssueId::new("ankh", "1"),
        title: title.map(String::from),
        checks: (!checks.is_empty()).then(|| {
            checks
                .iter()
                .map(|(d, p)| temet_work_core::model::Check::new(*d, *p))
                .collect()
        }),
        send,
    }
}

fn a_persons_refine_writes_the_title_to_the_tracker_first_and_status_and_the_view_show_it() {
    use temet_work::socket::{Reply, answer};

    let (mut host, starts, titled) = titled();
    let ask = |host: &mut Host, by: Option<&str>, command| {
        answer(host, 1, &from(&starts, by, command), &Peer::Person).expect("answer")
    };
    let reply = ask(
        &mut host,
        None,
        refine_ankh_1(
            Some("Mend the clock by dusk"),
            &[("the clock strikes six at dusk", "listening at dusk")],
            false,
        ),
    );
    assert_eq!(
        reply,
        Reply::Done {
            text: "ankh#1: its title is now \"Mend the clock by dusk\" in its tracker; it has 1 \
                   person's check"
                .into()
        }
    );
    assert_eq!(
        titled.title("1"),
        "Mend the clock by dusk",
        "written to the tracker"
    );
    let Reply::Done { text } = ask(&mut host, None, Command::Status) else {
        panic!("status refused");
    };
    assert!(
        text.contains("\n  ankh#1  plan, round 1  Mend the clock by dusk\n"),
        "{text}"
    );
    let Reply::Done { text } = ask(
        &mut host,
        None,
        Command::Issue {
            json: false,
            issue: IssueId::new("ankh", "1"),
        },
    ) else {
        panic!("issue refused");
    };
    assert!(
        text.starts_with("ankh#1  Mend the clock by dusk\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "Person's checks:\n  - the clock strikes six at dusk (shown by: listening at dusk)\n"
        ),
        "{text}"
    );
    let Reply::View { view } = ask(&mut host, None, Command::View) else {
        panic!("view refused");
    };
    let json: serde_json::Value =
        serde_json::from_str(&serde_json::to_string_pretty(&view).expect("json")).expect("reads");
    assert_eq!(json["issues"][0]["title"], "Mend the clock by dusk");
    assert_eq!(
        json["issues"][0]["person_checks"],
        serde_json::json!([{
            "done_when": "the clock strikes six at dusk",
            "proven_by": "listening at dusk"
        }])
    );
    host.advance(120_000).expect("sync");
    assert_eq!(
        host.world().issues[&IssueId::new("ankh", "1")].title,
        "Mend the clock by dusk"
    );
    assert_eq!(replayed(&host).issues, host.world().issues);
}

fn a_tracker_that_refuses_the_title_refuses_the_refine_and_nothing_is_logged() {
    use temet_work::socket::{Reply, answer};

    let (mut host, starts, titled) = titled();
    *titled.refuse.lock().expect("refuse") = Some("HTTP 403: the guild says no".into());
    let logged = kept(&host).len();
    let request = from(
        &starts,
        None,
        refine_ankh_1(Some("Mend the clock by dusk"), &[("a check", "")], true),
    );
    let reply = answer(&mut host, 1, &request, &Peer::Person).expect("answer");
    let Reply::Refused { why, .. } = reply else {
        panic!("taken: {reply:?}");
    };
    assert!(
        why.contains("did not take the title") && why.contains("HTTP 403: the guild says no"),
        "{why}"
    );
    assert_eq!(kept(&host).len(), logged, "the log gets no new line");
    let i = &host.world().issues[&IssueId::new("ankh", "1")];
    assert_eq!(i.title, "Mend the clock");
    assert!(i.person_checks.is_empty());
    assert_eq!(titled.title("1"), "Mend the clock");
}

fn a_send_through_the_daemon_stops_the_refiner_and_starts_one_with_the_persons_checks() {
    use temet_work::socket::{Reply, answer};

    let (mut host, starts, _) = titled();
    let request = from(
        &starts,
        None,
        refine_ankh_1(None, &[("the clock strikes six at dusk", "")], true),
    );
    let reply = answer(&mut host, 1, &request, &Peer::Person).expect("answer");
    assert_eq!(
        reply,
        Reply::Done {
            text: "ankh#1: it has 1 person's check; it is refining, and a refiner starts with a \
                   new brief; refiner-1 is stopped"
                .into()
        }
    );
    let started = starts
        .lock()
        .expect("starts")
        .last()
        .cloned()
        .expect("a start");
    assert_eq!(
        started.labels.get("agent").map(String::as_str),
        Some("refiner-2")
    );
    let brief = format!("{:?}", started.program);
    assert!(
        brief.contains("The person's checks, each a point your plan must hold:")
            && brief.contains("the clock strikes six at dusk"),
        "{brief}"
    );
    let same = from(
        &starts,
        None,
        refine_ankh_1(Some("Mend the clock"), &[], false),
    );
    assert_eq!(
        answer(&mut host, 1, &same, &Peer::Person).expect("answer"),
        Reply::Done {
            text: "nothing changed on ankh#1".into()
        }
    );
}

/// A Claude agent starts with a fresh session id, logged with its start; the reading
/// of its session reaches the view; and no event the daemon logs holds any of it.
#[cfg(feature = "harness-claude")]
fn a_claude_agent_is_read_by_its_session_id_and_the_log_holds_no_reading() {
    let mut runtimes = harness::Harnesses::default();
    runtimes.add(Box::new(claude::harness::Claude));
    let mut trackers = tracker::Trackers::default();
    trackers.add(Box::new(FakeTracker {
        issues: vec![tracked("city/ankh", "1", 1)],
        ..FakeTracker::default()
    }));
    let fake = FakeRunner::default().prints(
        "agent-usage",
        "{\"context_tokens\":84000,\"context_window\":1000000,\"total_tokens\":1250000}\n",
    );
    let (starts, calls) = (fake.starts(), fake.calls());
    let mut runners = runner::Runners::default();
    runners.add(Box::new(fake));
    let mut host = Host::new(
        world(),
        vec![Box::new(trackers), Box::new(runners), Box::new(runtimes)],
    );
    for event in Config::parse(&on_claude())
        .expect("config")
        .events(host.world())
    {
        host.handle(0, event).expect("config event");
    }
    host.advance(0).expect("advance");
    let refiner = AgentId::new("refiner-1");
    let id = host.world().agents[&refiner]
        .session_id
        .clone()
        .expect("a session id");
    let argv = starts.lock().expect("starts")[0].program.argv.clone();
    assert!(
        argv.windows(2).any(|w| w == ["--session-id", id.as_str()]),
        "{argv:?}"
    );
    assert_eq!(
        replayed(&host).agents[&refiner].session_id.as_deref(),
        Some(id.as_str()),
        "the log gives the agent the same id after a restart"
    );
    host.advance(1).expect("advance");
    host.advance(2).expect("advance");
    let read: Vec<String> = calls
        .lock()
        .expect("calls")
        .iter()
        .filter_map(|c| match c {
            runner::fake::Call::Exec { program, .. } if program.argv[1] == "agent-usage" => {
                Some(program.argv.join(" "))
            }
            _ => None,
        })
        .filter(|argv| argv.contains(&id))
        .collect();
    assert_eq!(read.len(), 1, "read once: {read:?}");
    assert!(
        read[0].starts_with("temet-work agent-usage claude"),
        "{read:?}"
    );
    let view = temet_work_core::View::new(host.world(), host.problems());
    let shown = view.agents.iter().find(|a| a.id == refiner).expect("shown");
    assert_eq!(
        shown.context.map(|c| (c.tokens, c.window)),
        Some((84_000, Some(1_000_000)))
    );
    assert_eq!(shown.usage.map(|u| u.tokens), Some(1_250_000));
    for event in kept(&host).iter() {
        let line = serde_json::to_string(event).expect("json");
        assert!(
            !line.contains("context_tokens") && !line.contains("total_tokens"),
            "an event holds a reading: {line}"
        );
    }
}

const REFUSED_CLOSE: &str = "Validation Failed (HTTP 422)";

impl Titled {
    fn set_closed(&self, key: &str, closed: bool) {
        let mut fake = self.fake.lock().expect("fake");
        let found = fake.issues.iter_mut().find(|(_, i)| i.key == key);
        found.expect("issue").1.closed = closed;
    }

    fn is_closed(&self, key: &str) -> bool {
        let mut fake = self.fake.lock().expect("fake");
        tracker::BlockingTracker::closed(&mut *fake, "city/ankh", key).expect("known")
    }

    fn closes_sent(&self) -> usize {
        *self.closes.lock().expect("closes")
    }
}

/// Takes ankh#1 from refining through CI and review to its approval, which
/// merges it and closes it; `merged` runs just before the approval, as the
/// tracker's own close for a pull request that says `Closes #N`.
fn merge_ankh_1(host: &mut Host, starts: &Starts, merged: impl FnOnce()) {
    use temet_work::socket::{Reply, answer};
    use temet_work_core::Verdict;
    use temet_work_core::model::{Check, Plan};

    let issue = IssueId::new("ankh", "1");
    let run = |host: &mut Host, by: &str, command: Command| {
        let request = from(starts, Some(by), command);
        if let Reply::Refused { why, .. } =
            answer(host, 1, &request, &Peer::Person).expect("answer")
        {
            panic!("{by}: refused: {why}");
        }
    };
    let plan = Plan {
        repos: Vec::new(),
        settings: Default::default(),
        checks: vec![Check {
            done_when: "the clock strikes thirteen".into(),
            proven_by: "listening at midnight".into(),
            state: None,
        }],
        ..Default::default()
    };
    run(
        host,
        "refiner-1",
        Command::Plan {
            issue: issue.clone(),
            plan,
        },
    );
    run(
        host,
        "author-1",
        Command::Ready {
            issue: issue.clone(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: Vec::new(),
        },
    );
    host.advance(1).expect("CI read: the reviewer starts");
    merged();
    run(
        host,
        "reviewer-1",
        Command::Review {
            issue,
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
}

fn ankh_1_problems(host: &Host) -> Vec<String> {
    host.problems()
        .iter()
        .filter(|(d, p)| d.contains("ankh#1") || p.contains("ankh#1"))
        .map(|(d, p)| format!("{d}: {p}"))
        .collect()
}

fn a_close_refused_because_the_merge_closed_the_issue_is_done_and_lists_no_problem() {
    let (mut host, starts, titled) = titled();
    *titled.refuse_close.lock().expect("refuse_close") = Some(REFUSED_CLOSE.into());
    merge_ankh_1(&mut host, &starts, || titled.set_closed("1", true));
    host.advance(2).expect("after the merge and the close");
    let issue = IssueId::new("ankh", "1");
    assert_eq!(host.world().issues[&issue].stage, Stage::Done);
    assert!(titled.closes_sent() >= 1, "the close was sent and refused");
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    let text = temet_work_core::text::text(host.world(), host.problems());
    assert!(!text.contains("close ankh#1 in its tracker"), "{text}");
}

fn a_close_refused_while_the_issue_is_open_is_listed_once_and_clears_when_a_sync_closes_it() {
    let (mut host, starts, titled) = titled();
    *titled.refuse_close.lock().expect("refuse_close") = Some(REFUSED_CLOSE.into());
    merge_ankh_1(&mut host, &starts, || ());
    host.advance(2).expect("after the merge and the close");
    let issue = IssueId::new("ankh", "1");
    assert_eq!(host.world().issues[&issue].stage, Stage::Done);
    assert_eq!(
        host.problems()
            .get("close ankh#1 in its tracker")
            .map(String::as_str),
        Some(REFUSED_CLOSE),
        "{:?}",
        host.problems()
    );
    let text = temet_work_core::text::text(host.world(), host.problems());
    assert!(
        text.contains(&format!("close ankh#1 in its tracker: {REFUSED_CLOSE}")),
        "{text}"
    );
    host.advance(61_000).expect("sync");
    assert_eq!(ankh_1_problems(&host).len(), 1, "{:?}", host.problems());
    assert!(!titled.is_closed("1"));
    *titled.refuse_close.lock().expect("refuse_close") = None;
    host.advance(122_000).expect("sync");
    assert!(titled.is_closed("1"));
    assert!(host.problems().is_empty(), "{:?}", host.problems());
}

fn a_refused_close_clears_at_the_next_sync_when_the_tracker_closed_the_issue_meanwhile() {
    let (mut host, starts, titled) = titled();
    *titled.refuse_close.lock().expect("refuse_close") = Some(REFUSED_CLOSE.into());
    merge_ankh_1(&mut host, &starts, || ());
    host.advance(2).expect("after the merge and the close");
    assert_eq!(ankh_1_problems(&host).len(), 1, "{:?}", host.problems());
    titled.set_closed("1", true);
    host.advance(61_000).expect("sync");
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    let sent = titled.closes_sent();
    host.advance(122_000).expect("sync");
    assert_eq!(
        titled.closes_sent(),
        sent,
        "a close that worked is forgotten"
    );
}

/// A named merge started by a person, in a file of its own.
#[path = "daemon/merges.rs"]
mod merges;

/// The daemon over TCP, in a file of its own.
#[path = "daemon/tcp.rs"]
mod tcp;

#[cfg(feature = "mirror")]
#[path = "daemon/plugin.rs"]
mod plugin;

/// The analyst kept from the holdout through the command line, in a file of its own.
#[path = "daemon/analyst.rs"]
mod analyst;

/// An agent whose turn ends on a usage limit is continued after a wait that
/// grows, in a file of its own.
#[path = "daemon/limits.rs"]
mod limits;

/// Agents under accounts kept in separate config folders, in a file of its
/// own.
#[cfg(all(feature = "harness-claude", feature = "harness-codex"))]
#[path = "daemon/accounts.rs"]
mod accounts;
#[cfg(feature = "harness-claude")]
#[path = "daemon/corpus.rs"]
mod corpus;

/// Warm sessions on Claude Code, in a file of their own.
#[cfg(feature = "harness-claude")]
#[path = "daemon/warm.rs"]
mod warm;

/// Antigravity CLI agents told apart by their launches, in a file of its own.
#[cfg(feature = "harness-agy")]
#[path = "daemon/agy.rs"]
mod agy_launches;

/// Agents on the fake runner and on tmux at once, in a file of its own.
#[cfg(feature = "runner-tmux")]
#[path = "daemon/runners.rs"]
mod runners;

/// A database of a test's own for each second daemon a test starts.
#[cfg(feature = "store-postgres")]
mod with_database;

mod setup {
    //! What a step and a loop agent keep of the setup they started with: the base
    //! commit, the issue's text at the last sync, the brief, and what the client sent.
    use super::*;
    use temet_work::socket::{self, Reply};
    use temet_work_core::event::Event;
    use temet_work_core::ids::MachineId;
    use temet_work_core::model::StepKind;
    use temet_work_core::records::text_key;

    /// The default branch's head as the code host read it.
    const READ_HEAD: &str = "a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0";
    /// The head the author's folder was prepared at, which the code host has
    /// not read yet.
    const FOLDER_HEAD: &str = "b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1b1";
    const BODY: &str = "The clock in the square is slow.\n\nDone is a clock that strikes on time.";

    fn tracker() -> FakeTracker {
        let (name, mut issue) = tracked("city/ankh", "1", 1);
        issue.body = BODY.into();
        FakeTracker {
            issues: vec![(name, issue)],
            ..FakeTracker::default()
        }
    }

    fn read_head(host: &mut Host) {
        host.handle(
            0,
            Event::ProjectFileRead {
                project: temet_work_core::ids::ProjectId::new("ankh"),
                commit: READ_HEAD.into(),
                text: None,
                briefs: Default::default(),
            },
        )
        .expect("the project file");
    }

    fn start_step() -> Command {
        Command::StartStep {
            issue: IssueId::new("ankh", "1"),
            stage: "plan".into(),
            seat: None,
            kind: StepKind::Session,
            machine: MachineId::new("morpork"),
            body: Default::default(),
            again: true,
            expect: Some(1),
            brief: Some("Walk the beat".into()),
            runtime: Some("claude".into()),
            model: Some("opus".into()),
            effort: Some("high".into()),
            session: Some("vimes-1".into()),
            agent: None,
            base: None,
        }
    }

    pub(super) fn an_authors_start_keeps_the_head_its_folder_was_prepared_at() {
        let (mut host, starts) = host_running(
            world(),
            fake_runtimes(),
            CONFIG,
            None,
            Box::new(tracker()),
            runner::Runners::default(),
            FakeRunner::default().prints("-c", &format!("done {FOLDER_HEAD}\n")),
        );
        read_head(&mut host);
        host.advance(0).expect("sync");
        plan_one_check(&mut host, &starts);
        let author = &host.world().agents[&AgentId::new("author-1")];
        assert_eq!(author.base.as_deref(), Some(FOLDER_HEAD));
        assert_eq!(author.issue_text, Some(text_key(BODY)));
        assert_eq!(author.effort.as_deref(), Some("high"));
        let task = starts
            .lock()
            .expect("starts")
            .iter()
            .find_map(|s| {
                s.labels
                    .get("agent")
                    .filter(|a| *a == "author-1")
                    .map(|_| ())
            })
            .is_some();
        assert!(task, "the author started");
        assert!(author.brief.is_some());
        assert!(
            issue_view(&mut host).contains(&format!("from {FOLDER_HEAD}")),
            "{}",
            issue_view(&mut host)
        );
    }

    fn started(host: &mut Host) -> Reply {
        let request = Request::new(None, start_step());
        socket::answer(host, 1, &request, &Peer::Person).expect("answer")
    }

    pub(super) fn a_step_start_keeps_the_default_branch_head_and_the_synced_text() {
        let (mut host, _) = host_tracking(world(), fake_runtimes(), CONFIG, None, tracker());
        read_head(&mut host);
        host.advance(0).expect("sync");
        let Reply::Steps { steps } = started(&mut host) else {
            panic!("not steps")
        };
        let step = &steps[0];
        assert_eq!(step.base.as_deref(), Some(READ_HEAD));
        assert_eq!(step.issue_text, Some(text_key(BODY)));
        assert_eq!(step.brief, Some(text_key("Walk the beat")));
    }

    pub(super) fn the_steps_reply_and_the_issue_command_show_a_steps_setup() {
        let (mut host, _) = host_tracking(world(), fake_runtimes(), CONFIG, None, tracker());
        read_head(&mut host);
        host.advance(0).expect("sync");
        let reply = started(&mut host);
        let json = serde_json::to_value(&reply).expect("JSON");
        let step = &json["steps"][0];
        for (field, want) in [
            ("brief", text_key("Walk the beat")),
            ("runtime", "claude".into()),
            ("model", "opus".into()),
            ("effort", "high".into()),
            ("session", "vimes-1".into()),
            ("base", READ_HEAD.into()),
            ("issue_text", text_key(BODY)),
        ] {
            assert_eq!(step[field], want, "{field} in {json}");
        }
        let shown = issue_view(&mut host);
        for line in [
            "\nSteps:\n",
            "2 plan on morpork: runs",
            "runs claude opus high; session vimes-1; base ",
            &format!("base {READ_HEAD}"),
            &format!("brief {}", text_key("Walk the beat")),
            &format!("issue text {}", text_key(BODY)),
        ] {
            assert!(shown.contains(line), "missing {line:?} in:\n{shown}");
        }
    }
}

/// The check that opens one event log twice runs while no other check starts a program.
#[test]
fn the_daemon_starts_agents_from_what_it_synced_and_keeps_their_setup() {
    #[cfg(feature = "store-jsonl")]
    checks![
        a_start_over_an_older_log_names_a_persons_project_model_as_replaced_and_runs_the_agents
    ];
    lanes![
        [
            routing::an_agent_reaches_its_daemon_from_another_folder,
            a_synced_issue_gets_a_refiner_in_a_labelled_terminal,
            #[cfg(feature = "harness-codex")]
            a_reviewer_whose_agent_runs_codex_starts_the_codex_program,
        ],
        [
            #[cfg(feature = "harness-bridge")]
            an_issues_author_runs_through_the_example_runtime,
            setup::an_authors_start_keeps_the_head_its_folder_was_prepared_at,
            setup::a_step_start_keeps_the_default_branch_head_and_the_synced_text,
            setup::the_steps_reply_and_the_issue_command_show_a_steps_setup,
        ],
        [
            #[cfg(feature = "tracker-bridge")]
            an_issue_syncs_and_closes_through_the_example_tracker,
            #[cfg(feature = "harness-claude")]
            a_claude_agent_is_read_by_its_session_id_and_the_log_holds_no_reading,
            a_folder_on_another_machine_needs_daemon_host_before_an_agent_starts_there,
        ],
        [
            #[cfg(all(feature = "harness-codex", feature = "harness-claude"))]
            each_plan_reviewer_starts_its_own_program_and_model_once_each_round,
            #[cfg(all(feature = "harness-claude", feature = "harness-codex"))]
            a_refiners_plan_naming_runtime_is_refused_and_the_author_runs_claude_in_plan_mode,
        ],
    ];
}

#[test]
fn agents_start_on_their_runner_and_account_and_wait_out_a_usage_limit() {
    lanes![
        [
            limits::a_limited_agent_is_continued_after_15_30_and_60_minutes_then_every_2_hours,
            limits::a_limit_pauses_other_starts_until_the_single_recovery_turn_succeeds,
        ],
        [
            limits::a_daemon_started_again_keeps_the_wait,
            limits::a_new_recovery_session_that_finishes_before_the_first_poll_reopens_the_account,
        ],
        [
            #[cfg(all(feature = "harness-claude", feature = "harness-codex"))]
            accounts::a_claude_agent_starts_under_the_first_listed_account,
            #[cfg(all(feature = "harness-claude", feature = "harness-codex"))]
            accounts::a_codex_agent_starts_under_its_runtimes_own_list_and_is_trusted_in_that_folder,
            #[cfg(all(feature = "harness-claude", feature = "harness-codex"))]
            accounts::with_no_account_set_agents_start_on_the_daemons_own_sign_in,
            #[cfg(feature = "harness-agy")]
            agy_launches::each_agy_agent_of_a_folder_is_read_by_its_own_launch,
        ],
        [
            #[cfg(feature = "harness-claude")]
            corpus::an_agents_manifest_lists_the_files_its_fixture_holds,
            #[cfg(feature = "runner-tmux")]
            runners::a_runner_set_to_tmux_globally_starts_every_agent_in_tmux,
            #[cfg(feature = "runner-tmux")]
            runners::a_runner_set_to_tmux_for_the_project_starts_its_agents_in_tmux,
            #[cfg(feature = "runner-tmux")]
            runners::with_no_runner_set_every_agent_starts_on_the_builds_default,
            #[cfg(feature = "runner-tmux")]
            runners::a_person_setting_runner_tmux_for_one_issue_starts_only_its_agents_in_tmux,
            #[cfg(feature = "runner-tmux")]
            runners::two_issues_run_at_once_one_on_herdr_and_one_on_tmux,
            #[cfg(feature = "runner-tmux")]
            runners::an_unreadable_tmux_screen_shows_unknown_in_status,
        ],
    ];
}

#[test]
fn a_persons_commands_reach_the_daemon_and_change_its_issues() {
    lanes![
        [
            a_persons_assign_and_unassign_reach_the_daemon_and_exit_0_and_an_agents_are_refused_with_1,
            commands_reach_the_daemon_over_its_socket,
            settings_commands::two_socket_clients_cannot_both_set_the_record_they_read,
        ],
        [
            settings_commands::a_refused_setting_exits_1_and_a_done_one_exits_0,
            settings_commands::set_settings_and_unset_go_through_the_daemon_and_are_events_with_who_made_them,
            settings_commands::a_refiners_plan_model_leaves_the_persons_reviewer_model,
            settings_commands::a_value_of_the_wrong_kind_an_unknown_key_or_an_adapter_the_build_lacks_is_refused_with_why,
        ],
        [
            a_persons_hold_starts_nothing_through_rounds_and_a_restart_until_a_resume,
            a_persons_stop_starts_no_agent_on_its_issue_through_rounds_and_a_restart_until_a_start,
            #[cfg(feature = "store")]
            a_saved_list_is_changed_once_on_its_owner_and_requires_a_store,
        ],
        [
            investigations::a_refiner_files_pieces_in_its_project_and_records_them_on_the_parent,
            investigations::a_persons_depend_links_the_issue_in_its_tracker_and_the_world_has_it_at_once,
            investigations::an_issue_the_investigator_files_gets_a_refiner_at_once_and_the_next_sync_adds_nothing,
            merges::a_persons_wait_holds_the_merge_until_its_named_start,
        ],
    ];
}

#[test]
fn issues_move_through_plan_review_choices_and_refines() {
    lanes![
        [
            staged_plan_uses_the_workflow_version_and_starts_the_saved_stage,
            the_issue_command_shows_the_text_the_last_sync_read_above_the_plan,
        ],
        [
            #[cfg(feature = "store")]
            staged_plan_settles_roles_before_committing_the_plan,
            the_issue_command_before_the_first_sync_says_the_text_was_not_read,
            a_tracker_that_refuses_the_title_refuses_the_refine_and_nothing_is_logged,
        ],
        [
            an_overturn_and_a_keep_go_through_the_daemon_and_reach_the_next_brief,
            an_authors_choice_is_listed_by_status_and_the_view_and_kept_in_the_log,
            a_person_overturns_an_agents_recorded_choice_through_the_daemon,
        ],
        [
            a_persons_refine_writes_the_title_to_the_tracker_first_and_status_and_the_view_show_it,
            a_send_through_the_daemon_stops_the_refiner_and_starts_one_with_the_persons_checks,
            moves::a_moves_reply_says_the_stage_and_names_the_pull_request_left_open,
        ],
    ];
}

#[test]
fn merges_close_issues_and_a_refused_close_clears() {
    lanes![
        [
            two_repositories::both_merge_in_order_after_uis_main_pipeline_and_the_issue_is_closed,
            two_repositories::ci_failing_on_the_second_repository_sends_the_author_back_naming_it,
        ],
        [two_repositories::a_named_merge_checks_and_merges_each_repository_or_goes_back],
        [
            a_close_refused_because_the_merge_closed_the_issue_is_done_and_lists_no_problem,
            a_close_refused_while_the_issue_is_open_is_listed_once_and_clears_when_a_sync_closes_it,
            a_refused_close_clears_at_the_next_sync_when_the_tracker_closed_the_issue_meanwhile,
        ],
        [
            finding::an_approved_finding_is_posted_once_and_closes_the_issue_after_a_refused_close,
            finding::a_waiting_finding_closes_once_when_a_person_starts_its_merge,
        ],
    ];
}

#[path = "daemon/finding.rs"]
mod finding;

#[test]
fn requests_reach_the_daemon_through_the_socket_ssh_and_the_relay() {
    lanes![
        [a_summary_of_twenty_projects_of_fifty_issues_is_a_tenth_of_the_whole_view],
        [
            the_same_request_gets_equal_replies_through_the_socket_and_through_ssh,
            a_person_at_a_different_build_reads_one_line_and_exit_code_1,
        ],
        [
            an_agent_commands_arrive_over_ssh_as_its_own,
            the_relay_compares_the_client_with_the_daemons_build_not_its_own,
            relay_with_no_daemon_exits_non_zero_saying_so,
        ],
        [
            status_json_prints_the_view,
            status_to_a_gone_reader_is_a_quiet_success,
            #[cfg(target_os = "linux")]
            status_to_a_full_device_is_reported_and_exits_2,
            json_on_a_command_other_than_status_is_refused_with_the_usage,
            #[cfg(feature = "harness-claude")]
            has_session_refuses_a_session_that_is_too_large_or_gone,
        ],
    ];
}

#[test]
fn agents_and_persons_are_told_apart_on_every_transport() {
    lanes![
        [senders::a_person_command_from_an_agent_with_its_variables_unset_is_refused_and_a_persons_is_done],
        [senders::an_agent_without_its_variables_is_refused_a_persons_commands_on_every_transport],
        [
            senders::a_request_naming_an_agent_needs_that_agents_own_secret_through_the_command_line,
            senders::an_agent_acts_through_mcp_with_its_secret_and_is_refused_without_it,
        ],
        [
            senders::a_person_command_through_the_relay_needs_the_person_token_and_reads_pass,
            #[cfg(feature = "store-jsonl")]
            senders::every_agent_gets_a_secret_of_its_own_and_none_is_logged_or_shown,
            #[cfg(feature = "store-jsonl")]
            senders::after_a_restart_running_agents_keep_their_secrets_and_older_ones_their_ids,
        ],
    ];
}

#[test]
fn the_daemon_answers_over_tcp_only_a_right_token_at_its_build() {
    lanes![
        [tcp::the_same_request_gets_equal_replies_through_the_socket_and_through_tcp],
        [
            tcp::tls_checks_the_fingerprint_and_reloads_the_certificate,
            tcp::a_right_token_at_another_build_gets_the_relays_refusal_and_nothing_reaches_the_loop,
        ],
        [
            tcp::the_command_line_runs_status_over_tcp_with_the_token_from_its_file_or_its_variable,
            tcp::a_tcp_request_is_a_persons_only_with_the_person_token,
        ],
        [
            tcp::temet_work_token_makes_a_file_only_its_user_reads_refuses_a_second_and_new_replaces_it,
            tcp::listening_is_refused_in_one_line_naming_a_missing_token_file_an_open_one_or_a_taken_address,
            tcp::a_connection_without_the_right_token_first_is_closed_with_nothing_sent_or_delivered,
            tcp::a_connection_that_sends_no_first_line_in_time_is_closed_with_nothing_sent,
        ],
    ];
}

mod machine_commands {
    //! A person's `group set` and its like change what the daemon works and rewrite its
    //! machine file, which may be gone.
    use super::*;
    use temet_work::daemon::Daemon;
    use temet_work_core::Event;
    use temet_work_core::machine::MachineChange;

    /// ankh and clacks, each with one fake tracker issue, in the group `group-1`
    /// that refines one issue at a time. clacks' issue is the older, so it is taken first.
    const TWO: &str = r#"# The night watch.
[[project]]
id = "ankh"
repo = "fake:city/ankh"
path = "/srv/ankh"

[[project]]
id = "clacks"
repo = "fake:city/clacks"
path = "/srv/clacks"

[[agent]]
id = "clerk"
runtime = "fake"
model = "hex"
effort = "high"

[[group]]
id = "group-1"
projects = ["ankh", "clacks"]  # what the group takes
does = ["refine"]
agent = "clerk"
"#;

    /// A daemon on [`TWO`] in a folder of its own, with both issues synced and nothing
    /// started, since a person held it.
    fn held(name: &str) -> (Daemon, std::path::PathBuf, short_dir::ShortDir) {
        let dir = short_dir::ShortDir::new();
        let file = dir.path().join(format!("{name}.toml"));
        std::fs::write(&file, TWO).expect("a machine file");
        let (mut host, _) = host_from(
            world(),
            fake_runtimes(),
            TWO,
            None,
            vec![tracked("city/clacks", "1", 1), tracked("city/ankh", "1", 2)],
        );
        host.handle(0, Event::Held).expect("held");
        host.advance(0).expect("both issues synced");
        assert_eq!(starts_of(&host), (0, 0), "held: nothing started");
        let mut daemon = Daemon::new(host, temet_work::Keep::nothing(), || 0);
        daemon.config_applied(file.clone(), TWO.into());
        (daemon, file, dir)
    }

    /// How many agents the log shows started on clacks' and on ankh's issues.
    fn starts_of(host: &Host) -> (usize, usize) {
        let of = |project: &str| {
            kept(host)
                .iter()
                .filter(|e| matches!(e, Event::AgentStarted { issue: Some(i), .. } if i.project.0 == project))
                .count()
        };
        (of("clacks"), of("ankh"))
    }

    fn set(words: &[&str]) -> MachineChange {
        let words: Vec<String> = words.iter().map(|w| (*w).to_string()).collect();
        MachineChange::parse("group", "set", "group-1", &words).expect("parses")
    }

    fn a_group_set_takes_a_project_out_of_a_group_and_rewrites_the_file() {
        let (mut daemon, file, _dir) = held("set");
        let said = daemon
            .manage(1, &set(&["projects=ankh"]))
            .expect("taken")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(said.contains("changed group group-1"), "{said}");
        let text = std::fs::read_to_string(&file).expect("the file");
        assert!(
            text.starts_with("# The night watch.")
                && text.contains("projects = [\"ankh\"]  # what the group takes"),
            "{text}"
        );
        let host = daemon.host();
        assert!(
            kept(host).iter().any(|e| matches!(e,
                Event::GroupCreated { group, projects, .. }
                    if group.0 == "group-1"
                        && projects.iter().map(|p| p.0.as_str()).collect::<Vec<_>>() == ["ankh"])),
            "the group is made again without clacks"
        );
        host.handle(2, Event::Resumed).expect("resumed");
        host.advance(3).expect("a round");
        assert_eq!(
            starts_of(host),
            (0, 1),
            "an agent works ankh's issue, none clacks'"
        );
    }

    fn a_daemon_whose_file_is_deleted_keeps_running_and_the_next_command_writes_it() {
        let (mut daemon, file, _dir) = held("deleted");
        std::fs::remove_file(&file).expect("deleted");
        let host = daemon.host();
        let status = temet_work_core::text::text(host.world(), host.problems());
        assert!(
            status.contains("ankh#1") && status.contains("clacks#1"),
            "{status}"
        );
        let said = daemon
            .manage(1, &set(&["name=Night shift"]))
            .expect("taken")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(said.contains(&file.display().to_string()), "{said}");
        let text = std::fs::read_to_string(&file).expect("written again");
        assert!(
            text.starts_with("# The night watch.")
                && text.contains("name = \"Night shift\"")
                && text.contains("# what the group takes"),
            "{text}"
        );
        assert!(daemon.host().problems().get("config").is_none());
    }

    fn temet_work_add_sends_add_project_to_a_daemon_that_answers() {
        use temet_work::socket;
        let sockets = socket_folder();
        let path = sockets.path().join("add.sock");
        let requests = socket::listen(&path, &person_file(&path)).expect("listen");
        let home = sockets.path().join("home");
        let client = {
            let (path, home) = (path.clone(), home.clone());
            std::thread::spawn(move || {
                std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
                    .args(["add", "github:ankh-morpork/watch", "--authors", "2"])
                    .stdin(std::process::Stdio::null())
                    .env("TEMET_WORK_SOCKET", &path)
                    .env("XDG_CONFIG_HOME", &home)
                    .env("HOME", &home)
                    .env_remove("TEMET_WORK_DAEMON")
                    .env_remove("TEMET_WORK_AGENT")
                    .env_remove(SECRET_VAR)
                    .output()
                    .expect("runs")
            })
        };
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the request");
        assert!(
            matches!(&pending.request.command, Command::AddProject { answers, print: false }
                if answers.source == "github:ankh-morpork/watch"
                    && answers.authors.as_deref() == Some("2")),
            "{:?}",
            pending.request.command
        );
        pending.answer(temet_work::socket::Reply::Done {
            text: "added watch".into(),
        });
        let out = client.join().expect("client");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "added watch\n",
            "{out:?}"
        );
        assert!(!home.exists(), "no machine file was written here");
    }

    #[test]
    fn a_person_changes_the_machine_with_commands_and_the_file_follows() {
        checks![
            a_group_set_takes_a_project_out_of_a_group_and_rewrites_the_file,
            a_daemon_whose_file_is_deleted_keeps_running_and_the_next_command_writes_it,
            temet_work_add_sends_add_project_to_a_daemon_that_answers,
        ];
    }
}

#[path = "daemon/review_facts.rs"]
mod review_facts;

#[cfg(feature = "store")]
#[path = "daemon/schedules.rs"]
mod schedules;
#[path = "daemon/work_health.rs"]
mod work_health;

#[cfg(feature = "store")]
fn a_saved_list_is_changed_once_on_its_owner_and_requires_a_store() {
    use temet_work::daemon::{Daemon, Input};
    use temet_work::socket::{Local, Transport, listen_on};
    use temet_work_core::ids::ProjectId;
    use temet_work_core::records::{Order, Position};
    use temet_work_core::version::Version;
    use temet_work_core::{Event, Reply};
    let project = ProjectId::new("watch");
    let (initial, world) = store::tests::made(vec![vec![Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: "city/watch".into(),
        code_host: Some("other".into()),
        repo: Some("city/code".into()),
    }]]);
    let fake = store::Fake::default();
    let keep = temet_work::Keep::store(std::sync::Arc::new(fake.clone()));
    store::block_on(keep.commit(initial)).unwrap();
    let intent = Command::Order {
        project: project.clone(),
        edit: Order {
            milestone: 2,
            issue: Some(12),
            position: Position::Before(9),
            members: vec![9, 12],
        },
        expect: Some(0),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_time()
        .build()
        .unwrap();
    let dir = socket_folder();
    let start = |name: &str, keep, times| {
        let path = dir.path().join(name);
        let pending = listen_on(
            temet_work::socket::bind(&path).unwrap(),
            &person_file(&path),
        );
        let daemon = Daemon::new(Host::new(world.clone(), vec![]), keep, || 42);
        let inbox = daemon.inbox();
        runtime.spawn(daemon.run());
        let relay = std::thread::spawn(move || {
            for _ in 0..times {
                let p = pending
                    .recv_timeout(std::time::Duration::from_secs(3))
                    .unwrap();
                assert!(matches!(p.peer, Peer::Person));
                inbox.blocking_send(Input::Request(Box::new(p))).unwrap();
            }
        });
        (path, relay)
    };
    let (path, relay) = start("owner.sock", keep, 4);
    let first = Local { path: path.clone() };
    let second = Local { path };
    let send = |client: &Local, command| {
        let mut req = Request::new(None, command);
        req.person = Some(PERSON.into());
        client.send(&req).unwrap()
    };
    for client in [&first, &second] {
        let reply = send(
            client,
            Command::Version {
                target: intent.version_target().unwrap(),
            },
        );
        assert_eq!(
            reply,
            Reply::Version {
                version: Version::Order {
                    revision: 0,
                    repo: "fake:city/watch".into()
                }
            }
        );
    }
    let won = send(&first, intent.clone());
    assert!(
        matches!(&won,Reply::Records{records,..} if records[0].version==1 && records[0].body==Some(serde_json::json!([12,9]))),
        "{won:?}"
    );
    let stale = send(&second, intent.clone());
    assert!(matches!(stale,Reply::Refused{conflict:Some(c),..} if c.current==Version::Revision(1)));
    relay.join().unwrap();
    let events = fake.events();
    let committed: Vec<_> = events
        .iter()
        .filter(|(_, e)| matches!(e, Event::RecordSet { .. }))
        .collect();
    assert_eq!(committed.len(), 1);
    assert!(
        !events
            .iter()
            .any(|(_, e)| matches!(e, Event::WriteAsked { .. }))
    );
    let (at, event) = committed[0];
    let mut follower = Host::new(world.clone(), vec![]);
    follower.follow(*at, event).unwrap();
    assert_eq!(
        follower.world().order_bodies[&(project, "issues/2".into())],
        (1, serde_json::json!([12, 9]))
    );
    let (path, relay) = start("volatile.sock", temet_work::Keep::nothing(), 1);
    let reply = send(&Local { path }, intent);
    assert!(matches!(reply,Reply::Refused{why,..} if why.contains("no store")));
    relay.join().unwrap();
}

#[test]
fn tidy_waits_for_every_selected_machine_and_records_only_applied_results() {
    use temet_work::socket::{Answered, Reply, answer, answer_or_defer};
    use temet_work_core::{
        Effect, Event,
        host::Performed,
        ids::{FolderId, MachineId, ProjectId},
        model::FolderKind,
        tidy::{self, Branch, Proof, Source, proof},
    };
    let parse = |args: &str| {
        temet_work::cli::request(
            &args
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
            None,
            |_| unreachable!(),
        )
    };
    for bad in [
        "tidy --all",
        "tidy ankh lancre",
        "tidy --dry-run --dry-run",
        "tidy -x",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
    let mut w = world();
    let project = ProjectId::new("ankh");
    let id = IssueId::new("ankh", "12");
    let src = Source {
        project: project.clone(),
        host: "fake".into(),
        repo: "ankh-morpork/watch".into(),
        number: "57".into(),
        branch: "issue-12".into(),
        head: "a".repeat(40),
    };
    for (name, repo) in [("ankh", src.repo.as_str()), ("guild", "ankh-morpork/guild")] {
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new(name),
            tracker: "fake".into(),
            name: repo.into(),
            repo: None,
            code_host: None,
        });
    }
    let reopen = Event::IssueSynced {
        issue: id.clone(),
        title: "Light the lamps".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
        labels: None,
    };
    w.apply(&reopen);
    for (machine, name) in [("ankh", "ankh"), ("lancre", "ankh"), ("sto-lat", "guild")] {
        for n in 1..=2 {
            w.apply(&Event::FolderAdded {
                folder: FolderId::new(format!("{machine}-{n}")),
                project: ProjectId::new(name),
                machine: MachineId::new(machine),
                path: format!("/srv/{name}/{n}"),
                kind: FolderKind::Worktree {
                    checkout: format!("/checkout/{name}"),
                },
            });
        }
        if name == "ankh" {
            w.apply(&proof(
                &id,
                Proof::Created {
                    project: project.clone(),
                    branch: Box::new(Branch {
                        issue: id.clone(),
                        project: project.clone(),
                        host: src.host.clone(),
                        repo: src.repo.clone(),
                        machine: MachineId::new(machine),
                        run: 1,
                        checkout: "/checkout/ankh".into(),
                        path: "/checkout/ankh/issue-12".into(),
                        origin: "c".repeat(40),
                        name: src.branch.clone(),
                        source: None,
                        local_done: false,
                        remote_done: false,
                    }),
                },
            ));
        }
    }
    let i = w.issues.get_mut(&id).unwrap();
    i.stage = Stage::Merging;
    i.pulls.insert(project.clone(), src.number.clone());
    w.apply(&proof(&id, Proof::Merged(src.clone())));
    w.apply(&Event::Merged {
        issue: id.clone(),
        repo: Some(project.clone()),
        snapshot: None,
        commit: Some("b".repeat(40)),
    });
    w.issues.get_mut(&id).unwrap().closed_by_loop = false;
    let fixture = |case: &str| {
        let counts = std::sync::Arc::new(std::sync::Mutex::new(runner::fake::Cleanup::default()));
        let fake = fake_runner().with_cleanup(counts.clone()).offline("ankh");
        let mut service = FakeCodeHost::default();
        service.pulls.push((
            src.repo.clone(),
            Pull {
                title: None,
                base: None,
                number: src.number.clone(),
                state: PullState::Merged,
                checks: None,
                conflicting: false,
                draft: false,
                from_fork: false,
                branch: src.branch.clone(),
                head: src.head.clone(),
                runs: None,
            },
        ));
        if matches!(case, "source" | "destination") {
            let mut other = service.pulls[0].1.clone();
            other.number = "58".into();
            other.state = PullState::Open;
            if case == "destination" {
                other.base = Some(src.branch.clone());
                other.branch = "lanterns".into();
            }
            service.pulls.push((src.repo.clone(), other));
        }
        service
            .tidy
            .refs
            .lock()
            .unwrap()
            .insert(src.branch.clone(), src.head.clone());
        let audit = service.tidy.clone();
        let mut hosts = codehost::CodeHosts::default();
        hosts.add(Box::new(service));
        let mut runners = runner::Runners::default();
        runners.add(Box::new(fake.clone()));
        let mut host = Host::new(w.clone(), vec![Box::new(runners), Box::new(hosts)]);
        host.advance(0).unwrap();
        (host, fake, audit, counts)
    };
    let (mut host, fake, audit, counts) = fixture("apply");
    let all = parse("tidy --dry-run").unwrap();
    let one = parse("tidy ankh --dry-run").unwrap();
    assert!(matches!(&one.command,Command::Tidy{project:Some(p),dry_run:true} if p==&project));
    assert!(matches!(
        answer(&mut host, 1, &one, &Peer::Unproven { why: None }).unwrap(),
        Reply::Refused { .. }
    ));
    assert!(matches!(
        answer(&mut host, 1, &parse("tidy bogus").unwrap(), &Peer::Person).unwrap(),
        Reply::Refused { .. }
    ));
    assert!(
        host.world()
            .events(Some(&AgentId::new("vimes")), &one.command)
            .is_err()
    );
    assert_eq!(*audit.batches.lock().unwrap(), 0);
    let calls = || {
        fake.calls()
            .lock()
            .unwrap()
            .iter()
            .filter(|call| {
                matches!(call, runner::fake::Call::Exec { program, .. }
                if program.argv.get(3).is_some_and(|arg|arg=="tidy"))
            })
            .count()
    };
    assert_eq!(calls(), 0);
    let Reply::Done { text } = answer(&mut host, 2, &all, &Peer::Person).unwrap() else {
        panic!("preview")
    };
    assert!(
        text.contains("sto-lat: nothing to clean") && text.contains("ankh: /checkout/ankh: failed"),
        "{text}"
    );
    assert_eq!(calls(), 3);
    let Performed::Now(Ok(events)) = host
        .perform(
            3,
            &Effect::Tidy {
                project: None,
                dry_run: true,
            },
        )
        .unwrap()
    else {
        panic!("effect")
    };
    assert_eq!(text, tidy::render(&events));
    let Reply::Done { text } = answer(&mut host, 4, &one, &Peer::Person).unwrap() else {
        panic!("scoped")
    };
    assert!(
        !text.contains("sto-lat")
            && text.contains("lancre: remote")
            && text.contains("would remove"),
        "{text}"
    );
    assert_eq!(calls(), 8);
    assert!(audit.removed.lock().unwrap().is_empty());
    assert!(
        !kept(&host)
            .iter()
            .any(|e| matches!(e, Event::Tidied { .. } | Event::TidyStarted { .. }))
    );
    let mut host = host.defer();
    let apply = parse("tidy ankh").unwrap();
    let Answered::Waiting { ticket, then } =
        answer_or_defer(&mut host, 5, &apply, &Peer::Person).unwrap()
    else {
        panic!("ticket")
    };
    assert!(matches!(
        host.perform(
            5,
            &Effect::Tidy {
                project: None,
                dry_run: false
            }
        )
        .unwrap(),
        Performed::Now(Err(_))
    ));
    let job = |host: &mut Host| {
        let mut jobs = host
            .flush(5)
            .unwrap()
            .jobs
            .into_iter()
            .filter(|job| job.part() == "runner");
        let job = jobs.next().expect("one tidy job");
        assert!(jobs.next().is_none());
        job
    };
    let check = job(&mut host);
    assert!(host.settle(5, check.run()).unwrap().is_empty());
    assert!(audit.removed.lock().unwrap().is_empty());
    let write = job(&mut host);
    let [(answered, result)]: [_; 1] = host.settle(5, write.run()).unwrap().try_into().unwrap();
    assert_eq!(answered, ticket);
    let Reply::Done { text } = then(&mut host, 6, result).unwrap().wait() else {
        panic!("reply")
    };
    assert!(
        text.contains("lancre: local branch") && text.contains("ankh: /checkout/ankh: failed"),
        "{text}"
    );
    assert_eq!(text.matches("remote ").count(), 1);
    assert_eq!(calls(), 10);
    assert_eq!(*audit.batches.lock().unwrap(), 4);
    assert_eq!(*audit.removed.lock().unwrap(), ["issue-12"]);
    assert_eq!(
        kept(&host)
            .iter()
            .filter(|e| matches!(e, Event::Tidied { .. }))
            .count(),
        2
    );
    assert!(host.problems().contains_key("tidy ankh"));
    let restored = restarted(&host);
    assert!(restored.reservation().is_none());
    assert!(restored.tidy_request(&None, false).unwrap().sources()[&src]);
    host.reload(restored);
    host.advance(7).unwrap();
    assert_eq!(calls(), 10);
    assert_eq!(audit.removed.lock().unwrap().len(), 1);
    assert_eq!(counts.lock().unwrap().deletions, 1);

    for case in [
        "before read",
        "before write",
        "claim lost",
        "source",
        "destination",
    ] {
        let (other, _, audit, counts) = fixture(case);
        let mut other = other.defer();
        let Answered::Waiting { ticket, .. } =
            answer_or_defer(&mut other, 5, &apply, &Peer::Person).unwrap()
        else {
            panic!("{case}")
        };
        let read = job(&mut other);
        assert!(other.world().reservation().is_some());
        if case == "before read" {
            other.handle(5, reopen.clone()).unwrap();
        }
        assert!(other.settle(5, read.run()).unwrap().is_empty(), "{case}");
        assert!(audit.removed.lock().unwrap().is_empty(), "{case}");
        let write = job(&mut other);
        if case == "before write" {
            other.handle(5, reopen.clone()).unwrap();
        }
        if case == "claim lost" {
            other.set_claims(Some(Default::default()));
        }
        let [(answered, result)]: [_; 1] =
            other.settle(5, write.run()).unwrap().try_into().unwrap();
        assert_eq!(ticket, answered, "{case}");
        if case == "claim lost" {
            assert!(result.is_err());
        } else {
            let report = tidy::render(&result.unwrap());
            assert!(
                report.contains("remote ")
                    && report.contains("kept (")
                    && !report.contains(": removed"),
                "{case}: {report}"
            );
            if case.starts_with("before") {
                assert_eq!(other.world().issues[&id].stage, Stage::New, "{case}");
                assert!(other.world().issues[&id].tidy.is_empty());
            }
        }
        assert_eq!(*audit.batches.lock().unwrap(), 1, "{case}");
        assert_eq!(
            audit.refs.lock().unwrap().get(&src.branch),
            Some(&src.head),
            "{case}"
        );
        assert!(audit.removed.lock().unwrap().is_empty(), "{case}");
        assert_eq!(counts.lock().unwrap().deletions, 0, "{case}");
    }
}
