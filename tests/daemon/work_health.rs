use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use temet_work::daemon::Daemon;
use temet_work::socket;
use temet_work_core::follow::{Change, Followed, Item};
use temet_work_core::ids::{AgentId, FolderId, GroupId, MachineId, ProjectId};
use temet_work_core::model::{FolderKind, Reading, Review, Role, SessionRequests};
use temet_work_core::work_health::TreeSample;
use temet_work_core::{Due, Effect, Event, Outcome, Part, Reply, Wake};

use super::{Command, Host, IssueId, PERSON, Request, World, person_file, socket_folder};

static CLOCK: AtomicU64 = AtomicU64::new(1_795_000_001_000);

fn clock() -> u64 {
    CLOCK.load(Ordering::SeqCst)
}

struct Meter {
    sample: Arc<Mutex<TreeSample>>,
    reading: Reading,
    wake: Arc<Mutex<Wake>>,
    calls: Arc<AtomicUsize>,
    applied: u64,
}

impl Part for Meter {
    fn id(&self) -> &'static str {
        "meter"
    }

    fn wake_with(&mut self, wake: Wake) {
        *self.wake.lock().unwrap() = wake;
    }

    fn due(&mut self, world: &World, _: u64) -> Due {
        assert_eq!(world.applied, self.applied);
        self.calls.fetch_add(1, Ordering::SeqCst);
        Due::nothing()
    }

    fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
        match effect {
            Effect::StopAgent { .. } => Outcome::done(),
            _ => Outcome::NotMine,
        }
    }

    fn readings(&self) -> BTreeMap<AgentId, Reading> {
        [(AgentId::new("author-1"), self.reading)].into()
    }

    fn tree_sizes(&self) -> BTreeMap<FolderId, TreeSample> {
        let size = self.sample.lock().unwrap().clone();
        [(size.tree.folder.clone(), size)].into()
    }
}

#[test]
fn health_and_issue_detail_show_work_readings() {
    let mut world = World::default();
    let issue = IssueId::new("watch", "1");
    let folder = FolderId::new("night");
    world.apply(&Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "Light the lamps".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    });
    world.apply(&Event::FolderAdded {
        folder: folder.clone(),
        project: ProjectId::new("watch"),
        machine: MachineId::new("lancre"),
        path: "/srv/watch/idle".into(),
        kind: FolderKind::Worktree {
            checkout: "/srv/watch".into(),
        },
    });
    let f = world.folders.get_mut(&folder).unwrap();
    f.holder = Some(issue.clone());
    f.prepared = Some(issue.clone());
    f.work = Some("/srv/watch/one".into());
    let i = world.issues.get_mut(&issue).unwrap();
    i.folder = Some(folder.clone());
    let review = Review {
        size: None,
        opened: None,
        took_ms: None,
        round: 1,
        reviewer: None,
        approve: true,
        points: Vec::new(),
        replies: Vec::new(),
        states: Vec::new(),
        outcome: None,
        ran_as: None,
        tests: None,
        heads: Default::default(),
    };
    i.reviews = vec![review.clone(), review];
    let size = Arc::new(Mutex::new(TreeSample {
        tree: world.held_tree(&folder).unwrap(),
        bytes: Some(1234),
        at_ms: clock(),
    }));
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
            issue: Some(issue.clone()),
            machine: MachineId::new("lancre"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: Some("octavo".into()),
            model: None,
            session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
        },
    );
    let applied_at_start = world.applied;
    let observed = clock();
    let reading = |context_tokens| Reading {
        context_tokens,
        context_window: Some(1_000_000),
        total_tokens: 2 * context_tokens,
        cost_cents: None,
        requests: Some(SessionRequests {
            total: 23,
            hour: Some(8),
            step: None,
            at_ms: observed,
        }),
    };
    let wake = Arc::new(Mutex::new(Wake::none()));
    let calls = Arc::new(AtomicUsize::new(0));
    let host = Host::new(
        world,
        vec![Box::new(Meter {
            sample: Arc::clone(&size),
            reading: reading(10_000),
            wake: Arc::clone(&wake),
            calls: Arc::clone(&calls),
            applied: applied_at_start,
        })],
    );
    let dir = socket_folder();
    let at = dir.path().join("health.sock");
    let mut daemon = Daemon::new(host, temet_work::Keep::nothing(), clock);
    daemon.view_every(0);
    daemon.take_requests(socket::listen_on_with(
        socket::bind(&at).unwrap(),
        daemon.views(),
        &person_file(&at),
    ));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let task = runtime.spawn(daemon.run());

    let stream = UnixStream::connect(&at).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let mut follower = BufReader::new(stream);
    let mut send = |command| {
        let mut request = Request::new(None, command);
        request.person = Some(PERSON.into());
        writeln!(writer, "{}", serde_json::to_string(&request).unwrap()).unwrap();
    };
    let mut next = || loop {
        let mut line = String::new();
        assert_ne!(follower.read_line(&mut line).unwrap(), 0);
        let reply = serde_json::from_str::<Reply>(&line).unwrap();
        if let Reply::Changed { changes, .. } = reply {
            break changes;
        }
        assert!(matches!(reply, Reply::Progress { .. }), "{reply:?}");
    };
    send(Command::WatchSummary);
    next();
    let before = calls.load(Ordering::SeqCst);
    send(Command::Follow {
        what: Followed::Issue(issue),
    });
    let detail = |changes: Vec<Change>| {
        changes
            .into_iter()
            .find_map(|c| match c {
                Change::Put(Item::Detail(d)) if d.id == "watch#1" => d.work_health,
                _ => None,
            })
            .expect("updated issue detail")
    };
    let first = detail(next());
    assert_eq!(
        first.sessions[0].requests,
        reading(10_000).requests.unwrap()
    );
    assert_eq!(first.rounds["review"], 1);
    assert_eq!(first.trees[0].bytes, Some(1234));

    let cli = std::process::Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .env_remove("TEMET_WORK_DAEMON")
        .env_remove("TEMET_WORK_AGENT")
        .env_remove(super::SECRET_VAR)
        .env("TEMET_WORK_SOCKET", &at)
        .env(super::PERSON_VAR, PERSON)
        .env("XDG_STATE_HOME", dir.path())
        .arg("health")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&cli.stdout);
    assert!(
        cli.status.success(),
        "{out} {}",
        String::from_utf8_lossy(&cli.stderr)
    );
    for phrase in [
        "temet-workd answers",
        "watch#1",
        "23 requests, 8 in the last hour",
        "1 review round",
        "1234 bytes",
    ] {
        assert!(out.contains(phrase), "{out}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), before);

    size.lock().unwrap().bytes = Some(4567);
    wake.lock().unwrap().wake();
    let mut updated = first;
    updated.trees[0].bytes = Some(4567);
    assert_eq!(detail(next()), updated);
    assert_eq!(calls.load(Ordering::SeqCst), before + 1);
    task.abort();
}
