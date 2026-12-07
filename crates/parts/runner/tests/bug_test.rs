//! A plan's bug test run by the runner part in an issue's work folder at the
//! merge base and at the head, on real git repositories in a temporary
//! folder, by the runner of `tests/local` that runs each program on this
//! machine. The bug test is a plain shell check, so each case takes
//! milliseconds.
//!
//! Each case makes its own repositories, on tmpfs (`/dev/shm`) where the
//! machine has it: a bare `origin.git` whose `main` has the bug, and the
//! author's clone `watch` on branch `watch-12`, whose one commit fixes it and
//! adds a test file. Every git command runs with no global or system
//! configuration.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use runner::{Program, Runner, RunnerError, Runners, Start, TerminalId};
use temet_work_core::Part;
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{FolderId, IssueId, MachineId, ProjectId};
use temet_work_core::model::{Check, FolderKind, Plan, Stage};
use temet_work_core::tests_changed::{BugRun, RunOutcome, TestReport};
use temet_work_core::world::LOCAL;
use temet_work_core::{Effect, Event, Outcome, World};

mod local;

use local::{Local, hermetic};

/// Fails where the bug is (`src/watch.txt` says broken) and passes once it is
/// fixed, and needs the test file the fix adds.
const SHOWS_THE_BUG: &str = "test -f tests/watch_test.txt && grep -q fixed src/watch.txt";

/// A case's repositories.
struct Repos {
    root: PathBuf,
    /// The author's clone, on branch `watch-12`.
    watch: PathBuf,
    /// The commit at the head of `main`: the merge base.
    base: String,
    /// The commit at the head of `watch-12`.
    head: String,
}

impl Drop for Repos {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let (ok, out, err) = git_status(dir, args);
    assert!(
        ok,
        "git {} in {} failed: {err}",
        args.join(" "),
        dir.display()
    );
    out
}

fn git_status(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    hermetic(&mut command, dir);
    let out = command.output().expect("git runs");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn repos(case: &str) -> Repos {
    let shm = Path::new("/dev/shm");
    let root = if shm.is_dir() {
        shm.join(format!("temet-work-bug-test-{}-{case}", std::process::id()))
    } else {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("bug-test")
            .join(case)
    };
    let _ = std::fs::remove_dir_all(&root);
    let seed = root.join("seed");
    std::fs::create_dir_all(seed.join("src")).expect("seed");
    git(&root, &["init", "--quiet", "-b", "main", "seed"]);
    std::fs::write(seed.join("README"), "The Night Watch\n").expect("write");
    std::fs::write(seed.join("src/watch.txt"), "broken\n").expect("write");
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "--quiet", "-m", "The watch house"]);
    git(&root, &["clone", "--quiet", "--bare", "seed", "origin.git"]);
    git(&root, &["clone", "--quiet", "origin.git", "watch"]);
    let watch = root.join("watch");
    let base = git(&watch, &["rev-parse", "HEAD"]);
    git(&watch, &["switch", "--quiet", "-c", "watch-12"]);
    std::fs::create_dir_all(watch.join("tests")).expect("tests");
    std::fs::write(watch.join("src/watch.txt"), "fixed\n").expect("write");
    std::fs::write(watch.join("tests/watch_test.txt"), "the bell rings\n").expect("write");
    git(&watch, &["add", "."]);
    git(&watch, &["commit", "--quiet", "-m", "Fix the bell"]);
    let head = git(&watch, &["rev-parse", "HEAD"]);
    Repos {
        root,
        watch,
        base,
        head,
    }
}

fn issue() -> IssueId {
    IssueId::new("watch", "12")
}

fn folder() -> FolderId {
    FolderId::new("watch-1")
}

