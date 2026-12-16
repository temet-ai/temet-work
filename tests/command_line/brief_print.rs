//! `temet-work brief print` and `brief check` over a checkout's files and a world, with the
//! daemon and TemeT's text faked.

use std::path::{Path, PathBuf};

use temet_work::briefs::{self, Daemon, StageSource};
use temet_work_core::ids::{FolderId, IssueId, MachineId, ProjectId};
use temet_work_core::model::FolderKind;
use temet_work_core::stagetext::StageText;
use temet_work_core::{Command, Event, World};

const FLOW: &str = r#"
[[stage]]
name = "plan"
brief = "Write the plan."

[[stage]]
name = "plan-review"
reviewers = ["plan-architect"]
brief = "Plan review decides the plan against the issue."

[[stage]]
name = "implement"
checkout = "worktree"
brief = "Follow the plan."

[[stage]]
name = "review"
reviewers = ["code-reviewer"]
arbiter = "arbiter"
brief = "Judge the pull request."
"#;

struct World_(World);

impl Daemon for World_ {
    fn ask(&self, command: Command) -> Result<String, String> {
        let Command::BriefParts {
            project,
            issue,
            files,
        } = command
        else {
            return Err("not a brief command".into());
        };
        temet_work_core::stagetext::brief_parts(&self.0, &project, issue.as_ref(), &files)
    }
}

struct Built;

impl StageSource for Built {
    fn built(&self, _: &str, _: &str, _: &str, stage: &str) -> Result<Vec<StageText>, String> {
        Ok(vec![
            temet_work_core::stagetext::from_prompt(&format!(
                r#"[{{"stage":"{stage}","parts":[{{"source":"start::{stage}","text":"Read the pull request."}}]}}]"#
            ))?
            .remove(0),
        ])
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("brief-print-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
    std::fs::write(file, text).expect("a file");
}

fn run(args: &[&str], world: &World, root: &Path, config: &Path) -> Result<String, String> {
    let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
    briefs::run(&args, &World_(world.clone()), root, config, &Built)
}

#[test]
fn brief_print_lists_each_stages_parts_in_order_with_their_source() {
    let (root, config) = (folder("work"), folder("config"));
    write(&config, "CLAUDE.md", "Be brief.\n");
    write(&root, ".temet/flow.toml", FLOW);
    write(&root, "AGENTS.md", "Rust code has no comments.\n");
    write(
        &root,
        ".claude/rules/notes.md",
        "Test data uses made-up names.\n",
    );
    write(
        &root,
        ".claude/agents/plan-architect.md",
        "---\nname: a\n---\nCheck the fit.\n",
    );
    write(
        &root,
        ".claude/agents/code-reviewer.md",
        "---\nname: code-reviewer\n---\nFile an issue for a fault outside the change.\n",
    );
    write(
        &root,
        ".claude/agents/arbiter.md",
        "---\nname: arbiter\n---\nRule PASS or FIX.\n",
    );
    write(
        &root,
        ".temet-work/briefs/reviewer.md",
        "Never file one for what review finds.\n",
    );
    write(
        &root,
        ".claude/rules/mike-lessons.md",
        "# lessons\n\n[lesson:4114 rev:1] [correction] Stop at once.\n",
    );
    let ankh = ProjectId::new("ankh");
    let world = World::replay(&[
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: Some("city/ankh".into()),
        },
        Event::FolderAdded {
            folder: FolderId::new("ankh/main"),
            project: ankh,
            machine: MachineId::new(temet_work_core::world::LOCAL),
            path: root.display().to_string(),
            kind: FolderKind::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "1"),
            title: "The rota".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    ])
    .0;

    let printed = run(&["print", "ankh#1"], &world, &root, &config).expect("printed");
    let listed = run(&["print", "ankh#1", "--json"], &world, &root, &config).expect("json");
    let stages: Vec<StageText> = serde_json::from_str(&listed).expect("a list of stages");
    let names: Vec<&str> = stages.iter().map(|s| s.stage.as_str()).collect();
    assert_eq!(
        names,
        [
            "plan",
            "plan-review",
            "implement",
            "review",
            "review (arbiter)"
        ]
    );
    let review = &stages[3];
    let sources: Vec<&str> = review.parts.iter().map(|p| p.source.as_str()).collect();
    assert!(
        sources[0].ends_with("brief-print-config/CLAUDE.md"),
        "{sources:?}"
    );
    assert_eq!(
        sources[1..],
        [
            "AGENTS.md",
            ".claude/rules/notes.md",
            ".claude/agents/code-reviewer.md",
            ".temet/flow.toml stage review",
            ".temet-work/briefs/reviewer.md",
            ".claude/rules/mike-lessons.md",
            "lesson:4114",
            "temet_work_core::brief::write",
            "start::review",
        ]
    );
    for stage in &stages {
        let mut at = 0;
        for part in &stage.parts {
            let heading = format!("-- {} --\n{}", part.source, part.text.trim_end());
            let found = printed[at..].find(&heading);
            assert!(
                found.is_some(),
                "{} of {} out of order",
                part.source,
                stage.stage
            );
            at += found.unwrap_or(0) + heading.len();
        }
    }

    let one = run(
        &["print", "ankh#1", "--stage", "plan-review"],
        &world,
        &root,
        &config,
    )
    .expect("one stage");
    assert!(
        one.contains("==> plan-review <==") && !one.contains("==> review <=="),
        "{one}"
    );
    assert!(
        run(
            &["print", "ankh#1", "--stage", "nonesuch"],
            &world,
            &root,
            &config
        )
        .is_err()
    );

    let checked = run(&["check", "ankh"], &world, &root, &config).expect("checked");
    assert!(
        checked.contains("contradicts") && checked.contains(".claude/agents/code-reviewer.md:1"),
        "{checked}"
    );
}
