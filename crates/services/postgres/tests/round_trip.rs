//! What goes into PostgreSQL comes back out: batches load as the world their events
//! replay to, a reader hears each event once and in order, and a change to an issue
//! alone leaves its plan and review rounds as they were.

mod common;
use store::core::Commands as _;

use store::core as schedule_core;
#[path = "../../../../tests/common/scheduled.rs"]
mod scheduled;

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::Db;
use postgres::store::PgStore;
use sqlx::Row;
use store::Store;
use store::block_on;
use store::contract::{Cursor, Followed};
use store::core::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
use store::core::model::{Channel, IssueStep, Role, StepKind};
use store::core::{Event, ObjectKey, Stream};
use store::tests::{batches, loaded, made};

#[test]
fn what_one_daemon_commits_loads_back() {
    Db::new().each(&[
        (
            "an older build's limit and usage events and rows load and change nothing",
            an_older_builds_limit_and_usage_events_and_rows_load_and_change_nothing,
        ),
        ("a variant round trips", variant_round_trips),
        (
            "an event is heard past a listener whose connection went silent without an error",
            an_event_is_heard_past_a_listener_that_went_silent,
        ),
        ("merge history and pending slots survive reload", merge_and_slot_facts),
        ("personal schedules and pending runs survive reload",schedules_round_trip),
        ("saved orders remain editable", saved_orders_remain_editable_after_load),
        ("launch reservations and quota recovery survive reload", launch_safety_round_trips),
        ("write order survives pruning and upgrade", write_order_after_upgrade),
        (
            "a stage change rewrites neither the issue's plan nor its rounds",
            a_stage_change_rewrites_neither_the_issues_plan_nor_its_rounds,
        ),
        (
            "an object put again with the body it has leaves its row as it is",
            an_object_put_again_with_the_body_it_has_leaves_its_row_as_it_is,
        ),
        (
            "an issue's first start keeps its wall-clock time",
            an_issues_first_start_keeps_its_wall_clock_time,
        ),
        (
            "a step's setup, an agent's and a folder's read back and older rows read back as none",
            a_steps_setup_an_agents_and_a_folders_read_back_and_older_rows_read_back_as_none,
        ),
        (
            "a lease survives a restart and its holder keeps it with a whole term",
            a_lease_survives_a_restart_and_its_holder_keeps_it_with_a_whole_term,
        ),
        (
            "a running experiment's members in both arms and an experiment's decision on a done issue round trip",
            experiments_round_trip,
        ),
        (
            "workflows set before a restart are read after it and a project's come in one query",
            workflows_set_before_a_restart_are_read_after_it_and_a_projects_come_in_one_query,
        ),
        (
            "steps survive a restart and a project's open steps come in one query",
            steps_survive_a_restart_and_a_projects_open_steps_come_in_one_query,
        ),
    ]);
}

#[test]
fn readers_and_writers_side_by_side_see_each_commit_once_and_refuse_a_stale_one() {
    Db::new().each(&[
        (
            "batches cut and committed at random load as their events replay",
            batches_cut_and_committed_at_random_load_as_their_events_replay,
        ),
        (
            "a reader never passes an event whose transaction is still open",
            a_reader_never_passes_an_event_whose_transaction_is_still_open,
        ),
        (
            "a daemon that takes a claim over before following its last event is refused until it loads",
            a_daemon_that_takes_a_claim_over_before_following_its_last_event_is_refused_until_it_loads,
        ),
        (
            "a commit waits on a stream another writer holds and reads its number after",
            a_commit_waits_on_a_stream_another_writer_holds_and_reads_its_number_after,
        ),
        (
            "a step written on an issue another daemon wrote past keeps no row",
            a_step_written_on_an_issue_another_daemon_wrote_past_keeps_no_row,
        ),
    ]);
}

/// The project ankh's channel set to `channel`.
fn channel(channel: Channel) -> Event {
    Event::ChannelChanged {
        project: ProjectId::new("ankh"),
        channel,
    }
}

/// The issue `project#key`, synced from its tracker.
fn synced(project: &str, key: &str) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new(project, key),
        title: "The bell in the Watch House".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 9,
        from_outside: false,
        closed: false,
    }
}

/// The agent `agent` started as `role` on ankh#12 under the runtime hex.
fn started(agent: &str, role: Role) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(IssueId::new("ankh", "12")),
        machine: MachineId::new("local"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("hex".into()),
        model: None,
        session_id: None,
    }
}

/// Step `n` of `issue` at `stage`, started on morpork and still open.
fn step(issue: IssueId, n: u32, stage: &str) -> IssueStep {
    IssueStep {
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
        issue,
        step: n,
        stage: stage.into(),
        seat: None,
        kind: StepKind::Session,
        machine: MachineId::new("morpork"),
        started_ms: 1_764_770_000_000,
        ended_ms: None,
        until_ms: Some(1_764_770_180_000),
        result: None,
        version: 1,
        again: false,
        was: None,
        body: serde_json::Map::new(),
    }
}

/// A small generator with a fixed seed, so a failure repeats.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % sides
    }
}

/// Every event after `after` once there are `n`, waiting at most two seconds.
fn read_n(store: &PgStore, after: Cursor, n: usize) -> Vec<Followed> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let read = read_all(store, after);
        if read.len() >= n || std::time::Instant::now() > until {
            return read;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn read_all(store: &PgStore, mut after: Cursor) -> Vec<Followed> {
    let mut out = Vec::new();
    loop {
        let page = block_on(store.events_after(after, vec![], 3)).expect("a read");
        if page.events.is_empty() {
            return out;
        }
        after = page.next;
        out.extend(page.events);
    }
}

fn batches_cut_and_committed_at_random_load_as_their_events_replay(db: &Db) {
    let store = db.store("vimes");
    let mut events: Vec<Event> = batches().into_iter().flatten().collect();
    let issue = IssueId::new("ankh", "42");
    let sync = synced("ankh", "42");
    let mut source = store::core::World::default();
    source.apply(&sync);
    let observed = source.observe_body(&issue, "Wind the clock").unwrap();
    source.apply(&observed);
    let reservation = store::core::summary::Reservation {
        fingerprint: source.summaries.inputs[&issue].fingerprint.clone(),
        issue,
        started_ms: 41,
        retry: false,
    };
    let failed = |fingerprint: &str, retry, said: &str, unsent| {
        let reservation = store::core::summary::Reservation {
            fingerprint: fingerprint.into(),
            retry,
            ..reservation.clone()
        };
        [
            Event::SummaryStarted {
                reservation: reservation.clone(),
            },
            Event::SummarySettled {
                reservation,
                outcome: Some(Err(store::core::summary::Failure::Exit)),
                said: Some(said.into()),
                unsent,
            },
        ]
    };
    let failures = [
        failed("bell", false, "Not logged in", true),
        failed("bell", true, "", true),
        failed("rope", false, "Not logged in", true),
    ];
    events.extend([
        sync,
        observed,
        Event::SummaryStarted {
            reservation: reservation.clone(),
        },
        Event::SummarySettled {
            reservation,
            outcome: Some(Ok(store::core::summary::Summary {
                line: "Wind the clock".into(),
                sentences: vec!["The clock stopped.".into(), "Wind it.".into()],
                stages: [("plan".into(), "Find the key".into())].into(),
            })),
            said: None,
            unsent: false,
        },
    ]);
    events.extend(failures.into_iter().flatten());
    let mut dice = Dice(312);
    for round in 0..6 {
        db.empty();
        loaded(&store).expect("a load");
        let mut cut: Vec<Vec<Event>> = vec![vec![]];
        for e in &events {
            cut.last_mut().expect("a batch").push(e.clone());
            if dice.roll(5) < 2 {
                cut.push(vec![]);
            }
        }
        cut.retain(|b| !b.is_empty());
        let (made, world) = made(cut);
        let mut follower = store.follow(Cursor::default(), vec![]).expect("a follower");
        let mut left = made.clone();
        while !left.is_empty() {
            let n = (1 + dice.roll(3) as usize).min(left.len());
            let run: Vec<_> = left.drain(..n).collect();
            block_on(store.commit(run)).unwrap_or_else(|e| panic!("round {round}: {e}"));
        }
        assert_eq!(
            loaded(&store).expect("a load"),
            world,
            "round {round}: the loaded world is not the replayed one"
        );
        let sent: Vec<Event> = made
            .iter()
            .flat_map(|b| b.events.iter().map(|(_, e)| e.clone()))
            .collect();
        let read = read_n(&store, Cursor::default(), sent.len());
        assert_eq!(
            read.iter().map(|f| f.event.clone()).collect::<Vec<_>>(),
            sent,
            "round {round}: the events read back are not those committed, in order"
        );
        let mut seqs: BTreeMap<Stream, u64> = BTreeMap::new();
        for f in &read {
            let last = seqs.entry(f.stream.clone()).or_default();
            assert_eq!(f.seq, *last + 1, "round {round}: a gap in {}", f.stream);
            *last = f.seq;
        }
        let mut heard = Vec::new();
        while heard.len() < sent.len() {
            let page = block_on(follower.next()).expect("the follower reads");
            heard.extend(page.events.into_iter().map(|f| f.event));
        }
        assert_eq!(
            heard, sent,
            "round {round}: the follower heard another list"
        );
        drop(follower);
    }
}

/// The port of a relay to the server at `to` that swallows, once `cut` is set, every byte
/// of a connection that sent a `LISTEN` before, and leaves it open.
fn relay(to: (String, u16), cut: &Arc<AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("bound").port();
    let cut = Arc::clone(cut);
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let server = TcpStream::connect((to.0.as_str(), to.1)).expect("the server");
            let listens = Arc::new(AtomicBool::new(false));
            for (mut from, mut to) in [
                (
                    client.try_clone().expect("a copy"),
                    server.try_clone().expect("a copy"),
                ),
                (server, client),
            ] {
                let (cut, listens) = (Arc::clone(&cut), Arc::clone(&listens));
                std::thread::spawn(move || {
                    let mut buf = [0; 8192];
                    while let Ok(n @ 1..) = from.read(&mut buf) {
                        if listens.load(Ordering::SeqCst) && cut.load(Ordering::SeqCst) {
                            continue;
                        }
                        if !cut.load(Ordering::SeqCst)
                            && buf[..n].windows(7).any(|w| w == b"LISTEN ")
                        {
                            listens.store(true, Ordering::SeqCst);
                        }
                        if to.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        }
    });
    port
}

fn an_event_is_heard_past_a_listener_that_went_silent(db: &Db) {
    let direct = db.options();
    let cut = Arc::new(AtomicBool::new(false));
    let port = relay((direct.get_host().into(), direct.get_port()), &cut);
    let through = direct.host("127.0.0.1").port(port);
    let heard_by = {
        let _on = db.rt.enter();
        PgStore::open_with(&through, "carrot").expect("the store opens")
    };
    heard_by.silent_after(Duration::from_millis(200));
    let writer = db.store("vimes");
    let mut follower = heard_by
        .follow(Cursor::default(), vec![])
        .expect("a follower");
    let (all, _) = made(vec![
        vec![Event::Held],
        vec![Event::Resumed],
        vec![Event::Held],
    ]);
    for (n, batch) in all.into_iter().enumerate() {
        let event = batch.events[0].1.clone();
        block_on(writer.commit(vec![batch])).expect("a commit");
        let page = db
            .rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(5), follower.next()).await })
            .unwrap_or_else(|_| panic!("event {n} was not heard"))
            .expect("the follower reads");
        assert_eq!(page.events.last().map(|f| &f.event), Some(&event));
        cut.store(true, Ordering::SeqCst);
    }
}

