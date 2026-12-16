//! The daemon does not start with an agent whose runtime this build lacks, or a
//! setting that names a runner it lacks, and says which ones it has. It names once a
//! model it no longer reads, and `--hold` starts it held.

#![cfg(all(
    feature = "harness-claude",
    feature = "harness-codex",
    feature = "runner-herdr",
    feature = "store-jsonl",
    feature = "store-postgres"
))]

use crate::each;
use crate::in_process;
use crate::with_database;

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
                labels: None,
                issue: IssueId::new("ankh", "1"),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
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

fn hold_is_logged_before_the_configuration_places_work() {
    let line = ankh_1_after_a_round("start-unheld-order", false);
    assert!(line.contains("plan, round 1"), "{line}");
    let line = ankh_1_after_a_round("start-hold-order", true);
    assert!(
        line.contains("new") && !line.contains("plan, round 1"),
        "{line}"
    );
}

#[test]
fn hold_starts_the_daemon_held_and_its_store_keeps_one_hold_and_the_new_review_rules_once_through_restarts()
 {
    let db = Database::new();
    let dir = dir("start-hold");
    db.claim_global(&temet_work::database::daemon_id(
        &Default::default(),
        &dir.join("events.jsonl"),
    ));
    #[cfg(target_os = "linux")]
    the_first_command_on_a_service_managers_socket_starts_the_daemon_and_is_answered(&db);
    let named = |host: &str| {
        let config = temet_work::config::Config {
            daemon_host: Some(host.into()),
            ..Default::default()
        };
        temet_work::database::keep_daemon_id(&config, &dir.join("named/events.jsonl"))
    };
    std::fs::create_dir_all(dir.join("named")).expect("a folder");
    assert!(named("local").is_err_and(|why| why.contains("daemon_host")));
    for host in ["ankh", "quirm"] {
        assert_eq!(named(host), Ok("ankh".into()), "the first name is kept");
    }
    for hold in [true, false, true] {
        let status = db.round_here(&dir, "", hold).expect("a round");
        assert!(status.starts_with("Held since "), "hold {hold}: {status}");
    }
    assert_eq!(db.events_of("Held"), 1);
    for kind in ["LoopRulesChanged", "StageModelsKept"] {
        assert_eq!(db.events_of(kind), 1, "{kind}");
    }
    #[cfg(target_os = "linux")]
    a_daemon_with_no_machine_file_starts_from_the_database_it_is_given(&db);
}

/// A person's model for ankh's reviewers, in a log in the old shape, is no longer
/// read: the start names it once, with where it is and who set it, and goes on.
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

fn an_agents_runtime_or_a_runner_at_any_level_this_build_lacks_stops_the_daemon_listing_the_ones_it_has()
 {
    let runner = format!("{ANKH}[project.settings.reviewer]\nrunner = \"nonesuch\"\n");
    for (case, config, says) in [
        (
            "an agent's runtime this build lacks",
            "[[agent]]\nid = \"far\"\nruntime = \"nonesuch\"\nmodel = \"hex\"\n",
            &[
                "agent far: runtime \"nonesuch\"",
                "this build has: claude, codex",
            ][..],
        ),
        (
            "a runner this build lacks at any level",
            runner.as_str(),
            &["nonesuch", "herdr"][..],
        ),
    ] {
        let err = round_here(&dir("start-lacks"), config, false).expect_err(case);
        for said in says {
            assert!(err.contains(said), "{case}: {err}");
        }
    }
}

/// The machine file names Jira as an area's tracker: its projects' own files
/// name a project's.
#[cfg(feature = "tracker-jira")]
fn an_area_on_the_jira_tracker_loads_and_the_daemon_polls_it() {
    let config = format!(
        "{ANKH}[[area]]\nid = \"guild\"\nprojects = [\"ankh\"]\ntracker = \"jira\"\n\
         tracker_project = \"ENG\"\n"
    );
    let (text, _) =
        round_here(&dir("start-jira"), &config, false).unwrap_or_else(|e| panic!("{e}"));
    assert!(text.contains("TEMET_WORK_SANDBOX"), "{text}");
}

/// A project on GitLab whose own file names no tracker takes its issues from
/// GitLab's tracker. Before there was one, it showed only "no tracker".
#[cfg(feature = "tracker-gitlab")]
fn a_project_on_gitlab_loads_and_the_daemon_polls_its_gitlab_tracker() {
    let config = "[[project]]\nid = \"watch\"\nrepo = \"gitlab:ankh-morpork/watch\"\n\
                  path = \"/srv/watch\"\n";
    let (text, _) =
        round_here(&dir("start-gitlab"), config, false).unwrap_or_else(|e| panic!("{e}"));
    assert!(text.contains("glab is not run"), "{text}");
    assert!(!text.contains("no tracker"), "{text}");
}

