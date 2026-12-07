//! An eval case's tests run by the runner part in the project's case worktree at the
//! case's base and merged head, on real git repositories in a temporary folder, by the
//! runner of `tests/local` that runs each program on this machine.

use std::path::{Path, PathBuf};
use std::process::Command;

use runner::{Runner, Runners};
use temet_work_core::Part;
use temet_work_core::cases::{self, Case};
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{FolderId, MachineId, ProjectId};
use temet_work_core::model::FolderKind;
use temet_work_core::tests_changed::{BugRun, RunOutcome};
use temet_work_core::world::LOCAL;
use temet_work_core::{Effect, Event, Outcome, World};

mod local;

use local::{Local, hermetic};

/// Fails where the bug is (`src/watch.txt` says broken) and passes once it is
/// fixed, and needs the test file the fix adds.
const SHOWS_THE_BUG: &str = "test -f tests/watch_test.txt && grep -q fixed src/watch.txt";

/// The case's key.
const KEY: &str = "watch#12";

struct Repos {
    root: PathBuf,
    /// The person's clone, on `main` at the base.
    watch: PathBuf,
    /// The commit at the head of `main`: the case's base.
    base: String,
    /// The commit `refs/pull/1/head` names: the case's head.
    head: String,
}

impl Drop for Repos {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    hermetic(&mut command, dir);
    let out = command.output().expect("git runs");
    assert!(
        out.status.success(),
        "git {} in {} failed: {}",
        args.join(" "),
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn repos(case: &str) -> Repos {
    let shm = Path::new("/dev/shm");
    let root = if shm.is_dir() {
        shm.join(format!("temet-work-case-run-{}-{case}", std::process::id()))
    } else {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("case-run")
            .join(case)
    };
    let _ = std::fs::remove_dir_all(&root);
    let seed = root.join("seed");
    std::fs::create_dir_all(seed.join("src")).expect("seed");
    git(&root, &["init", "--quiet", "-b", "main", "seed"]);
    std::fs::write(seed.join("README"), "The Night Watch\n").expect("write");
    std::fs::write(seed.join(".gitignore"), "target/\n").expect("write");
    std::fs::write(seed.join("src/watch.txt"), "broken\n").expect("write");
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "--quiet", "-m", "The watch house"]);
    git(&root, &["clone", "--quiet", "--bare", "seed", "origin.git"]);
    git(&root, &["clone", "--quiet", "origin.git", "watch"]);
    git(&root, &["clone", "--quiet", "origin.git", "carrot"]);
    let watch = root.join("watch");
    let carrot = root.join("carrot");
    let base = git(&watch, &["rev-parse", "HEAD"]);
    std::fs::create_dir_all(carrot.join("tests")).expect("tests");
    std::fs::write(carrot.join("src/watch.txt"), "fixed\n").expect("write");
    std::fs::write(carrot.join("tests/watch_test.txt"), "the bell rings\n").expect("write");
    git(&carrot, &["add", "."]);
    git(&carrot, &["commit", "--quiet", "-m", "Fix the bell"]);
    let head = git(&carrot, &["rev-parse", "HEAD"]);
    git(
        &carrot,
        &["push", "--quiet", "origin", "HEAD:refs/pull/1/head"],
    );
    Repos {
        root,
        watch,
        base,
        head,
    }
}

fn project() -> ProjectId {
    ProjectId::new("watch")
}

/// The project `watch` with its person's checkout as its work folder, the
/// worktrees folder under the case's root, and case [`KEY`] whose command is
/// `command`.
fn world(r: &Repos, command: &str) -> World {
    let mut w = World::default();
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("watch-main"),
        project: project(),
        machine: MachineId::new(LOCAL),
        path: r.watch.display().to_string(),
        kind: FolderKind::Main,
    });
    w.worktrees = Some(r.root.join("worktrees"));
    let mut case = Case::listed(&project(), KEY, Some("1".into()), 0);
    case.base = Some(r.base.clone());
    case.head = Some(r.head.clone());
    case.pull_ref = Some("refs/pull/1/head".into());
    case.tests = vec!["tests/watch_test.txt".into()];
    case.command = Some(command.into());
    w.cases.insert((project(), KEY.into()), case);
    w
}

