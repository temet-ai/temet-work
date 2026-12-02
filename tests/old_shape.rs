//! A machine file in the shape before #271 stops the start with one message
//! naming each old key and the key that replaced it (decision 123); a save of
//! one while the daemon runs is refused and the last good file stays
//! (`tests/saves.rs`). A log
//! written before the change, moved into the database with `temet-workd
//! import`, still replays: the clones the new file does not list leave once
//! their issues finish, and no issue changes stage.

#![cfg(all(
    feature = "store-jsonl",
    feature = "store-postgres",
    feature = "harness-claude",
    feature = "runner-herdr"
))]

mod with_database;

use std::path::{Path, PathBuf};

use jsonl::store::Log;
use temet_work::config::Config;
use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId};
use temet_work_core::model::{Check, FolderKind, Plan, Stage};
use temet_work_core::{Event, World};
use with_database::Database;

/// The world a daemon starts from on `db`: what it loads, checked by
/// `temet-workd verify` to be what its events replay to.
fn started(db: &Database, dir: &Path) -> World {
    let out = db.workd(dir, "", &["verify"]);
    assert!(out.status.success(), "{out:?}");
    db.world()
}

/// Writes `events` as an older daemon's log in `dir` and moves it into `db`.
fn imported(db: &Database, dir: &Path, events: impl IntoIterator<Item = Event>) {
    let path = dir.join("old.jsonl");
    let (mut log, _) = Log::open(&path).expect("a log");
    for event in events {
        log.append(1, &event).expect("logged");
    }
    drop(log);
    db.import(dir, &path);
}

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

/// One round of the daemon on `config`, `db` and the state folder `dir`.
fn round(db: &Database, dir: &Path, config: &str) -> std::process::Output {
    db.workd(dir, config, &["--once"])
}

#[test]
fn an_old_file_stops_the_start_with_one_message_naming_each_old_key_and_its_replacement() {
    let db = Database::new();
    let dir = dir("old-shape-start");
    let out = round(&db, &dir, OLD);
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
    assert_eq!(db.events_of("%"), 0, "nothing is kept");
}

#[test]
fn a_log_written_before_the_change_replays_and_its_clones_leave_once_their_issues_finish() {
    let db = Database::new();
    let dir = dir("old-log-replay");
    let issue = IssueId::new("ankh", "1");
    let plan = Plan {
        checks: vec![Check::new("the clock strikes", "the bell test")],
        ..Plan::default()
    };
    imported(
        &db,
        &dir,
        [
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
        ],
    );
    // Before the new file: the issue is being worked in the first clone.
    let before = started(&db, &dir);
    assert_eq!(before.issues[&issue].stage, Stage::Working);
    assert_eq!(before.issues[&issue].folder, Some(FolderId::new("ankh-1")));
    let out = round(&db, &dir, NEW);
    assert!(out.status.success(), "{out:?}");
    let after = started(&db, &dir);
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
    let db = Database::new();
    let dir = dir("old-model-start");
    imported(
        &db,
        &dir,
        [
            Event::LogStarted { id: "lamp".into() },
            Event::SettingSet {
                scope: temet_work_core::settings::Scope::Project(ProjectId::new("ankh")),
                role: Some(temet_work_core::model::Role::Refiner),
                key: "model.claude".into(),
                value: temet_work_core::settings::Value::Text("opus".into()),
                by: "person".into(),
            },
        ],
    );
    let out = round(&db, &dir, NEW);
    assert!(out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    let line = "no longer read, replaced by the groups' agents";
    assert_eq!(said.matches(line).count(), 1, "{said}");
    assert!(
        said.contains("model.claude = opus at ankh for refiners, set by person"),
        "{said}"
    );
}

/// The shapes the old docs showed beside [[folder]]: models per runtime in
/// settings tables, and a project with name and an owner/name repo.
const OLD_TABLES: &str = r#"
[settings]
runtime = "claude"

[settings.model]
claude = "sonnet"

[settings.reviewer]
runtime = "codex"

[[project]]
id = "guild"
name = "GLD"
repo = "ankh-morpork/guild"
code_host = "gitlab"

[project.settings.model]
claude = "haiku"

[[milestone]]
of = "guild"
name = "Heist"

[milestone.settings.model]
claude = "opus"
"#;

#[test]
fn old_model_tables_and_a_name_beside_an_owner_name_repo_are_named_in_the_one_message() {
    let why = Config::parse(OLD_TABLES).expect_err("old shape");
    assert!(why.contains("before temet-work#271"), "{why}");
    for (old, new) in [
        ("runtime in [settings]", "[[agent]]"),
        ("model in [settings]", "[[agent]]"),
        ("reviewer.runtime in [settings]", "[[agent]]"),
        ("model in [project.settings] of guild", "[[agent]]"),
        ("model in [milestone.settings] of Heist", "[[agent]]"),
        (
            "[[project]] guild name and repo = \"ankh-morpork/guild\"",
            "repo = \"gitlab:ankh-morpork/guild\"",
        ),
        ("[[project]] guild code_host", "first part of repo"),
    ] {
        assert!(why.contains(old) && why.contains(new), "{old}: {why}");
    }
    assert!(
        !why.contains("is not a setting, and is not a role either"),
        "{why}"
    );
}