fn a_reader_never_passes_an_event_whose_transaction_is_still_open(db: &Db) {
    let store = db.store("vimes");
    let mut held = db.conn();
    let early = serde_json::to_string(&Event::Held).expect("json");
    db.rt
        .block_on(async {
            sqlx::raw_sql("BEGIN").execute(&mut held).await?;
            sqlx::query(
                "INSERT INTO temet_work.events (stream, seq, at, kind, daemon, body)
             VALUES ('project:quirm', 1, now(), 'Held', 'carrot', $1::jsonb)",
            )
            .bind(&early)
            .execute(&mut held)
            .await
        })
        .expect("the early event is written");
    let (later, _) = made(vec![vec![Event::Resumed]]);
    block_on(store.commit(later)).expect("a commit");
    assert!(
        read_all(&store, Cursor::default()).is_empty(),
        "a reader read past a transaction still open"
    );
    db.rt
        .block_on(sqlx::raw_sql("COMMIT").execute(&mut held))
        .expect("the early event commits");
    let read = read_n(&store, Cursor::default(), 2);
    assert_eq!(
        read.iter().map(|f| f.event.clone()).collect::<Vec<_>>(),
        [Event::Held, Event::Resumed],
        "the reader did not get both, in the order their transactions began"
    );
}

fn an_older_builds_limit_and_usage_events_and_rows_load_and_change_nothing(db: &Db) {
    use store::core::model::AgentState;
    let store = db.store("vimes");
    let account = serde_json::json!({"runtime": "hex", "machine": "local"});
    let older = |json: serde_json::Value| -> Event {
        serde_json::from_value(json).expect("an older build's event reads")
    };
    let mut events = batches();
    events.push(vec![
        started("arbiter-1", Role::Arbiter),
        older(serde_json::json!({"AgentChanged": {
            "agent": "arbiter-1",
            "state": {"Errored": {
                "line": "You've hit your 5-hour limit · resets 5:40pm",
                "resets_ms": 1_700_000_600_000_u64,
            }},
            "lost": false,
        }})),
        older(serde_json::json!({"UsageRead": {
            "account": account,
            "window": {"window_mins": 300, "used": 100, "resets_ms": 1_700_000_600_000_u64,
                "seen_ms": 1_700_000_000_000_u64, "source": "statusline", "identity": null},
        }})),
        older(serde_json::json!({"LimitReset": {
            "account": account, "opens_ms": 1_700_000_660_000_u64,
        }})),
    ]);
    let (batch, world) = made(events);
    assert!(world.agents[&AgentId::new("arbiter-1")].state.on_limit());
    assert!(matches!(
        world.agents[&AgentId::new("arbiter-1")].state,
        AgentState::Errored { limit: true, .. }
    ));
    block_on(store.commit(batch)).expect("a commit");
    let key = account.to_string();
    let mut conn = db.conn();
    db.rt
        .block_on(async {
            for (kind, body) in [
                (
                    "limit",
                    r#"{"resets_ms": 1700000600000, "opens_ms": 1700000660000}"#,
                ),
                ("usage", r#"{"300": {"window_mins": 300, "used": 100}}"#),
            ] {
                sqlx::query(
                    "INSERT INTO temet_work.facts (kind, key, body, updated_at)
                     VALUES ($1, $2, $3::jsonb, now())",
                )
                .bind(kind)
                .bind(&key)
                .bind(body)
                .execute(&mut conn)
                .await?;
            }
            Ok::<_, sqlx::Error>(())
        })
        .expect("an older build's rows are written");
    assert_eq!(loaded(&store).expect("a load"), world);
}

fn merge_and_slot_facts(db: &Db) {
    let store = db.store("vimes");
    let mut events = batches();
    let (_, before) = made(events.clone());
    let issue = IssueId::new("ankh", "12");
    let project = ProjectId::new("ankh");
    let merge = before.snapshot_merge(&before.issues[&issue], &project, "57", "feed", None);
    let slot = store::core::capacity::Slot {
        owner: Stream::Issue(issue),
        machine: MachineId::new("sto-lat"),
        command: true,
        job: "watch check".into(),
    };
    events.push(vec![
        Event::Landed {
            project,
            upto: "feed".into(),
            baseline: None,
            commits: Vec::new(),
            history: vec![merge],
        },
        Event::SlotRequested {
            slot: slot.clone(),
            ticket: 3,
        },
        Event::SlotGranted {
            slot: slot.clone(),
            ticket: Some(3),
        },
    ]);
    let (changes, expected) = made(events);
    block_on(store.commit(changes)).unwrap();
    let actual = loaded(&store).unwrap();
    assert_eq!(actual.history.len(), 1);
    assert_eq!(actual.history, expected.history);
    assert_eq!(actual.requests.get(&slot), Some(&3));
    assert_eq!(actual.grants.get(&slot), Some(&3));
}

fn variant_round_trips(db: &Db) {
    use store::core::variants::{Do, Piece, Place, Variant, VariantUsed};
    let store = db.store("vimes");
    let lamp = Variant {
        id: "lamp".into(),
        pieces: vec![
            Piece {
                place: Place::Config,
                path: "rules/vimes.md".into(),
                action: Do::Replace,
                text: Some("Sam Vimes' rules".into()),
            },
            Piece {
                place: Place::Work,
                path: "AGENTS.md".into(),
                action: Do::Withhold,
                text: None,
            },
            Piece {
                place: Place::Brief,
                path: "end".into(),
                action: Do::Add,
                text: Some("Mind the dragons.".into()),
            },
        ],
    };
    let mut events = batches();
    events.push(vec![
        Event::VariantSet {
            id: lamp.id.clone(),
            variant: lamp.clone(),
        },
        started("author-1", Role::Author),
        Event::AgentVariant {
            agent: AgentId::new("author-1"),
            variant: VariantUsed::of(&lamp),
        },
    ]);
    let (made_one, world) = made(events.clone());
    assert_eq!(world.variants.get("lamp"), Some(&lamp));
    block_on(store.commit(made_one)).expect("a commit with a variant");
    let kept = loaded(&store).expect("a load");
    assert_eq!(kept.variants, world.variants);
    assert_eq!(
        kept.agents[&AgentId::new("author-1")].variant,
        Some(VariantUsed::of(&lamp)),
        "the agent keeps the record of what it ran under"
    );
    assert_eq!(kept, world);

    events.push(vec![Event::VariantRemoved { id: "lamp".into() }]);
    let (mut removed, world) = made(events);
    assert!(world.variants.is_empty());
    block_on(store.commit(vec![removed.pop().expect("the removal")])).expect("a commit");
    assert_eq!(loaded(&store).expect("a load"), world);
}

fn a_stage_change_rewrites_neither_the_issues_plan_nor_its_rounds(db: &Db) {
    let store = db.store("vimes");
    let mut events = batches();
    for e in events.iter_mut().flatten() {
        if let Event::PlanWritten { plan, .. } = e {
            plan.checks.clear();
        }
    }
    events.push(vec![Event::PullRequestReady {
        issue: IssueId::new("ankh", "12"),
        pull: None,
        pulls: [(ProjectId::new("ankh"), "57".to_string())].into(),
        replies: vec![],
        tests: None,
    }]);
    let (mut made, _) = made(events);
    let moved = made.pop().expect("the move");
    let keys: Vec<&ObjectKey> = moved.changes.put.keys().collect();
    assert!(
        keys.contains(&&ObjectKey::Issue(IssueId::new("ankh", "12")))
            && !keys
                .iter()
                .any(|k| matches!(k, ObjectKey::Plan(_) | ObjectKey::Round(..))),
        "the core reported {keys:?}"
    );
    block_on(store.commit(made)).expect("a commit");
    let pool = store.read_pool();
    let positions = |table: &str| -> Vec<i64> {
        let sql = match table {
            "issues" => "SELECT position FROM temet_work.issues ORDER BY key",
            "plans" => "SELECT position FROM temet_work.plans ORDER BY key",
            _ => "SELECT position FROM temet_work.rounds ORDER BY issue, round",
        };
        db.rt
            .block_on(sqlx::query(sql).fetch_all(&pool))
            .expect("positions")
            .iter()
            .map(|r| r.get::<i64, _>("position"))
            .collect()
    };
    let (issues, plans, rounds) = (positions("issues"), positions("plans"), positions("rounds"));
    assert!(
        !plans.is_empty() && !rounds.is_empty(),
        "the fixture keeps a plan and a round"
    );
    let stage = || -> String {
        db.rt
            .block_on(
                sqlx::query("SELECT stage FROM temet_work.issues WHERE key = 'ankh#12'")
                    .fetch_one(&pool),
            )
            .expect("the stage")
            .get("stage")
    };
    assert_eq!(stage(), "Fixing");
    block_on(store.commit(vec![moved])).expect("the ready commits");
    assert_eq!(stage(), "InReview", "the issue's stage did not change");
    assert_ne!(
        positions("issues"),
        issues,
        "the issue's row was not rewritten"
    );
    assert_eq!(positions("plans"), plans, "the plan's row was rewritten");
    assert_eq!(positions("rounds"), rounds, "a round's row was rewritten");
}

fn an_object_put_again_with_the_body_it_has_leaves_its_row_as_it_is(db: &Db) {
    let store = db.store("vimes");
    let (made, _) = made(batches());
    let mut again = store::Batch::default();
    for batch in &made {
        for key in &batch.changes.removed {
            again.changes.put.remove(key);
        }
        again.changes.put.extend(batch.changes.put.clone());
    }
    assert!(!again.changes.put.is_empty(), "the fixture puts objects");
    block_on(store.commit(made)).expect("a commit");
    let pool = store.read_pool();
    let versions = || -> Vec<String> {
        let sql = "SELECT t || ' ' || xmin::text AS v FROM (
                SELECT 'facts' AS t, xmin FROM temet_work.facts
                UNION ALL SELECT 'issues', xmin FROM temet_work.issues
                UNION ALL SELECT 'plans', xmin FROM temet_work.plans
                UNION ALL SELECT 'rounds', xmin FROM temet_work.rounds
                UNION ALL SELECT 'agents', xmin FROM temet_work.agents
                UNION ALL SELECT 'projects', xmin FROM temet_work.projects
                UNION ALL SELECT 'groups', xmin FROM temet_work.groups
                UNION ALL SELECT 'folders', xmin FROM temet_work.folders
            ) r ORDER BY v";
        db.rt
            .block_on(sqlx::query(sql).fetch_all(&pool))
            .expect("row versions")
            .iter()
            .map(|r| r.get::<String, _>("v"))
            .collect()
    };
    let before = versions();
    assert!(
        before.iter().any(|v| v.starts_with("facts "))
            && before.iter().any(|v| v.starts_with("issues ")),
        "{before:?}"
    );
    block_on(store.commit(vec![again.clone()])).expect("the same rows commit");
    assert_eq!(
        versions(),
        before,
        "a row put again unchanged was rewritten"
    );
    let (key, object) = again
        .changes
        .put
        .iter()
        .find(|(k, _)| matches!(k, ObjectKey::Issue(_)))
        .map(|(k, o)| (k.clone(), o.clone()))
        .expect("an issue");
    let store::core::Object::Issue {
        mut issue,
        updated,
        revision,
    } = object
    else {
        panic!("{object:?}");
    };
    issue.title = "Wind the clock backwards".into();
    let mut changed = store::Batch::default();
    changed.changes.put.insert(
        key,
        store::core::Object::Issue {
            issue,
            updated,
            revision,
        },
    );
    block_on(store.commit(vec![changed])).expect("the change commits");
    assert_ne!(versions(), before, "a changed issue was not written");
}