/// watch#12 in review round 1 holding the work folder `watch-1` of `kind` at
/// the author's clone, its plan's bug test `command`, and the round's report
/// naming `base` and `head`.
fn world(r: &Repos, kind: FolderKind, command: &str, base: Option<&str>, head: &str) -> World {
    let mut w = World::default();
    w.apply(&Event::FolderAdded {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new(LOCAL),
        path: r.watch.display().to_string(),
        kind,
    });
    w.apply(&Event::IssueSynced {
        issue: issue(),
        title: "The bell rings at noon".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        closed: false,
    });
    let i = w.issues.get_mut(&issue()).expect("issue");
    i.stage = Stage::InReview { round: 1 };
    i.round = 1;
    i.folder = Some(folder());
    i.plan = Some(Plan {
        checks: vec![Check::new("the bell rings at midnight", "the bell test")],
        bug_test: Some(command.into()),
        ..Plan::default()
    });
    i.tests = Some(TestReport {
        round: 1,
        changes: Some(vec![]),
        base: base.map(Into::into),
        head: Some(head.into()),
        bug: None,
    });
    w
}

fn clone_world(r: &Repos, command: &str) -> World {
    world(r, FolderKind::Clone, command, Some(&r.base), &r.head)
}

fn part(runner: impl Runner + 'static) -> Runners {
    let mut part = Runners::default();
    part.add(Box::new(runner));
    part
}

/// The bug run the part reports for round 1.
fn bug_run(part: &mut Runners, w: &World) -> BugRun {
    let effect = Effect::RunBugTest {
        issue: issue(),
        round: 1,
    };
    match carry_out_here(part, &effect, w, 0) {
        Outcome::Done { events, .. } => match events.as_slice() {
            [
                Event::BugTestRan {
                    issue: i,
                    round: 1,
                    run,
                },
            ] if *i == issue() => run.clone(),
            other => panic!("one bug run: {other:?}"),
        },
        other => panic!("done: {other:?}"),
    }
}

/// Whether the folder is on branch `watch-12` at the head, with nothing of
/// the run's left under its git dir.
fn back_on_its_branch(r: &Repos) -> bool {
    let git_dir = r.watch.join(".git");
    git(&r.watch, &["symbolic-ref", "--short", "HEAD"]) == "watch-12"
        && git(&r.watch, &["rev-parse", "HEAD"]) == r.head
        && git(&r.watch, &["status", "--porcelain"]).is_empty()
        && !git_dir.join("temet-work-bug-test").exists()
        && !git_dir.join("temet-work-bug-test.lock").exists()
}

#[test]
fn a_test_that_fails_at_the_merge_base_and_passes_at_the_head_shows_the_bug() {
    let r = repos("shows");
    let run = bug_run(
        &mut part(Local::new(&r.root)),
        &clone_world(&r, SHOWS_THE_BUG),
    );
    assert_eq!(run.at_base.outcome, RunOutcome::Failed, "{run:?}");
    assert_eq!(run.at_head.outcome, RunOutcome::Passed, "{run:?}");
    assert!(run.shows_bug());
    assert_eq!(
        (run.base.as_str(), run.head.as_str()),
        (r.base.as_str(), r.head.as_str())
    );
    assert_eq!(run.command, SHOWS_THE_BUG);
    assert!(back_on_its_branch(&r));
}

#[test]
fn a_test_that_passes_at_both_does_not_show_the_bug() {
    let r = repos("passes");
    let run = bug_run(
        &mut part(Local::new(&r.root)),
        &clone_world(&r, "test -f README"),
    );
    assert_eq!(run.at_base.outcome, RunOutcome::Passed, "{run:?}");
    assert_eq!(run.at_head.outcome, RunOutcome::Passed, "{run:?}");
    assert!(!run.shows_bug());
    assert!(back_on_its_branch(&r));
}

#[test]
fn the_test_files_alone_go_to_the_merge_base_and_the_output_is_kept() {
    let r = repos("output");
    // It prints what it found; the fix itself stays at the head.
    let command = "cat src/watch.txt; test -f tests/watch_test.txt && grep -q fixed src/watch.txt";
    let run = bug_run(&mut part(Local::new(&r.root)), &clone_world(&r, command));
    assert_eq!(run.at_base.tail, "broken");
    assert_eq!(run.at_head.tail, "fixed");
}

