//! The daemon keeps its state in PostgreSQL: it applies the migrations a database lacks
//! and records each start and why one failed, `temet-workd import` moves an event log in
//! and `verify` agrees with it, and a daemon starts from the database without reading events.

#![cfg(all(feature = "store-jsonl", feature = "store-postgres"))]

mod each;
mod in_process;
mod with_database;

#[path = "database/old_shape.rs"]
mod old_shape;
#[path = "database/start.rs"]
mod start;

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

/// Checks on one database, in order: the import finds it without events, and the last
/// takes its migrations away.
#[test]
fn a_daemon_imports_once_starts_without_reading_events_is_given_its_database_by_address_or_file_and_records_failed_migrations()
 {
    let db = Database::new();
    imports_once_and_starts_without_reading_events(&db);
    database_use_checks_address(&db);
    database_file_is_a_daemon_fallback(&db);
    refuses_missing_database_or_migrations(&db);
}

fn imports_once_and_starts_without_reading_events(db: &Database) {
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
}

fn isolated(program: &str, home: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_STATE_HOME", home)
        .env("TEMET_WORK_SOCKET", home.join("no-daemon.sock"))
        .env_remove("TEMET_WORK_DATABASE")
        .env_remove("MISSING_WATCH_DATABASE")
        .env_remove("TEMET_WORK_DAEMON");
    command
}

fn database_use_checks_address(db: &Database) {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    let home = dir("database-use");
    let path = home.join("temet-work/database");
    let (server, name) = db.url().rsplit_once('/').unwrap();
    let good = format!("{server}/{name}?password=WatchSecret");
    let bad = format!("{server}/missing_watch?password=WatchSecret");
    let run = |args: &[&str], success| {
        let out = isolated(env!("CARGO_BIN_EXE_temet-work"), &home)
            .arg("database")
            .args(args)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!text.contains("WatchSecret"));
        assert_eq!(out.status.success(), success, "{text}");
        text
    };
    run(&["use", &bad], false);
    assert!(!path.exists());
    assert!(run(&["status"], false).contains("temet-work database start"));
    let calls = || db.calls_like("SELECT $1");
    let before = calls();
    run(&["use", &good], true);
    assert_eq!(calls(), before + 1);
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
    let saved = format!("{good}\n");
    run(&["use", &bad], false);
    let status = run(&["status"], true);
    assert!(
        status.contains(name) && status.contains("127.0.0.1:5433") && status.contains("answers"),
        "{status}"
    );
    assert_eq!(calls(), before + 2);
    assert_eq!(fs::read(&path).unwrap(), saved.as_bytes());
    fs::write(&path, &bad).unwrap();
    let down = run(&["status"], false);
    assert!(
        down.contains("missing_watch")
            && down.contains("127.0.0.1:5433")
            && down.contains("did not answer"),
        "{down}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    run(&["use", &good], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
}

fn database_file_is_a_daemon_fallback(db: &Database) {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let home = dir("database-fallback");
    let file = home.join("temet-work/config.toml");
    let selection = file.with_file_name("database");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&selection, db.url()).unwrap();
    fs::set_permissions(&selection, fs::Permissions::from_mode(0o600)).unwrap();
    let migrate = |args: &[&str], override_url: Option<&str>, success| {
        let mut command = isolated(env!("CARGO_BIN_EXE_temet-workd"), &home);
        if let Some(url) = override_url {
            command.env("TEMET_WORK_DATABASE", url);
        }
        let out = command
            .env("WATCH_DATABASE", db.url())
            .arg("migrate")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.success(), success, "{args:?} {out:?}");
    };
    migrate(&[], None, true);
    assert!(!file.exists());
    let round = isolated(env!("CARGO_BIN_EXE_temet-workd"), &home)
        .env("HOME", &home)
        .env("TEMET_WORK_SANDBOX", "1")
        .arg("--once")
        .output()
        .unwrap();
    assert!(round.status.success(), "{round:?}");
    migrate(&["--config", "other.toml"], None, false);
    fs::write(home.join("other.toml"), "").unwrap();
    migrate(&["--config", "other.toml"], None, false);
    migrate(&["--config", "other.toml"], Some(db.url()), true);
    fs::write(&file, "").unwrap();
    migrate(&[], None, true);
    let bad = "postgres://127.0.0.1:5433/missing_watch";
    fs::write(&file, "[store]\ndatabase = 'env:MISSING_WATCH_DATABASE'").unwrap();
    migrate(&[], None, false);
    migrate(&[], Some(db.url()), true);
    migrate(
        &["--database", "env:MISSING_WATCH_DATABASE"],
        Some(db.url()),
        false,
    );
    fs::write(&selection, bad).unwrap();
    fs::write(&file, "[store]\ndatabase = 'env:WATCH_DATABASE'").unwrap();
    migrate(&[], None, true);
    migrate(&[], Some(bad), false);
    migrate(&["--database", "env:WATCH_DATABASE"], Some(bad), true);
    fs::write(&file, "invalid = [").unwrap();
    migrate(&[], Some(db.url()), false);
}