fn workflows_set_before_a_restart_are_read_after_it_and_a_projects_come_in_one_query(db: &Db) {
    use serde_json::json;
    use store::core::model::{IssueWorkflow, WorkflowStages};
    use store::core::{Command, World};

    let store = db.store("vimes");
    let mut events = batches();
    let checked = json!([
        {"name":"plan","brief":"Sam Vimes plans"},
        {"name":"plan-review","reviewers":[{"agent":"angua","model":"hex"}],"after":"plan","on_revise":"plan"},
        {"name":"build","after":["plan","plan-review"],"checkout":"worktree"},
        {"name":"land","merge":"squash","check":"make test"},
        {"name":"ring","run":"ring","on":"morpork","timeout_minutes":5}
    ]);
    let legacy = json!([{"key":"plan","prompt":"Sam Vimes plans"}]);
    let malformed = json!([42, {"bad":true}]);
    let broken = json!("broken");
    let set = |project: &str,
               key: &str,
               stages: &serde_json::Value,
               runs: bool,
               until: Option<&str>,
               at_ms: u64| {
        Event::WorkflowSet {
            workflow: IssueWorkflow {
                agents: if stages == &checked {
                    [("angua".into(), "Read the roster".into())].into()
                } else {
                    Default::default()
                },
                agents_commit: (stages == &checked).then(|| "c0ffee".into()),
                issue: IssueId::new(project, key),
                stages: serde_json::from_value(stages.clone()).unwrap(),
                planned: false,
                runs,
                until: until.map(String::from),
                at_ms,
            },
        }
    };
    events.push(vec![
        synced("ankh", "13"),
        synced("quirm", "1"),
        synced("quirm", "2"),
        synced("quirm", "3"),
        set("ankh", "12", &checked, true, Some("build"), 1),
        set("ankh", "13", &legacy, false, Some("plan"), 2),
        set("quirm", "1", &json!(null), true, None, 3),
        set("quirm", "2", &malformed, false, None, 3),
        set("quirm", "3", &broken, false, None, 3),
    ]);
    events.push(vec![set("ankh", "12", &checked, false, None, 4)]);
    let selected = IssueId::new("quirm", "4");
    events.push(vec![
        Event::IssueFlowsEnabled,
        Event::Held,
        Event::ProjectAdded {
            project: selected.project.clone(),
            tracker: "fake".into(),
            name: "quirm/guard".into(),
            repo: None,
            code_host: None,
        },
        synced("quirm", "4"),
        set("quirm", "4", &checked, true, None, 1),
        Event::GroupCreated {
            group: GroupId::new("guard"),
            name: "Guard".into(),
            projects: vec![selected.project.clone()],
            areas: vec![],
            milestones: vec![],
            refining_at_once: 4,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::Resumed,
        Event::PlanWritten {
            issue: selected.clone(),
            plan: Default::default(),
        },
        set("quirm", "4", &json!(null), true, None, 2),
    ]);
    let (made, world) = made(events);
    let count = made.iter().map(|batch| batch.events.len()).sum();
    assert_eq!(world.workflows.len(), 6);
    block_on(store.commit(made)).expect("a commit");
    drop(store);

    let again = db.store("vimes");
    block_on(again.load()).expect("the pools connect");
    db.count_from_now();
    let kept = loaded(&again).expect("a load");
    let n = db.sent();
    assert_eq!(n, 1, "the load sent {n} statements");
    assert_eq!(kept.workflows, world.workflows);
    let history = read_n(&again, Cursor::default(), count);
    assert_eq!(history.len(), count);
    let replayed = World::replay(history.iter().map(|entry| &entry.event)).0;
    assert_eq!(kept.workflows, replayed.workflows);
    assert!(kept.issue_flows_enabled());
    assert!(kept.workflows[&selected].stages.is_none());
    let item = &kept.issues[&selected];
    assert_eq!(item.selection, replayed.issues[&selected].selection);
    assert_eq!(item.active_review().unwrap().seats, ["angua"]);
    assert!(
        kept.stage_text_for(
            &selected,
            &selected.project,
            Role::Reviewer,
            Some("plan-review"),
            Some("angua")
        )
        .contains("Read the roster")
    );
    let saved = &kept.workflows[&IssueId::new("ankh", "12")].stages;
    assert!(matches!(saved, Some(WorkflowStages::Checked(_))));
    assert_eq!(serde_json::to_value(saved).unwrap(), checked);
    assert_eq!(kept.workflows[&IssueId::new("quirm", "1")].stages, None);
    for (issue, raw) in [
        (IssueId::new("ankh", "13"), &legacy),
        (IssueId::new("quirm", "2"), &malformed),
        (IssueId::new("quirm", "3"), &broken),
    ] {
        let read = &store::core::workflow::workflows_of(&kept, Some(&issue), None)[0];
        assert_eq!(read.stages.as_ref().unwrap().legacy(), Some(raw), "{issue}");
        let change = |stages| Command::SetWorkflow {
            issue: issue.clone(),
            stages,
            planned: false,
            runs: false,
            until: None,
            at_ms: 5,
            expect: Some(read.at_ms),
            force: false,
        };
        assert!(
            kept.events(None, &change(legacy.as_array().cloned()))
                .is_err(),
            "{issue}"
        );
        let built_in = json!([{"name":"plan","agent":"plan-architect"}]);
        for stages in [Some(&built_in), None] {
            let edit = change(stages.and_then(|v| v.as_array().cloned()));
            let events = kept.events(None, &edit).unwrap();
            let [Event::WorkflowSet { workflow }] = events.as_slice() else {
                panic!("{issue}: {events:?}")
            };
            assert_eq!(
                serde_json::to_value(&workflow.stages).unwrap(),
                json!(stages),
                "{issue}"
            );
        }
    }
    let ankh = store::core::workflow::workflows_of(&kept, None, Some(&ProjectId::new("ankh")));
    assert_eq!(
        ankh.iter()
            .map(|w| (w.issue.to_string(), w.runs, w.at_ms))
            .collect::<Vec<_>>(),
        vec![
            ("ankh#12".to_string(), false, 4),
            ("ankh#13".to_string(), false, 2)
        ]
    );
    assert_eq!(
        ankh.iter().map(|w| w.until.as_deref()).collect::<Vec<_>>(),
        vec![None, Some("plan")],
        "the stop set before the restart is read after it"
    );
    assert_eq!(
        one(
            db,
            "SELECT count(*)::text AS n FROM temet_work.workflows WHERE project = 'ankh'"
        ),
        "2",
        "one row for each of ankh's issues"
    );
}

fn a_daemon_that_takes_a_claim_over_before_following_its_last_event_is_refused_until_it_loads(
    db: &Db,
) {
    let vimes = db.store("vimes");
    let carrot = db.store("carrot");
    let ankh = Stream::Project(ProjectId::new("ankh"));
    let (made, _) = made(vec![
        vec![channel(Channel::Off)],
        vec![channel(Channel::Lost)],
        vec![channel(Channel::Off)],
    ]);
    block_on(carrot.load()).expect("a load");
    let first = block_on(vimes.claim(ankh.clone()))
        .expect("a claim")
        .expect("a free claim");
    block_on(vimes.commit(made[..1].to_vec())).expect("a commit under the claim");
    block_on(vimes.commit(made[1..2].to_vec())).expect("a commit under the claim");

    db.expire(&ankh);
    let seen = block_on(carrot.claims())
        .expect("the claims")
        .held
        .into_iter()
        .find(|h| h.claim.on == ankh && h.claim.epoch == first.epoch)
        .expect("the lapsed claim listed");
    let mine = block_on(carrot.take_over(seen.claim))
        .expect("a takeover")
        .expect("the lapsed claim");
    let mut behind = made[2].clone();
    behind.applied.insert(ankh.clone(), 1);
    let before = read_all(&carrot, Cursor::default()).len();
    let refused = block_on(carrot.commit(vec![behind.clone()])).expect_err("a stale commit");
    assert!(
        refused.0.contains("stale") && refused.0.contains("project ankh is at 2, not at 1"),
        "{refused}"
    );
    assert_eq!(
        read_all(&carrot, Cursor::default()).len(),
        before,
        "a stale commit kept an event"
    );
    assert!(
        block_on(carrot.renew())
            .expect("a renewal")
            .iter()
            .any(|c| c.on == ankh && c.epoch == mine.epoch),
        "a stale commit cost the daemon its claim"
    );

    block_on(carrot.load()).expect("a load");
    block_on(carrot.commit(vec![behind])).expect("the commit after the load");
    let read = read_all(&carrot, Cursor::default());
    let last = read.last().expect("the events");
    assert_eq!(
        (last.stream.clone(), last.seq, last.daemon.as_str()),
        (ankh, 3, "carrot")
    );
}

fn a_commit_waits_on_a_stream_another_writer_holds_and_reads_its_number_after(db: &Db) {
    let carrot = db.store("carrot");
    let ankh = Stream::Project(ProjectId::new("ankh"));
    let (made, _) = made(vec![
        vec![channel(Channel::Off)],
        vec![channel(Channel::Lost)],
    ]);
    block_on(carrot.claim(ankh.clone()))
        .expect("a claim")
        .expect("a free claim");
    block_on(carrot.commit(made[..1].to_vec())).expect("a commit under the claim");

    let mut hold = db.conn();
    db.rt
        .block_on(
            sqlx::raw_sql(
                "BEGIN; UPDATE temet_work.streams SET seq = seq + 1 WHERE stream = 'project:ankh'",
            )
            .execute(&mut hold),
        )
        .expect("the stream held");
    let mut next = made[1].clone();
    next.applied.insert(ankh.clone(), 1);
    let committing = {
        let carrot = carrot.clone();
        std::thread::spawn(move || block_on(carrot.commit(vec![next])))
    };
    let mut watch = db.conn();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let waiting: i64 = db
            .rt
            .block_on(
                sqlx::query(
                    "SELECT count(*) AS n FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'",
                )
                .fetch_one(&mut watch),
            )
            .expect("the activity")
            .get("n");
        if waiting > 0 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "carrot's commit never waited on the held stream"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    db.rt
        .block_on(sqlx::raw_sql("COMMIT").execute(&mut hold))
        .expect("the other writer commits");
    let refused = committing
        .join()
        .expect("the commit's thread")
        .expect_err("a stale commit");
    assert!(
        refused.0.contains("stale") && refused.0.contains("project ankh is at 2, not at 1"),
        "{refused}"
    );
}

fn a_step_written_on_an_issue_another_daemon_wrote_past_keeps_no_row(db: &Db) {
    let vimes = db.store("vimes");
    let carrot = db.store("carrot");
    let started = step(IssueId::new("ankh", "12"), 1, "plan");
    let mut changed = started.clone();
    changed.body.insert("acted".into(), serde_json::json!(true));
    changed.version = 2;
    let (made, _) = made(vec![
        vec![Event::StepStarted { step: started }],
        vec![Event::StepChanged { step: changed }],
    ]);
    block_on(carrot.load()).expect("a load");
    block_on(vimes.commit(made[..1].to_vec())).expect("the start");
    let refused = block_on(carrot.commit(made[1..].to_vec())).expect_err("a stale commit");
    assert!(
        refused.0.contains("stale") && refused.0.contains("issue ankh#12 is at 1, not at 0"),
        "{refused}"
    );
    assert_eq!(
        one(
            db,
            "SELECT body ->> 'version' AS n FROM temet_work.steps
             WHERE issue = 'ankh#12' AND step = 1"
        ),
        "1",
        "a stale commit wrote the steps row"
    );
}

fn steps_survive_a_restart_and_a_projects_open_steps_come_in_one_query(db: &Db) {
    use store::core::model::StepResult;
    let store = db.store("vimes");
    let mut events = batches();
    let open = |project: &str, key: &str, n: u32, stage: &str| IssueStep {
        seat: (n == 6).then(|| "reviewer-2".to_string()),
        started_ms: 1_764_770_000_000 + u64::from(n),
        until_ms: Some(1_764_770_180_000 + u64::from(n)),
        body: serde_json::json!({"prompt": "Sam Vimes walks the beat"})
            .as_object()
            .cloned()
            .unwrap_or_default(),
        ..step(IssueId::new(project, key), n, stage)
    };
    let mut reader = open("ankh", "12", 6, "build");
    let key = store::core::records::text_key("Night shift");
    reader.by_loop = Some(store::core::model::LoopStep {
        stale: true,
        agent: Some(AgentId::new("carrot")),
        role: Some(Role::Author),
        phase: store::core::model::Stage::Working,
        round: 1,
        checks: None,
        verdict: None,
        start: store::core::model::StepStart::Unknown,
        note: None,
        not_started: false,
        prompts: vec![store::core::prompt::Receipt {
            round: 1,
            heads: Default::default(),
            delivered: true,
            alternative: None,
            parts: vec![store::core::prompt::Reference {
                source: "recent steps".into(),
                key: key.clone(),
                bytes: 11,
                results: vec![store::core::prompt::ResultRead {
                    note: "0193a0c4-5b6e-7f00-8000-000000000001".into(),
                    producer: Some(5),
                    bytes: 0..11,
                }],
            }],
        }],
    });
    let mut ended = open("ankh", "12", 5, "plan");
    ended.ended_ms = Some(1_764_770_060_000);
    ended.result = Some(StepResult::Note(
        "0193a0c4-5b6e-7f00-8000-000000000001".into(),
    ));
    let mut changed = ended.clone();
    changed.body.insert("acted".into(), serde_json::json!(true));
    let mut lost = open("quirm", "1", 1, "plan");
    lost.ended_ms = Some(1_764_770_180_001);
    lost.result = Some(StepResult::Lost(()));
    events.push(vec![
        synced("ankh", "13"),
        synced("quirm", "1"),
        Event::StepStarted {
            step: open("ankh", "12", 5, "plan"),
        },
        Event::StepStarted { step: reader },
        Event::StepStarted {
            step: open("ankh", "13", 1, "plan"),
        },
        Event::StepStarted {
            step: open("quirm", "1", 1, "plan"),
        },
    ]);
    events.push(vec![
        Event::StepEnded { step: ended },
        Event::StepChanged { step: changed },
        Event::StepLost { step: lost },
    ]);
    let twelve = IssueId::new("ankh", "12");
    events.push(vec![
        Event::StepFeedback {
            issue: twelve.clone(),
            step: 5,
            feedback: store::core::model::SessionFeedback {
                read_ms: 1_764_772_460_000,
                judged: true,
                corrections: vec![store::core::model::Correction {
                    turn: "41".into(),
                    prompt: "No, the other bell".into(),
                    evidence: Some("the person named another bell".into()),
                }],
                verdicts: vec![store::core::model::SessionVerdict {
                    judge: "judge-model".into(),
                    rubric: None,
                    verdict: "partial".into(),
                    score_hundredths: Some(62),
                    reason: "It rang the wrong bell first".into(),
                }],
                arm: Some("mod".into()),
                ..Default::default()
            },
        },
        Event::StepOutcomeSent {
            issue: twelve.clone(),
            step: 5,
            sent: store::core::model::OutcomeSent {
                at_ms: 1_764_772_460_001,
                failed: None,
            },
        },
    ]);
    let (made, world) = made(events);
    assert_eq!(world.steps.len(), 8, "{:?}", world.steps);
    block_on(store.commit(made)).expect("a commit");
    drop(store);

    let again = db.store("vimes");
    block_on(again.load()).expect("the pools connect");
    db.count_from_now();
    let kept = loaded(&again).expect("a load");
    let n = db.sent();
    assert_eq!(n, 1, "the load sent {n} statements");
    let mut conn = db.conn();
    assert_eq!(kept.steps, world.steps);
    let reader = &kept.steps[&(twelve.clone(), 6)];
    assert!(reader.by_loop.as_ref().unwrap().stale);
    assert_eq!(reader.first_reads().next().unwrap().0, key);
    let mut old = serde_json::to_value(reader).unwrap();
    old["by_loop"].as_object_mut().unwrap().remove("stale");
    old["by_loop"]["prompts"][0]["parts"][0]
        .as_object_mut()
        .unwrap()
        .remove("results");
    let old: IssueStep = serde_json::from_value(old).unwrap();
    assert!(old.first_reads().next().is_none() && !old.by_loop.unwrap().stale);
    let read = &kept.steps[&(twelve, 5)];
    assert!(
        read.feedback.is_some() && read.outcome_sent.is_some(),
        "{read:?}"
    );
    let open = kept.steps_of(None, Some(&ProjectId::new("ankh")), true);
    assert_eq!(
        open.iter()
            .map(|s| (s.issue.to_string(), s.step))
            .collect::<Vec<_>>(),
        vec![
            ("ankh#12".to_string(), 4),
            ("ankh#12".to_string(), 6),
            ("ankh#13".to_string(), 1)
        ]
    );
    let rows: Vec<(String, i64, String)> = db
        .rt
        .block_on(
            sqlx::query(
                "SELECT issue, step, stage FROM temet_work.steps
                 WHERE project = 'ankh' AND ended_ms IS NULL ORDER BY issue, step",
            )
            .fetch_all(&mut conn),
        )
        .expect("the rows")
        .into_iter()
        .map(|r| (r.get("issue"), r.get("step"), r.get("stage")))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("ankh#12".to_string(), 4, "implement".to_string()),
            ("ankh#12".to_string(), 6, "build".to_string()),
            ("ankh#13".to_string(), 1, "plan".to_string())
        ]
    );
}