#[test]
fn with_no_merge_base_recorded_it_is_found_from_the_default_branch() {
    let r = repos("no-base");
    let w = world(&r, FolderKind::Clone, SHOWS_THE_BUG, None, &r.head);
    let run = bug_run(&mut part(Local::new(&r.root)), &w);
    assert!(run.shows_bug(), "{run:?}");
    assert_eq!(run.base, r.base);
    assert!(back_on_its_branch(&r));
}

#[test]
fn an_untracked_or_uncommitted_file_stops_the_run_and_is_left_alone() {
    let r = repos("untracked");
    std::fs::write(r.watch.join("notes.txt"), "Vimes's notes\n").expect("write");
    let run = bug_run(
        &mut part(Local::new(&r.root)),
        &clone_world(&r, SHOWS_THE_BUG),
    );
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert!(
        run.at_base.tail.contains("uncommitted or untracked"),
        "{run:?}"
    );
    assert_eq!(
        std::fs::read_to_string(r.watch.join("notes.txt")).expect("kept"),
        "Vimes's notes\n"
    );
    std::fs::write(r.watch.join("src/watch.txt"), "half fixed\n").expect("write");
    std::fs::remove_file(r.watch.join("notes.txt")).expect("remove");
    let run = bug_run(
        &mut part(Local::new(&r.root)),
        &clone_world(&r, SHOWS_THE_BUG),
    );
    assert_eq!(run.at_head.outcome, RunOutcome::NotRun);
    assert_eq!(
        std::fs::read_to_string(r.watch.join("src/watch.txt")).expect("kept"),
        "half fixed\n"
    );
    assert_eq!(
        git(&r.watch, &["symbolic-ref", "--short", "HEAD"]),
        "watch-12"
    );
}

#[test]
fn a_folder_at_another_commit_than_the_head_the_ready_read_is_not_run() {
    let r = repos("moved");
    let w = world(&r, FolderKind::Clone, SHOWS_THE_BUG, Some(&r.base), &r.base);
    let run = bug_run(&mut part(Local::new(&r.root)), &w);
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert!(run.at_base.tail.contains("not at the head"), "{run:?}");
    assert!(back_on_its_branch(&r));
}

#[test]
fn a_live_lock_of_another_run_leaves_the_folder_untouched() {
    let r = repos("locked");
    let git_dir = r.watch.join(".git");
    let lock = git_dir.join("temet-work-bug-test.lock");
    std::fs::create_dir(&lock).expect("lock");
    // This test's own process: alive while the run looks.
    std::fs::write(lock.join("pid"), std::process::id().to_string()).expect("pid");
    // A marker that run wrote: put back only by the run that holds the lock.
    std::fs::write(git_dir.join("temet-work-bug-test"), "branch watch-12\n").expect("marker");
    git(&r.watch, &["checkout", "--quiet", "--detach", &r.base]);
    let run = bug_run(
        &mut part(Local::new(&r.root)),
        &clone_world(&r, SHOWS_THE_BUG),
    );
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert!(run.at_base.tail.contains("another bug test run"), "{run:?}");
    assert!(lock.join("pid").exists() && git_dir.join("temet-work-bug-test").exists());
    assert_eq!(git(&r.watch, &["rev-parse", "HEAD"]), r.base, "untouched");
}

#[test]
fn a_folder_left_at_the_merge_base_by_a_killed_run_is_put_back_before_the_next_run() {
    let r = repos("left");
    let git_dir = r.watch.join(".git");
    git(&r.watch, &["checkout", "--quiet", "--detach", &r.base]);
    git(
        &r.watch,
        &["checkout", "--quiet", &r.head, "--", "tests/watch_test.txt"],
    );
    std::fs::write(git_dir.join("temet-work-bug-test"), "branch watch-12\n").expect("marker");
    // Its lock is left too, by a pid long gone.
    let lock = git_dir.join("temet-work-bug-test.lock");
    std::fs::create_dir(&lock).expect("lock");
    std::fs::write(lock.join("pid"), "999999999").expect("pid");
    let run = bug_run(
        &mut part(Local::new(&r.root)),
        &clone_world(&r, SHOWS_THE_BUG),
    );
    assert!(run.shows_bug(), "{run:?}");
    assert!(back_on_its_branch(&r));
}

