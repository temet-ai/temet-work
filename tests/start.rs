//! The daemon does not start with an agent in its file whose runtime this
//! build lacks, or a setting that names a runner it lacks, and says which ones
//! it has. It names once a model set before #271 that it no longer reads.
//! `--hold` starts it held. Each daemon here keeps its state in a database of
//! the test's own (`tests/with_database`); an older log is moved in with
//! `temet-workd import` first.

#![cfg(all(
    feature = "harness-claude",
    feature = "harness-codex",
    feature = "runner-herdr",
    feature = "store-jsonl",
    feature = "store-postgres"
))]

mod with_database;

use std::path::Path;

use temet_work_core::Event;
use with_database::{Database, dir};

/// A project in the machine file, with a made-up checkout: the sandbox does not
/// look for it on disk.
const ANKH: &str = "[[project]]\nid = \"ankh\"\nrepo = \"github:ankh-morpork/watch\"\n\
                    path = \"/srv/ankh\"\n";

/// An agent this build runs.
const DEEP: &str =
    "[[agent]]\nid = \"deep\"\nruntime = \"claude\"\nmodel = \"opus\"\neffort = \"high\"\n";

/// One round of the daemon with `flags`, on the configuration `config` and
/// `db`, with its state folder `dir`.
fn once(db: &Database, dir: &Path, config: &str, flags: &[&str]) -> std::process::Output {
    let mut args = vec!["--once"];
    args.extend(flags);
    db.workd(dir, config, &args)
}

/// Writes `events` as an older daemon's log in `dir` and moves it into `db`.
fn imported(db: &Database, dir: &Path, events: &[Event]) {
    let path = dir.join("old.jsonl");
    let (mut log, _) = jsonl::store::Log::open(&path).expect("a log");
    for event in events {
        log.append(1, event).expect("logged");
    }
    drop(log);
    db.import(dir, &path);
}

/// The line `status` prints for ankh#1 after one round on a store that holds
/// it as a new issue, with a configuration whose group would take it, and
/// `flags`.
fn ankh_1_after_a_round(name: &str, flags: &[&str]) -> String {
    use temet_work_core::ids::IssueId;

    let db = Database::new();
    let dir = dir(name);
    imported(
        &db,
        &dir,
        &[
            Event::LogStarted { id: "lamp".into() },
            Event::IssueSynced {
                issue: IssueId::new("ankh", "1"),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                closed: false,
            },
        ],
    );
    let config = format!(
        "{ANKH}{DEEP}[[group]]\nid = \"watch\"\nname = \"Night watch\"\n\
         projects = [\"ankh\"]\ndoes = [\"refine\"]\nagent = \"deep\"\n"
    );
    let out = once(&db, &dir, &config, flags);
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find(|l| l.contains("ankh#1"))
        .unwrap_or_else(|| panic!("no ankh#1 in {out:?}"))
        .to_string()
}

#[test]
fn hold_is_logged_before_the_configuration_places_work() {
    // Without the hold, the group the configuration adds takes the issue at once.
    let line = ankh_1_after_a_round("start-unheld-order", &[]);
    assert!(line.contains("refining"), "{line}");
    let line = ankh_1_after_a_round("start-hold-order", &["--hold"]);
    assert!(line.contains("new") && !line.contains("refining"), "{line}");
}

#[test]
fn hold_starts_the_daemon_held_and_its_store_keeps_one_hold_through_restarts() {
    let db = Database::new();
    let dir = dir("start-hold");
    for flags in [&["--hold"][..], &[], &["--hold"]] {
        let out = once(&db, &dir, "", flags);
        assert!(out.status.success(), "{out:?}");
        let status = String::from_utf8_lossy(&out.stdout);
        assert!(status.starts_with("Held since "), "{flags:?}: {status}");
    }
    assert_eq!(db.events_of("Held"), 1);
}

/// A person's model for ankh's reviewers, in a log written before #271, is
/// no longer read: the groups' agents replaced it. The start names it once,
/// with where it is and who set it, and goes on.
#[test]
fn a_start_over_a_log_with_a_persons_project_model_names_it_once_as_replaced() {
    use temet_work_core::ids::ProjectId;
    use temet_work_core::model::Role;
    use temet_work_core::settings::{Scope, Value};

    let db = Database::new();
    let dir = dir("start-replaced");
    imported(
        &db,
        &dir,
        &[
            Event::LogStarted { id: "lamp".into() },
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "github".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("ankh")),
                role: Some(Role::Reviewer),
                key: "model".into(),
                value: Value::Text("haiku".into()),
                by: "person".into(),
            },
        ],
    );
    let out = once(&db, &dir, ANKH, &["--hold"]);
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        err.matches("no longer read, replaced by the groups' agents in ")
            .count(),
        1,
        "{err}"
    );
    assert!(
        err.contains("model.claude = haiku at ankh for reviewers, set by person"),
        "{err}"
    );
}

