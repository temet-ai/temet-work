//! temet-work runs from its own files (#271): its `.temet-work/config.toml`
//! and the role texts in `.temet-work/briefs/`, which hold what used to be
//! written into every project's briefs. Every key of both files, wherever
//! temet-work writes or shows one, carries the comment the one table gives it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use temet_work_core::files::{self, File, KEYS};
use temet_work_core::ids::{GroupId, IssueId, MilestoneId, ProjectId};
use temet_work_core::model::{Role, Stage, Step};
use temet_work_core::{Event, World};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Each `key = value  # comment` of `text`, a file of `file`, has the table's
/// comment for that key.
fn comments_match(file: File, text: &str, what: &str) -> usize {
    let keys = files::commented_keys(text);
    for (table, name, said) in &keys {
        let table = match file {
            File::Machine => files::settings_table(table),
            File::Project => table.strip_prefix("milestone.").unwrap_or(table),
        };
        let k = KEYS
            .iter()
            .find(|k| k.file == file && k.table == table && k.name == *name)
            .unwrap_or_else(|| panic!("{what}: [{table}] {name} is in no file's table"));
        assert_eq!(said, k.comment, "{what}: [{table}] {name}");
    }
    keys.len()
}

#[test]
fn temet_works_own_file_reads_and_each_key_carries_its_comment() {
    let text = read(".temet-work/config.toml");
    let f = files::parse_project(&text).expect("it reads");
    assert_eq!(f.tracker.as_deref(), Some("github"));
    assert!(comments_match(File::Project, &text, ".temet-work/config.toml") >= 8);
    assert_eq!(
        f.briefs.keys().copied().collect::<Vec<_>>(),
        [
            Role::Refiner,
            Role::Author,
            Role::Reviewer,
            Role::Arbiter,
            Role::Investigator
        ]
    );
    for path in f.briefs.values() {
        assert!(root().join(path).is_file(), "{path}");
    }
}