fn a_lease_survives_a_restart_and_its_holder_keeps_it_with_a_whole_term(db: &Db) {
    use store::core::Host;
    use store::core::command::Command;
    use store::core::ids::MachineId;
    use store::core::model::{ClientLease, LEASE_MOST_MS, LeaseHolder};
    use store::core::reply::Reply;
    let store = db.store("vimes");
    let lease = |kind: &str, key: &str, holder: Option<(&str, u32)>, epoch| ClientLease {
        project: ProjectId::new("ankh"),
        kind: kind.into(),
        key: key.into(),
        holder: holder.map(|(machine, pid)| LeaseHolder {
            machine: MachineId::new(machine),
            pid,
        }),
        epoch,
        until_ms: 1_764_770_180_000,
    };
    let mut events = batches();
    events.push(vec![
        Event::LeaseTaken {
            lease: lease("drive", "morpork", Some(("morpork", 4242)), 1),
        },
        Event::LeaseTaken {
            lease: lease("hub", "", Some(("pseudopolis", 7)), 1),
        },
    ]);
    events.push(vec![Event::LeaseGiven {
        lease: lease("hub", "", None, 1),
    }]);
    let (made, world) = made(events);
    assert_eq!(world.client_leases.len(), 2, "{:?}", world.client_leases);
    block_on(store.commit(made)).expect("a commit");
    drop(store);

    let again = db.store("vimes");
    let kept = loaded(&again).expect("a load");
    assert_eq!(kept.client_leases, world.client_leases);
    let mut conn = db.conn();
    type LeaseRow = (String, String, Option<String>, Option<i64>, i64);
    let rows: Vec<LeaseRow> = db
        .rt
        .block_on(
            sqlx::query(
                "SELECT kind, key, machine, pid, epoch FROM temet_work.leases
                 WHERE project = 'ankh' ORDER BY kind, key",
            )
            .fetch_all(&mut conn),
        )
        .expect("the rows")
        .into_iter()
        .map(|r| {
            (
                r.get("kind"),
                r.get("key"),
                r.get("machine"),
                r.get("pid"),
                r.get("epoch"),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                "drive".to_string(),
                "morpork".to_string(),
                Some("morpork".to_string()),
                Some(4242),
                1
            ),
            ("hub".to_string(), String::new(), None, None, 1),
        ]
    );
    let now = 1_764_780_000_000;
    let mut host = Host::new(kept, Vec::new());
    let take = |kind: &str, key: &str, machine: &str| Command::TakeLease {
        project: ProjectId::new("ankh"),
        kind: kind.into(),
        key: key.into(),
        holder: LeaseHolder {
            machine: MachineId::new(machine),
            pid: 9,
        },
        for_ms: 180_000,
    };
    let reply = host
        .lease_command(now, None, &take("drive", "morpork", "pseudopolis"))
        .expect("a lease command")
        .expect("answered");
    assert_eq!(
        reply,
        Reply::Refused {
            conflict: None,
            why: format!(
                "the lease drive/morpork of ankh is held by morpork pid 4242 until {}",
                now + LEASE_MOST_MS
            )
        }
    );
    let reply = host
        .lease_command(now, None, &take("hub", "", "pseudopolis"))
        .expect("a lease command")
        .expect("answered");
    assert!(
        matches!(&reply, Reply::Leases { leases } if leases[0].epoch == 2),
        "{reply:?}"
    );
}

