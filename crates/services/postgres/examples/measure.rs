//! Times the PostgreSQL store's commits, alone and with eight writers, and a load
//! of an imported event log, on the test server at `TEMET_WORK_TEST_DATABASE`:
//! `cargo run --release -p postgres --example measure -- [LOG]`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use postgres::store::PgStore;
use postgres::store::testdb::TestDb;
use sqlx::{Connection, Row};
use store::core::ids::IssueId;
use store::core::{Batch, Event, Object, ObjectKey, Stream, World};
use store::{Store, block_on};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The 50th and 99th percentiles, and the largest, in milliseconds.
fn spread(mut times: Vec<Duration>) -> (f64, f64, f64) {
    times.sort();
    let at = |p: f64| ms(times[((times.len() - 1) as f64 * p).round() as usize]);
    (at(0.5), at(0.99), ms(*times.last().expect("a time")))
}

fn row(what: &str, n: usize, times: Vec<Duration>) {
    let (p50, p99, max) = spread(times);
    println!("| {what} | {n} | {p50:.2} | {p99:.2} | {max:.2} |");
}

/// A batch like most the daemon commits: one event about an issue and the
/// issue as it is after it.
fn told(issue: &IssueId, object: &Object, at: u64) -> Batch {
    let mut b = Batch {
        events: vec![(
            at,
            Event::Told {
                issue: issue.clone(),
                upto: 0,
            },
        )],
        streams: vec![Stream::Issue(issue.clone())],
        ..Batch::default()
    };
    b.changes
        .put
        .insert(ObjectKey::Issue(issue.clone()), object.clone());
    b
}

/// An issue object from the store part's fixture, renamed to `id`.
fn an_issue(id: &IssueId) -> Object {
    let (_, world) = store::tests::made(store::tests::batches());
    let mut issue = world.issues.values().next().expect("an issue").clone();
    issue.id = id.clone();
    Object::Issue {
        revision: 1,
        issue,
        updated: Some(1),
    }
}

/// Commits `n` batches from each of `writers` writers at once, each on an
/// issue of its own, and gives each commit's time.
fn commits(db: &TestDb, rt: &tokio::runtime::Runtime, writers: usize, n: usize) -> Vec<Duration> {
    commits_with(db.options(), rt, writers, n)
}

