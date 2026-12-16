//! Two daemons on one store: each takes its share of the open issues and starts
//! agents only for its own, each applies the other's events once, and their worlds
//! agree.
#![cfg(feature = "store")]

use crate::each;
#[path = "shared/machines.rs"]
mod machines;
#[cfg(feature = "tracker")]
use crate::reports;
use temet_work_core::Commands as _;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use store::contract::Cursor;
use store::{Fake, Store};
use temet_work::claimer::{Claimer, PAUSE_AFTER_MS, WATCH_LAPSE_MS, Wants};
use temet_work::shared::Shared;
use temet_work_core::event::Event;
use temet_work_core::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, ProjectId};
use temet_work_core::model::Role;
use temet_work_core::work::block_on;
use temet_work_core::{Effect, Host, Outcome, Part, Stream, World};

static CLOCK: AtomicU64 = AtomicU64::new(1_000_000);

fn clock() -> u64 {
    CLOCK.load(Ordering::SeqCst)
}

const NOW: u64 = 1_700_000_000_000;

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

fn issue(key: &str) -> IssueId {
    IssueId::new("watch", key)
}

/// The night watch with two new issues, each waiting for a refiner.
fn setup() -> Vec<Event> {
    let synced = |key: &str, order| Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("Gaspode's lamp {key}"),
        milestone: None,
        depends_on: vec![],
        order,
        from_outside: false,
        closed: false,
    };
    vec![
        Event::ProjectAdded {
            project: watch(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![watch()],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        synced("1", 1),
        synced("2", 2),
    ]
}

fn refiner(id: &str, key: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(id),
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

/// A runner that holds every agent: it records each stop it is asked for,
/// and starts nothing.
#[derive(Clone, Default)]
struct Stops(Arc<Mutex<Vec<AgentId>>>);

impl Stops {
    fn asked(&self) -> Vec<AgentId> {
        self.0.lock().expect("the stops").clone()
    }
}

impl Part for Stops {
    fn id(&self) -> &'static str {
        "stops"
    }

    fn carry_out(&mut self, effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        match effect {
            Effect::StopAgent { agent } => {
                self.0.lock().expect("the stops").push(agent.clone());
                Outcome::done()
            }
            _ => Outcome::NotMine,
        }
    }
}

/// A daemon over `store`: its host, loaded from the store, and the loop's
/// side of the shared store, with the claims its claimer took for `wants`.
struct Daemon {
    store: Arc<dyn Store>,
    host: Host,
    shared: Shared,
    claimer: Claimer,
    stops: Stops,
}

impl Daemon {
    fn start(store: Fake, wants: impl Fn(&World) -> Wants) -> Self {
        Self::start_on(Arc::new(store), wants)
    }

    fn start_on(store: Arc<dyn Store>, wants: impl Fn(&World) -> Wants) -> Self {
        let loaded = block_on(store.load()).expect("a load");
        let after = loaded.after.clone();
        let world = World::from_loaded(loaded, Default::default());
        let mut claimer = Claimer::new(Arc::clone(&store), clock);
        let claims = block_on(claimer.turn(&wants(&world))).expect("claims");
        let stops = Stops::default();
        let mut host = Host::new(world, vec![Box::new(stops.clone())]);
        host.rows_left_in_store();
        host.set_claims(Some(claims.clone()));
        let last = Shared::last_followed(&claims.daemon, &after.facts);
        let mut shared = Shared::new(claimer, claims, after, host.world());
        let (claimer, _wants) = shared.take_claimer().expect("the claimer");
        if let Some(from) = last {
            let page = block_on(store.events_after(from, vec!["IssueSynced".into()], 1_000))
                .expect("a read");
            shared.missed(host.world(), page);
        }
        shared.catch_up(&mut host);
        Self {
            store,
            host,
            shared,
            claimer,
            stops,
        }
    }

    fn commit(&mut self) -> Result<(), String> {
        let mut batch = self.host.take_batch();
        self.shared.stamp(&mut batch.facts);
        self.shared.mark(&mut batch);
        block_on(self.store.commit(vec![batch])).map_err(|e| e.0)
    }

    /// Reads and applies what was committed after `from`.
    fn follow(&mut self, from: Cursor) {
        let page = block_on(self.store.events_after(from, Vec::new(), 1_000)).expect("a read");
        self.shared.followed(&mut self.host, page);
    }

    /// Reads the rows of each done issue an event reopened, and applies the
    /// events that waited for them, as the daemon's loop does.
    fn read_rows(&mut self) {
        for id in self.host.wanted_rows() {
            let rows = block_on(self.store.issue(id.clone())).ok();
            self.host.rows_read(NOW, &id, rows).expect("applied");
        }
    }

    fn turn(&mut self) {
        let claims = block_on(self.claimer.turn(&Wants::of(self.host.world()))).expect("a turn");
        self.shared.claimed(&mut self.host, claims);
        self.shared.check_pause(&mut self.host);
    }

    /// The starts the daemon decided on: with no part to do them, each is
    /// listed as a problem.
    fn starts(&mut self) -> Vec<String> {
        let listed: Vec<String> = self
            .host
            .problems()
            .keys()
            .filter(|k| k.starts_with("start a"))
            .cloned()
            .collect();
        for k in listed {
            self.host.set_problem(&k, None);
        }
        self.host.recover(NOW).expect("recover");
        self.host
            .problems()
            .keys()
            .filter(|k| k.starts_with("start a"))
            .cloned()
            .collect()
    }
}

/// A world's objects, without what counts the events in the order this daemon
/// applied them, which differs between two daemons.
fn comparable(world: &World) -> temet_work_core::Loaded {
    use temet_work_core::{Object, ObjectKey};
    let mut objects = world.objects();
    objects.objects.remove(&ObjectKey::Applied);
    objects.objects.remove(&ObjectKey::AsOf);
    for o in objects.objects.values_mut() {
        match o {
            Object::Agent(a) => a.started = 0,
            Object::Issue { issue, .. } => {
                if let Some(s) = &mut issue.started_by {
                    s.at = 0;
                }
                if let Some(m) = &mut issue.measured {
                    m.at = 0;
                }
            }
            _ => {}
        }
    }
    objects
}

/// A store holding [`setup`], committed by a lone daemon.
fn store() -> Fake {
    let fake = Fake::default();
    let mut lone = Host::new(World::default(), Vec::new());
    for e in setup() {
        lone.handle(NOW, e).expect("an event");
    }
    block_on(fake.commit(vec![lone.take_batch()])).expect("a commit");
    fake
}

/// Vimes starts first and takes the first issue only; Carrot then takes its
/// share, the second.
fn two(fake: &Fake) -> (Daemon, Daemon) {
    let vimes = Daemon::start(fake.daemon("vimes"), |w| Wants {
        open: vec![issue("1")],
        ..Wants::of(w)
    });
    let carrot = Daemon::start(fake.daemon("carrot"), Wants::of);
    (vimes, carrot)
}

fn the_global_claim_grants_the_last_session_once() {
    struct Start;
    impl Part for Start {
        fn id(&self) -> &'static str {
            "watch"
        }
        fn carry_out(&mut self, e: &Effect, _: &World, _: u64) -> Outcome {
            let Effect::StartAgent { issue, .. } = e else {
                return Outcome::NotMine;
            };
            let mut event = refiner(&format!("refiner-{}", issue.key), &issue.key);
            if let Event::AgentStarted { machine, .. } = &mut event {
                *machine = MachineId::new("local");
            }
            Outcome::Done {
                events: vec![event],
                effects: vec![],
            }
        }
    }
    let fake = store();
    let (mut v, mut c) = two(&fake);
    let machine = MachineId::new("local");
    v.host
        .handle(
            NOW,
            Event::MachineSet {
                machine: machine.clone(),
                limits: temet_work_core::machine::Limits::sessions(Some(1)),
            },
        )
        .unwrap();
    v.commit().unwrap();
    let from = Cursor {
        xid: 2,
        position: 0,
    };
    c.follow(from);
    for d in [&mut v, &mut c] {
        d.host = Host::new(d.host.world().clone(), vec![Box::new(Start)]).defer();
    }
    c.host.recover(NOW).unwrap();
    c.host.recover(NOW).unwrap();
    assert_eq!(c.host.world().requests.len(), 1);
    assert_eq!(c.host.world().slots_in_use(&machine), 0);
    c.commit().unwrap();
    v.host.recover(NOW).unwrap();
    v.commit().unwrap();
    v.follow(from);
    c.follow(from);
    v.host.recover(NOW).unwrap();
    v.commit().unwrap();
    c.follow(from);
    c.host.recover(NOW).unwrap();
    c.commit().unwrap();
    v.follow(from);
    let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
    let page = block_on(fake.events_after(Cursor::default(), Vec::new(), 100)).unwrap();
    let replay = World::default()
        .replay_at(page.events.iter().map(|e| (e.at_ms, &e.event)))
        .0;
    assert_eq!(
        page.events
            .iter()
            .filter(|e| matches!(
                e.event,
                Event::SlotGranted {
                    ticket: Some(_),
                    ..
                }
            ))
            .count(),
        1
    );
    for world in [&loaded, &replay, v.host.world(), c.host.world()] {
        assert_eq!(world.slots_in_use(&machine), 1);
        assert_eq!(
            world.holders(&machine, false),
            loaded.holders(&machine, false)
        );
        assert_eq!(world.requests, loaded.requests);
        assert_eq!(world.grants, loaded.grants);
    }
}

fn two_daemons_each_work_their_own_issues_and_apply_each_others_events_once() {
    the_global_claim_grants_the_last_session_once();
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    assert!(vimes.shared.claims().global);
    assert_eq!(vimes.starts(), ["start a refiner on watch#1"]);
    assert_eq!(carrot.starts(), ["start a refiner on watch#2"]);

    let from = Cursor {
        xid: 2,
        position: 0,
    };
    vimes
        .host
        .handle(NOW + 1, refiner("refiner-vimes-1", "1"))
        .unwrap();
    vimes.commit().expect("vimes commits its own issue");
    carrot
        .host
        .handle(NOW + 2, refiner("refiner-carrot-1", "2"))
        .unwrap();
    carrot.commit().expect("carrot commits its own issue");
    vimes.follow(from);
    carrot.follow(from);
    assert_eq!(
        comparable(vimes.host.world()),
        comparable(carrot.host.world()),
        "the two worlds agree"
    );
    let before = vimes.host.world().clone();
    vimes.follow(from);
    assert_eq!(vimes.host.world(), &before);
    let batch = vimes.host.take_batch();
    assert!(
        batch.owners.iter().all(|s| *s == Stream::Global),
        "{:?}",
        batch.owners
    );
    assert!(!batch.changes.is_empty());
    let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
    assert!(loaded.agents.contains_key(&AgentId::new("refiner-vimes-1")));
    assert!(
        loaded
            .agents
            .contains_key(&AgentId::new("refiner-carrot-1"))
    );
    let by = AgentId::new("refiner-vimes-1");
    for cmd in [
        temet_work_core::Command::Note {
            issue: issue("1"),
            id: "01950000-0000-7000-8000-000000000832".into(),
            kind: "result".into(),
            text: "Check Gaspode's lamp at dusk.".into(),
            replaces: None,
            step: None,
        },
        temet_work_core::Command::Plan {
            issue: issue("1"),
            plan: temet_work_core::model::Plan {
                checks: vec![temet_work_core::model::Check::new(
                    "the lamp lights",
                    "look at dusk",
                )],
                ..Default::default()
            },
        },
    ] {
        for event in vimes.host.world().events(Some(&by), &cmd).unwrap() {
            vimes.host.handle(NOW + 3, event).unwrap();
        }
    }
    vimes.commit().unwrap();
    carrot.follow(from);
    let pending =
        |world: &World| {
            world.missing().start.iter().filter(|e| matches!(e,
            Effect::StartAgent {issue: id, role: Role::Reviewer, ..} if *id == issue("1")
        ) && world.acts_on(e)).count()
        };
    assert_eq!(pending(vimes.host.world()), 2);
    assert_eq!(pending(carrot.host.world()), 0);
    fake.advance(store::LEASE_MS + 1);
    carrot.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    carrot.turn();
    assert_eq!(pending(carrot.host.world()), 2);
}

fn a_daemon_whose_renewals_stop_pauses_and_goes_on_after_the_next() {
    let fake = store();
    let (mut vimes, _carrot) = two(&fake);
    CLOCK.fetch_add(PAUSE_AFTER_MS, Ordering::SeqCst);
    vimes.shared.check_pause(&mut vimes.host);
    assert_eq!(vimes.starts().len(), 1, "at 20 s it still works");
    CLOCK.fetch_add(1, Ordering::SeqCst);
    vimes.shared.check_pause(&mut vimes.host);
    assert_eq!(vimes.starts(), Vec::<String>::new());
    assert!(vimes.host.problems().contains_key("claims"));
    vimes.turn();
    assert_eq!(vimes.starts(), ["start a refiner on watch#1"]);
    assert!(!vimes.host.problems().contains_key("claims"));
}

fn an_event_this_build_cannot_read_pauses_its_project_and_is_not_passed() {
    let fake = store();
    let (mut vimes, _carrot) = two(&fake);
    let from = Cursor::default();
    fake.write_unread(&Stream::Issue(issue("2")), "Boiled");
    let page = block_on(vimes.store.events_after(from, Vec::new(), 1_000)).unwrap();
    let stopped_at = page.next;
    assert!(page.unread.is_some());
    vimes.shared.followed(&mut vimes.host, page);
    assert_eq!(vimes.starts(), Vec::<String>::new());
    assert!(vimes.host.problems()["unread events"].contains("Boiled"));
    let again = block_on(vimes.store.events_after(stopped_at, Vec::new(), 1_000)).unwrap();
    assert!(
        again.events.is_empty() && again.unread.is_some(),
        "the reader stays in front of it"
    );

    let fake = store();
    let (mut vimes, _carrot) = two(&fake);
    fake.write_unread(&Stream::Origin("carrot".into()), "Boiled");
    let page = block_on(vimes.store.events_after(from, Vec::new(), 1_000)).unwrap();
    vimes.shared.followed(&mut vimes.host, page);
    assert_eq!(
        vimes.starts(),
        Vec::<String>::new(),
        "a machine's own stream stops the reader for every project"
    );
}

