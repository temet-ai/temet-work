//! The daemon keeps its state in PostgreSQL: it does not start without
//! `[store] database` or on a database that lacks a migration, and says what
//! to do; `temet-workd import` moves an event log in and `verify` agrees with
//! it; a daemon starts from what the database holds without reading its
//! events; and `temet-work status` shows the database's figures.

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

/// `total` events: a project and 12 issues, each synced in turn, a quarter of
/// them closed in the tracker at the last. Few issues, because a replay marks
/// every issue after every event: 2,000 issues took import and verify of
/// 10,000 events past 20 s in a debug build.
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
                issue: ankh(n),
                title: format!("Mend clock tower {n}, look {round}"),
                milestone: None,
                depends_on: vec![],
                order: n as u64,
                // The last round may be cut short at the total, so the
                // closing comes in the two last.
                closed: round + 2 >= rounds && n % 4 == 0,
            });
        }
    }
    events
}

#[test]
fn a_daemon_without_a_database_named_does_not_start_and_names_the_key() {
    let dir = dir("database-none");
    std::fs::write(dir.join("config.toml"), "").expect("a config");
    let out = Command::new(env!("CARGO_BIN_EXE_temet-workd"))
        .args(["--once", "--config"])
        .arg(dir.join("config.toml"))
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .env("TEMET_WORK_SANDBOX", "1")
        .output()
        .expect("runs");
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("has no [store] database"), "{said}");
    assert!(said.contains("docs/configuration.md"), "{said}");
}

#[test]
fn a_daemon_on_a_database_missing_a_migration_does_not_start_and_names_it() {
    let db = Database::new();
    db.forget_migrations();
    let dir = dir("database-unmigrated");
    let out = db.workd(&dir, "", &["--once"]);
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("lacks the migration 2026"), "{said}");
    assert!(said.contains("temet-workd migrate"), "{said}");
    // The ledger lost its rows, not the schema: migrate puts them back by
    // applying the migration again, which a database with the tables refuses.
    assert_eq!(db.events_of("Held"), 0);
}

#[test]
fn an_imported_log_verifies_and_a_second_import_is_refused() {
    let db = Database::new();
    let dir = dir("database-imported");
    let file = dir.join("old.jsonl");
    let n = log(&file, synced(300));
    assert_eq!(n, 300);
    db.import(&dir, &file);
    let out = db.workd(&dir, "", &["verify"]);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("replayed 300 events"), "{said}");
    assert!(said.contains("holds what its events replay to"), "{said}");
    // A second import into a database that holds events is refused.
    let again = db.workd(&dir, "", &["import", file.to_str().expect("UTF-8")]);
    assert!(!again.status.success(), "{again:?}");
    let said = String::from_utf8_lossy(&again.stderr);
    assert!(said.contains("already holds events"), "{said}");
}

/// The verify and the refused second import are the test above's, on 300
/// events. This one checks only that a start reads none of the events it
/// loads after: it counts the statements that read events, which stay at
/// none however long the log is, so 1,000 events show it as 10,000 did, at a
/// tenth of the import.
#[test]
fn a_daemon_starts_from_a_thousand_imported_events_without_reading_them() {
    let db = Database::new();
    let dir = dir("database-thousand");
    let file = dir.join("old.jsonl");
    let n = log(&file, synced(1_000));
    assert_eq!(n, 1_000);
    db.import(&dir, &file);
    // The reads of events go from a cursor; a start sends none.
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
    // A closed issue is done, and its world holds it.
    let world = db.world();
    assert_eq!(world.issues.len(), 12);
    assert_eq!(
        world.issues[&ankh(4)].stage,
        temet_work_core::model::Stage::Done
    );
}

#[test]
fn status_on_a_running_daemon_shows_the_databases_figures() {
    let db = Database::new();
    let dir = dir("database-status");
    std::fs::write(dir.join("config.toml"), with_database::with_store("")).expect("a config");
    // A short path, since a socket's is capped at about a hundred bytes, in a
    // folder only this user may enter, made new here.
    let private = std::env::temp_dir().join(format!("tw-db-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&private);
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&private)
        .expect("a private folder");
    let socket = private.join("d.sock");
    let mut daemon = db
        .on(&mut Command::new(env!("CARGO_BIN_EXE_temet-workd")))
        .arg("--config")
        .arg(dir.join("config.toml"))
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .arg("--hold")
        .env("TEMET_WORK_SOCKET", &socket)
        .env("TEMET_WORK_SANDBOX", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the daemon runs");
    let until = Instant::now() + Duration::from_secs(10);
    while std::os::unix::net::UnixStream::connect(&socket).is_err() {
        if let Ok(Some(ended)) = daemon.try_wait() {
            panic!("the daemon ended: {ended}");
        }
        assert!(Instant::now() < until, "the daemon did not answer");
        std::thread::sleep(Duration::from_millis(20));
    }
    let status = Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .arg("status")
        .env("TEMET_WORK_SOCKET", &socket)
        .env_remove("TEMET_WORK_DAEMON")
        .env_remove("TEMET_WORK_AGENT")
        .env_remove(temet_work_core::launch::SECRET_VAR)
        .output()
        .expect("runs");
    let _ = daemon.kill();
    let _ = daemon.wait();
    let _ = std::fs::remove_dir_all(&private);
    assert!(status.status.success(), "{status:?}");
    let text = String::from_utf8_lossy(&status.stdout);
    assert!(text.contains("Database\n  database round trip: "), "{text}");
    assert!(text.contains("  statements "), "{text}");
}