/// [`commits`] on connections made with `options`.
fn commits_with(
    options: sqlx::postgres::PgConnectOptions,
    rt: &tokio::runtime::Runtime,
    writers: usize,
    n: usize,
) -> Vec<Duration> {
    let threads: Vec<_> = (0..writers)
        .map(|w| {
            let store = {
                let _on = rt.enter();
                PgStore::open_with(&options, &format!("writer-{w}")).expect("a store")
            };
            std::thread::spawn(move || {
                let issue = IssueId::new(format!("quirm{w}"), "1");
                let object = an_issue(&issue);
                block_on(store.load()).expect("a load");
                (0..n)
                    .map(|i| {
                        let batch = told(&issue, &object, 1_700_000_000_000 + i as u64);
                        let t = Instant::now();
                        block_on(store.commit(vec![batch])).expect("a commit");
                        t.elapsed()
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    threads
        .into_iter()
        .flat_map(|t| t.join().expect("a writer"))
        .collect()
}

/// The events of a log file, with their times.
fn read_log(path: &str) -> Vec<(u64, Event)> {
    let text = std::fs::read_to_string(path).expect("the log");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            let at = v.get("at_ms")?.as_u64()?;
            let event: Event = serde_json::from_value(v.get("event")?.clone()).ok()?;
            Some((at, event))
        })
        .collect()
}

fn main() {
    let log = std::env::args().nth(1);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("a runtime");
    let db = rt.block_on(TestDb::new()).unwrap_or_else(|e| panic!("{e}"));
    println!("| What | Count | p50 ms | p99 ms | Largest ms |");
    println!("|---|---|---|---|---|");
    let _ = commits(&db, &rt, 1, 50);
    row(
        "Commit of one batch, one writer",
        500,
        commits(&db, &rt, 1, 500),
    );
    rt.block_on(
        sqlx::raw_sql(
            "CREATE FUNCTION public.pg_notify(text, text) RETURNS void
             LANGUAGE sql AS $$ SELECT $$",
        )
        .execute(
            &mut rt
                .block_on(sqlx::PgConnection::connect_with(&db.options()))
                .expect("a connection"),
        ),
    )
    .expect("the stand-in");
    let silent = db
        .options()
        .options([("search_path", "public, pg_catalog")]);
    const ROUNDS: usize = 8;
    const EACH: usize = 125;
    let (mut notified, mut nowhere) = (Vec::new(), Vec::new());
    for round in 0..ROUNDS {
        let mut with = || notified.extend(commits(&db, &rt, 8, EACH));
        let mut without = || nowhere.extend(commits_with(silent.clone(), &rt, 8, EACH));
        if round % 2 == 0 {
            with();
            without();
        } else {
            without();
            with();
        }
    }
    let (n50, n99, _) = spread(notified.clone());
    let (s50, s99, _) = spread(nowhere.clone());
    row(
        "Commit of one batch, eight writers at once, notified",
        notified.len(),
        notified,
    );
    row(
        "The same, notifications sent nowhere",
        nowhere.len(),
        nowhere,
    );
    println!(
        "| The wait on the notification lock: notified less nowhere | | {:.2} | {:.2} | |",
        n50 - s50,
        n99 - s99
    );

    if let Some(log) = log {
        let events = read_log(&log);
        let n = events.len();
        let replays: Vec<Duration> = (0..5)
            .map(|_| {
                let t = Instant::now();
                let _ = World::default().replay_at(events.iter().map(|(t, e)| (*t, e)));
                t.elapsed()
            })
            .collect();
        row(
            &format!("Replay of the log ({n} events), today's start"),
            5,
            replays,
        );
        let store = {
            let _on = rt.enter();
            PgStore::open_with(&db.options(), "import").expect("a store")
        };
        block_on(store.load()).expect("a load");
        rt.block_on(
            sqlx::raw_sql("TRUNCATE temet_work.issues, temet_work.events, temet_work.streams")
                .execute(&store.write_pool()),
        )
        .expect("emptied");
        let mut world = World::default();
        let mut batches = Vec::new();
        for chunk in events.chunks(1_000) {
            let mut b = Batch::default();
            for (at, e) in chunk {
                world.apply_at(*at, e);
                b.streams.push(world.stream(e));
                b.events.push((*at, e.clone()));
            }
            batches.push(b);
        }
        let t = Instant::now();
        for b in batches {
            block_on(store.commit(vec![b])).expect("the events commit");
        }
        let mut objects = Batch::default();
        objects.changes.put = world.objects().objects;
        let count = objects.changes.put.len();
        block_on(store.commit(vec![objects])).expect("the objects commit");
        row(
            &format!("Import of the log ({n} events, {count} objects)"),
            1,
            vec![t.elapsed()],
        );
        let loads: Vec<Duration> = (0..10)
            .map(|_| {
                let t = Instant::now();
                let loaded = block_on(store.load()).expect("a load");
                let _ = World::from_loaded(loaded, BTreeMap::new());
                t.elapsed()
            })
            .collect();
        row(
            "Load of the imported store, and the world built from it",
            10,
            loads,
        );
        let largest = rt
            .block_on(
                sqlx::query(
                    "SELECT key, pg_column_size(body) AS size FROM temet_work.issues
                     ORDER BY pg_column_size(body) DESC LIMIT 1",
                )
                .fetch_one(&store.read_pool()),
            )
            .expect("the largest issue");
        let key: String = largest.get("key");
        let size: i32 = largest.get("size");
        let (project, number) = key.split_once('#').expect("an issue key");
        let issue = IssueId::new(project, number);
        let object = world
            .objects()
            .objects
            .remove(&ObjectKey::Issue(issue.clone()))
            .expect("the issue");
        let store = Arc::new(store);
        let rewrites: Vec<Duration> = (0..200)
            .map(|i| {
                let batch = told(&issue, &object, 1_800_000_000_000 + i);
                let t = Instant::now();
                block_on(store.commit(vec![batch])).expect("a commit");
                t.elapsed()
            })
            .collect();
        row(
            &format!("Commit that rewrites the largest issue row ({size} bytes stored)"),
            200,
            rewrites,
        );
    }
    rt.block_on(db.drop()).expect("the database is dropped");
}