/// A follower of the view hears a workflow set another daemon kept when the
/// world keeps it too, and never one older than the workflow the world holds.
fn a_followed_workflow_set_is_heard_when_newer_and_not_when_older() {
    use temet_work_core::model::IssueWorkflow;
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    let set = |runs: bool, at_ms: u64| Event::WorkflowSet {
        workflow: IssueWorkflow {
            agents: Default::default(),
            agents_commit: None,
            issue: issue("2"),
            stages: None,
            planned: false,
            runs,
            until: None,
            at_ms,
        },
    };
    let heard = |vimes: &mut Daemon| {
        let page = block_on(
            vimes
                .store
                .events_after(Cursor::default(), Vec::new(), 1_000),
        )
        .expect("a read");
        let applied = vimes.shared.followed(&mut vimes.host, page);
        applied
            .iter()
            .filter_map(temet_work_core::reply::news)
            .map(|r| serde_json::to_value(r).expect("a line"))
            .collect::<Vec<_>>()
    };
    carrot.host.handle(NOW + 1, set(true, 30)).unwrap();
    carrot
        .commit()
        .expect("carrot commits its issue's workflow");
    assert_eq!(
        heard(&mut vimes),
        [serde_json::json!({"reply": "workflow", "workflows": [{
            "issue": {"project": "watch", "key": "2"},
            "stages": null, "planned": false, "runs": true, "at_ms": 30
        }]})],
        "the newer set is heard"
    );
    carrot.host.handle(NOW + 2, set(false, 20)).unwrap();
    carrot.commit().expect("carrot commits the older set");
    assert_eq!(heard(&mut vimes), Vec::<serde_json::Value>::new());
    assert_eq!(vimes.host.world().workflows[&issue("2")].at_ms, 30);
}

type Starts = Vec<(String, u64)>;
#[derive(Clone, Default)]
struct Bells(Arc<Mutex<Starts>>);
impl Part for Bells {
    fn id(&self) -> &'static str {
        "bells"
    }
    fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
        let Effect::RunSchedule { run, .. } = effect else {
            return Outcome::NotMine;
        };
        let requested = (run.name.clone(), run.id);
        let starts = Arc::clone(&self.0);
        Outcome::later(temet_work_core::Work::blocking(move || {
            starts.lock().unwrap().push(requested);
        }))
    }
}