fn a_steps_setup_an_agents_and_a_folders_read_back_and_older_rows_read_back_as_none(db: &Db) {
    use store::core::corpus::{CorpusFile, Half, Side, Subject, hash_of};
    use store::core::ids::FolderId;
    let store = db.store("vimes");
    let twelve = IssueId::new("ankh", "12");
    let mut events = batches();
    for e in events.iter_mut().flatten() {
        if let Event::AgentStarted {
            agent,
            effort,
            brief,
            base,
            issue_text,
            ..
        } = e
            && *agent == AgentId::new("author-1")
        {
            *effort = Some("high".into());
            *brief = Some(format!("sha256:{}", hash_of(b"Walk the beat")));
            *base = Some("c0ffee0000000000000000000000000000000000".into());
            *issue_text = Some(format!("sha256:{}", hash_of(b"Find who rang the bell")));
        }
    }
    let half = Half {
        from: "/home/vimes/.claude".into(),
        files: vec![CorpusFile {
            path: "CLAUDE.md".into(),
            sha256: hash_of(b"Sam Vimes writes the tests first"),
            size: 32,
            kept: true,
        }],
        why: None,
    };
    let set_up = IssueStep {
        brief: Some(format!("sha256:{}", hash_of(b"Walk the beat"))),
        runtime: Some("claude".into()),
        model: Some("opus".into()),
        effort: Some("high".into()),
        session: Some("vimes-1".into()),
        base: Some("c0ffee0000000000000000000000000000000000".into()),
        issue_text: Some(format!("sha256:{}", hash_of(b"Find who rang the bell"))),
        ..step(twelve.clone(), 5, "plan")
    };
    events.push(vec![
        Event::StepStarted { step: set_up },
        Event::CorpusRead {
            subject: Subject::Step {
                issue: twelve.clone(),
                step: 5,
            },
            side: Side::Config,
            half: half.clone(),
        },
        Event::CorpusRead {
            subject: Subject::Agent {
                agent: AgentId::new("author-1"),
            },
            side: Side::Config,
            half,
        },
        Event::FolderPrepared {
            folder: FolderId::new("f1"),
            issue: twelve.clone(),
            commit: Some("f01de70000000000000000000000000000000000".into()),
        },
    ]);
    let (mut made, world) = made(events);
    let author = &world.agents[&AgentId::new("author-1")];
    assert_eq!(author.effort.as_deref(), Some("high"));
    assert!(author.corpus.is_some());
    assert!(world.steps[&(twelve.clone(), 5)].corpus.is_some());
    assert_eq!(
        world.folders[&FolderId::new("f1")]
            .prepared_commit
            .as_deref(),
        Some("f01de70000000000000000000000000000000000")
    );
    for text in [
        "Walk the beat",
        "Find who rang the bell",
        "Sam Vimes writes the tests first",
    ] {
        let key = store::core::records::text_key(text);
        made.last_mut().expect("a batch").changes.put.insert(
            ObjectKey::Text(twelve.project.clone(), key.clone()),
            store::core::Object::Text(store::core::records::Text {
                project: twelve.project.clone(),
                key,
                version: 1,
                at_ms: 0,
                text: Some(text.into()),
            }),
        );
    }
    block_on(store.commit(made)).expect("a commit");
    assert_eq!(loaded(&store).expect("a load"), world);

    let mut conn = db.conn();
    // mike-keep: rust-sql-from-string each statement is a string literal of this array and takes no input
    for sql in [
        "UPDATE temet_work.steps SET body = body - 'brief' - 'runtime' - 'model' - 'effort'
            - 'session' - 'base' - 'issue_text' - 'corpus'",
        "UPDATE temet_work.agents SET body = body - 'effort' - 'brief' - 'base' - 'issue_text'
            - 'corpus'",
        "UPDATE temet_work.folders SET body = body - 'prepared_commit'",
    ] {
        // mike-keep: rust-sql-from-string `sql` is one of the three literals above and takes no input
        db.rt
            .block_on(sqlx::raw_sql(sql).execute(&mut conn))
            .expect("the row is made old");
    }
    let old = loaded(&store).expect("a load");
    let step = &old.steps[&(twelve, 5)];
    assert_eq!(
        (
            &step.brief,
            &step.runtime,
            &step.base,
            &step.issue_text,
            &step.corpus
        ),
        (&None, &None, &None, &None, &None)
    );
    let author = &old.agents[&AgentId::new("author-1")];
    assert_eq!(
        (&author.effort, &author.brief, &author.base, &author.corpus),
        (&None, &None, &None, &None)
    );
    assert_eq!(old.folders[&FolderId::new("f1")].prepared_commit, None);
}

