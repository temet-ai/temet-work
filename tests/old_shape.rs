//! A machine file in the shape before #271 stops the start with one message
//! naming each old key and the key that replaced it (decision 123); a save of
//! one while the daemon runs is refused and the last good file stays. A log
//! written before the change still replays: the clones the new file does not
//! list leave once their issues finish, and no issue changes stage.

#![cfg(all(
    feature = "store",
    feature = "harness-claude",
    feature = "runner-herdr"
))]

use std::path::{Path, PathBuf};
use std::process::Command;

use temet_work::config::{self, Config};
use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId};
use temet_work_core::model::{Check, FolderKind, Plan, Stage};
use temet_work_core::{Event, World};

/// This machine's file before #271, in its parts, with made-up names.
const OLD: &str = r#"
[[project]]
id = "ankh"
tracker = "github"
name = "ankh-morpork/watch"

[[folder]]
id = "ankh-1"
project = "ankh"
path = "/srv/ankh-1"

[[folder]]
id = "ankh-2"
project = "ankh"
path = "/srv/ankh-2"

[[group]]
id = "watch"
projects = ["ankh"]
milestones = ["Next"]
refining_at_once = 5
model = "sonnet"
"#;

/// The same machine in the new shape.
const NEW: &str = r#"
[[project]]
id = "ankh"
repo = "github:ankh-morpork/watch"
path = "/srv/vimes/watch"
authors = 2

[[agent]]
id = "sonnet"
runtime = "claude"
model = "sonnet"
effort = "medium"

[[group]]
id = "watch"
projects = ["ankh"]
milestones = ["Next"]
does = ["refine", "author", "review", "arbitrate"]
refining_at_once = 5
agent = "sonnet"
"#;

fn dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

/// One round of the daemon on `config` and the log in `dir`.
fn round(dir: &Path, config: &str) -> std::process::Output {
    let file = dir.join("config.toml");
    std::fs::write(&file, config).expect("a config");
    Command::new(env!("CARGO_BIN_EXE_temet-workd"))
        .args(["--once", "--config"])
        .arg(&file)
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .env("TEMET_WORK_SANDBOX", "1")
        .output()
        .expect("runs")
}

#[test]
fn an_old_file_stops_the_start_with_one_message_naming_each_old_key_and_its_replacement() {
    let dir = dir("old-shape-start");
    let out = round(&dir, OLD);
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    for (old, new) in [
        ("[[folder]] (ankh-1, ankh-2)", "authors = N"),
        (
            "[[project]] ankh name",
            "repo = \"github:ankh-morpork/watch\"",
        ),
        ("[[project]] ankh tracker", "[project] tracker"),
        ("[[group]] watch has no does", "does = ["),
        ("[[group]] watch model = \"sonnet\"", "[[agent]]"),
    ] {
        assert!(said.contains(old) && said.contains(new), "{old}: {said}");
    }
    assert!(!dir.join("events.jsonl").exists(), "nothing is logged");
}

#[test]
fn a_save_of_an_old_file_while_the_daemon_runs_is_refused_and_the_last_good_one_stays() {
    let path = Path::new("config.toml");
    let world = World {
        worktrees: Some("/srv/worktrees".into()),
        ..World::default()
    };
    let good = config::prepare(&world, path, NEW).expect("the new shape");
    let (world, _) = world.replay_onto(good.events());
    let why = config::prepare(&world, path, OLD).expect_err("the old shape");
    assert!(why.contains("before temet-work#271"), "{why}");
    // The daemon's reload keeps what the good file gave (src/daemon.rs `reload`).
    assert_eq!(
        Config::parse(NEW).expect("parse").events(&world),
        Vec::new(),
        "the world is still the good file's"
    );
}

#[test]
fn a_log_written_before_the_change_replays_and_its_clones_leave_once_their_issues_finish() {
    let dir = dir("old-log-replay");
    let issue = IssueId::new("ankh", "1");
    let (mut log, _) = store::Log::open(&dir.join("events.jsonl")).expect("a log");
    let plan = Plan {
        checks: vec![Check::new("the clock strikes", "the bell test")],
        ..Plan::default()
    };
    for event in [
        Event::LogStarted { id: "lamp".into() },
        // What the old file gave: a project named for its tracker, two clones
        // and a group with a model and no stages.
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "github".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("ankh-1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("local"),
            path: "/srv/ankh-1".into(),
            kind: FolderKind::Clone,
        },
        Event::FolderAdded {
            folder: FolderId::new("ankh-2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("local"),
            path: "/srv/ankh-2".into(),
            kind: FolderKind::Clone,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![temet_work_core::ids::MilestoneId::new("Next")],
            refining_at_once: 5,
            model: Some("sonnet".into()),
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            issue: issue.clone(),
            title: "Mend the clock".into(),
            milestone: Some(temet_work_core::ids::MilestoneId::new("Next")),
            depends_on: vec![],
            order: 1,
            closed: false,
        },
        Event::PlanWritten {
            issue: issue.clone(),
            plan,
        },
    ] {
        log.append(1, &event).expect("logged");
    }
    drop(log);
    // Before the new file: the issue is being worked in the first clone.
    let (_, entries) = store::Log::open(&dir.join("events.jsonl")).expect("reads");
    let before = store::replay_onto(World::default(), &entries);
    assert_eq!(before.issues[&issue].stage, Stage::Working);
    assert_eq!(before.issues[&issue].folder, Some(FolderId::new("ankh-1")));
    let out = round(&dir, NEW);
    assert!(out.status.success(), "{out:?}");
    let (_, entries) = store::Log::open(&dir.join("events.jsonl")).expect("reads");
    let after = store::replay_onto(World::default(), &entries);
    let i = &after.issues[&issue];
    assert_eq!(i.stage, Stage::Working, "no issue changes stage");
    assert_eq!(
        i.folder,
        Some(FolderId::new("ankh-1")),
        "it keeps its clone"
    );
    let held = &after.folders[&FolderId::new("ankh-1")];
    assert!(held.leaving, "the clone it holds leaves once it finishes");
    assert!(
        !after.folders.contains_key(&FolderId::new("ankh-2")),
        "the free clone goes at once"
    );
    for n in ["ankh/1", "ankh/2"] {
        assert!(
            matches!(
                after.folders[&FolderId::new(n)].kind,
                FolderKind::Worktree { .. }
            ),
            "{n}"
        );
    }
    let g = &after.groups[&GroupId::new("watch")];
    assert_eq!(g.agents.len(), 4, "the group's agents replace its model");
}

#[test]
fn a_start_names_once_a_runtime_or_model_a_person_set_before_as_replaced_by_the_groups_agents() {
    let dir = dir("old-model-start");
    let (mut log, _) = store::Log::open(&dir.join("events.jsonl")).expect("a log");
    for event in [
        Event::LogStarted { id: "lamp".into() },
        Event::SettingSet {
            scope: temet_work_core::settings::Scope::Project(ProjectId::new("ankh")),
            role: Some(temet_work_core::model::Role::Refiner),
            key: "model.claude".into(),
            value: temet_work_core::settings::Value::Text("opus".into()),
            by: "person".into(),
        },
    ] {
        log.append(1, &event).expect("logged");
    }
    drop(log);
    let out = round(&dir, NEW);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    let line = "no longer read, replaced by the groups' agents";
    assert_eq!(said.matches(line).count(), 1, "{said}");
    assert!(
        said.contains("model.claude = opus at ankh for refiners, set by person"),
        "{said}"
    );
}