fn one_project_claim_commits_the_request_after_a_handover() {
    use temet_work_core::repository_change::{Change, Detail, Source, Ticket};
    let fake = Fake::default();
    let mut lone = Host::new(World::default(), Vec::new());
    lone.handle(NOW, setup().remove(0)).unwrap();
    lone.handle(
        NOW,
        Event::ProjectFileRead {
            project: watch(),
            commit: "abc123def4567890".into(),
            text: None,
            briefs: [(
                temet_work_core::flow::FILE.into(),
                "[[schedule]]\nname='bell'\non='closed'\ndebounce='1s'\nrun='ring'".into(),
            )]
            .into(),
        },
    )
    .unwrap();
    block_on(fake.commit(vec![lone.take_batch()])).unwrap();
    let mut vimes = Daemon::start(fake.daemon("vimes"), Wants::of);
    let mut carrot = Daemon::start(fake.daemon("carrot"), Wants::of);
    let bells = Bells::default();
    for daemon in [&mut vimes, &mut carrot] {
        daemon.host = Host::new(daemon.host.world().clone(), vec![Box::new(bells.clone())]).defer();
    }
    let project = Stream::Project(watch());
    assert!(vimes.host.world().decides(&project));
    assert!(!carrot.host.world().decides(&project));
    vimes
        .host
        .handle(
            NOW + 1,
            Event::RepositoryChanged {
                change: Box::new(Change {
                    project: watch(),
                    id: "yard".into(),
                    at_ms: 0,
                    source: Source::Channel,
                    detail: Detail::Closed(Ticket {
                        number: "12".into(),
                        milestone: None,
                    }),
                }),
            },
        )
        .unwrap();
    vimes.commit().unwrap();
    carrot.follow(Cursor {
        xid: 2,
        position: 0,
    });
    assert_eq!(
        vimes.host.world().schedule_queues,
        carrot.host.world().schedule_queues
    );
    #[cfg(feature = "runner")]
    live_schedule_handover(fake.events());
    let follower = carrot.host.flush(NOW + 1001).unwrap();
    assert!(follower.jobs.is_empty());
    let requested = |e: &Event| {
        matches!(e,Event::ScheduleChanged {change,..}
        if matches!(**change,temet_work_core::schedule::Change::Requested{..}))
    };
    assert!(!follower.batch.events.iter().any(|(_, e)| requested(e)));
    let mut paused = vimes.shared.claims().clone();
    paused.paused = Some("renewal overdue".into());
    vimes.host.set_claims(Some(paused));
    let stopped = vimes.host.flush(NOW + 1001).unwrap();
    assert!(stopped.jobs.is_empty());
    assert!(!stopped.batch.events.iter().any(|(_, e)| requested(e)));
    vimes.host.set_claims(Some(vimes.shared.claims().clone()));
    fake.advance(store::LEASE_MS + 1);
    carrot.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    carrot.turn();
    assert!(carrot.host.world().decides(&project));
    let mut stale = vimes.host.flush(NOW + 1001).unwrap();
    assert!(stale.batch.events.iter().any(|(_, e)| requested(e)));
    assert_eq!(stale.jobs.len(), 1);
    vimes.shared.mark(&mut stale.batch);
    block_on(vimes.store.commit(vec![stale.batch]))
        .expect_err("the previous holder lost its lease");
    drop(stale.jobs);
    assert!(bells.0.lock().unwrap().is_empty());
    assert!(!fake.events().iter().any(|(_, e)| requested(e)));
    let mut due = carrot.host.flush(NOW + 1001).unwrap();
    carrot.shared.mark(&mut due.batch);
    block_on(carrot.store.commit(vec![due.batch])).unwrap();
    assert_eq!(due.jobs.len(), 1);
    let placements: Vec<_> = fake
        .events()
        .into_iter()
        .filter_map(|(_, e)| {
            if let Event::ScheduleChanged { change, .. } = e
                && let temet_work_core::schedule::Change::Placed { target } = *change
            {
                Some(target.machine.0)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(placements, ["local"]);
    for job in due.jobs {
        carrot.host.settle(NOW + 1001, job.run()).unwrap();
    }
    assert_eq!(bells.0.lock().unwrap().len(), 1);
    assert!(carrot.host.flush(NOW + 1002).unwrap().jobs.is_empty());
    assert_eq!(
        fake.events().iter().filter(|(_, e)| requested(e)).count(),
        1
    );
}

#[cfg(feature = "runner")]
fn live_schedule_handover(seed: Vec<(u64, Event)>) {
    use runner::{
        Runner, Runners,
        fake::{Call, FakeRunner},
    };
    use std::fmt::Write;
    use temet_work_core::{
        Claims,
        machine::Limits,
        schedule_run::{Phase, Verdict},
    };

    struct Yard;
    impl Part for Yard {
        fn id(&self) -> &'static str {
            "yard"
        }
        fn clone_addresses(&self, _: &World) -> std::collections::BTreeMap<ProjectId, String> {
            [(watch(), "https://example.com/ankh-morpork/watch.git".into())].into()
        }
    }
    let make = |w: World, fake: &FakeRunner, address: &str| {
        let mut part = Runners::default();
        part.schedule_endpoint(fake.id(), address.into());
        part.add(Box::new(fake.clone()));
        part.schedule_history(Arc::new(|_| Ok("lamps".into())));
        Host::new(w, vec![Box::new(part), Box::new(Yard)])
    };
    let owner = |daemon: &str| {
        Some(Claims {
            daemon: daemon.into(),
            global: true,
            projects: [watch()].into(),
            ..Default::default()
        })
    };
    let mut tower = FakeRunner::default()
        .exec_works()
        .prints("-c", &format!("done {}", "a".repeat(40)))
        .prints("schedule-state", "/state/tower")
        .prints("schedule-origin", "missing");
    let cells = FakeRunner::default().exec_works();
    let store = Fake::default();
    let mut a = make(World::default(), &tower, "tower").defer();
    a.set_claims(owner("vimes"));
    for (at, ev) in seed {
        if matches!(
            ev,
            Event::ProjectAdded { .. }
                | Event::ProjectFileRead { .. }
                | Event::RepositoryChanged { .. }
        ) {
            a.handle(at, ev).unwrap();
        }
    }
    let m = MachineId::new("local");
    a.handle(
        NOW + 1,
        Event::MachineSet {
            machine: m.clone(),
            limits: Limits {
                commands: Some(1),
                ..Default::default()
            },
        },
    )
    .unwrap();
    for n in 0..5 {
        let now = NOW + 1001 + n;
        let out = a.flush(now).unwrap();
        block_on(store.commit(vec![out.batch])).unwrap();
        for job in out.jobs {
            let reply = job.run();
            if tower.starts().lock().unwrap().is_empty() {
                a.settle(now, reply).unwrap();
            }
        }
        if !tower.starts().lock().unwrap().is_empty() {
            break;
        }
    }
    let reload = || store::tests::loaded(&store).unwrap();
    let w = reload();
    let (key, started) = w.schedule_runs.first_key_value().unwrap();
    let key = key.clone();
    assert_eq!(started.phase, Phase::Launching);
    assert!(started.terminal.is_none());
    let slot = started.slot.clone();
    let log = started.log_key();
    let mut b = make(w, &cells, "cells");
    b.set_claims(Some(Claims {
        daemon: "carrot".into(),
        others: [(Stream::Project(watch()), "vimes".into())].into(),
        ..Default::default()
    }));
    let late = NOW + 4_000_000;
    for t in [late, late + 1, late + 2] {
        if t > late {
            b.set_claims(owner("carrot"));
        }
        cells.list_next(vec![]);
        let out = b.flush(t).unwrap();
        assert!(
            !out.batch
                .events
                .iter()
                .any(|(_, e)| matches!(e, Event::SlotReleased { .. }))
        );
        assert_eq!(b.world().holders(&m, true), std::slice::from_ref(&slot.job));
        assert_eq!(b.world().schedule_runs[&key].phase, Phase::Launching);
        block_on(store.commit(vec![out.batch])).unwrap();
    }
    assert!(!cells.calls().lock().unwrap().iter().any(|c| match c {
        Call::Exec { program, .. } => program.argv.iter().any(|a| a.contains("/state/tower")),
        Call::Stop(_) | Call::Start(_) => true,
    }));
    let mut c = make(reload(), &tower, "tower");
    c.set_claims(owner("carrot"));
    let active = tower.updates();
    let terminal = active[0].terminal.clone();
    tower.list_next(active);
    let out = c.flush(late + 3).unwrap();
    assert_eq!(
        c.world().schedule_runs[&key].terminal.as_deref(),
        Some(terminal.0.as_str())
    );
    block_on(store.commit(vec![out.batch])).unwrap();
    tower.end_program(&terminal);
    let verdict = Verdict {
        status: Some(0),
        cpu_ms: Some(12),
        peak_bytes: Some(1024),
        ..Default::default()
    };
    let bytes = serde_json::to_vec(&(&verdict, "lamps\n")).unwrap();
    let mut answer = format!("{}:", bytes.len());
    for byte in bytes {
        write!(answer, "{byte:02x}").unwrap();
    }
    tower = tower.prints("schedule-result", &answer);
    for t in 4..=6 {
        let out = c.flush(late + t).unwrap();
        block_on(store.commit(vec![out.batch])).unwrap();
    }
    let saved = reload();
    assert_eq!(saved.schedule_runs[&key].verdict, Some(verdict));
    assert!(saved.schedule_runs[&key].cleaned);
    let text = block_on(store.text(watch(), log)).unwrap().unwrap();
    assert_eq!(text.version, 1);
    assert_eq!(text.text.as_deref(), Some("lamps\n"));
    assert_eq!(tower.starts().lock().unwrap().len(), 1);
    assert_eq!(
        store
            .events()
            .iter()
            .filter(|(_, e)| matches!(e,Event::SlotReleased{slot:s,..} if s==&slot))
            .count(),
        1
    );
}

fn a_claim_moves_after_thirty_seconds_lapsed_and_the_old_holder_writes_nothing() {
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    fake.advance(store::LEASE_MS + 1);
    carrot.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    carrot.turn();
    assert!(carrot.shared.claims().issues.contains(&issue("1")));
    assert!(carrot.shared.claims().global);
    assert_eq!(carrot.starts().len(), 2, "carrot works both issues now");
    vimes
        .host
        .handle(NOW + 1, refiner("refiner-vimes-1", "1"))
        .unwrap();
    let refused = vimes.commit().expect_err("the old holder's commit");
    assert!(
        refused.contains("watch#1") || refused.contains("global"),
        "{refused}"
    );
    let mut lost = vec![store::contract::refused_on(&refused).expect("a stream")];
    assert!(vimes.shared.refused(&mut vimes.host, &refused));
    vimes
        .host
        .handle(NOW + 2, refiner("refiner-vimes-2", "1"))
        .unwrap();
    while let Err(again) = vimes.commit() {
        let on = store::contract::refused_on(&again).expect("a stream");
        assert!(!lost.contains(&on), "{on} refused twice");
        lost.push(on);
        assert!(lost.len() <= 2, "{lost:?}");
        assert!(vimes.shared.refused(&mut vimes.host, &again));
    }
    assert!(!vimes.host.world().writes(&Stream::Issue(issue("1"))));
    assert_eq!(vimes.stops.asked(), []);
    vimes.host.recover(NOW + 3).expect("a round");
    assert!(
        vimes
            .stops
            .asked()
            .contains(&AgentId::new("refiner-vimes-1")),
        "{:?}",
        vimes.stops.asked()
    );
}

/// A daemon that learns at its renewal that its issue's claim moved stops
/// the agents it ran there, and leaves the new holder's running. A pause
/// before it, which keeps the claim, stopped nothing.
fn a_renewal_without_the_issues_claim_stops_the_old_holders_agents_there() {
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    vimes
        .host
        .handle(NOW + 1, refiner("refiner-vimes-1", "1"))
        .unwrap();
    vimes.commit().expect("vimes commits its own issue");
    CLOCK.fetch_add(PAUSE_AFTER_MS + 1, Ordering::SeqCst);
    vimes.shared.check_pause(&mut vimes.host);
    vimes.host.recover(NOW + 2).expect("a round");
    assert_eq!(vimes.stops.asked(), [], "a pause keeps the claim");
    fake.advance(store::LEASE_MS + 1);
    carrot.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    carrot.turn();
    assert!(carrot.shared.claims().issues.contains(&issue("1")));
    carrot.follow(Cursor::default());
    carrot
        .host
        .handle(NOW + 3, refiner("refiner-carrot-7", "1"))
        .unwrap();
    carrot
        .commit()
        .expect("carrot commits the issue it took over");
    vimes.follow(Cursor::default());
    vimes.turn();
    assert!(!vimes.shared.claims().issues.contains(&issue("1")));
    vimes.host.recover(NOW + 4).expect("a round");
    assert_eq!(vimes.stops.asked(), [AgentId::new("refiner-vimes-1")]);
}

/// A machine file this build cannot run with stops the start before the
/// daemon claims anything, so no other daemon waits out a claim it left.
fn a_start_refused_for_its_machine_file_leaves_no_claim() {
    let fake = store();
    let keep = temet_work::Keep::store(Arc::new(fake.daemon("vimes")));
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("shared-refused");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let file = dir.join("config.toml");
    let text = "[[agent]]\nid = \"far\"\nruntime = \"nonesuch\"\nmodel = \"hex\"\n";
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let _in = runtime.enter();
    let log = dir.join("events.jsonl");
    let parts = temet_work::parts_with(Some(&log));
    let refused = temet_work::starting(&keep, &log, parts, &file, Some(text))
        .err()
        .expect("refused");
    assert!(refused.contains("nonesuch"), "{refused}");
    let held = block_on(fake.claims()).expect("the claims").held;
    assert!(held.is_empty(), "{held:?}");
}

/// An author switched before the store holds [`Event::StageModelsKept`] stays switched
/// when a newer build starts on it; one sent back after that keeps its stage's model.
fn a_newer_build_records_the_model_rule_once_and_keeps_the_steps_taken_before_it() {
    use temet_work_core::flow::{DEFAULT_FLOW, FLOW_SETTING};
    use temet_work_core::model::{AgentSpec, Check, Plan, Stage};
    use temet_work_core::settings::{Scope, Value};

    let fails = |host: &mut Host, key: &str| {
        let ready = Event::PullRequestReady {
            issue: issue(key),
            pull: Some(format!("7{key}")),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        };
        let failed = Event::ChecksFinished {
            issue: issue(key),
            passed: false,
            failing: Vec::new(),
            on_main: Vec::new(),
        };
        for e in [ready, failed] {
            host.handle(NOW, e).expect("an event");
        }
    };
    let fake = Fake::default();
    let mut older = Host::new(World::default(), Vec::new());
    for mut e in setup() {
        if let Event::GroupCreated { agents, .. } = &mut e {
            let coder = AgentSpec {
                id: "coder".into(),
                runtime: "claude".into(),
                model: "sonnet".into(),
                effort: Some("high".into()),
                escalate_to: None,
            };
            agents.insert(Role::Author, coder);
        }
        older.handle(NOW, e).expect("an event");
    }
    for key in ["1", "2"] {
        let yard = FolderId::new(format!("yard-{key}"));
        let mut author = refiner(&format!("author-{key}"), key);
        if let Event::AgentStarted {
            role,
            machine,
            folder,
            ..
        } = &mut author
        {
            *role = Role::Author;
            *machine = MachineId::new("local");
            *folder = Some(yard.clone());
        }
        for e in [
            Event::FolderAdded {
                folder: yard,
                project: watch(),
                machine: MachineId::new("local"),
                path: format!("/srv/yard-{key}"),
                kind: Default::default(),
            },
            refiner(&format!("refiner-{key}"), key),
            Event::PlanWritten {
                issue: issue(key),
                plan: Plan {
                    checks: vec![Check::new("the lamp burns", "a look at midnight")],
                    ..Plan::default()
                },
            },
            author,
        ] {
            older.handle(NOW, e).expect("an event");
        }
        assert_eq!(older.world().issues[&issue(key)].stage, Stage::Working);
    }
    let implement = "name = \"implement\"";
    let flow = DEFAULT_FLOW.replace(implement, &format!("{implement}\nmodel = 'opus'"));
    older
        .handle(
            NOW,
            Event::SettingSet {
                scope: Scope::Project(watch()),
                role: None,
                key: FLOW_SETTING.into(),
                value: Value::Text(flow),
                by: "file".into(),
            },
        )
        .expect("an event");
    for key in ["1", "1", "2"] {
        fails(&mut older, key);
    }
    block_on(fake.commit(vec![older.take_batch()])).expect("a commit");

    for start in 0..2 {
        let mut newer = Daemon::start(fake.daemon("vimes"), Wants::of);
        newer.host.keep_stage_models(NOW).expect("a start");
        if start == 1 {
            fails(&mut newer.host, "2");
        }
        newer.commit().expect("a commit");
    }

    let kept = block_on(fake.events_after(Cursor::default(), vec!["StageModelsKept".into()], 10))
        .expect("a read");
    assert_eq!(kept.events.len(), 1);
    let found = block_on(store::history::verify(&fake, Default::default())).expect("a replay");
    assert!(found.agrees(), "{:?}", found.differs);
    let world = World::from_loaded(block_on(fake.load()).expect("a load"), Default::default());
    for (key, steps, model) in [("1", 1, "sonnet"), ("2", 0, "opus")] {
        let i = &world.issues[&issue(key)];
        let runs = world.chosen(&GroupId::new("watch"), Role::Author, Some(&i.id));
        assert_eq!(
            (i.send_backs, i.escalations.len(), runs.model.as_deref()),
            (2, steps, Some(model)),
            "watch#{key}"
        );
    }
}

/// A person's command about an issue another daemon holds is refused first
/// for want of the person token, naming no daemon; with the token, it is
/// refused naming the holder, and so is a stop of an agent on that issue.
fn a_command_without_the_person_token_is_refused_for_that_before_the_claim() {
    use temet_work_core::{Command, Peer, Request};

    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    let request = Request {
        client_id: None,
        by: None,
        secret: None,
        person: None,
        relayed: false,
        read_only: false,
        command: Command::Move {
            guard: temet_work_core::version::Guard::FORCE,
            issue: issue("1"),
            stage: "ready".into(),
        },
    };
    let without = temet_work::socket::sender_of(&request, &Peer::NONE);
    assert_eq!(
        carrot
            .shared
            .refusal(carrot.host.world(), &without, &request.command),
        None
    );
    let reply = temet_work::socket::answer(&mut carrot.host, NOW, &request, &Peer::NONE)
        .expect("an answer");
    let text = format!("{reply:?}");
    assert!(text.contains("person token"), "{text}");
    assert!(!text.contains("vimes"), "{text}");
    let with = temet_work::socket::sender_of(&request, &Peer::Person);
    use temet_work_core::follow::{Followed, Following, Item, Key, Snapshot};
    let id = issue("1");
    let mut following = Following::default();
    following.follow(&Followed::Issue(id.clone()));
    let snapshot = Snapshot::of(&carrot.host.view(), 1).heard_by(&following);
    let Item::Detail(detail) = &snapshot.items[&Key::Detail(id.to_string())] else {
        unreachable!()
    };
    for name in ["review", "plan"] {
        let row = detail.stages.iter().find(|s| s.stage == name).unwrap();
        let command = Command::StartStage {
            issue: id.clone(),
            stage: name.into(),
            guard: temet_work_core::version::Guard::FORCE,
        };
        let refused = carrot.shared.refusal(carrot.host.world(), &with, &command);
        assert_eq!(
            refused.as_deref(),
            Some(temet_work_core::workflow::START_CLAIM)
        );
        assert!(!row.can_start);
        assert_eq!(refused, row.start_refusal, "{name}");
    }
    let why = carrot
        .shared
        .refusal(carrot.host.world(), &with, &request.command)
        .expect("refused");
    assert!(why.contains("vimes"), "{why}");
    vimes
        .host
        .handle(NOW + 1, refiner("refiner-vimes-1", "1"))
        .unwrap();
    vimes.commit().expect("vimes commits its refiner");
    carrot.follow(Cursor::default());
    let stop = Command::Stop {
        agent: AgentId::new("refiner-vimes-1"),
    };
    let why = carrot
        .shared
        .refusal(carrot.host.world(), &with, &stop)
        .expect("refused");
    assert!(why.contains("watch#1") && why.contains("vimes"), "{why}");
}

/// A person's command that changes what only the global claim's holder
/// writes, the review rounds here, is refused on a daemon without that claim,
/// naming the holder; the holder takes it and writes it.
fn a_setting_sent_to_a_daemon_without_the_global_claim_is_refused_naming_the_holder() {
    use temet_work_core::settings::Target;
    use temet_work_core::{Command, Peer, Request};

    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    assert!(!carrot.shared.claims().global);
    let request = Request {
        client_id: None,
        by: None,
        secret: None,
        person: None,
        relayed: false,
        read_only: false,
        command: Command::Set {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::Global,
            role: None,
            key: "starts".into(),
            value: "3".into(),
        },
    };
    let person = temet_work::socket::sender_of(&request, &Peer::Person);
    let why = carrot
        .shared
        .refusal(carrot.host.world(), &person, &request.command)
        .expect("refused");
    assert!(
        why.contains("vimes") && why.contains("global claim"),
        "{why}"
    );
    let target = request.command.version_target().unwrap();
    let initial = temet_work_core::version::version(carrot.host.world(), None, &target).unwrap();
    let followed = carrot.shared.from();
    let settings = |w: &World| w.settings.len();
    let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
    assert_eq!(settings(&loaded), 0);
    assert_eq!(
        vimes
            .shared
            .refusal(vimes.host.world(), &person, &request.command),
        None
    );
    let reply =
        temet_work::socket::answer(&mut vimes.host, NOW, &request, &Peer::Person).expect("set");
    assert!(!format!("{reply:?}").contains("Refused"), "{reply:?}");
    vimes.commit().expect("vimes commits the setting");
    let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
    assert_eq!(settings(&loaded), 1);
    carrot.follow(followed);
    let current = temet_work_core::version::version(&loaded, None, &target).unwrap();
    assert_ne!(current, initial);
    assert_eq!(
        temet_work_core::version::version(carrot.host.world(), None, &target),
        Ok(current.clone())
    );

    fake.expire(&Stream::Global);
    let claim = block_on(carrot.store.claims())
        .unwrap()
        .held
        .into_iter()
        .find(|held| held.claim.on == Stream::Global)
        .unwrap()
        .claim;
    assert!(block_on(carrot.store.take_over(claim)).unwrap().is_some());
    let mut stale = request.command;
    stale
        .set_guard(temet_work_core::version::Guard {
            expect: Some(initial),
            force: false,
        })
        .unwrap();
    assert_eq!(
        carrot
            .host
            .world()
            .versioned_events(None, &stale)
            .unwrap_err()
            .current,
        Some(current)
    );
}

/// The third issue of the store, synced into `fake` by a lone daemon and taken to
/// done with a plan, a review round and `note`, which a load holds out.
fn a_done_third(fake: &Fake, note: &temet_work_core::model::Note) {
    use temet_work_core::event::Verdict;
    use temet_work_core::model::Plan;
    let three = issue("3");
    let synced = synced_three;
    let loaded = block_on(fake.load()).expect("a load");
    let mut lone = Host::new(World::from_loaded(loaded, Default::default()), Vec::new());
    let started = |id: &str, role| Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(three.clone()),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    };
    let plan = |issue: IssueId| Event::PlanWritten {
        issue,
        plan: Plan {
            repos: vec![watch()],
            ..Plan::default()
        },
    };
    let folder = |id: &str| Event::FolderAdded {
        folder: FolderId::new(id),
        project: watch(),
        machine: MachineId::new("morpork"),
        path: format!("/srv/watch/{id}"),
        kind: Default::default(),
    };
    for e in [
        plan(issue("1")),
        folder("watch-1"),
        folder("watch-3"),
        synced(false),
        started("refiner-lone-3", Role::Refiner),
        plan(three.clone()),
        started("author-lone-3", Role::Author),
        Event::PullRequestReady {
            issue: three.clone(),
            pull: Some("53".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
        Event::PullHead {
            issue: three.clone(),
            repo: watch(),
            number: "53".into(),
            head: "c0ffee".into(),
        },
        started("reviewer-lone-3", Role::Reviewer),
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: three.clone(),
            round: 1,
            verdict: Verdict::Approve,
            failed: Some(Vec::new()),
            open: Some(Vec::new()),
        },
        Event::NoteWritten { note: note.clone() },
        synced(true),
    ] {
        lone.handle(NOW, e).expect("an event");
    }
    let done = &lone.world().issues[&three];
    assert!(done.plan.is_some() && done.reviews.len() == 1, "{done:?}");
    block_on(fake.commit(vec![lone.take_batch()])).expect("a commit");
}

/// The sync of the third issue, open or closed in its tracker.
fn synced_three(closed: bool) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue("3"),
        title: "Gaspode's lamp 3".into(),
        milestone: None,
        depends_on: vec![],
        order: 3,
        from_outside: false,
        closed,
    }
}