/// The one row of `sql`'s single column `n`, as text.
fn one(db: &Db, sql: &'static str) -> String {
    let mut conn = db.conn();
    db.rt
        .block_on(sqlx::query(sql).fetch_one(&mut conn))
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .get("n")
}

fn experiments_round_trip(db: &Db) {
    use store::core::experiment::{Arm, State};
    use store::core::ids::{DecisionId, ExperimentId};
    use store::core::model::Stage;
    let store = db.store("vimes");
    let (made, world) = made(store::tests::experimented());
    let twelve = IssueId::new("ankh", "12");
    let running = &world.experiments[&ExperimentId(1)];
    assert_eq!(running.state, State::Running);
    assert_eq!(running.arm(Arm::Variant).collect::<Vec<_>>(), [&twelve]);
    assert_eq!(
        running.arm(Arm::Control).collect::<Vec<_>>(),
        [&IssueId::new("ankh", "13")]
    );
    assert_ne!(running.started_ms, 0, "its start is on the wall clock");
    assert_eq!(world.issues[&twelve].stage, Stage::Done);
    block_on(store.commit(made)).expect("a commit with experiments and a decision");
    assert_eq!(
        one(db, "SELECT count(*)::text AS n FROM temet_work.experiments"),
        "2",
        "one row for each experiment"
    );
    assert_eq!(
        one(
            db,
            "SELECT kind || ' ' || issue AS n FROM temet_work.decisions WHERE key = '40'"
        ),
        "experiment ankh#12"
    );
    assert_eq!(
        loaded(&store).expect("a load").experiments,
        world.experiments
    );
    let kept = loaded(&db.store("vimes")).expect("a load");
    assert_eq!(
        kept.experiments, world.experiments,
        "a daemon that starts again loads the same experiments"
    );
    assert_eq!(kept.issues[&twelve].stage, Stage::Done);
    assert_eq!(
        kept.decisions.get(&DecisionId(40)),
        world.decisions.get(&DecisionId(40)),
        "the decision loads although its issue is done"
    );
    assert!(
        kept.experiments[&ExperimentId(2)].decision == Some(DecisionId(40)),
        "the ended experiment names its decision"
    );
    let mut ruled = world.decisions[&DecisionId(40)].clone();
    ruled.id = DecisionId(41);
    ruled.kind = store::core::model::DecisionKind::Question { n: 1 };
    let mut question = store::Batch::default();
    question.changes.put.insert(
        ObjectKey::Decision(ruled.id),
        store::core::Object::Decision(ruled.clone()),
    );
    block_on(store.commit(vec![question])).expect("a commit of a question's ruling");
    assert_eq!(
        one(
            db,
            "SELECT kind || ' ' || issue AS n FROM temet_work.decisions WHERE key = '41'"
        ),
        "question ankh#12"
    );
    let read = block_on(store.decisions(twelve.clone(), Some(40))).expect("a read");
    assert_eq!(
        read.rows,
        [ruled],
        "a question's ruling reads back as written"
    );
}

fn an_issues_first_start_keeps_its_wall_clock_time(db: &Db) {
    let store = db.store("vimes");
    let (made, world) = made(batches());
    let twelve = IssueId::new("ankh", "12");
    let start = world.issues[&twelve].started_by.clone().expect("a start");
    assert_ne!(start.at_ms, 0, "the start has a wall-clock time");
    block_on(store.commit(made)).expect("a commit");
    assert_eq!(
        one(
            db,
            "SELECT body -> 'issue' -> 'started_by' ->> 'at_ms' AS n
             FROM temet_work.issues WHERE key = 'ankh#12'"
        ),
        start.at_ms.to_string(),
        "the issue's row keeps the time in its body"
    );
    let again = db.store("vimes");
    assert_eq!(
        loaded(&again).expect("a load").issues[&twelve].started_by,
        Some(start)
    );
}

