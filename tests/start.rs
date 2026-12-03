//! The daemon does not start with an agent in its file whose runtime this
//! build lacks, or a setting that names a runner it lacks, and says which ones
//! it has. It names once a model set before #271 that it no longer reads.
//! `--hold` starts it held. A start here runs in the test's process, as
//! `temet-workd --once` runs it ([`temet_work::starting`]), on an event log in
//! the test's folder, or, for what a start keeps through restarts, on a
//! database of the test's own (`tests/with_database`); a start by the service
//! manager runs `temet-workd` on one.

#![cfg(all(
    feature = "harness-claude",
    feature = "harness-codex",
    feature = "runner-herdr",
    feature = "store-jsonl",
    feature = "store-postgres"
))]

mod in_process;
mod with_database;

use in_process::{round_here, written};
use temet_work_core::Event;
use with_database::{Database, dir};

/// A project in the machine file, with a made-up checkout: the sandbox does not
/// look for it on disk.
const ANKH: &str = "[[project]]\nid = \"ankh\"\nrepo = \"github:ankh-morpork/watch\"\n\
                    path = \"/srv/ankh\"\n";

/// An agent this build runs.
const DEEP: &str =
    "[[agent]]\nid = \"deep\"\nruntime = \"claude\"\nmodel = \"opus\"\neffort = \"high\"\n";

/// The line `status` prints for ankh#1 after one round on a log that holds
/// it as a new issue, with a configuration whose group would take it, held
/// when `hold`.
fn ankh_1_after_a_round(name: &str, hold: bool) -> String {
    use temet_work_core::ids::IssueId;

    let dir = dir(name);
    written(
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
    let (text, _) = round_here(&dir, &config, hold).unwrap_or_else(|e| panic!("{e}"));
    text.lines()
        .find(|l| l.contains("ankh#1"))
        .unwrap_or_else(|| panic!("no ankh#1 in {text}"))
        .to_string()
}

#[test]
fn hold_is_logged_before_the_configuration_places_work() {
    // Without the hold, the group the configuration adds takes the issue at once.
    let line = ankh_1_after_a_round("start-unheld-order", false);
    assert!(line.contains("refining"), "{line}");
    let line = ankh_1_after_a_round("start-hold-order", true);
    assert!(line.contains("new") && !line.contains("refining"), "{line}");
}

#[test]
fn hold_starts_the_daemon_held_and_its_store_keeps_one_hold_through_restarts() {
    let db = Database::new();
    let dir = dir("start-hold");
    for hold in [true, false, true] {
        let status = db.round_here(&dir, "", hold).expect("a round");
        assert!(status.starts_with("Held since "), "hold {hold}: {status}");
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

    let dir = dir("start-replaced");
    written(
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
    let (_, replaced) = round_here(&dir, ANKH, true).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        replaced,
        ["model.claude = haiku at ankh for reviewers, set by person"]
    );
}

#[test]
fn an_agents_runtime_this_build_lacks_stops_the_daemon_listing_the_ones_it_has() {
    let err = round_here(
        &dir("start-runtime"),
        "[[agent]]\nid = \"far\"\nruntime = \"nonesuch\"\nmodel = \"hex\"\n",
        false,
    )
    .expect_err("refused");
    assert!(err.contains("agent far: runtime \"nonesuch\""), "{err}");
    assert!(err.contains("this build has: claude, codex"), "{err}");
}

#[test]
fn a_runner_this_build_lacks_at_any_level_stops_the_daemon_too() {
    let config = format!("{ANKH}[project.settings.reviewer]\nrunner = \"nonesuch\"\n");
    let err = round_here(&dir("start-runner"), &config, false).expect_err("refused");
    assert!(err.contains("nonesuch") && err.contains("herdr"), "{err}");
}

/// The machine file names Jira as an area's tracker: its projects' own files
/// name a project's.
#[cfg(feature = "tracker-jira")]
#[test]
fn an_area_on_the_jira_tracker_loads_and_the_daemon_polls_it() {
    let config = format!(
        "{ANKH}[[area]]\nid = \"guild\"\nprojects = [\"ankh\"]\ntracker = \"jira\"\n\
         tracker_project = \"ENG\"\n"
    );
    let (text, _) =
        round_here(&dir("start-jira"), &config, false).unwrap_or_else(|e| panic!("{e}"));
    // The sandbox is on, so Jira is not called; the poll's failure shows it was made.
    assert!(text.contains("TEMET_WORK_SANDBOX"), "{text}");
}

/// A project on GitLab whose own file names no tracker takes its issues from
/// GitLab's tracker. Before there was one, it showed only "no tracker".
#[cfg(feature = "tracker-gitlab")]
#[test]
fn a_project_on_gitlab_loads_and_the_daemon_polls_its_gitlab_tracker() {
    let config = "[[project]]\nid = \"watch\"\nrepo = \"gitlab:ankh-morpork/watch\"\n\
                  path = \"/srv/watch\"\n";
    let (text, _) =
        round_here(&dir("start-gitlab"), config, false).unwrap_or_else(|e| panic!("{e}"));
    // The sandbox is on, so glab is not run; the poll's failure shows it was asked.
    assert!(text.contains("glab is not run"), "{text}");
    assert!(!text.contains("no tracker"), "{text}");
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
        std::thread::sleep(Duration::from_millis(2));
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