/// The note `a_done_third` writes.
fn lamp_note() -> temet_work_core::model::Note {
    use temet_work_core::model::{Note, NoteKind};
    Note {
        id: "note-lamp-3".into(),
        issue: issue("3"),
        kind: NoteKind::Finding,
        by: None,
        stage: None,
        round: None,
        step: None,
        session: None,
        heads: Default::default(),
        replaces: None,
        at: 1,
        at_ms: NOW,
        text: "the wick wants trimming".into(),
    }
}

fn a_done_issue_another_daemon_reopens_comes_back_with_the_rows_its_store_keeps() {
    let fake = store();
    let three = issue("3");
    let synced = synced_three;
    let note = lamp_note();
    a_done_third(&fake, &note);
    let (mut vimes, mut carrot) = two(&fake);
    let held_out = carrot.host.world();
    assert!(
        !held_out.notes.contains_key(&note.id)
            && held_out.issues[&three].plan.is_none()
            && held_out.issues[&three].reviews.is_empty(),
        "held out at the load"
    );
    let rows = block_on(carrot.store.issue(three.clone())).expect("a read");
    let mut shown = held_out.clone();
    shown.with_held_out(&three, rows);
    assert_eq!(
        shown.issues[&three].plan.as_ref().map(|p| p.repos.clone()),
        Some(vec![watch()])
    );
    assert_eq!(shown.issues[&three].reviews.len(), 1);
    assert!(shown.notes.contains_key(&note.id));
    let from = Cursor {
        xid: 3,
        position: 0,
    };
    vimes.host.handle(NOW + 1, synced(false)).unwrap();
    vimes.read_rows();
    vimes.commit().expect("vimes commits the reopen");
    let rows = block_on(vimes.store.issue(three.clone())).expect("a read");
    assert!(
        !rows.objects.keys().any(|k| matches!(
            k,
            temet_work_core::ObjectKey::Plan(_) | temet_work_core::ObjectKey::Round(..)
        )),
        "{:?}",
        rows.objects.keys().collect::<Vec<_>>()
    );
    carrot.follow(from);
    assert_eq!(carrot.host.wanted_rows(), [three.clone()].into());
    carrot.read_rows();
    let back = carrot
        .host
        .world()
        .notes
        .get(&note.id)
        .expect("the note is back");
    assert_eq!(back.text, note.text);
    let reopened = &carrot.host.world().issues[&three];
    assert!(reopened.plan.is_none() && reopened.reviews.is_empty());
    assert_eq!(
        carrot.host.world().issues[&three],
        vimes.host.world().issues[&three]
    );
}

fn a_followed_workflow_set_and_step_that_wait_for_their_issues_rows_are_heard() {
    use temet_work_core::model::{IssueStep, IssueWorkflow, StepKind};
    let fake = store();
    let three = issue("3");
    a_done_third(&fake, &lamp_note());
    let (mut vimes, mut carrot) = two(&fake);
    let from = Cursor {
        xid: 3,
        position: 0,
    };
    let workflow = IssueWorkflow {
        agents: Default::default(),
        agents_commit: None,
        issue: three.clone(),
        stages: None,
        planned: false,
        runs: true,
        until: None,
        at_ms: 30,
    };
    let step = IssueStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        base: None,
        base_given: false,
        agent: None,
        issue_text: None,
        corpus: None,
        feedback: None,
        by_loop: None,
        outcome_sent: None,
        issue: three.clone(),
        step: 4,
        stage: "plan".into(),
        seat: None,
        kind: StepKind::Session,
        machine: MachineId::new("morpork"),
        started_ms: NOW + 3,
        ended_ms: None,
        until_ms: Some(NOW + 3 + temet_work_core::model::STEP_LEASE_MS),
        result: None,
        version: 1,
        again: false,
        was: None,
        body: serde_json::Map::new(),
    };
    vimes.host.handle(NOW + 1, synced_three(false)).unwrap();
    vimes.read_rows();
    vimes
        .host
        .handle(
            NOW + 2,
            Event::WorkflowSet {
                workflow: workflow.clone(),
            },
        )
        .unwrap();
    vimes
        .host
        .handle(NOW + 3, Event::StepStarted { step: step.clone() })
        .unwrap();
    vimes
        .commit()
        .expect("vimes commits the reopen, the set and the step");
    let page = block_on(carrot.store.events_after(from, Vec::new(), 1_000)).expect("a read");
    let heard: Vec<serde_json::Value> = carrot
        .shared
        .followed(&mut carrot.host, page)
        .iter()
        .filter_map(temet_work_core::reply::news)
        .map(|r| serde_json::to_value(r).expect("a line"))
        .collect();
    assert_eq!(carrot.host.wanted_rows(), [three.clone()].into());
    assert!(
        !carrot.host.world().workflows.contains_key(&three),
        "the set waits for the rows"
    );
    assert!(
        carrot
            .host
            .world()
            .steps_on(&three)
            .all(|s| s.by_loop.is_some()),
        "the step waits for the rows"
    );
    assert_eq!(
        heard,
        [
            serde_json::json!({"reply": "workflow", "workflows": [{
                "issue": {"project": "watch", "key": "3"},
                "stages": null, "planned": false, "runs": true, "at_ms": 30
            }]}),
            serde_json::to_value(temet_work_core::Reply::Steps {
                steps: vec![step.clone()]
            })
            .expect("a line"),
        ],
        "a set and a step that wait are heard"
    );
    carrot.read_rows();
    assert_eq!(carrot.host.world().workflows.get(&three), Some(&workflow));
    assert_eq!(
        carrot.host.world().steps.get(&(three.clone(), step.step)),
        Some(&step)
    );
}

/// The project's claimant reads its tracker for every issue of the project,
/// so a change to an issue another daemon holds reaches that daemon as the
/// claimant's event, and the holder carries out what it leads to.
fn a_piece_is_recorded_by_its_parents_holder_and_finishes_the_parent_after_restart() {
    use temet_work_core::model::{Plan, Stage};
    use temet_work_core::{Command, Peer, Sender};
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    vimes.turn();
    let file = Command::File {
        labels: Vec::new(),
        project: watch(),
        title: "Wind the lamp".into(),
        body: "Wind it".into(),
        milestone: None,
        depends_on: vec![],
        part_of: Some(issue("2")),
    };
    let person = Sender {
        by: None,
        proof: None,
        peer: Peer::Person,
    };
    assert_eq!(
        carrot.shared.refusal(carrot.host.world(), &person, &file),
        None
    );
    assert!(
        vimes
            .shared
            .refusal(vimes.host.world(), &person, &file)
            .is_some()
    );
    let filed = Event::IssueFiled {
        unlabelled: Vec::new(),
        group: GroupId::new("watch"),
        agent: AgentId::new("refiner-carrot-1"),
        issue: issue("3"),
        title: "Wind the lamp".into(),
        milestone: None,
        unlinked: vec![],
        part_of: Some(issue("2")),
    };
    assert_eq!(
        carrot.host.world().stream(&filed),
        Stream::Issue(issue("2"))
    );
    carrot.host.handle(NOW + 1, filed).unwrap();
    carrot
        .host
        .handle(
            NOW + 2,
            Event::PlanWritten {
                issue: issue("2"),
                plan: Plan::default(),
            },
        )
        .unwrap();
    carrot.commit().unwrap();
    let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
    assert_eq!(loaded.issues[&issue("2")].pieces, [issue("3")]);
    assert_eq!(loaded.issues[&issue("2")].stage, Stage::Ready);
    vimes.follow(Cursor::default());
    vimes.host.handle(NOW + 3, synced_three(true)).unwrap();
    vimes.commit().unwrap();
    drop(carrot);
    let mut carrot = Daemon::start(fake.daemon("carrot"), Wants::of);
    carrot.host.recover(NOW + 4).unwrap();
    assert_eq!(carrot.host.world().issues[&issue("2")].stage, Stage::Done);
    assert!(carrot.host.world().issues[&issue("2")].closed_by_loop);
    carrot.commit().unwrap();
    let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
    assert_eq!(loaded.issues[&issue("2")].stage, Stage::Done);
}

#[test]
fn repository_changes_are_committed_followed_and_resumed_by_a_new_holder() {
    use temet_work_core::repository_change::{Delivery, Detail, Part, Ticket};
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    let project = watch();
    let d = Delivery {
        id: "watch-12-open".into(),
        detail: Detail::Opened(Ticket {
            number: "12".into(),
            milestone: None,
        }),
    };
    let mut sample = vimes
        .host
        .world()
        .sample(&project, Part::Issues, None)
        .expect("owns the project");
    assert!(
        carrot
            .host
            .world()
            .sample(&project, Part::Issues, None)
            .is_none()
    );
    let request = temet_work_core::Request::new(
        None,
        temet_work_core::Command::Emit {
            project: project.clone(),
            detail: d.detail.clone(),
        },
    );
    let person = temet_work::socket::sender_of(&request, &temet_work_core::Peer::Person);
    assert!(
        carrot
            .shared
            .refusal(carrot.host.world(), &person, &request.command)
            .is_some_and(|why| why.contains("vimes"))
    );
    sample.delivery(&d);
    for event in sample.finish() {
        vimes.host.handle(NOW + 1, event).expect("accepts change");
    }
    vimes.commit().expect("the change is kept");
    carrot.follow(Cursor::default());
    assert!(carrot.host.world().delivered(&project, &d.id));
    fake.advance(store::LEASE_MS + 1);
    carrot.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    carrot.turn();
    let repeat = |host: &Host| {
        let mut s = host
            .world()
            .sample(&project, Part::Issues, None)
            .expect("now owns project");
        s.delivery(&d);
        assert!(s.finish().is_empty());
    };
    repeat(&carrot.host);
    drop(vimes);
    drop(carrot);
    let again = Daemon::start(fake.daemon("carrot"), Wants::of);
    repeat(&again.host);
    let page =
        block_on(again.store.repository_changes(project.clone(), None, None)).expect("history");
    assert_eq!(page.changes.len(), 1);
    assert_eq!(page.changes[0].id, d.id);
    let resumed =
        block_on(again.store.repository_changes(project, Some(d.id), None)).expect("resume");
    assert!(resumed.changes.is_empty());
}

fn a_sync_by_the_projects_claimant_reaches_the_daemon_holding_the_issue() {
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    assert_eq!(carrot.starts(), ["start a refiner on watch#2"]);
    carrot
        .host
        .handle(NOW + 1, refiner("refiner-carrot-1", "2"))
        .unwrap();
    carrot.commit().expect("carrot commits its own issue");
    let from = Cursor {
        xid: 2,
        position: 0,
    };
    vimes.follow(from);
    vimes
        .host
        .handle(
            NOW + 2,
            Event::IssueSynced {
                labels: None,
                issue: issue("2"),
                title: "Gaspode's lamp 2, mended".into(),
                milestone: None,
                depends_on: vec![],
                order: 2,
                from_outside: false,
                closed: true,
            },
        )
        .unwrap();
    assert_eq!(vimes.host.logged().len(), 1, "vimes writes the sync");
    vimes.commit().expect("vimes commits the sync");
    carrot.follow(from);
    let two = &carrot.host.world().issues[&issue("2")];
    assert_eq!(two.title, "Gaspode's lamp 2, mended");
    assert_eq!(
        carrot.stops.asked(),
        [AgentId::new("refiner-carrot-1")],
        "carrot carries out what the close leads to for its refiner"
    );
    let before = block_on(fake.load()).expect("a load");
    assert_ne!(
        World::from_loaded(before, Default::default()).issues[&issue("2")].title,
        "Gaspode's lamp 2, mended",
        "vimes wrote no row of carrot's issue"
    );
    carrot
        .commit()
        .expect("carrot commits the rows the sync changed");
    let after = World::from_loaded(block_on(fake.load()).expect("a load"), Default::default());
    assert_eq!(after.issues[&issue("2")].title, "Gaspode's lamp 2, mended");
}