fn launch_safety_round_trips(db: &Db) {
    use store::core::admission::{Key, Phase};
    use store::core::model::AgentState;
    use store::core::{Host, World};
    use store::history::verify;
    let store = db.store("vimes");
    assert_eq!(
        one(
            db,
            "SELECT count(*)::text AS n FROM temet_work.facts WHERE kind = 'kept store' AND key = 'launch_safety'"
        ),
        "0"
    );
    let mut h = Host::new(World::default(), Vec::new());
    let id = AgentId::new("refiner-1");
    for e in [
        synced("ankh", "12"),
        started("refiner-1", Role::Refiner),
        Event::AgentByPerson { agent: id.clone() },
        Event::LaunchPending { agent: id.clone() },
        Event::AgentChanged {
            agent: id.clone(),
            state: AgentState::Errored {
                line: "Usage limit reached".into(),
                limit: true,
            },
            lost: false,
        },
    ] {
        h.handle(1_800_000_000_000, e).unwrap();
    }
    block_on(store.commit(vec![h.take_batch()])).expect("persist pending launch and quota");
    let key = Key::Issue {
        issue: IssueId::new("ankh", "12"),
        role: Role::Refiner,
    };
    let mut w = loaded(&store).expect("reload");
    assert_eq!(w.launches[&key][0].phase, Phase::Pending);
    assert_eq!(w.quotas, h.world().quotas);
    let account = store::core::quota::Key::new("hex", None);
    let due = w.quotas[&account].retry_ms;
    let mut h = Host::new(w, Vec::new());
    let mut old = serde_json::to_value(Event::QuotaProbe {
        account: account.clone(),
        retry_ms: due,
        probe: Some(store::core::outage::Probe::Agent { agent: id.clone() }),
        limit_only: true,
    })
    .unwrap();
    old["QuotaProbe"]
        .as_object_mut()
        .unwrap()
        .remove("limit_only");
    h.handle(due, serde_json::from_value(old).unwrap()).unwrap();
    h.handle(
        due,
        Event::LaunchSettled {
            agent: id.clone(),
            up: true,
        },
    )
    .unwrap();
    block_on(store.commit(vec![h.take_batch()])).expect("persist recovery probe");
    w = loaded(&store).expect("reload probe");
    assert_eq!(w.launches[&key][0].phase, Phase::Settled);
    assert_eq!(w.quotas[&account].agent, Some(id.clone()));
    let mut due = due;
    for wait in [30, 15] {
        let mut h = Host::new(w, Vec::new());
        for e in h.world().quota_events(due) {
            h.handle(due, e).unwrap();
        }
        assert_eq!(h.world().quotas[&account].limit_only, wait == 15);
        for e in [
            Event::Continued {
                agent: id.clone(),
                due_ms: due,
            },
            Event::AgentChanged {
                agent: id.clone(),
                state: AgentState::Errored {
                    line: "API Error: 529 overloaded".into(),
                    limit: false,
                },
                lost: false,
            },
        ] {
            h.handle(due, e).unwrap();
        }
        block_on(store.commit(vec![h.take_batch()])).expect("persist a failed recovery");
        w = loaded(&store).expect("reload a failed recovery");
        due += wait * 60_000;
        let q = &w.quotas[&account];
        assert_eq!((q.failures, q.retry_ms), (2, due));
        let result = block_on(verify(&store, Default::default())).unwrap();
        assert!(result.agrees(), "{wait} min: {result:?}");
    }
    let mut h = Host::new(w, Vec::new());
    for e in h.world().quota_events(due) {
        h.handle(due, e).unwrap();
    }
    h.handle(
        due,
        Event::Continued {
            agent: id.clone(),
            due_ms: due,
        },
    )
    .unwrap();
    h.handle(
        due + 1,
        Event::AgentChanged {
            agent: id,
            state: AgentState::Idle,
            lost: false,
        },
    )
    .unwrap();
    block_on(store.commit(vec![h.take_batch()])).expect("persist recovery");
    assert!(loaded(&store).unwrap().quotas.is_empty());
    for installed in [false, true] {
        db.empty();
        launch_safety_upgrade(db, installed);
    }
}

fn write_order_after_upgrade(db: &Db) {
    use store::core::Host;
    use store::core::write::Write;

    let store = db.store("vimes");
    let repo = "ankh-morpork/watch";
    let ask = |id: &str| Event::WriteAsked {
        id: id.into(),
        repo: repo.into(),
        write: Write::Labels {
            issue: 12,
            labels: vec![id.into()],
        },
    };
    let (legacy, _) = made(vec![vec![
        ask("night"),
        ask("night"),
        Event::WriteFailed {
            id: "night".into(),
            repo: repo.into(),
            kind: "refused".into(),
            why: "The tower is down".into(),
            status: Some(503),
        },
        ask("day"),
    ]]);
    block_on(store.commit(legacy)).unwrap();
    let pruned = block_on(store.prune(store::Retention::days(1_700_000_010_000, 30, 0))).unwrap();
    assert_eq!(pruned.writes, 1);
    db.run(
        "UPDATE temet_work.facts SET body = body - 'writes' WHERE kind = 'counters';
         UPDATE temet_work.writes SET body = body - 'accepted';",
    );
    db.run(include_str!(
        "../migrations/20261212235500_write_acceptance.sql"
    ));
    let world = loaded(&store).unwrap();
    assert_eq!(world.writes.len(), 1);
    assert_eq!(world.writes["day"].accepted, 2);
    assert_eq!(world.counters.writes, 2);
    let mut host = Host::new(world, Vec::new());
    host.handle(1_700_000_011_000, ask("dawn")).unwrap();
    block_on(store.commit(vec![host.take_batch()])).unwrap();
    assert_eq!(loaded(&store).unwrap().writes["dawn"].accepted, 3);
    let result = block_on(store::history::verify(&store, Default::default())).unwrap();
    assert!(result.agrees(), "{result:?}");
}

