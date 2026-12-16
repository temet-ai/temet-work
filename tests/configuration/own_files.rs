//! temet-work runs from its own files: its `.temet-work/config.toml`, and its stage
//! file `.temet/flow.toml` with the role files it names. Every key of its project
//! file, wherever temet-work writes or shows one, carries the comment the one table gives it.

use crate::each;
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

fn schedules_in_the_examples_belong_to_their_project() {
    use temet_work::config::Config;
    use temet_work_core::{repository_change::Kind, schedule::Timing};
    let text = read("docs/configuration.md");
    let section = text.split_once("## Schedules\n").unwrap().1;
    let block = section
        .split_once("```toml\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let book = temet_work_core::flow::parse(block).unwrap().schedules;
    assert_eq!(book.problems, Vec::<String>::new());
    assert_eq!(book.entries.len(), 2);
    let check = &book.entries["night-watch"].work;
    assert!(
        matches!(&check.action,temet_work_core::schedule::Action::Run(cmd) if cmd=="scripts/check-rota")
    );
    assert_eq!(check.list("machines"), ["tower", "yard"]);
    assert_eq!(check.option("checkout"), Some("worktree"));
    assert_eq!(check.timeout_ms(), 900_000);
    assert_eq!(check.option("report_on"), Some("issue:12"));
    assert_eq!(check.keep(), 14);
    assert_eq!(book.entries["report"].work.keep(), 50);
    let example = section
        .split_once("### Starting a schedule on a change")
        .unwrap()
        .1
        .split_once("```toml\n")
        .unwrap()
        .1
        .split_once("```")
        .unwrap()
        .0;
    let schedules = temet_work_core::flow::parse(example).unwrap().schedules;
    assert!(schedules.problems.is_empty(), "{:?}", schedules.problems);
    assert!(matches!(&schedules.entries["lamps"].timing, Timing::On(t) if t.kind == Kind::Closed));
    schedules_the_daemon_does_itself_are_documented(section);
    let session = &schedules.entries["lamps"].work;
    assert!(
        matches!(&session.action,temet_work_core::schedule::Action::Session{skill:Some(skill),brief:Some(brief)} if skill=="lamps" && brief.contains("{event.number}"))
    );
    assert_eq!(session.option("program"), Some("codex"));
    assert_eq!(session.option("effort"), Some("high"));
    assert_eq!(session.option("checkout"), Some("readers"));
    assert_eq!(session.timeout_ms(), 2_700_000);
    assert_eq!(session.option("report_on"), Some("event"));
    assert!(read("docs/commands.md").contains(r#"temet-work note --run "$TEMET_WORK_RUN" -"#));
    for key in ["schedule/RUN/log", "schedule/RUN/report"] {
        assert!(read("docs/privacy.md").contains(key), "{key}");
    }
    let (_, mine) = documented()
        .into_iter()
        .find(|(_, b)| b.contains("[[schedule]]"))
        .unwrap();
    let config = Config::parse(&mine).unwrap();
    let rota = ProjectId::new("rota");
    let morning = &config.schedules[&rota]["morning"].work;
    assert_eq!(morning.option("report_on"), Some("issue:12"));
    assert_eq!(morning.keep(), 14);
    assert!(
        matches!(&config.schedules[&rota]["space"].timing, Timing::On(t) if t.kind == Kind::LowDisk)
    );
    let changes = |e: &Event| matches!(e, Event::PersonalSchedulesSet { .. });
    let mut world = World::default();
    let events = config.events(&world);
    assert_eq!(events.iter().filter(|e| changes(e)).count(), 1);
    for e in events {
        world.apply(&e);
    }
    assert!(!config.events(&world).iter().any(changes));
    let (plain, row) = mine.split_once("[[schedule]]").unwrap();
    assert!(
        Config::parse(plain)
            .unwrap()
            .events(&world)
            .iter()
            .any(changes)
    );
    assert!(Config::parse(&mine.replace("project = \"rota\"", "project = \"unknown\"")).is_err());
    assert!(Config::parse(&format!("{mine}\n[[schedule]]{row}")).is_err());
    the_documented_schedule_commands_and_gallery_are_the_shipped_ones(section);
}

fn schedules_the_daemon_does_itself_are_documented(configuration: &str) {
    use temet_work_core::schedule::{Action, Catalog, Selector, Timing};
    let entry = |heading: &str, name: &str| {
        let (_, rest) = configuration.split_once(heading).unwrap();
        let (_, rest) = rest.split_once("```toml\n").unwrap();
        let (block, _) = rest.split_once("```").unwrap();
        let book = temet_work_core::flow::parse(block).unwrap().schedules;
        assert_eq!(book.problems, Vec::<String>::new(), "{name}");
        book.entries[name].clone()
    };
    let relief = entry("### Opening an issue\n", "relief");
    let (Action::Open(issue), Timing::On(closed)) = (&relief.work.action, &relief.timing) else {
        panic!("{relief:?}")
    };
    assert_eq!(
        closed.filters().count(),
        1,
        "the milestone beside the table filters"
    );
    let open = Catalog::from([(MilestoneId::new("Night Watch 2"), Default::default())]);
    let fill = |key: &str| Some(if key == "match.watch" { "2" } else { "12" }.to_owned());
    let draft = issue.draft(fill, "A lamp went out.", &open).unwrap();
    assert_eq!(draft.title, "Relieve watch 2");
    assert_eq!(draft.body, "Issue 12 closed on 12.\n\nA lamp went out.");
    assert_eq!(draft.labels, ["rota", "watch-2"]);
    assert_eq!(draft.milestone.unwrap().title, "Night Watch 2");
    assert!(issue.draft(fill, "", &Catalog::new()).is_err());
    let next = entry("### Running or pausing milestones\n", "next-watch");
    let Action::Milestone(work) = &next.work.action else {
        panic!("{next:?}")
    };
    assert_eq!(
        (work.pause, work.until.as_deref()),
        (false, Some("plan-review"))
    );
    assert!(matches!(&work.which, Selector::Title(_)));
    assert_eq!(
        work.when_empty.as_ref().unwrap().to_string(),
        "Night Watch 1*"
    );
    let both = "[[schedule]]\nname='x'\non='closed'\n\
                filters={milestone='Night Watch 1*'}\nmilestone={pause=7}";
    let both = temet_work_core::flow::parse(both).unwrap().schedules;
    assert!(
        matches!(&both.entries["x"].timing, Timing::On(t) if t.filters().count() == 1),
        "{both:?}"
    );
    let privacy = read("docs/privacy.md");
    for sent in [
        "`issue` table",
        "marker line",
        "`milestone` table",
        "tracker.open",
    ] {
        assert!(privacy.contains(sent), "{sent}");
    }
}

fn the_documented_schedule_commands_and_gallery_are_the_shipped_ones(configuration: &str) {
    use temet_work_core::{Command, schedule::gallery};
    let commands = read("docs/commands.md");
    let section = commands
        .split_once("## Schedules of a project\n")
        .unwrap()
        .1
        .split_once("\n## ")
        .unwrap()
        .0;
    let block = gallery::find("triage").unwrap().block;
    let mut verbs = std::collections::BTreeSet::new();
    for line in section
        .lines()
        .filter_map(|line| line.strip_prefix("temet-work "))
    {
        let line = line.split(" < ").next().unwrap();
        let words: Vec<String> = line
            .split('\'')
            .enumerate()
            .flat_map(|(n, part)| match n % 2 {
                0 => part.split_whitespace().map(str::to_owned).collect(),
                _ => vec![part.to_owned()],
            })
            .collect();
        let sent = temet_work::cli::request(&words, None, |_| Ok(block.into()))
            .unwrap_or_else(|why| panic!("{line}: {why}"));
        let Command::Schedule { verb, .. } = sent.command else {
            panic!("{line}");
        };
        verbs.insert(serde_json::to_value(verb).unwrap()["verb"].to_string());
    }
    assert_eq!(verbs.len(), 9, "an example of each verb: {verbs:?}");
    for json in section
        .lines()
        .filter(|line| line.starts_with("{\"by\":null"))
    {
        serde_json::from_str::<temet_work_core::Request>(json)
            .unwrap_or_else(|why| panic!("{json}: {why}"));
    }
    let shipped = configuration
        .split_once("### Schedules temet-work ships\n")
        .unwrap()
        .1
        .split_once("\n## ")
        .unwrap()
        .0;
    for entry in &gallery::ENTRIES {
        assert!(
            shipped.contains(&format!("| `{}` |", entry.name)),
            "{}",
            entry.name
        );
        let mine = gallery::personal_block("rota", entry.block);
        let file = format!("[[project]]\nid='rota'\nrepo='fake:rota'\npath='/srv/rota'\n{mine}");
        temet_work::config::Config::parse(&file)
            .unwrap_or_else(|why| panic!("{}: {why}", entry.name));
    }
    assert!(shipped.contains(block), "the example is what copy prints");
}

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
            labels: None,
            issue: IssueId::new("temet-work", "12"),
            title: "Mend the clock".into(),
            milestone: Some(MilestoneId::new("Next")),
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    ] {
        w.apply(&e);
    }
    w
}

/// A text of temet-work's own stage file and role files, by the role whose
/// brief holds it.
fn stage_texts() -> Vec<(Role, &'static str)> {
    vec![
        (
            Role::Refiner,
            "Split a plan whose change would pass about 800 lines or span more than three crates",
        ),
        (
            Role::Refiner,
            "record the parent plan with one check per piece",
        ),
        (
            Role::Refiner,
            "For each loop, timer or event handler the plan adds or changes",
        ),
        (
            Role::Author,
            "A change that adds or changes a loop, timer or event handler",
        ),
        (
            Role::Reviewer,
            "Judge the pull request against the issue's done-when and the plan.",
        ),
        (
            Role::Reviewer,
            "Read every changed file outside tests and generated files, or say which you skipped \
             and why. Say whether the change's size fits what the issue asks. Treat a removed or \
             skipped test or assertion, or a plan step not built, as a block on the done-when \
             line it weakens unless the pull request gives the reason. Send a dispute to the \
             arbiter as you would any other point.",
        ),
    ]
}

/// A text of both temet-work's own stage files and the default ones, by the role,
/// stage and reviewer whose brief holds it.
fn shared_stage_texts() -> Vec<(Role, &'static str, Option<&'static str>, &'static str)> {
    let moved = "A Done when line the plan moved to its \"After merge\" section is neither left \
                 out nor changed.";
    let (architect, specialist) = (Some("plan-architect"), Some("plan-specialist"));
    vec![
        (
            Role::Refiner,
            "plan",
            None,
            "a Done when line names no check or needs a deploy, add ",
        ),
        (
            Role::Refiner,
            "plan",
            None,
            "No issue waits for a deploy before it merges: a Done when line is something the \
             branch and its checks can show, and a deploy, a wait for machines or a live figure \
             read after a deploy goes in an \"After merge\" section of the plan, not in its \
             checks. A change must work while some machines still run the old build: when it \
             changes something both builds read or write, such as a table, a message or a file, \
             the plan adds the new form first and leaves removing the old one to a later change.",
        ),
        (Role::Reviewer, "plan-review", architect, moved),
        (Role::Reviewer, "plan-review", specialist, moved),
        (
            Role::Reviewer,
            "plan-review",
            architect,
            ". The plan breaks a machine that still runs the old build: it changes something both \
             builds read or write, such as a table, a message or a file, and removes or stops \
             writing the old form in the same change.\n",
        ),
        (
            Role::Reviewer,
            "plan-review",
            specialist,
            "or it can never pass, or it needs a deploy, a wait for machines or a live figure \
             read after a deploy, which belongs in the plan's \"After merge\" section. A check \
             the plan names as a person's step, with who runs it, is fine when it can be done \
             before the merge.\n",
        ),
        (
            Role::Author,
            "implement",
            None,
            "Never deploy to a shared or production machine, and never wait for a deploy before \
             marking the pull request ready.",
        ),
    ]
}

/// temet-work's own stage file and the role files it names, by path.
fn own_stage_files() -> BTreeMap<String, String> {
    let flow = read(".temet/flow.toml");
    let mut files: BTreeMap<String, String> = temet_work_core::flow::parse(&flow)
        .expect("it reads")
        .agent_paths()
        .into_iter()
        .filter(|p| root().join(p).is_file())
        .map(|p| {
            let text = read(&p);
            (p, text)
        })
        .collect();
    files.insert(".temet/flow.toml".into(), flow);
    files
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

fn temet_works_own_stage_file_puts_each_stage_text_into_its_role_and_a_project_without_one_runs_the_default()
 {
    let own = world_with(None, &own_stage_files());
    let bare = world_with(None, &BTreeMap::new());
    let roles = [
        Role::Refiner,
        Role::Author,
        Role::Reviewer,
        Role::Arbiter,
        Role::Investigator,
    ];
    let own_briefs: BTreeMap<_, _> = roles.map(|role| (role, brief(&own, role))).into();
    let bare_briefs: BTreeMap<_, _> = roles.map(|role| (role, brief(&bare, role))).into();
    for (role, said) in stage_texts() {
        let theirs = &own_briefs[&role];
        assert!(theirs.contains(said), "{role:?} has {said}:\n{theirs}");
        assert!(
            !theirs.contains(temet_work_core::flow::ON_DEFAULT),
            "{theirs}"
        );
        for other in roles {
            assert!(
                !bare_briefs[&other].contains(said),
                "a project without a stage file: the {other:?}'s brief holds {said}"
            );
        }
    }
    let (group, issue) = (GroupId::new("core"), IssueId::new("temet-work", "12"));
    for (role, stage, seat, said) in shared_stage_texts() {
        for (files, w) in [("its own", &own), ("the default", &bare)] {
            let what = format!("{role:?} {seat:?} on {files} stage files");
            let text = w.stage_text_for(&issue, &issue.project, role, Some(stage), seat);
            assert!(text.contains(said), "{what} has {said}:\n{text}");
            let whole = w
                .launch_for(&group, role, &issue, None, Some(stage), seat, 0)
                .expect("known")
                .brief
                .task;
            assert!(whole.contains(said), "{what}: the brief has {said}");
            assert!(whole.len() <= 102_400, "{what}: {} bytes", whole.len());
        }
    }
    for (role, whole) in own_briefs.iter().chain(&bare_briefs) {
        assert!(whole.len() <= 102_400, "{role:?}: {} bytes", whole.len());
    }
    for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
        let theirs = &bare_briefs[&role];
        assert!(
            theirs.contains(temet_work_core::flow::ON_DEFAULT),
            "{role:?}:\n{theirs}"
        );
    }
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

fn the_docs_put_a_deploy_after_the_merge() {
    let runs = "docs/user-guide/how-an-issue-runs.md";
    for page in [runs, "docs/user-guide/first-issue.md", "docs/objects.md"] {
        let text = read(page);
        for said in [
            "\"After merge\" section",
            "a wait for machines or a live figure read after a deploy",
        ] {
            assert!(text.contains(said), "{page}: {said}");
        }
    }
    assert!(
        read(runs).contains("work while some machines still run the old build"),
        "{runs}"
    );
}

/// The files of the project in `tests/fixtures/stage-files/review`, which
/// temet-herdr's tests hold too, by path in that project.
fn review_project() -> BTreeMap<String, String> {
    let at = "tests/fixtures/stage-files/review";
    [
        ".temet/flow.toml",
        ".claude/agents/vimes.md",
        ".claude/agents/vetinari.md",
    ]
    .into_iter()
    .map(|p| (p.to_string(), read(&format!("{at}/{p}"))))
    .collect()
}

fn an_issues_worktree_is_in_the_repository_on_its_own_branch() {
    use temet_work_core::flow::{Facts, parse};
    let repo = Path::new("/srv/ankh-morpork/watch");
    assert_eq!(
        Facts::default().worktree(repo, "6"),
        (
            PathBuf::from("/srv/ankh-morpork/watch/.claude/worktrees/issue-6"),
            "issue-6".to_string()
        )
    );
    let own = parse(&read("tests/fixtures/stage-files/own/.temet/flow.toml")).expect("it reads");
    assert_eq!(
        own.facts.worktree(repo, "6"),
        (
            PathBuf::from("/srv/ankh-morpork/watch/wt/fix-6"),
            "fix-6".to_string()
        )
    );

    let project = ProjectId::new("ankh");
    let folder = temet_work_core::ids::FolderId::new("f1");
    let mut w = World::default();
    for e in [
        Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: folder.clone(),
            project: project.clone(),
            machine: temet_work_core::ids::MachineId::new("morpork"),
            path: "/state/worktrees/ankh/1".into(),
            kind: temet_work_core::model::FolderKind::Worktree {
                checkout: repo.display().to_string(),
            },
        },
    ] {
        w.apply(&e);
    }
    let six = IssueId::new("ankh", "6");
    assert_eq!(
        w.worktree_for(&folder, &six),
        Some((
            "/srv/ankh-morpork/watch/.claude/worktrees/issue-6".to_string(),
            "issue-6".to_string()
        ))
    );
    w.apply(&Event::ProjectFileRead {
        project,
        commit: "9d2f1c3a7b5e".into(),
        text: None,
        briefs: [(
            ".temet/flow.toml".to_string(),
            read("tests/fixtures/stage-files/own/.temet/flow.toml"),
        )]
        .into(),
    });
    assert_eq!(
        w.worktree_for(&folder, &six),
        Some((
            "/srv/ankh-morpork/watch/wt/fix-6".to_string(),
            "fix-6".to_string()
        ))
    );
}

fn temet_workds_reviewer_gets_the_instruction_text_temet_gives_its_review_stage() {
    let expected = read("tests/fixtures/stage-files/review/expected-reviewer.txt");
    let w = world_with(None, &review_project());
    let reviewer = brief(&w, Role::Reviewer);
    assert!(
        reviewer.contains(&format!(
            "temet-work's own instructions:\n{}",
            expected.trim()
        )),
        "{reviewer}"
    );
    let (flow, agents, default) = w.flow_of(&ProjectId::new("temet-work"));
    assert!(!default);
    assert_eq!(flow.instruction(Role::Reviewer, &agents), expected.trim());
}

/// Each line of a Rust file under `dir` outside its tests that holds one of `texts`.
fn outside_tests(dir: &Path, texts: &[&str], out: &mut Vec<String>) {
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
            outside_tests(&path, texts, out);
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
            for text in texts {
                if line.contains(text) {
                    out.push(format!("{name}:{}: {text}", n + 1));
                }
            }
        }
    }
}

fn the_moved_texts_are_in_no_rust_outside_tests() {
    let texts = ["git push --force-with-lease", "File no issue for a defect"];
    let mut found = Vec::new();
    outside_tests(&root().join("crates"), &texts, &mut found);
    outside_tests(&root().join("src"), &texts, &mut found);
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn temet_works_own_files_read_and_say_what_they_mean() {
    each::cases!(
        temet_works_own_file_reads_and_each_key_carries_its_comment,
        every_example_in_the_docs_reads_and_carries_each_keys_comment,
        schedules_in_the_examples_belong_to_their_project,
        temet_works_own_stage_file_puts_each_stage_text_into_its_role_and_a_project_without_one_runs_the_default,
        the_docs_put_a_deploy_after_the_merge,
        an_issues_worktree_is_in_the_repository_on_its_own_branch,
        temet_workds_reviewer_gets_the_instruction_text_temet_gives_its_review_stage,
        the_moved_texts_are_in_no_rust_outside_tests,
    );
}