/// A sync the project's claimant commits while the daemon holding the issue is
/// stopped reaches that daemon when it starts again under its name.
fn a_sync_committed_while_the_issues_holder_is_stopped_reaches_it_when_it_starts_again() {
    use temet_work_core::version::{Guard, Target};
    use temet_work_core::{Command, Peer, Reply, Request};

    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    assert_eq!(carrot.starts(), ["start a refiner on watch#2"]);
    carrot
        .commit()
        .expect("carrot's first commit says where its reader stands");
    let target = Target::Issue { issue: issue("2") };
    let version = |daemon: &Daemon| {
        temet_work_core::version::version(daemon.host.world(), None, &target).unwrap()
    };
    let old = version(&carrot);
    let original = carrot.host.world().issues[&issue("2")].title.clone();
    vimes.turn();
    for title in ["Gaspode's lamp 2, mended", &original] {
        vimes
            .host
            .handle(
                NOW + 2,
                Event::IssueSynced {
                    labels: None,
                    issue: issue("2"),
                    title: title.into(),
                    milestone: None,
                    depends_on: vec![],
                    order: 2,
                    from_outside: false,
                    closed: false,
                },
            )
            .unwrap();
        vimes.commit().expect("vimes commits the sync");
        let before = version(&carrot);
        carrot.follow(Cursor::default());
        assert_eq!(carrot.host.world().issues[&issue("2")].title, title);
        assert_ne!(version(&carrot), before, "{title}");
    }
    let continuous = version(&carrot);
    drop(carrot);
    let stale = World::from_loaded(block_on(fake.load()).expect("a load"), Default::default());
    assert_eq!(
        temet_work_core::version::version(&stale, None, &target).unwrap(),
        old,
        "the row kept its old version"
    );

    let mut carrot = Daemon::start(fake.daemon("carrot"), Wants::of);
    assert_counts_once(&carrot, &fake);
    assert!(carrot.shared.claims().issues.contains(&issue("2")));
    assert_eq!(carrot.host.world().issues[&issue("2")].title, original);
    assert_eq!(version(&carrot), continuous);
    assert_eq!(
        temet_work::socket::answer(
            &mut carrot.host,
            NOW + 3,
            &Request::new(
                None,
                Command::Move {
                    issue: issue("2"),
                    stage: "new".into(),
                    guard: Guard {
                        expect: Some(old),
                        force: false
                    }
                }
            ),
            &Peer::Person,
        )
        .unwrap(),
        Reply::version_refused(temet_work_core::version::Refusal {
            why: "the record changed since it was read".into(),
            current: Some(continuous.clone()),
        })
    );
    carrot.commit().expect("carrot writes the row");
    let after = World::from_loaded(block_on(fake.load()).expect("a load"), Default::default());
    assert_eq!(
        temet_work_core::version::version(&after, None, &target).unwrap(),
        continuous
    );
}

/// Commits Carrot's list of its machine, on its own origin, once at each of `times`.
fn carrot_lists(fake: &Fake, times: &[u64]) {
    let mut carrot = Daemon::start(fake.daemon("carrot"), |_| Wants::default());
    assert!(!carrot.shared.claims().global);
    assert_counts_once(&carrot, fake);
    for at in times {
        let listed = Event::MachineListed {
            machine: MachineId::new("carrot"),
            listing: Default::default(),
        };
        carrot.host.handle(*at, listed).expect("listed");
    }
    carrot.commit().expect("kept on its own origin");
    assert!(carrot.host.settled(), "the count is not Carrot's to write");
}

/// A store with the count Vimes left when it stopped, holding the global claim, and two
/// events Carrot committed at once since.
fn written_past() -> (Fake, u64) {
    let fake = store();
    let mut vimes = Daemon::start(fake.daemon("vimes"), |_| Wants::default());
    vimes.host.handle(NOW + 1, Event::Held).expect("held");
    vimes.commit().expect("kept");
    let count = fake.events().len() as u64;
    carrot_lists(&fake, &[NOW + 2, NOW + 3]);
    assert_eq!(fake.events().len() as u64, count + 2);
    (fake, count)
}

/// What others commit while the global claimant is stopped is told by the replay,
/// excuses no other difference, and is counted by the claimant's first commit.
fn events_committed_past_the_stopped_global_claimant_are_counted_when_it_returns() {
    use temet_work_core::model::{Check, Plan};
    use temet_work_core::{Batch, Object, ObjectKey};

    let replay = |fake: &Fake| block_on(store::history::verify(fake, Default::default()));
    let rows = |fake: &Fake| {
        let held = block_on(fake.load()).expect("a load").objects;
        match (held.get(&ObjectKey::Applied), held.get(&ObjectKey::AsOf)) {
            (Some(Object::Applied(n)), Some(Object::AsOf(Some(at)))) => (*n, *at),
            other => panic!("{other:?}"),
        }
    };
    let set = |fake: &Fake, count, at| {
        let mut batch = Batch::default();
        batch.changes.put.extend([
            (ObjectKey::Applied, Object::Applied(count)),
            (ObjectKey::AsOf, Object::AsOf(Some(at))),
        ]);
        block_on(fake.commit(vec![batch])).expect("the rows are set");
    };
    let start = |fake: &Fake| Daemon::start(fake.daemon("vimes"), |_| Wants::default());

    let (fake, count) = written_past();
    let both = vec!["Applied", "AsOf"];
    for (case, stored, at, differs) in [
        ("as left", count, NOW + 1, vec![]),
        ("too low", count - 1, NOW + 1, both.clone()),
        ("too high", count + 3, NOW + 1, both.clone()),
        ("the time of a later event", count, NOW + 2, both.clone()),
        ("inside a commit", count + 1, NOW + 2, both),
        ("a low count alone", count, NOW + 3, vec!["Applied"]),
        ("an old time alone", count + 2, NOW + 1, vec!["AsOf"]),
        ("as left again", count, NOW + 1, vec![]),
    ] {
        set(&fake, stored, at);
        let found = replay(&fake).expect("a replay");
        assert_eq!(found.differs, differs, "{case}");
        assert_eq!(found.agrees(), differs.is_empty(), "{case}");
        assert_eq!(found.behind.len(), if differs.is_empty() { 2 } else { 0 });
    }

    carrot_lists(&fake, &[]);
    assert_eq!(rows(&fake), (count, NOW + 1), "not Carrot's to write");
    let mut vimes = start(&fake);
    assert!(!vimes.host.settled(), "the count waits for a batch");
    vimes.commit().expect("a commit with no event");
    assert!(vimes.host.settled());
    assert_eq!(fake.events().len() as u64, count + 2);
    assert_eq!(rows(&fake), (count + 2, NOW + 3));
    let found = replay(&fake).expect("a replay");
    assert!(found.agrees() && found.behind.is_empty(), "{found:?}");

    carrot_lists(&fake, &[NOW + 4]);
    let found = replay(&fake).expect("a replay");
    assert!(found.agrees(), "{found:?}");
    assert_eq!(
        found.behind,
        [
            format!("Applied ({} of {})", count + 2, count + 3),
            "AsOf".into()
        ]
    );

    vimes.follow(Cursor::default());
    vimes.host.handle(NOW + 5, Event::Resumed).expect("resumed");
    vimes.commit().expect("kept");
    let total = fake.events().len() as u64;
    assert_eq!(rows(&fake), (total, NOW + 5));
    drop(vimes);
    set(&fake, total - 2, NOW + 5);
    let found = replay(&fake).expect("a replay");
    assert_eq!(
        found.differs,
        ["Applied"],
        "a low count after its own event"
    );
    start(&fake).commit().expect("a commit with no event");
    assert_eq!(fake.events().len() as u64, total);
    assert_eq!(rows(&fake), (total, NOW + 5));
    assert!(replay(&fake).expect("a replay").agrees());

    let (fake, _) = written_past();
    fake.lose("MachineListed");
    let found = replay(&fake).expect("a replay");
    assert!(found.behind.is_empty() && !found.agrees(), "{found:?}");
    assert!(found.missing[0].contains("origin carrot"), "{found:?}");

    let closed_after = |done: Event| {
        let fake = store();
        let mut lone = Host::new(store::tests::loaded(&fake).unwrap(), Vec::new());
        for e in [synced_three(false), done, synced_three(true)] {
            lone.handle(NOW, e).expect("an event");
        }
        block_on(fake.commit(vec![lone.take_batch()])).expect("a commit");
        fake
    };
    let fake = closed_after(Event::PlanWritten {
        issue: issue("3"),
        plan: Plan {
            checks: vec![Check::new("the lamp burns", "a look at midnight")],
            ..Plan::default()
        },
    });
    fake.lose("PlanWritten");
    let found = replay(&fake).expect("a replay");
    assert!(
        found.pruned.is_empty() && found.missing[0].contains("issue watch#3"),
        "a done issue with no pruned agent: {found:?}"
    );

    let fake = closed_after(refiner("refiner-3", "3"));
    let key = ObjectKey::Agent(AgentId::new("refiner-3"));
    let held = block_on(store::contract::whole(&fake)).expect("a load");
    let mut row = held.objects[&key].clone();
    if let Object::Agent(agent) = &mut row {
        agent.heard += 7;
    }
    let mut edited = Batch::default();
    edited.changes.put.insert(key.clone(), row);
    block_on(fake.commit(vec![edited])).expect("the row is set");
    let found = replay(&fake).expect("a replay");
    assert_eq!(
        found.differs,
        [format!("{key:?}")],
        "no event of the issue is gone"
    );

    let (fake, _) = written_past();
    fake.write_unread(&Stream::Origin("carrot".into()), "Boiled");
    let why = replay(&fake).expect_err("unread");
    assert!(why.0.contains("Boiled"), "{why}");
}

/// Fails unless `daemon` counts each event the store or its next batch holds once.
fn assert_counts_once(daemon: &Daemon, fake: &Fake) {
    let events = fake.events().len() + daemon.host.logged().len();
    assert_eq!(daemon.host.world().applied, events as u64);
}

/// A warm session that is ready, as the events of its start and end leave it.
fn warmed(daemon: &mut Daemon, id: &str, at: u64) {
    use temet_work_core::warm::{Phase, Session, Spec};
    let starting = Session {
        spec: Spec {
            project: watch(),
            stage: "plan".into(),
            machine: MachineId::new("morpork"),
            runtime: "hex".into(),
            account: None,
            model: None,
            effort: None,
            source: String::new(),
        },
        id: id.into(),
        runner: "clacks".into(),
        folder: "/srv/watch/readers".into(),
        started_ms: at,
        terminal: None,
        phase: Phase::Starting,
    };
    let ready = Session {
        phase: Phase::Ready,
        ..starting.clone()
    };
    for session in [starting, ready] {
        daemon.host.handle(at, session.event()).expect("a change");
    }
}

/// An agent that cannot fork its stage's warm session, on an issue whose holder is not the
/// project's, while the project's holder is stopped: every daemon that starts or loads again
/// finds the session out of use, and only the project's holder writes that, once.
fn a_fork_that_failed_while_the_projects_holder_is_stopped_retires_its_warm_session() {
    use temet_work_core::settings::{Scope, Value};
    use temet_work_core::warm::{Phase, State, Warm};

    let kept = |w: &World| w.warm.values().next().cloned().expect("a warm session");
    let failed = |warm: &Warm| match warm.session.as_ref().map(|s| &s.phase) {
        Some(Phase::Failed { why, at_ms }) => Some((why.clone(), *at_ms)),
        _ => None,
    };
    for (at_once, done) in [(false, false), (true, false), (false, true), (true, true)] {
        let fake = store();
        let stored = || {
            kept(&World::from_loaded(
                block_on(fake.load()).expect("a load"),
                Default::default(),
            ))
        };
        let (mut vimes, mut carrot) = two(&fake);
        let on = Event::SettingSet {
            scope: Scope::Project(watch()),
            role: None,
            key: "warm".into(),
            value: Value::Flag(true),
            by: "file".into(),
        };
        vimes.host.handle(NOW, on).unwrap();
        vimes.host.handle(NOW, synced_three(true)).unwrap();
        warmed(&mut vimes, "warm-1", NOW);
        vimes.commit().expect("the project's holder writes it");
        carrot.follow(Cursor::default());
        let ready = stored();
        assert_eq!(failed(&ready), None);
        drop(vimes);

        let agent = AgentId::new("refiner-carrot-1");
        let (why, warm) = ("no transcript".to_string(), "warm-1".to_string());
        let mut events = vec![refiner(&agent.0, "2")];
        if at_once {
            events.extend([
                Event::SessionForked {
                    agent: agent.clone(),
                    warm,
                },
                Event::AgentNotStarted {
                    agent: agent.clone(),
                    why,
                },
            ]);
        } else {
            events.push(Event::SessionNotForked {
                agent: agent.clone(),
                warm,
                why,
            });
        }
        if done {
            events.push(Event::AgentChanged {
                agent: agent.clone(),
                state: temet_work_core::model::AgentState::Ended,
                lost: false,
            });
            events.extend([
                Event::IssueFiled {
                    unlabelled: Vec::new(),
                    group: GroupId::new("watch"),
                    agent: agent.clone(),
                    issue: issue("3"),
                    title: "Gaspode's lamp 3".into(),
                    milestone: None,
                    unlinked: vec![],
                    part_of: Some(issue("2")),
                },
                Event::PlanWritten {
                    issue: issue("2"),
                    plan: temet_work_core::model::Plan::default(),
                },
            ]);
        }
        for e in events {
            carrot.host.handle(NOW + 5, e).unwrap();
        }
        if done {
            carrot.host.recover(NOW + 6).unwrap();
        }
        let live = kept(carrot.host.world());
        assert!(failed(&live).is_some_and(|(_, at)| at == NOW + 5));
        carrot.commit().expect("the issue's holder writes its rows");
        assert_eq!(stored(), ready, "the project's row is not its to write");

        let mut carrot = Daemon::start(fake.daemon("carrot"), Wants::of);
        assert!(!carrot.shared.claims().projects.contains(&watch()));
        assert_eq!(
            kept(carrot.host.world()),
            live,
            "another daemon starts again"
        );
        carrot.commit().expect("a commit");
        assert_eq!(stored(), ready);

        let mut vimes = Daemon::start(fake.daemon("vimes"), Wants::of);
        assert!(vimes.shared.claims().projects.contains(&watch()));
        let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
        let stage = loaded.issues[&issue("2")].stage;
        assert_eq!(stage == temet_work_core::model::Stage::Done, done);
        assert_eq!(
            loaded.agents.contains_key(&agent),
            !done,
            "a load leaves it out"
        );
        assert_eq!(loaded.fork_failures[&issue("2")].len(), 1);
        let check = |vimes: &Daemon| {
            let world = vimes.host.world();
            assert_eq!(kept(world), live, "as if it had followed the failure");
            assert_eq!(
                world.agents, loaded.agents,
                "no agent's end is applied again"
            );
            assert_eq!(world.launches, loaded.launches);
            assert!(vimes.host.logged().is_empty(), "and nothing is logged");
            assert!(vimes.stops.asked().is_empty());
            let view = vimes.host.view();
            let line = view.projects[0].warm.iter().find(|l| l.stage == "plan");
            assert_eq!(line.expect("a line").state, State::Cold);
        };
        check(&vimes);
        let again = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
        assert_eq!(failed(&kept(&again)), None, "the store still says ready");
        let _ = vimes.host.reload(again);
        check(&vimes);
        vimes.commit().expect("the project's holder writes the row");
        assert_eq!(stored(), live);
        drop(vimes);

        let mut vimes = Daemon::start(fake.daemon("vimes"), Wants::of);
        assert_eq!(
            kept(vimes.host.world()),
            live,
            "a second start changes nothing"
        );
        warmed(&mut vimes, "warm-2", NOW + 9);
        vimes.commit().expect("a newer session");
        assert!(
            vimes.host.world().fork_failures.is_empty(),
            "the old one is dropped"
        );
        let newer = stored();
        assert_eq!(failed(&newer), None);
        drop(vimes);
        let mut vimes = Daemon::start(fake.daemon("vimes"), Wants::of);
        assert_eq!(
            kept(vimes.host.world()),
            newer,
            "an old failure is not the newer one's"
        );
        let late = [
            Event::SessionNotForked {
                agent: agent.clone(),
                warm: "warm-1".into(),
                why: "late".into(),
            },
            Event::AgentNotStarted {
                agent: agent.clone(),
                why: "late".into(),
            },
        ];
        for e in &late {
            vimes.host.follow(NOW + 10, e).unwrap();
        }
        assert_eq!(kept(vimes.host.world()), newer);
        assert!(vimes.host.world().fork_failures.is_empty());
        vimes.commit().expect("a commit");
        let mut carrot = Daemon::start(fake.daemon("carrot"), Wants::of);
        assert_eq!(kept(carrot.host.world()), newer);
        assert!(carrot.host.world().fork_failures.is_empty());
        carrot.commit().expect("a commit");
        let end = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
        assert_eq!(kept(&end), newer);
        assert_eq!(
            end.fork_failures.is_empty(),
            !done,
            "an open issue's holder drops its row, and a done issue has none"
        );
        let host = Host::new(end, Vec::new());
        assert_eq!(kept(host.world()), newer, "a row left over changes nothing");
        assert!(host.world().fork_failures.is_empty());
    }
}