#[test]
fn a_run_over_its_time_limit_is_ended_and_the_folder_put_back() {
    let r = repos("late");
    // At the merge base it waits far past its limit; at the head it passes.
    let command = "grep -q fixed src/watch.txt || sleep 5";
    let mut part = part(Local::new(&r.root)).bug_test_limit(Duration::from_millis(300));
    let run = bug_run(&mut part, &clone_world(&r, command));
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun, "{run:?}");
    assert!(run.at_base.tail.contains("over its limit"), "{run:?}");
    assert_eq!(run.at_head.outcome, RunOutcome::Passed, "{run:?}");
    assert!(back_on_its_branch(&r));
}

/// A runner whose bug test program ends as a lost connection would end it:
/// the folder is left at the merge base with the marker, and the exec fails.
/// Every other program runs as on [`Local`].
struct Cut(Local, PathBuf, String);

impl Runner for Cut {
    fn id(&self) -> &'static str {
        "cut"
    }

    fn is_default(&self) -> bool {
        true
    }

    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        self.0.start(start)
    }

    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        if program.argv[2].contains("running the bug test") {
            git(&self.1, &["checkout", "--quiet", "--detach", &self.2]);
            std::fs::write(self.1.join(".git/temet-work-bug-test"), "branch watch-12\n")
                .expect("marker");
            return Err(RunnerError::Other(
                "the connection to watch was lost".into(),
            ));
        }
        self.0.exec(machine, program)
    }

    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<runner::Delivery, RunnerError> {
        self.0.send(terminal, text, only_if_idle)
    }

    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError> {
        self.0.screen(terminal)
    }

    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        self.0.stop(terminal)
    }

    fn feed(&self) -> std::sync::Arc<dyn runner::Feed> {
        self.0.feed()
    }
}

#[test]
fn a_run_whose_program_is_cut_off_puts_the_folder_back_and_says_so() {
    let r = repos("cut");
    let cut = Cut(Local::new(&r.root), r.watch.clone(), r.base.clone());
    let run = bug_run(&mut part(cut), &clone_world(&r, SHOWS_THE_BUG));
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert!(
        run.at_base
            .tail
            .contains("the connection to watch was lost")
            && run
                .at_base
                .tail
                .ends_with("the work folder is back on its branch"),
        "{run:?}"
    );
    assert!(back_on_its_branch(&r));
}

#[test]
fn the_persons_own_checkout_and_an_issue_with_no_folder_are_not_run() {
    let r = repos("main");
    let local = Local::new(&r.root);
    let mut part = part(local.clone());
    let w = world(&r, FolderKind::Main, SHOWS_THE_BUG, Some(&r.base), &r.head);
    let run = bug_run(&mut part, &w);
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert_eq!(
        run.at_base.tail,
        "the work folder is the person's own checkout; the bug test runs only in worktrees \
         and clones",
        "{run:?}"
    );
    let mut w = clone_world(&r, SHOWS_THE_BUG);
    w.issues.get_mut(&issue()).expect("issue").folder = None;
    let run = bug_run(&mut part, &w);
    assert_eq!(run.at_head.tail, "the issue holds no work folder");
    assert_eq!(local.runs(), 0, "nothing ran");
    assert!(back_on_its_branch(&r));
}

#[test]
fn a_run_asked_again_while_one_runs_is_left_to_it() {
    let r = repos("again");
    let mut part = part(Local::new(&r.root));
    let w = clone_world(&r, SHOWS_THE_BUG);
    let effect = Effect::RunBugTest {
        issue: issue(),
        round: 1,
    };
    let Outcome::Later { work, .. } = part.carry_out(&effect, &w, 0) else {
        panic!("the run is work");
    };
    assert!(matches!(
        part.carry_out(&effect, &w, 0),
        Outcome::Done { ref events, .. } if events.is_empty()
    ));
    let settled = part.settled(work.wait(), &w, 0);
    assert!(matches!(
        settled,
        Outcome::Done { ref events, .. } if matches!(events.as_slice(), [Event::BugTestRan { .. }])
    ));
}
