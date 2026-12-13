//! The daemon keeps its state in PostgreSQL: it applies the migrations a database lacks
//! and records each start and why one failed, `temet-workd import` moves an event log in
//! and `verify` agrees with it, and a daemon starts from the database without reading events.

#![cfg(all(feature = "store-jsonl", feature = "store-postgres"))]

mod with_database;

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use temet_work_core::Event;
use temet_work_core::ids::{IssueId, ProjectId};
use with_database::{Database, dir};

/// Writes `events` as an older daemon's log at `path`, a second apart, synced
/// once.
fn log(path: &Path, events: impl IntoIterator<Item = Event>) -> usize {
    let (mut log, _) = jsonl::store::Log::open(path).expect("a log");
    let mut n = 0;
    for (i, event) in events.into_iter().enumerate() {
        log.write(1_700_000_000_000 + 1_000 * i as u64, &event)
            .expect("written");
        n += 1;
    }
    log.sync().expect("synced");
    n
}

fn ankh(n: usize) -> IssueId {
    IssueId::new("ankh", n.to_string())
}

/// `total` events: a project and 12 issues, each synced in turn, a quarter of them
/// closed in the tracker at the last.
fn synced(total: usize) -> Vec<Event> {
    const ISSUES: usize = 12;
    let mut events = vec![
        Event::LogStarted { id: "lamp".into() },
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "github".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
    ];
    let rounds = total.div_ceil(ISSUES);
    for round in 0..rounds {
        for n in 0..ISSUES {
            if events.len() == total {
                break;
            }
            events.push(Event::IssueSynced {
                labels: None,
                issue: ankh(n),
                title: format!("Mend clock tower {n}, look {round}"),
                milestone: None,
                depends_on: vec![],
                order: n as u64,
                from_outside: false,
                closed: round + 2 >= rounds && n % 4 == 0,
            });
        }
    }
    events
}

/// A daemon with no database named, then two on one database whose migrations cannot
/// be applied, once with `--once` and once as a service starts.
fn refuses_missing_database_or_migrations(db: &Database) {
    let none = dir("database-none");
    std::fs::write(none.join("config.toml"), "").expect("a config");
    let out = Command::new(env!("CARGO_BIN_EXE_temet-workd"))
        .args(["--once", "--config"])
        .arg(none.join("config.toml"))
        .arg("--log")
        .arg(none.join("events.jsonl"))
        .env("TEMET_WORK_SANDBOX", "1")
        .output()
        .expect("runs");
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("has no [store] database"), "{said}");
    assert!(said.contains("docs/configuration.md"), "{said}");

    let held = db.events_of("Held");
    db.forget_migrations();
    let unmigrated = dir("database-unmigrated");
    let out = db.workd(&unmigrated, "", &["--once"]);
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.contains("the database's migrations could not be applied"),
        "{said}"
    );
    assert_eq!(db.events_of("Held"), held);

    let dir = dir("database-start-records");
    let out = db.workd(&dir, "", &[]);
    assert!(!out.status.success(), "{out:?}");
    let records = std::fs::read_to_string(temet_work::starts::beside(&dir.join("events.jsonl")))
        .expect("the start records");
    let marks: Vec<_> = records
        .lines()
        .filter_map(temet_work_core::starts::Mark::parse)
        .collect();
    assert!(
        matches!(marks.as_slice(), [temet_work_core::starts::Mark::Started { .. }, temet_work_core::starts::Mark::Failed { why, .. }] if why.contains("could not be applied")),
        "{records}"
    );
}

/// A daemon imports once and starts without reading events, then records a start
/// refused for migrations it cannot apply.
#[test]
fn a_daemon_checks_its_database_imports_once_starts_without_reading_events_and_records_failed_migrations()
 {
    let db = Database::new();
    let dir = dir("database-imported");
    let file = dir.join("old.jsonl");
    let n = log(&file, synced(60));
    assert_eq!(n, 60);
    db.import(&file);
    let out = db.workd(&dir, "", &["verify"]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("replayed 60 events"), "{said}");
    assert!(said.contains("holds what its events replay to"), "{said}");
    let again = db.workd(&dir, "", &["import", file.to_str().expect("UTF-8")]);
    assert!(!again.status.success(), "{again:?}");
    let said = String::from_utf8_lossy(&again.stderr);
    assert!(said.contains("already holds events"), "{said}");

    let reads = db.calls_like("%(xid, position) >%");
    let started = Instant::now();
    let project = "[[project]]\nid = \"ankh\"\nrepo = \"github:ankh-morpork/watch\"\n\
                   path = \"/srv/ankh\"\n";
    let out = db.workd(&dir, project, &["--once", "--hold"]);
    let took = started.elapsed();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        db.calls_like("%(xid, position) >%"),
        reads,
        "the start read events"
    );
    assert!(took < Duration::from_secs(2), "the start took {took:?}");
    let status = String::from_utf8_lossy(&out.stdout);
    assert!(status.contains("ankh#1 "), "{status}");
    let world = db.world();
    assert_eq!(world.issues.len(), 12);
    assert_eq!(
        world.issues[&ankh(4)].stage,
        temet_work_core::model::Stage::Done
    );
    refuses_missing_database_or_migrations(&db);
}