/// A sync the daemon holding the issue followed is applied again when its next
/// commit fails and it loads the store again, as `recover` does.
fn a_sync_followed_before_a_failed_commit_is_applied_again_after_the_reload() {
    let fake = store();
    let (mut vimes, mut carrot) = two(&fake);
    assert_eq!(carrot.starts(), ["start a refiner on watch#2"]);
    carrot
        .commit()
        .expect("carrot says where its reader stands");
    vimes.turn();
    vimes
        .host
        .handle(
            NOW + 2,
            Event::IssueSynced {
                labels: None,
                issue: issue("2"),
                title: "Gaspode's lamp 2, mended".into(),
                milestone: None,
                depends_on: vec![],
                order: 2,
                from_outside: false,
                closed: false,
            },
        )
        .unwrap();
    vimes.commit().expect("vimes commits the sync");
    carrot.follow(Cursor {
        xid: 2,
        position: 0,
    });
    assert_eq!(
        carrot.host.world().issues[&issue("2")].title,
        "Gaspode's lamp 2, mended"
    );
    let loaded = block_on(fake.load()).expect("a load");
    carrot.shared.loaded(&loaded.after);
    let last = Shared::last_followed("carrot", &loaded.after.facts).expect("a stamp");
    let world = World::from_loaded(loaded, Default::default());
    let _ = carrot.host.reload(world);
    carrot.host.rows_left_in_store();
    assert_ne!(
        carrot.host.world().issues[&issue("2")].title,
        "Gaspode's lamp 2, mended"
    );
    let page = block_on(
        carrot
            .store
            .events_after(last, vec!["IssueSynced".into()], 1_000),
    )
    .expect("a read");
    carrot.shared.missed(carrot.host.world(), page);
    carrot.shared.catch_up(&mut carrot.host);
    assert_counts_once(&carrot, &fake);
    assert_eq!(
        carrot.host.world().issues[&issue("2")].title,
        "Gaspode's lamp 2, mended"
    );
}

fn a_daemon_that_took_a_claim_over_commits_on_what_it_followed_with_no_reload() {
    use std::time::Duration;
    use temet_work::Keep;
    use temet_work::daemon::{Daemon as Loop, Input, now_ms};
    use temet_work::socket::Pending;
    use temet_work_core::model::IssueWorkflow;
    use temet_work_core::{Command, Peer, Reply, Request};

    let fake = store();
    let one = issue("1");
    let mut vimes = Daemon::start(fake.daemon("vimes"), |w| Wants {
        open: vec![issue("1")],
        ..Wants::of(w)
    });
    let handle = fake.daemon("carrot");
    let store: Arc<dyn Store> = Arc::new(handle.clone());
    let loaded = block_on(store.load()).expect("a load");
    let after = loaded.after.clone();
    let world = World::from_loaded(loaded, Default::default());
    let mut claimer = Claimer::new(Arc::clone(&store), clock);
    block_on(claimer.turn(&Wants::of(&world))).expect("claims");
    let set = |at_ms| IssueWorkflow {
        agents: Default::default(),
        agents_commit: None,
        issue: one.clone(),
        stages: None,
        planned: false,
        runs: true,
        until: None,
        at_ms,
    };
    vimes
        .host
        .handle(NOW + 1, Event::WorkflowSet { workflow: set(10) })
        .unwrap();
    vimes
        .commit()
        .expect("vimes commits the first issue's workflow");
    fake.advance(store::LEASE_MS + 1);
    block_on(claimer.turn(&Wants::of(&world))).expect("a turn");
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    let claims = block_on(claimer.turn(&Wants::of(&world))).expect("a turn");
    assert!(claims.issues.contains(&one), "{claims:?}");

    let mut host = Host::new(world.clone(), Vec::new());
    host.rows_left_in_store();
    host.set_claims(Some(claims.clone()));
    let mut shared = Shared::new(claimer, claims, after, &world);
    let page = block_on(store.events_after(shared.from(), Vec::new(), 1_000)).expect("a read");
    shared.followed(&mut host, page);
    assert_eq!(host.world().workflows.get(&one), Some(&set(10)));
    let mut daemon = Loop::new(host, Keep::store(Arc::new(handle.clone())), now_ms);
    daemon.share(shared);
    let inbox = daemon.inbox();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .expect("runtime");
        let _ = runtime.block_on(daemon.run());
    });
    let send = |command| {
        let request = Request {
            client_id: None,
            by: None,
            secret: None,
            relayed: false,
            read_only: false,
            person: None,
            command,
        };
        let (pending, reply) = Pending::new(request, Peer::Person);
        inbox
            .blocking_send(Input::Request(Box::new(pending)))
            .expect("the loop takes it");
        reply.recv_timeout(Duration::from_secs(2)).expect("a reply")
    };
    assert_eq!(
        send(Command::Workflow {
            issue: Some(one.clone()),
            project: None,
        }),
        Reply::Workflow {
            workflows: vec![set(10)],
        }
    );
    let kept = send(Command::SetWorkflow {
        force: false,
        issue: one.clone(),
        stages: None,
        planned: false,
        runs: false,
        until: None,
        at_ms: 20,
        expect: Some(10),
    });
    assert_eq!(
        kept,
        Reply::Applied {
            text: "the workflow of watch#1 is kept".into(),
            version: temet_work_core::version::Version::Revision(20),
        }
    );
    let last = block_on(
        vimes
            .store
            .events_after(Cursor::default(), Vec::new(), 1_000),
    )
    .expect("a read")
    .events
    .into_iter()
    .rfind(|f| !matches!(f.event, Event::NoticeChanged { .. }))
    .expect("the events");
    assert_eq!(
        (last.stream, last.daemon.as_str(), last.event),
        (
            Stream::Issue(one.clone()),
            "carrot",
            Event::WorkflowSet {
                workflow: IssueWorkflow {
                    runs: false,
                    ..set(20)
                }
            }
        )
    );
    assert_eq!(handle.loads(), 1, "carrot loaded only at its start");
}

fn progressing_on_one_daemon_reaches_its_peer_without_a_second_origin_notice() {
    use temet_work::daemon::{Daemon as Loop, Input};
    use temet_work::socket::Pending;
    use temet_work::writer::Keep;
    use temet_work_core::follow::{CommandProgress, CommandState};
    use temet_work_core::{Command, Peer, Reply, Request};
    let store = store();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_time()
        .build()
        .unwrap();
    let fake = |name| Daemon::start(store.daemon(name), Wants::of);
    let start = |daemon: Daemon| {
        let mut real = Loop::new(daemon.host, Keep::store(daemon.store), clock);
        real.share(daemon.shared);
        let progress = real.views().progress();
        let inbox = real.inbox();
        runtime.spawn(real.run());
        (inbox, progress)
    };
    let (first, mut local) = start(fake("vimes"));
    let (second, mut remote) = start(fake("carrot"));
    runtime.block_on(async {
        for daemon in [&first, &second] {
            let (pending, reply) = Pending::new(Request::new(None, Command::Status), Peer::Person);
            daemon
                .send(Input::Request(Box::new(pending)))
                .await
                .unwrap();
            assert!(
                reply
                    .recv_timeout(std::time::Duration::from_secs(1))
                    .is_ok()
            );
        }
        store.hold();
        let mut request = Request::new(None, Command::Hold);
        request.client_id = Some("vimes-4".into());
        let (pending, reply) = Pending::new(request, Peer::Person);
        first.send(Input::Request(Box::new(pending))).await.unwrap();
        for state in [CommandState::Pending, CommandState::Done] {
            if state == CommandState::Done {
                store.release();
            }
            for stream in [&mut local, &mut remote] {
                let line = tokio::time::timeout(std::time::Duration::from_secs(1), stream.recv())
                    .await
                    .unwrap()
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    serde_json::from_str::<Reply>(&line).unwrap(),
                    Reply::Progress {
                        progress: CommandProgress {
                            id: "vimes-4".into(),
                            state: state.clone()
                        },
                    }
                );
            }
        }
        assert!(matches!(
            reply.recv_timeout(std::time::Duration::from_secs(1)),
            Ok(Reply::Done { .. })
        ));
        assert!(local.try_recv().is_err());
        assert!(remote.try_recv().is_err());
        assert_eq!(store.progress_calls(), 2);

        store.hold();
        let mut request = Request::new(None, Command::Resume);
        request.client_id = Some("vimes-5".into());
        let (pending, reply) = Pending::new(request, Peer::Person);
        first.send(Input::Request(Box::new(pending))).await.unwrap();
        let notice = |state| Reply::Progress {
            progress: CommandProgress {
                id: "vimes-5".into(),
                state,
            },
        };
        for stream in [&mut local, &mut remote] {
            let line = tokio::time::timeout(std::time::Duration::from_secs(1), stream.recv())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(
                serde_json::from_str::<Reply>(&line).unwrap(),
                notice(CommandState::Pending)
            );
        }
        assert_eq!(store.progress_calls(), 3);
        store.fail_progress(2);
        store.release();
        assert!(matches!(
            reply.recv_timeout(std::time::Duration::from_secs(1)),
            Ok(Reply::Done { .. })
        ));
        let line = tokio::time::timeout(std::time::Duration::from_secs(1), local.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Reply>(&line).unwrap(),
            notice(CommandState::Done)
        );
        for stream in [&mut local, &mut remote] {
            assert!(
                tokio::time::timeout(std::time::Duration::from_secs(1), stream.recv())
                    .await
                    .unwrap()
                    .unwrap()
                    .is_none(),
                "the relay invalidates both feeds without a new command"
            );
        }
        assert_eq!(
            store.progress_calls(),
            6,
            "pending, lost terminal, failed gap, recovered gap"
        );
        first.send(Input::Closed).await.unwrap();
        second.send(Input::Closed).await.unwrap();
    });
}

#[test]
fn two_daemons_on_one_store_follow_each_others_events() {
    each::cases!(
        progressing_on_one_daemon_reaches_its_peer_without_a_second_origin_notice,
        two_daemons_each_work_their_own_issues_and_apply_each_others_events_once,
        an_event_this_build_cannot_read_pauses_its_project_and_is_not_passed,
        a_followed_workflow_set_is_heard_when_newer_and_not_when_older,
        a_done_issue_another_daemon_reopens_comes_back_with_the_rows_its_store_keeps,
        a_followed_workflow_set_and_step_that_wait_for_their_issues_rows_are_heard,
        a_piece_is_recorded_by_its_parents_holder_and_finishes_the_parent_after_restart,
        a_sync_by_the_projects_claimant_reaches_the_daemon_holding_the_issue,
        a_sync_committed_while_the_issues_holder_is_stopped_reaches_it_when_it_starts_again,
        a_sync_followed_before_a_failed_commit_is_applied_again_after_the_reload,
        events_committed_past_the_stopped_global_claimant_are_counted_when_it_returns,
        a_fork_that_failed_while_the_projects_holder_is_stopped_retires_its_warm_session,
    );
}

#[test]
fn daemons_on_several_machines_each_work_what_their_own_file_lists() {
    each::cases!(
        machines::both_hold_what_either_file_lists_whichever_starts_first_or_again,
        machines::a_project_on_both_machines_is_shared_and_worked_where_it_is_claimed,
        machines::an_older_store_goes_on_under_the_machines_name_and_is_written_once,
        a_newer_build_records_the_model_rule_once_and_keeps_the_steps_taken_before_it,
        machines::a_lone_daemon_records_no_home_and_keeps_its_checkout_over_ssh,
    );
}