/// Under a service manager that holds the socket, as systemd's socket activation does,
/// no daemon runs until the first command: that command starts it, and the daemon
/// answers it on the socket it was handed.
#[cfg(target_os = "linux")]
fn the_first_command_on_a_service_managers_socket_starts_the_daemon_and_is_answered(db: &Database) {
    use std::process::Command;
    use std::time::{Duration, Instant};

    let dir = dir("start-activated");
    std::fs::write(dir.join("config.toml"), with_database::with_store("")).expect("a config");
    let socket = dir.join("d.sock");
    let mut manager = Command::new("systemd-socket-activate")
        .arg("--listen")
        .arg(&socket)
        .args([
            "--setenv=HOME",
            "--setenv=PATH",
            "--setenv=TEMET_WORK_SANDBOX=1",
        ])
        .arg(format!("--setenv=TEMET_WORK_SOCKET={}", socket.display()))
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

/// A daemon given no machine file but its database, by `--database env:NAME` or by
/// `TEMET_WORK_DATABASE`, starts on what the database holds, lists its projects, groups
/// and agents, and writes the file; with neither it stops as it always did.
#[cfg(target_os = "linux")]
fn a_daemon_with_no_machine_file_starts_from_the_database_it_is_given(db: &Database) {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let seed = dir("start-no-file-seed");
    let group = "[[group]]\nid = \"watch\"\nprojects = [\"ankh\"]\ndoes = [\"refine\"]\n\
                 agent = \"deep\"\n";
    let seeded = db.workd(&seed, &format!("{ANKH}{DEEP}{group}"), &["--once"]);
    assert!(seeded.status.success(), "{seeded:?}");

    let started = |name: &str, args: &[&str], env: Option<(&str, &str)>| {
        let dir = dir(name);
        let file = dir.join("absent.toml");
        let socket = dir.join("d.sock");
        let mut command = Command::new(env!("CARGO_BIN_EXE_temet-workd"));
        command
            .args(args)
            .arg("--config")
            .arg(&file)
            .arg("--log")
            .arg(dir.join("events.jsonl"))
            .env("TEMET_WORK_SANDBOX", "1")
            .env("TEMET_WORK_SOCKET", &socket)
            .env("XDG_CONFIG_HOME", &dir)
            .env("HOME", &dir)
            .env_remove("TEMET_WORK_DATABASE")
            .env_remove("LISTEN_FDS")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if let Some((name, value)) = env {
            command.env(name, value);
        }
        let mut daemon = command.spawn().expect("temet-workd runs");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !socket.exists() && daemon.try_wait().expect("polled").is_none() {
            assert!(
                Instant::now() < deadline,
                "no socket at {}",
                socket.display()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let status = Command::new(env!("CARGO_BIN_EXE_temet-work"))
            .args(["status", "--json"])
            .env("TEMET_WORK_SOCKET", &socket)
            .env_remove("TEMET_WORK_DAEMON")
            .env_remove("TEMET_WORK_AGENT")
            .env_remove(temet_work_core::launch::SECRET_VAR)
            .output()
            .expect("runs");
        let _ = daemon.kill();
        let said = daemon.wait_with_output().expect("ended");
        (
            status,
            String::from_utf8_lossy(&said.stderr).into_owned(),
            file,
        )
    };
    for (name, args, env) in [
        (
            "start-no-file-flag",
            vec!["--database", "env:TEMET_WORK_TEST_STORE"],
            Some((with_database::VAR, db.url())),
        ),
        (
            "start-no-file-env",
            Vec::new(),
            Some(("TEMET_WORK_DATABASE", db.url())),
        ),
    ] {
        let env = env.map(|(n, v)| (n, v.to_string()));
        let (status, said, file) =
            started(name, &args, env.as_ref().map(|(n, v)| (*n, v.as_str())));
        let stdout = String::from_utf8_lossy(&status.stdout);
        assert!(status.status.success(), "{name}: {status:?}\n{said}");
        let view: temet_work_core::View =
            serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{name}: {e}: {stdout}"));
        let ids = |v: Vec<&str>| v.join(",");
        assert_eq!(
            ids(view
                .machine
                .projects
                .iter()
                .map(|p| p.id.as_str())
                .collect()),
            "ankh",
            "{name}: {said}"
        );
        assert_eq!(
            ids(view.machine.groups.iter().map(|g| g.id.as_str()).collect()),
            "watch"
        );
        assert_eq!(
            ids(view.machine.agents.iter().map(|a| a.id.as_str()).collect()),
            "deep"
        );
        let written = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            written.contains("id = \"ankh\"") && written.contains("agent = \"deep\""),
            "{written}"
        );
    }

    let neither = dir("start-no-file-neither");
    let refused = Command::new(env!("CARGO_BIN_EXE_temet-workd"))
        .arg("--config")
        .arg(neither.join("absent.toml"))
        .arg("--log")
        .arg(neither.join("events.jsonl"))
        .env("TEMET_WORK_SANDBOX", "1")
        .env("XDG_CONFIG_HOME", &neither)
        .env("HOME", &neither)
        .env_remove("TEMET_WORK_DATABASE")
        .output()
        .expect("runs");
    assert!(!refused.status.success());
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("cannot read the configuration"), "{said}");
}

#[test]
fn startup_applies_the_machine_settings_and_reports_the_selected_services() {
    each::cases!(
        hold_is_logged_before_the_configuration_places_work,
        a_start_over_a_log_with_a_persons_project_model_names_it_once_as_replaced,
        an_agents_runtime_or_a_runner_at_any_level_this_build_lacks_stops_the_daemon_listing_the_ones_it_has,
        #[cfg(feature = "tracker-jira")]
        an_area_on_the_jira_tracker_loads_and_the_daemon_polls_it,
        #[cfg(feature = "tracker-gitlab")]
        a_project_on_gitlab_loads_and_the_daemon_polls_its_gitlab_tracker,
    );
}