#[test]
fn an_agents_runtime_this_build_lacks_stops_the_daemon_listing_the_ones_it_has() {
    let db = Database::new();
    let out = once(
        &db,
        &dir("start-runtime"),
        "[[agent]]\nid = \"far\"\nruntime = \"nonesuch\"\nmodel = \"hex\"\n",
        &[],
    );
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("agent far: runtime \"nonesuch\""), "{err}");
    assert!(err.contains("this build has: claude, codex"), "{err}");
}

#[test]
fn a_runner_this_build_lacks_at_any_level_stops_the_daemon_too() {
    let db = Database::new();
    let config = format!("{ANKH}[project.settings.reviewer]\nrunner = \"nonesuch\"\n");
    let out = once(&db, &dir("start-runner"), &config, &[]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("nonesuch") && err.contains("herdr"), "{err}");
}

/// The machine file names Jira as an area's tracker: its projects' own files
/// name a project's.
#[cfg(feature = "tracker-jira")]
#[test]
fn an_area_on_the_jira_tracker_loads_and_the_daemon_polls_it() {
    let db = Database::new();
    let config = format!(
        "{ANKH}[[area]]\nid = \"guild\"\nprojects = [\"ankh\"]\ntracker = \"jira\"\n\
         tracker_project = \"ENG\"\n"
    );
    let out = once(&db, &dir("start-jira"), &config, &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // The sandbox is on, so Jira is not called; the poll's failure shows it was made.
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("TEMET_WORK_SANDBOX"), "{text}");
}

/// Under a service manager that holds the socket, as systemd's socket activation does,
/// no daemon runs until the first command: that command starts it, and the daemon
/// answers it on the socket it was handed.
#[cfg(target_os = "linux")]
#[test]
fn the_first_command_on_a_service_managers_socket_starts_the_daemon_and_is_answered() {
    use std::process::Command;
    use std::time::{Duration, Instant};

    let db = Database::new();
    let dir = dir("start-activated");
    std::fs::write(dir.join("config.toml"), with_database::with_store("")).expect("a config");
    let socket = dir.join("d.sock");
    // systemd's own stand-in for a socket unit: it binds the socket and, on the first
    // connection, starts the daemon with the socket handed over in LISTEN_FDS.
    let mut manager = Command::new("systemd-socket-activate")
        .arg("--listen")
        .arg(&socket)
        .args([
            "--setenv=HOME",
            "--setenv=PATH",
            "--setenv=TEMET_WORK_SANDBOX=1",
        ])
        .arg(format!("--setenv=TEMET_WORK_SOCKET={}", socket.display()))
        // Its person-token file in the test's folder, never the user's own.
        .arg(format!("--setenv=XDG_CONFIG_HOME={}", dir.display()))
        .arg(format!("--setenv={}={}", with_database::VAR, db.url()))
        .arg(env!("CARGO_BIN_EXE_temet-workd"))
        .arg("--config")
        .arg(dir.join("config.toml"))
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .arg("--hold")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("systemd-socket-activate runs");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !socket.exists() {
        assert!(
            Instant::now() < deadline,
            "no socket at {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let status = Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .arg("status")
        .env("TEMET_WORK_SOCKET", &socket)
        .env_remove("TEMET_WORK_DAEMON")
        .env_remove("TEMET_WORK_AGENT")
        .env_remove(temet_work_core::launch::SECRET_VAR)
        .output()
        .expect("runs");
    manager.kill().expect("stopped");
    let said = manager.wait_with_output().expect("ended");
    assert!(status.status.success(), "{status:?}");
    let text = String::from_utf8_lossy(&status.stdout);
    assert!(text.starts_with("Held since "), "{text}");
    let said = String::from_utf8_lossy(&said.stderr);
    assert!(
        said.contains(&format!(
            "listening at {}, the service manager's socket",
            socket.display()
        )),
        "{said}"
    );
}