#[test]
fn two_daemons_on_one_store_hold_and_hand_over_claims() {
    each::cases!(
        a_daemon_whose_renewals_stop_pauses_and_goes_on_after_the_next,
        one_project_claim_commits_the_request_after_a_handover,
        a_claim_moves_after_thirty_seconds_lapsed_and_the_old_holder_writes_nothing,
        the_project_holder_uses_the_global_schedule_until_it_loses_the_claim,
        a_renewal_without_the_issues_claim_stops_the_old_holders_agents_there,
        a_start_refused_for_its_machine_file_leaves_no_claim,
        a_command_without_the_person_token_is_refused_for_that_before_the_claim,
        a_setting_sent_to_a_daemon_without_the_global_claim_is_refused_naming_the_holder,
        unchanged_workflows_still_guard_the_commit,
        a_daemon_that_took_a_claim_over_commits_on_what_it_followed_with_no_reload,
    );
}

fn the_project_holder_uses_the_global_schedule_until_it_loses_the_claim() {
    use temet_work::config::Config;
    let text = "[[project]]\nid='watch'\nrepo='fake:ankh-morpork/watch'\npath='/srv/watch'\n[[schedule]]\nproject='watch'\nname='bells'\nevery='hour'\nrun='ring'";
    let drum = "[[schedule]]\nproject='watch'\nname='drum'\nevery='2h'\nrun='sound'";
    let config = Config::parse(&format!("{text}\n{drum}")).unwrap();
    let remaining = Config::parse(&format!(
        "{}{drum}",
        text.split_once("[[schedule]]").unwrap().0
    ))
    .unwrap();
    let fake = store();
    let mut global = Daemon::start(fake.daemon("vimes"), |_| Wants::default());
    let mut owner = Daemon::start(fake.daemon("carrot"), Wants::of);
    global.turn();
    assert!(global.shared.claims().global && global.shared.claims().projects.is_empty());
    assert!(!owner.shared.claims().global && owner.shared.claims().projects.contains(&watch()));
    let bells = Bells::default();
    owner.host = Host::new(owner.host.world().clone(), vec![Box::new(bells.clone())]).defer();
    let publish = |host: &mut Host, conf: &Config| {
        let event = conf
            .events(host.world())
            .into_iter()
            .find(|e| matches!(e, Event::PersonalSchedulesSet { .. }))
            .unwrap();
        host.handle(1, event).unwrap();
    };
    publish(&mut global.host, &config);
    global.commit().unwrap();
    owner.follow(owner.shared.from());
    assert_eq!(owner.host.world().personal_schedules, config.schedules);
    publish(
        &mut owner.host,
        &Config::parse(&text.replace("hour", "30m")).unwrap(),
    );
    assert_eq!(owner.host.world().personal_schedules, config.schedules);
    assert!(owner.host.logged().is_empty());
    let mut initial = owner.host.flush(1).unwrap().batch;
    owner.shared.mark(&mut initial);
    block_on(owner.store.commit(vec![initial])).unwrap();
    global.follow(global.shared.from());

    let mut stale = owner.host.flush(3_600_000).unwrap();
    assert_eq!(stale.jobs.len(), 1);
    owner.shared.mark(&mut stale.batch);
    assert!(!stale.batch.writes().contains(&Stream::Global));
    publish(&mut global.host, &remaining);
    global.commit().unwrap();
    let why = block_on(owner.store.commit(vec![stale.batch])).unwrap_err();
    assert!(why.0.contains("stale") && why.0.contains("global"), "{why}");
    drop(stale.jobs);
    assert!(bells.0.lock().unwrap().is_empty());
    let loaded = block_on(owner.store.load()).unwrap();
    owner.shared.loaded(&loaded.after);
    let world = World::from_loaded(loaded, Default::default());
    assert_eq!(global.host.world().schedule_queues, world.schedule_queues);
    let _ = owner.host.reload(world);
    let mut next = owner.host.flush(7_200_000).unwrap();
    owner.shared.mark(&mut next.batch);
    block_on(owner.store.commit(vec![next.batch])).unwrap();
    assert_eq!(next.jobs.len(), 1);
    for job in next.jobs {
        owner.host.settle(7_200_000, job.run()).unwrap();
    }
    global.follow(global.shared.from());
    let loaded = World::from_loaded(block_on(fake.load()).unwrap(), Default::default());
    assert_eq!(global.host.world().schedule_queues, loaded.schedule_queues);
    assert_eq!(owner.host.world().schedule_queues, loaded.schedule_queues);
    let queue = &loaded.schedule_queues[&watch()];
    assert!(!queue.entries.contains_key("bells"));
    assert_eq!(queue.entries["drum"].active.len(), 1);
    assert!(queue.entries["drum"].active.contains_key(&queue.serial));
    assert_eq!(
        std::mem::take(&mut *bells.0.lock().unwrap()),
        [("drum".to_string(), queue.serial)]
    );

    publish(&mut global.host, &config);
    global.commit().unwrap();
    owner.follow(owner.shared.from());
    let mut due = owner.host.flush(10_800_000).unwrap();
    assert_eq!(due.jobs.len(), 1);
    owner.shared.mark(&mut due.batch);
    fake.expire(&Stream::Project(watch()));
    global.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    global.turn();
    assert!(global.shared.claims().projects.contains(&watch()));
    assert!(block_on(owner.store.commit(vec![due.batch])).is_err());
    drop(due.jobs);
    assert!(bells.0.lock().unwrap().is_empty());
    let mut next = Host::new(global.host.world().clone(), vec![Box::new(bells.clone())]).defer();
    let mut due = next.flush(10_800_000).unwrap();
    global.shared.mark(&mut due.batch);
    block_on(global.store.commit(vec![due.batch])).unwrap();
    assert_eq!(due.jobs.len(), 1);
    for job in due.jobs {
        next.settle(10_800_000, job.run()).unwrap();
    }
    assert_eq!(bells.0.lock().unwrap().len(), 1);
    assert!(next.flush(10_800_000).unwrap().jobs.is_empty());
}

fn unchanged_workflows_still_guard_the_commit() {
    use temet_work::socket::{answer, sender_of};
    use temet_work_core::workflow::{Edit, Member};
    use temet_work_core::{Command, Peer, Reply, Request};
    for case in ["noop", "foreign", "stale", "stale noop"] {
        let fake = store();
        let mut owner = Daemon::start(fake.daemon("vimes"), Wants::of);
        let later = Stream::Issue(issue("2"));
        let mut sync = setup().remove(2);
        if let Event::IssueSynced { depends_on, .. } = &mut sync {
            depends_on.push(issue("2"));
        }
        owner.host.handle(NOW, sync).unwrap();
        let edit = Edit {
            issue: issue("1"),
            runs: false,
            chain: true,
            stop: Default::default(),
        };
        let noop = case.ends_with("noop");
        let change = |id, at_ms| Event::WorkflowSet {
            workflow: temet_work_core::model::IssueWorkflow {
                issue: id,
                agents: Default::default(),
                agents_commit: None,
                stages: None,
                planned: false,
                runs: false,
                until: None,
                at_ms,
            },
        };
        owner.host.handle(NOW, change(issue("2"), 5)).unwrap();
        if noop {
            owner.host.handle(NOW, change(issue("1"), 5)).unwrap();
        }
        owner.commit().unwrap();
        let original = owner.host.world().workflows.clone();
        let req = Request::new(
            None,
            Command::ApplyWorkflow {
                edit,
                force: false,
                members: vec![
                    Member {
                        issue: issue("1"),
                        expect: Some(if noop { 5 } else { 0 }),
                    },
                    Member {
                        issue: issue("2"),
                        expect: Some(5),
                    },
                ],
            },
        );
        let sender = sender_of(&req, &Peer::Person);
        assert_eq!(
            owner
                .shared
                .refusal(owner.host.world(), &sender, &req.command),
            None
        );
        let result = answer(&mut owner.host, NOW, &req, &Peer::Person).unwrap();
        assert!(
            matches!(result, Reply::Workflow {ref workflows} if workflows.len()==2),
            "{case}: {result:?}"
        );
        let mut batch = owner.host.take_batch();
        owner.shared.mark(&mut batch);
        assert!(!batch.is_empty(), "{case}");
        assert!(batch.owners.contains(&later) && batch.applied.contains_key(&later));
        assert_eq!(batch.events.len(), usize::from(!noop), "{case}");
        if noop {
            assert!(batch.changes.is_empty());
        }
        let mut expected = original;
        if case == "foreign" {
            fake.expire(&later);
            let other = fake.daemon("carrot");
            let claim = block_on(other.claims())
                .unwrap()
                .held
                .into_iter()
                .find(|h| h.claim.on == later)
                .unwrap()
                .claim;
            assert!(block_on(other.take_over(claim)).unwrap().is_some());
            owner.turn();
            let why = owner
                .shared
                .refusal(owner.host.world(), &sender, &req.command)
                .unwrap();
            assert!(why.contains("watch#2") && why.contains("carrot"), "{why}");
        } else if case.starts_with("stale") {
            let unseen = fake.daemon("vimes");
            let mut other = Host::new(store::tests::loaded(&unseen).unwrap(), vec![]);
            other.handle(NOW, change(issue("2"), 6)).unwrap();
            block_on(unseen.commit(vec![other.take_batch()])).unwrap();
            expected.get_mut(&issue("2")).unwrap().at_ms = 6;
        }
        let before = fake.events().len();
        let result = block_on(owner.store.commit(vec![batch]));
        if case == "noop" {
            result.unwrap();
        } else {
            let why = result.unwrap_err().0;
            assert!(
                why.contains(if case == "foreign" { "carrot" } else { "stale" }),
                "{case}: {why}"
            );
        }
        assert_eq!(fake.events().len(), before);
        assert_eq!(
            store::tests::loaded(&fake).unwrap().workflows,
            expected,
            "{case}"
        );
    }
}

/// Ends a batch at `at`, commits it and runs its work when the commit is kept; the notes
/// of that work come back, not yet settled.
#[cfg(feature = "tracker")]
fn worked(d: &mut Daemon, at: u64) -> Result<Vec<temet_work_core::host::Finished>, String> {
    let mut out = d.host.flush(at)?;
    d.shared.mark(&mut out.batch);
    block_on(d.store.commit(vec![out.batch])).map_err(|e| e.0)?;
    Ok(out.jobs.into_iter().map(|job| job.run()).collect())
}

#[cfg(feature = "tracker")]
#[test]
fn scheduled_issue_creation_survives_pruning_and_handover() {
    use temet_work_core::schedule_report::fake::changed;
    const OPEN: &str = "watch#1, the last issue it opened, is still open";
    let tracker = reports::shared_tracker();
    let creates = || tracker.look(|t| t.drafts.len());
    let fake = Fake::default();
    let mut lone = Host::new(World::default(), Vec::new());
    for e in reports::rota("{changes}") {
        lone.handle(NOW, e).unwrap();
    }
    block_on(fake.commit(vec![lone.take_batch()])).unwrap();
    let [mut vimes, mut carrot] = ["vimes", "carrot"].map(|name| {
        let mut d = Daemon::start(fake.daemon(name), Wants::of);
        let mut parts: Vec<Box<dyn Part>> = Vec::new();
        #[cfg(feature = "runner")]
        parts.push(Box::new(runner::Runners::default()));
        parts.push(reports::issue_desk(&tracker));
        let keep = temet_work::Keep::store(Arc::new(fake.clone()));
        for part in &mut parts {
            part.schedule_history(keep.schedule_history());
        }
        d.host = Host::new(d.host.world().clone(), parts).defer();
        d
    });
    let from = Cursor {
        xid: 2,
        position: 0,
    };
    let ask = |h: &mut Host, at: u64| {
        let asked = temet_work_core::schedule::Change::Asked;
        h.handle(at, changed(&watch(), "rota", asked)).unwrap();
    };
    let pass = |d: &mut Daemon, at: u64| -> Result<(), String> {
        for step in 0..4 {
            for note in worked(d, at + step)? {
                d.host.settle(at + step, note)?;
            }
        }
        Ok(())
    };
    pass(&mut vimes, NOW + 1).unwrap();
    let closed = temet_work_core::repository_change::Change {
        project: watch(),
        id: "yard-12".into(),
        at_ms: NOW + 2,
        source: temet_work_core::repository_change::Source::Channel,
        detail: temet_work_core::repository_change::Detail::Closed(
            temet_work_core::repository_change::Ticket {
                number: "12".into(),
                milestone: None,
            },
        ),
    };
    let change = Box::new(closed);
    vimes
        .host
        .handle(NOW + 2, Event::RepositoryChanged { change })
        .unwrap();
    ask(&mut vimes.host, NOW + 10);
    tracker.look(|t| t.lose_answer = Some("the clacks broke".into()));
    for read in worked(&mut vimes, NOW + 10).unwrap() {
        vimes.host.settle(NOW + 10, read).unwrap();
    }
    assert_eq!(creates(), 0, "the changes are read first");
    let unsettled = worked(&mut vimes, NOW + 10).unwrap();
    assert_eq!(creates(), 1);
    carrot.follow(from);
    pass(&mut carrot, NOW + 11).unwrap();
    assert_eq!(creates(), 1, "a follower creates nothing");
    assert_eq!(
        carrot.host.world().schedule_queues,
        vimes.host.world().schedule_queues
    );

    fake.advance(store::LEASE_MS + 1);
    carrot.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    carrot.turn();
    assert!(carrot.host.world().decides(&Stream::Project(watch())));
    for note in unsettled {
        vimes.host.settle(NOW + 20, note).unwrap();
    }
    ask(&mut vimes.host, NOW + 20);
    worked(&mut vimes, NOW + 20)
        .map(|_| ())
        .expect_err("the previous holder lost its lease");
    pass(&mut carrot, NOW + 30).unwrap();
    assert_eq!(
        reports::ended(&carrot.host),
        ["opened watch#1"],
        "the new holder finds the issue of the run it took over"
    );
    ask(&mut carrot.host, NOW + 40);
    pass(&mut carrot, NOW + 40).unwrap();
    assert_eq!(reports::ended(&carrot.host), ["opened watch#1", OPEN]);
    assert_eq!(creates(), 1);
    let body = tracker.look(|t| t.drafts[0].body.clone());
    assert!(body.contains("\"number\":\"12\""), "{body}");
    let w = store::tests::loaded(&fake).unwrap();
    let opened = &w.schedule_queues[&watch()].opened["rota"];
    assert_eq!(opened["fake ankh-morpork/watch"].last.as_deref(), Some("1"));
}