fn part(runner: impl Runner + 'static) -> Runners {
    let mut part = Runners::default();
    part.add(Box::new(runner));
    part
}

fn effect() -> Effect {
    Effect::RunCase {
        project: project(),
        key: KEY.into(),
    }
}

/// The run the part reports for the case.
fn case_run(part: &mut Runners, w: &World) -> BugRun {
    match carry_out_here(part, &effect(), w, 0) {
        Outcome::Done { events, .. } => match events.as_slice() {
            [
                Event::CaseRan {
                    project: p,
                    key,
                    run,
                },
            ] if *p == project() && key == KEY => run.clone(),
            other => panic!("one case run: {other:?}"),
        },
        other => panic!("done: {other:?}"),
    }
}

#[test]
fn a_test_that_fails_at_the_base_and_passes_at_the_head_keeps_the_case() {
    let r = repos("kept");
    let mut part = part(Local::new(&r.root));
    let w = world(&r, SHOWS_THE_BUG);
    let run = case_run(&mut part, &w);
    assert_eq!(run.at_base.outcome, RunOutcome::Failed, "{run:?}");
    assert_eq!(run.at_head.outcome, RunOutcome::Passed, "{run:?}");
    assert_eq!(cases::judge(&run), Ok(()));
    assert_eq!(
        (run.base.as_str(), run.head.as_str()),
        (r.base.as_str(), r.head.as_str())
    );
    assert_eq!(git(&r.watch, &["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(git(&r.watch, &["rev-parse", "HEAD"]), r.base);
    assert!(git(&r.watch, &["status", "--porcelain"]).is_empty());
    let case_worktree = r.root.join("worktrees/cases-watch");
    assert_eq!(git(&case_worktree, &["rev-parse", "HEAD"]), r.head);
    std::fs::create_dir_all(case_worktree.join("target")).expect("target");
    std::fs::write(case_worktree.join("target/warm"), "built\n").expect("write");
    std::fs::write(case_worktree.join("notes.txt"), "Nobby's notes\n").expect("write");
    let again = case_run(&mut part, &w);
    assert_eq!(cases::judge(&again), Ok(()), "{again:?}");
    assert!(case_worktree.join("target/warm").exists(), "kept warm");
    assert!(!case_worktree.join("notes.txt").exists(), "cleaned");
}

#[test]
fn the_command_is_told_the_case_tests_at_both_commits() {
    let r = repos("told");
    let command = r#"test -n "$TEMET_WORK_CASE_TESTS" || { echo "no case tests named"; exit 3; }
for t in $TEMET_WORK_CASE_TESTS; do test -f "$t" || exit 4; echo "testing $t"; done
grep -q fixed src/watch.txt"#;
    let run = case_run(&mut part(Local::new(&r.root)), &world(&r, command));
    assert_eq!(run.at_base.outcome, RunOutcome::Failed, "{run:?}");
    assert_eq!(run.at_base.tail, "testing tests/watch_test.txt");
    assert_eq!(run.at_head.outcome, RunOutcome::Passed, "{run:?}");
    assert_eq!(run.at_head.tail, "testing tests/watch_test.txt");
    assert_eq!(cases::judge(&run), Ok(()));
}

#[test]
fn a_project_with_no_work_folder_is_not_run() {
    let r = repos("no-folder");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let mut w = world(&r, SHOWS_THE_BUG);
    w.folders.clear();
    let run = case_run(&mut part, &w);
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert_eq!(run.at_head.tail, "the project has no work folder");
    assert_eq!(local.runs(), 0, "nothing ran");
}

#[test]
fn a_case_asked_again_while_its_run_runs_is_left_to_it() {
    let r = repos("again");
    let mut part = part(Local::new(&r.root));
    let w = world(&r, SHOWS_THE_BUG);
    let Outcome::Later { work, .. } = part.carry_out(&effect(), &w, 0) else {
        panic!("the run is work");
    };
    assert!(matches!(
        part.carry_out(&effect(), &w, 0),
        Outcome::Done { ref events, .. } if events.is_empty()
    ));
    let settled = part.settled(work.wait(), &w, 0);
    assert!(matches!(
        settled,
        Outcome::Done { ref events, .. } if matches!(events.as_slice(), [Event::CaseRan { .. }])
    ));
}