/// Each TOML block of `docs/configuration.md` whose first line names the file
/// it is an example of.
fn documented() -> Vec<(File, String)> {
    let docs = read("docs/configuration.md");
    docs.split("```toml\n")
        .skip(1)
        .filter_map(|b| b.split_once("```").map(|(block, _)| block.to_string()))
        .filter_map(|block| {
            let first = block.lines().next().unwrap_or_default();
            if first.contains(File::Project.path()) {
                Some((File::Project, block))
            } else if first.contains("config.toml") {
                Some((File::Machine, block))
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn every_example_in_the_docs_reads_and_carries_each_keys_comment() {
    let blocks = documented();
    assert!(
        blocks.iter().any(|(f, _)| *f == File::Project)
            && blocks.iter().any(|(f, _)| *f == File::Machine),
        "docs/configuration.md has examples of both files"
    );
    for (file, block) in &blocks {
        let what = format!(
            "docs/configuration.md: {}",
            block.lines().next().unwrap_or("")
        );
        match file {
            File::Project => {
                files::parse_project(block).unwrap_or_else(|e| panic!("{what}: {e}"));
            }
            File::Machine => {
                temet_work::config::Config::parse(block).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(!block.contains("[[folder]]"), "{what}");
            }
        }
        comments_match(*file, block, &what);
    }
}

/// A world with temet-work as a project, its group doing every stage but
/// investigate with an investigation too, and one issue at each role's stage.
fn world_with(file: Option<&str>, briefs: &BTreeMap<String, String>) -> World {
    let mut w = World::default();
    let p = ProjectId::new("temet-work");
    let group = GroupId::new("core");
    for e in [
        Event::ProjectAdded {
            project: p.clone(),
            tracker: "github".into(),
            name: "temet-ai/temet-work".into(),
            code_host: Some("github".into()),
            repo: Some("temet-ai/temet-work".into()),
        },
        Event::GroupCreated {
            group: group.clone(),
            name: "Core".into(),
            projects: vec![p.clone()],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("Next")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: Some(Step::ALL.to_vec()),
            agents: BTreeMap::new(),
        },
        Event::ProjectFileRead {
            project: p.clone(),
            commit: "9d2f1c3a7b5e".into(),
            text: file.map(String::from),
            briefs: briefs.clone(),
        },
        Event::IssueSynced {
            issue: IssueId::new("temet-work", "12"),
            title: "Mend the clock".into(),
            milestone: Some(MilestoneId::new("Next")),
            depends_on: Vec::new(),
            order: 1,
            closed: false,
        },
    ] {
        w.apply(&e);
    }
    w
}

/// The five texts that left the Rust, by the role whose brief now holds each.
fn moved_texts() -> Vec<(Role, &'static str)> {
    vec![
        (Role::Reviewer, "Block on any point that is not met"),
        (Role::Arbiter, "Where a point is not met, rule fix"),
        (
            Role::Investigator,
            "File no issue for a defect in merged work",
        ),
        (Role::Refiner, "Each point the issue states needs a check"),
        (Role::Author, "git push --force-with-lease"),
    ]
}

fn brief(w: &World, role: Role) -> String {
    let issue = IssueId::new("temet-work", "12");
    let group = GroupId::new("core");
    match role {
        Role::Investigator => {
            let mut w = w.clone();
            w.apply(&Event::InvestigationStarted {
                group: group.clone(),
                agent: temet_work_core::ids::AgentId::new("investigator-1"),
                at_ms: 0,
            });
            w.launch_investigator(&group)
                .expect("investigates")
                .brief
                .task
        }
        role => {
            w.launch(&group, role, &issue, None)
                .expect("known")
                .brief
                .task
        }
    }
}

#[test]
fn temet_works_own_files_put_each_moved_text_into_its_role_and_a_project_without_briefs_gets_none()
{
    let text = read(".temet-work/config.toml");
    let f = files::parse_project(&text).expect("it reads");
    let briefs: BTreeMap<String, String> = f
        .briefs
        .values()
        .map(|path| (path.clone(), read(path)))
        .collect();
    let own = world_with(Some(&text), &briefs);
    let bare = world_with(None, &BTreeMap::new());
    for (role, said) in moved_texts() {
        let theirs = brief(&own, role);
        assert!(theirs.contains(said), "{role:?} has {said}:\n{theirs}");
        for other in [
            Role::Refiner,
            Role::Author,
            Role::Reviewer,
            Role::Arbiter,
            Role::Investigator,
        ] {
            assert!(
                !brief(&bare, other).contains(said),
                "a project without [briefs]: the {other:?}'s brief holds {said}"
            );
        }
    }
    // The conflict point sent to an author: a merge and a push without the
    // project's own rules, and those rules with them.
    let conflict = |w: &World| {
        let mut w = w.clone();
        let issue = IssueId::new("temet-work", "12");
        if let Some(i) = w.issues.get_mut(&issue) {
            i.stage = Stage::InReview { round: 1 };
            i.pulls.insert(ProjectId::new("temet-work"), "7".into());
            i.branches
                .insert(ProjectId::new("temet-work"), "fix-clock".into());
        }
        w.apply(&Event::PullConflicts {
            issue: issue.clone(),
            repo: Some(ProjectId::new("temet-work")),
        });
        w.issues[&issue].fix.join("\n")
    };
    let bare_point = conflict(&bare);
    assert!(
        bare_point.contains("merge that branch into fix-clock, then push fix-clock")
            && !bare_point.contains("force-with-lease"),
        "{bare_point}"
    );
    assert!(
        conflict(&own).contains("temet-work's own rules in your brief"),
        "{}",
        conflict(&own)
    );
}

/// Each line of a Rust file under `dir` outside its tests that holds `text`.
fn outside_tests(dir: &Path, text: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|n| n == "target" || n == "tests")
            {
                continue;
            }
            outside_tests(&path, text, out);
            continue;
        }
        let name = path.to_string_lossy();
        if !name.ends_with(".rs") || name.ends_with("_tests.rs") {
            continue;
        }
        let Ok(body) = std::fs::read_to_string(&path) else {
            continue;
        };
        let code = body.split("#[cfg(test)]").next().unwrap_or_default();
        for (n, line) in code.lines().enumerate() {
            if line.contains(text) {
                out.push(format!("{name}:{}", n + 1));
            }
        }
    }
}

#[test]
fn the_moved_texts_are_in_no_rust_outside_tests() {
    for text in ["force-with-lease", "File no issue for a defect"] {
        let mut found = Vec::new();
        outside_tests(&root().join("crates"), text, &mut found);
        outside_tests(&root().join("src"), text, &mut found);
        assert!(found.is_empty(), "{text}: {found:?}");
    }
}