#[cfg(feature = "tracker")]
#[test]
fn schedule_report_delivery() {
    use temet_work_core::schedule_report::SENT_MS;
    let threads = reports::Threads::default();
    let fake = Fake::default();
    let mut lone = Host::new(World::default(), Vec::new());
    for e in reports::project() {
        lone.handle(NOW, e).unwrap();
    }
    block_on(fake.commit(vec![lone.take_batch()])).unwrap();
    let [mut vimes, mut carrot, mut angua] = ["vimes", "carrot", "angua"].map(|name| {
        let mut d = Daemon::start(fake.daemon(name), Wants::of);
        let texts = temet_work::Keep::store(Arc::new(fake.clone())).schedule_texts();
        let desk = reports::desk(&threads, texts);
        d.host = Host::new(d.host.world().clone(), vec![desk, Box::new(reports::Bells)]).defer();
        d
    });
    let project = Stream::Project(watch());
    assert!(vimes.host.world().decides(&project));
    let first = reports::ran(&mut vimes.host, NOW);
    vimes.commit().unwrap();
    let from = Cursor {
        xid: 2,
        position: 0,
    };
    for d in [&mut carrot, &mut angua] {
        d.follow(from);
        assert_eq!(
            d.host.world().schedule_reports,
            vimes.host.world().schedule_reports
        );
        worked(d, NOW + 1).unwrap();
    }
    assert_eq!(vimes.host.world().schedule_reports.len(), 1);
    assert!(
        reports::calls(&threads).is_empty(),
        "a follower writes nothing"
    );

    let take_over = |d: &mut Daemon| {
        fake.advance(store::LEASE_MS + 1);
        d.turn();
        CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
        d.turn();
        assert!(d.host.world().decides(&project));
    };
    take_over(&mut carrot);
    worked(&mut vimes, NOW + 2)
        .map(|_| ())
        .expect_err("the previous holder lost its lease");
    assert!(
        reports::calls(&threads).is_empty(),
        "a commit that is refused starts no write"
    );
    threads.lock().unwrap().lose = 1;
    let unsettled = worked(&mut carrot, NOW + 2).unwrap();
    assert_eq!(reports::calls(&threads), ["create"]);
    assert!(reports::holds(&threads, &first));

    angua.follow(from);
    take_over(&mut angua);
    let second = reports::ran(&mut angua.host, NOW + 3);
    for note in worked(&mut angua, NOW + 3).unwrap() {
        angua.host.settle(NOW + 3, note).unwrap();
    }
    assert!(
        reports::calls(&threads).is_empty(),
        "the new holder waits until the lost write has ended"
    );
    let late = NOW + 2 + SENT_MS;
    for note in worked(&mut angua, late).unwrap() {
        angua.host.settle(late, note).unwrap();
    }
    worked(&mut angua, late + 1).unwrap();
    assert_eq!(reports::calls(&threads), ["find", "edit"]);
    assert!(
        reports::holds(&threads, &second),
        "one comment, the newest report"
    );
    for note in unsettled {
        carrot.host.settle(late + 2, note).unwrap();
    }
    worked(&mut carrot, late + 2)
        .map(|_| ())
        .expect_err("the answer comes back to a daemon without the claim");
    let w = store::tests::loaded(&fake).unwrap();
    let kept = w.schedule_reports.values().next().unwrap();
    assert_eq!(
        (kept.comment.as_deref(), kept.settled),
        (Some("c1"), kept.wanted)
    );
    worked(&mut angua, late + 2 * SENT_MS).unwrap();
    assert!(reports::calls(&threads).is_empty());
}

/// A store that counts the calls its daemon makes.
struct Counted {
    fake: Fake,
    calls: Arc<Mutex<std::collections::BTreeMap<&'static str, usize>>>,
}

impl Counted {
    fn count(&self, call: &'static str) {
        *self.calls.lock().unwrap().entry(call).or_default() += 1;
    }
}

impl Store for Counted {
    fn daemon(&self) -> String {
        Store::daemon(&self.fake)
    }
    fn load(&self) -> store::Call<'_, Result<temet_work_core::Loaded, store::StoreError>> {
        self.count("load");
        self.fake.load()
    }
    fn commit(
        &self,
        batches: Vec<temet_work_core::Batch>,
    ) -> store::Call<'_, Result<(), store::StoreError>> {
        self.count("commit");
        self.fake.commit(batches)
    }
    fn events_after(
        &self,
        after: Cursor,
        kinds: Vec<String>,
        limit: usize,
    ) -> store::Call<'_, Result<store::contract::Page, store::StoreError>> {
        self.fake.events_after(after, kinds, limit)
    }
    fn claim(
        &self,
        on: Stream,
    ) -> store::Call<'_, Result<Option<store::contract::Claim>, store::StoreError>> {
        self.count("claim");
        self.fake.claim(on)
    }
    fn take_over(
        &self,
        seen: store::contract::Claim,
    ) -> store::Call<'_, Result<Option<store::contract::Claim>, store::StoreError>> {
        self.count("take over");
        self.fake.take_over(seen)
    }
    fn claims(&self) -> store::Call<'_, Result<store::contract::Holders, store::StoreError>> {
        self.count("claims");
        self.fake.claims()
    }
    fn renew(&self) -> store::Call<'_, Result<Vec<store::contract::Claim>, store::StoreError>> {
        self.count("renew");
        self.fake.renew()
    }
}

#[test]
fn notice_replication() {
    use temet_work_core::notice::{Change, RunOutcome};
    use temet_work_core::version::Guard;
    use temet_work_core::{Command, Peer, Sender};
    let fake = store();
    let calls = Arc::new(Mutex::new(std::collections::BTreeMap::new()));
    let counted = Counted {
        fake: fake.daemon("vimes"),
        calls: Arc::clone(&calls),
    };
    let taken = |call| calls.lock().unwrap().get(call).copied().unwrap_or(0);
    let mut vimes = Daemon::start_on(Arc::new(counted), |w| Wants {
        open: vec![issue("1")],
        ..Wants::of(w)
    });
    assert_eq!(
        taken("claim"),
        4,
        "global, its origin, the project, an issue"
    );
    let mut carrot = Daemon::start(fake.daemon("carrot"), Wants::of);
    assert!(vimes.shared.claims().origin && carrot.shared.claims().origin);

    let shown = |d: &Daemon| -> Vec<(String, String)> {
        let records = d.host.world().shown_notices();
        records
            .filter(|r| !r.text.contains("start a"))
            .map(|r| (r.id.clone(), r.text.clone()))
            .collect()
    };
    let written = |fake: &Fake| {
        let events = fake.events();
        let changes = events.iter().filter_map(|(_, e)| match e {
            Event::NoticeChanged { change, .. } => Some((**change).clone()),
            _ => None,
        });
        changes
            .filter(
                |c| !matches!(c, Change::Began { notice, .. } if notice.text.contains("start a")),
            )
            .collect::<Vec<_>>()
    };
    let pass = |d: &mut Daemon| {
        d.host.advance(NOW).expect("advanced");
        d.commit()
    };
    let gossip = |vimes: &mut Daemon, carrot: &mut Daemon| {
        vimes.follow(Cursor::default());
        carrot.follow(Cursor::default());
    };
    vimes
        .host
        .set_problem("store-sample", Some("vimes's lamp is out".into()));
    carrot
        .host
        .set_problem("store-sample", Some("carrot's lamp is out".into()));
    vimes
        .host
        .run_went_wrong(NOW, &watch(), 7, RunOutcome::Failed, "run 7 failed")
        .expect("told");
    pass(&mut vimes).expect("kept");
    pass(&mut carrot).expect("kept");
    gossip(&mut vimes, &mut carrot);
    let both = shown(&vimes);
    assert_eq!(both.len(), 3, "{both:?}");
    assert_eq!(shown(&carrot), both, "the same ids on each");
    let ids: std::collections::BTreeSet<_> = both.iter().map(|(id, _)| id).collect();
    assert_eq!(ids.len(), 3, "each origin has ids of its own");
    let began = written(&fake).len();
    let commits = taken("commit");
    for _ in 0..3 {
        gossip(&mut vimes, &mut carrot);
        vimes.host.advance(NOW).expect("advanced");
        carrot.host.advance(NOW).expect("advanced");
        for d in [&mut vimes, &mut carrot] {
            let events = d.host.take_batch().events;
            assert!(
                !events
                    .iter()
                    .any(|(_, e)| matches!(e, Event::NoticeChanged { .. })),
                "{events:?}"
            );
        }
    }
    assert_eq!(shown(&vimes), both, "its own events change nothing again");
    assert_eq!(written(&fake).len(), began);
    assert_eq!(taken("commit"), commits);
    let (claims, listings, renewals) = (taken("claim"), taken("claims"), taken("renew"));
    let wants = Wants::of(vimes.host.world());
    block_on(vimes.claimer.turn_when_due(&wants)).expect("a turn");
    assert_eq!(
        (taken("claim"), taken("claims"), taken("renew")),
        (claims, listings + 1, renewals),
        "an idle turn only lists the claims"
    );
    CLOCK.fetch_add(temet_work::claimer::RENEW_AFTER_MS, Ordering::SeqCst);
    block_on(vimes.claimer.turn_when_due(&wants)).expect("a turn");
    assert_eq!(
        (taken("claim"), taken("claims"), taken("renew")),
        (claims, listings + 2, renewals + 1),
        "one renewal for every claim it holds"
    );

    let id_of = |text: &str| {
        let found = both.iter().find(|(_, t)| t.contains(text));
        found.expect("a notice").0.clone()
    };
    let (run, lamp) = (id_of("run 7"), id_of("vimes's lamp"));
    let person = Sender {
        by: None,
        proof: None,
        peer: Peer::Person,
    };
    let dismiss = |id: &str| Command::DismissNotice {
        id: id.into(),
        guard: Guard::FORCE,
    };
    for id in [&run, &lamp] {
        let refused = carrot
            .shared
            .refusal(carrot.host.world(), &person, &dismiss(id))
            .expect("not carrot's to change");
        assert!(refused.contains("vimes"), "{refused}");
        assert_eq!(
            vimes
                .shared
                .refusal(vimes.host.world(), &person, &dismiss(id)),
            None
        );
        let events = vimes
            .host
            .world()
            .events(None, &dismiss(id))
            .expect("dismissed");
        for e in events {
            vimes.host.handle(NOW, e).expect("handled");
        }
    }
    vimes.commit().expect("kept");
    gossip(&mut vimes, &mut carrot);
    assert_eq!(shown(&vimes).len(), 1);
    assert_eq!(shown(&carrot), shown(&vimes));

    drop(vimes);
    let mut vimes = Daemon::start(fake.daemon("vimes"), |w| Wants {
        open: vec![issue("1")],
        ..Wants::of(w)
    });
    assert!(vimes.shared.claims().origin, "its own claim again at once");
    let kept = |d: &Daemon, id: &str| {
        let live = d.host.world().lasting_notice(id);
        live.map(|l| l.dismissed)
    };
    for d in [&vimes, &carrot] {
        assert_eq!((kept(d, &run), kept(d, &lamp)), (Some(true), Some(true)));
    }

    fake.advance(store::LEASE_MS + 1);
    carrot.turn();
    CLOCK.fetch_add(WATCH_LAPSE_MS, Ordering::SeqCst);
    carrot.turn();
    let held = carrot.shared.claims();
    assert!(held.global && held.projects.contains(&watch()));
    assert!(
        held.others.contains_key(&Stream::Origin("vimes".into())),
        "no daemon takes another's origin: {held:?}"
    );
    carrot
        .host
        .run_went_wrong(NOW, &watch(), 7, RunOutcome::Failed, "run 7 failed")
        .expect("told");
    assert_eq!(
        kept(&carrot, &run),
        Some(true),
        "still the same, and hidden"
    );
    vimes
        .host
        .run_set_right(NOW, &watch(), 7)
        .expect("decided on a claim it lost");
    let refused = vimes.commit().expect_err("a stale owner writes nothing");
    assert!(refused.contains("another daemon"), "{refused}");
    carrot.host.run_set_right(NOW, &watch(), 7).expect("ended");
    pass(&mut carrot).expect("kept");

    let mut vimes = Daemon::start(fake.daemon("vimes"), |_| Wants::default());
    assert_eq!(kept(&vimes, &run), None);
    assert_eq!(kept(&vimes, &lamp), Some(true), "until it looks for itself");
    pass(&mut vimes).expect("kept");
    assert_eq!(kept(&vimes, &lamp), None, "the lamp burns again");
    carrot.follow(Cursor::default());
    assert_eq!((kept(&carrot, &run), kept(&carrot, &lamp)), (None, None));
}