fn launch_safety_upgrade(db: &Db, installed: bool) {
    use postgres::store::migrate::{MIGRATIONS, migrate, migrate_with};
    use store::core::Host;
    use store::core::model::{AgentAccount, AgentState};
    use store::history::verify;

    let store = db.store("vimes");
    let id = AgentId::new("refiner-1");
    let recovered = AgentId::new("author-1");
    let limited = |agent: &AgentId| Event::AgentChanged {
        agent: agent.clone(),
        state: AgentState::Errored {
            line: "Usage limit reached".into(),
            limit: true,
        },
        lost: false,
    };
    let (legacy, _) = made(vec![vec![
        synced("ankh", "12"),
        started("refiner-1", Role::Refiner),
        Event::AgentByPerson { agent: id.clone() },
        limited(&id),
        Event::Continued {
            agent: id.clone(),
            due_ms: 0,
        },
        limited(&id),
        started("author-1", Role::Author),
        Event::AgentAccount {
            agent: recovered.clone(),
            account: AgentAccount {
                name: "watch".into(),
                folder: "/watch".into(),
            },
        },
        limited(&recovered),
        Event::Continued {
            agent: recovered.clone(),
            due_ms: 0,
        },
        Event::AgentChanged {
            agent: recovered,
            state: AgentState::Idle,
            lost: false,
        },
    ]]);
    block_on(store.commit(legacy)).unwrap();
    db.run("DELETE FROM temet_work.facts WHERE kind IN ('quota', 'launches');
ALTER TABLE temet_work.facts RENAME CONSTRAINT facts_kind_with_machine_listing_check TO facts_kind_with_milestone_run_check;
ALTER TABLE temet_work.claims RENAME CONSTRAINT claims_kind_with_origin_check TO claims_kind_check;
        DELETE FROM public.temet_work_migrations WHERE version >= '20261211180000'");
    let boundary = MIGRATIONS
        .iter()
        .position(|m| m.version() == "20261212120000")
        .unwrap();
    let options = db.options();
    let list = if installed {
        &MIGRATIONS[..boundary]
    } else {
        MIGRATIONS
    };
    db.rt.block_on(migrate_with(&options, list)).unwrap();
    let w = loaded(&store).unwrap();
    assert!(w.launches.is_empty());
    assert_eq!(w.quotas.len(), 1);
    let account = store::core::quota::Key::new("hex", None);
    let due = w.quotas[&account].retry_ms;
    assert_eq!(w.quotas[&account].failures, 2);
    assert_eq!(Some(due), w.agents[&id].continue_ms());
    let check = || block_on(verify(&store, Default::default())).unwrap();
    if !installed {
        let result = check();
        assert!(result.agrees(), "{result:?}");
    }
    let [probe]: [Event; 1] = w
        .quota_events(due)
        .try_into()
        .expect("the remaining limited session gets the recovery turn");
    let mut h = Host::new(w, Vec::new());
    for event in [
        probe,
        Event::Continued {
            agent: id.clone(),
            due_ms: due,
        },
        started("reviewer-1", Role::Reviewer),
        Event::LaunchPending {
            agent: AgentId::new("reviewer-1"),
        },
    ] {
        h.handle(due, event).unwrap();
    }
    block_on(store.commit(vec![h.take_batch()])).unwrap();
    let applied = db.rt.block_on(migrate(&options)).unwrap();
    assert_eq!(applied.len(), MIGRATIONS.len() - list.len());
    assert!(db.rt.block_on(migrate(&options)).unwrap().is_empty());
    let w = loaded(&store).unwrap();
    assert!(w.quotas[&account].sent);
    assert_eq!(w.quotas[&account].agent.as_ref(), Some(&id));
    assert_eq!(w.launches.len(), 1);
    let result = check();
    assert!(result.agrees(), "installed={installed} {result:?}");
    db.run("DELETE FROM temet_work.facts WHERE kind IN ('quota', 'launches')");
    let result = check();
    assert!(
        result
            .differs
            .iter()
            .any(|key| key.starts_with("Launches(")),
        "{result:?}"
    );
    assert!(
        result.differs.iter().any(|key| key.starts_with("Quota(")),
        "{result:?}"
    );
    if installed {
        db.run(
            "UPDATE temet_work.facts SET body = to_jsonb(pg_current_xact_id()::text::numeric)
            WHERE kind = 'kept store' AND key = 'launch_safety'",
        );
        let err = block_on(verify(&store, Default::default())).unwrap_err();
        assert!(err.0.contains("precedes its migration boundary"), "{err}");
    }
}

fn schedules_round_trip(db: &Db) {
    use store::core::{Host, World, schedule};
    let store = db.store("vimes");
    let project = ProjectId::new("watch");
    let mut h = Host::new(World::default(), vec![]);
    h.handle(
        1,
        Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
    )
    .unwrap();
    let definitions = schedule::personal(
        &"[[schedule]]\nproject='watch'\nname='bells'\nevery='hour'\nrun='ring'\ndebounce='10s'"
            .parse()
            .unwrap(),
    )
    .unwrap();
    h.handle(1, Event::PersonalSchedulesSet { definitions })
        .unwrap();
    let (_, run) = scheduled::live();
    h.handle(1, run.event()).unwrap();
    let batch = h.flush(1).unwrap().batch;
    block_on(store.commit(vec![batch])).unwrap();
    let active = loaded(&store).unwrap();
    assert_eq!(active.schedule_runs[&run.key()], run);
    let mut h = Host::new(active, vec![]);
    let cmd = store::core::Command::RunNote {
        run: run.id.clone(),
        text: "Three lamps".into(),
    };
    let events = h.world().events(None, &cmd).unwrap();
    h.keep_run_note(&run.id, "Three lamps", 2).unwrap();
    for event in events {
        h.handle(2, event).unwrap();
    }
    h.handle(
        10,
        Event::ScheduleChanged {
            project: project.clone(),
            name: "bells".into(),
            change: Box::new(schedule::Change::Triggered {
                cause: schedule::Cause::Signal("vimes".into()),
            }),
        },
    )
    .unwrap();
    let night = store::core::ids::MilestoneId::new("Night Watch 1");
    h.handle(
        10,
        Event::MilestoneSynced {
            project: project.clone(),
            milestone: night.clone(),
            due: None,
            number: Some(7),
            open: true,
        },
    )
    .unwrap();
    let sent = store::core::schedule_issue::Sent {
        run: run.id.clone(),
        at_ms: 10,
    };
    let reserved = schedule::Change::IssueSent {
        tracker: "fake ankh-morpork/watch".into(),
        sent: sent.clone(),
    };
    h.handle(10, run.change(reserved)).unwrap();
    let second = h.flush(10).unwrap();
    assert_eq!(second.next_ms, Some(10_010));
    block_on(store.commit(vec![second.batch])).unwrap();
    let w = loaded(&store).unwrap();
    assert_eq!(w.schedule_runs, h.world().schedule_runs);
    assert_eq!(
        w.schedule_runs[&run.key()].result,
        Some(schedule::ResultOfRun::Passed)
    );
    let saved = block_on(store.text(project.clone(), run.report_key()))
        .unwrap()
        .unwrap();
    assert_eq!(saved.text.as_deref(), Some("Three lamps"));
    assert_eq!(w.personal_schedules, h.world().personal_schedules);
    assert_eq!(w.schedule_queues, h.world().schedule_queues);
    let opened = &w.schedule_queues[&project].opened[&run.run.name];
    assert_eq!(opened["fake ankh-morpork/watch"].sent, Some(sent));
    assert_eq!(w.milestones[&project][&night].number, Some(7));
    assert_eq!(w.schedule_due_ms(), Some(10_010));
    let owner = db.store("carrot");
    block_on(store.claim(Stream::Global)).unwrap().unwrap();
    block_on(owner.claim(Stream::Project(project.clone())))
        .unwrap()
        .unwrap();
    let mut project_host = Host::new(loaded(&owner).unwrap(), vec![]);
    let stale = project_host.flush(10_010).unwrap().batch;
    assert!(!stale.writes().contains(&Stream::Global));
    let mut h = Host::new(w, vec![]);
    h.handle(
        20,
        Event::PersonalSchedulesSet {
            definitions: Default::default(),
        },
    )
    .unwrap();
    block_on(store.commit(vec![h.take_batch()])).unwrap();
    let why = block_on(owner.commit(vec![stale])).unwrap_err();
    assert!(why.0.contains("stale") && why.0.contains("global"), "{why}");
    let mut project_host = Host::new(loaded(&owner).unwrap(), vec![]);
    block_on(owner.commit(vec![project_host.flush(10_011).unwrap().batch])).unwrap();
    let w = loaded(&store).unwrap();
    assert!(w.personal_schedules.is_empty());
    assert!(w.schedule_queues[&project].entries.is_empty());
    assert_eq!(w.schedule_due_ms(), None);
}

fn saved_orders_remain_editable_after_load(db: &Db) {
    use serde_json::json;
    use store::core::records::{Order, Position};
    use store::core::{Command, Host, Reply};
    let store = db.store("vimes");
    let project = ProjectId::new("ankh");
    let (initial, world) = made(batches());
    block_on(store.commit(initial)).unwrap();
    let mut host = Host::new(world, Vec::new());
    for (key, body) in [
        ("issues/2", json!(["9", 77, 12, 9])),
        ("milestones", json!(["none", "2", 8, "Hogswatch", 3])),
        ("issues/3", json!([null, 7])),
    ] {
        let command = Command::SetRecord {
            project: project.clone(),
            kind: "order".into(),
            key: key.into(),
            version: Some(0),
            body,
        };
        let reply = host
            .record_command(1_700_000_180_000, None, &command)
            .unwrap()
            .unwrap();
        assert!(matches!(reply, Reply::Records { .. }), "{reply:?}");
    }
    let other = Command::SetRecord {
        project: project.clone(),
        kind: "view".into(),
        key: "milestones".into(),
        body: json!([true]),
        version: Some(0),
    };
    let reply = host
        .record_command(1_700_000_180_000, None, &other)
        .unwrap()
        .unwrap();
    assert!(matches!(reply, Reply::Records { .. }), "{reply:?}");
    block_on(store.commit(vec![host.flush(1_700_000_181_000).unwrap().batch])).unwrap();
    drop(store);
    let mut w = loaded(&db.store("vimes")).unwrap();
    assert_eq!(w.order_lists.len(), 2);
    assert!(
        store::core::records::record(&w, &project, "view", "milestones")
            .unwrap()
            .body
            .is_none()
    );
    assert_eq!(w.order_bodies.len(), 3);
    let change = |milestone, issue, position, members, expect| Command::Order {
        project: project.clone(),
        edit: Order {
            milestone,
            issue,
            position,
            members,
        },
        expect: Some(expect),
    };
    for (command, expected) in [
        (
            change(2, Some(12), Position::Before(9), vec![9, 12], 1),
            json!([12, 9, 77]),
        ),
        (
            change(2, None, Position::After(3), vec![2, 3], 2),
            json!(["none", 8, "Hogswatch", 3, 2]),
        ),
    ] {
        let event = store::core::records::record_event(&w, None, &command).unwrap();
        let Event::RecordSet { record } = &event else {
            panic!()
        };
        assert_eq!(record.body.as_ref(), Some(&expected));
        w.apply(&event);
    }
    let why = store::core::records::record_event(
        &w,
        None,
        &change(3, Some(7), Position::End, vec![7], 3),
    )
    .unwrap_err();
    assert!(why.contains("malformed"), "{why}");
}
