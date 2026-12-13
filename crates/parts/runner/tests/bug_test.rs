//! A plan's bug test run by the runner part in an issue's work folder at the
//! merge base and at the head, on real git repositories in a temporary folder,
//! by the runner of `tests/local` that runs each program on this machine.

use std::path::PathBuf;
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

use local::{Local, Repos, git, part, put};

/// Fails where the bug is (`src/watch.txt` says broken) and passes once it is
/// fixed, and needs the test file the fix adds.
const SHOWS_THE_BUG: &str = "test -f tests/watch_test.txt && grep -q fixed src/watch.txt";

/// [`Repos`] with the author's clone `watch` on branch `watch-12`, one commit
/// past `main` that fixes `src/watch.txt` and adds a test file.
struct Fix {
    r: Repos,
    /// The commit at the head of `main`: the merge base.
    base: String,
    /// The commit at the head of `watch-12`.
    head: String,
}

fn fix() -> Fix {
    let r = Repos::new("bug-test", "watch-12");
    let base = git(&r.watch, &["rev-parse", "HEAD"]);
    git(&r.watch, &["switch", "--quiet", "-c", "watch-12"]);
    put(&r.watch, "src/watch.txt", "fixed\n");
    put(&r.watch, "tests/watch_test.txt", "the bell rings\n");
    git(&r.watch, &["add", "."]);
    git(&r.watch, &["commit", "--quiet", "-m", "Fix the bell"]);
    let head = git(&r.watch, &["rev-parse", "HEAD"]);
    Fix { r, base, head }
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
fn world(f: &Fix, kind: FolderKind, command: &str, base: Option<&str>, head: &str) -> World {
    let mut w = World::default();
    w.apply(&Event::FolderAdded {
        folder: folder(),
        project: ProjectId::new("watch"),
        machine: MachineId::new(LOCAL),
        path: f.r.watch.display().to_string(),
        kind,
    });
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue(),
        title: "The bell rings at noon".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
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
        size: None,
        started_ms: None,
        round: 1,
        changes: Some(vec![]),
        base: base.map(Into::into),
        head: Some(head.into()),
        bug: None,
    });
    w
}

/// The world of a clone whose report names the merge base and the head.
fn clone_world(f: &Fix, command: &str) -> World {
    world(f, FolderKind::Clone, command, Some(&f.base), &f.head)
}

fn effect() -> Effect {
    Effect::RunBugTest {
        issue: issue(),
        round: 1,
    }
}

/// The one bug run for round 1 in a finished outcome.
fn the_run(outcome: Outcome) -> BugRun {
    match outcome {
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

/// The bug run the part reports for round 1.
fn bug_run(part: &mut Runners, w: &World) -> BugRun {
    the_run(carry_out_here(part, &effect(), w, 0))
}

/// The bug run the part reports for round 1 when it is asked for again while
/// it runs, which leaves the second ask to the first run.
fn bug_run_asked_twice(part: &mut Runners, w: &World) -> BugRun {
    let Outcome::Later { work, .. } = part.carry_out(&effect(), w, 0) else {
        panic!("the run is work");
    };
    assert!(matches!(
        part.carry_out(&effect(), w, 0),
        Outcome::Done { ref events, .. } if events.is_empty()
    ));
    the_run(part.settled(work.wait(), w, 0))
}

/// Whether the folder is on branch `watch-12` at the head, with nothing of
/// the run's left under its git dir.
fn back_on_its_branch(f: &Fix) -> bool {
    let watch = &f.r.watch;
    let git_dir = watch.join(".git");
    let status = git(watch, &["status", "--porcelain=v2", "--branch"]);
    let oid = format!("# branch.oid {}", f.head);
    let lines: Vec<_> = status.lines().collect();
    lines.len() == 2
        && lines.contains(&oid.as_str())
        && lines.contains(&"# branch.head watch-12")
        && !git_dir.join("temet-work-bug-test").exists()
        && !git_dir.join("temet-work-bug-test.lock").exists()
}

/// A bug test command, the merge base its round recorded, and what its run
/// reports.
struct Row {
    case: &'static str,
    command: &'static str,
    base_recorded: bool,
    at_base: RunOutcome,
    at_head: RunOutcome,
    shows_bug: bool,
    base_tail: Option<&'static str>,
    head_tail: Option<&'static str>,
    head_says: &'static str,
}

#[test]
fn bug_runs_report_both_commits_and_preserve_the_work_folder() {
    let f = fix();
    clean_folder_outcomes(&f);
    busy_and_interrupted_folders(&f);
}

fn clean_folder_outcomes(f: &Fix) {
    let rows = [
        Row {
            case: "fails at the merge base and passes at the head, its output kept",
            command: "cat src/watch.txt; test -f tests/watch_test.txt && grep -q fixed src/watch.txt",
            base_recorded: true,
            at_base: RunOutcome::Failed,
            at_head: RunOutcome::Passed,
            shows_bug: true,
            base_tail: Some("broken"),
            head_tail: Some("fixed"),
            head_says: "",
        },
        Row {
            case: "no merge base recorded, found from the default branch",
            command: SHOWS_THE_BUG,
            base_recorded: false,
            at_base: RunOutcome::Failed,
            at_head: RunOutcome::Passed,
            shows_bug: true,
            base_tail: None,
            head_tail: None,
            head_says: "",
        },
        Row {
            case: "passes at both",
            command: "test -f README",
            base_recorded: true,
            at_base: RunOutcome::Passed,
            at_head: RunOutcome::Passed,
            shows_bug: false,
            base_tail: None,
            head_tail: None,
            head_says: "",
        },
        Row {
            case: "a command that is not there is not run rather than failed",
            command: "scripts/no-such-check-of-vimes",
            base_recorded: true,
            at_base: RunOutcome::NotRun,
            at_head: RunOutcome::NotRun,
            shows_bug: false,
            base_tail: None,
            head_tail: None,
            head_says: "exit 127",
        },
    ];
    for (n, row) in rows.iter().enumerate() {
        let case = row.case;
        let base = row.base_recorded.then_some(f.base.as_str());
        let w = world(f, FolderKind::Clone, row.command, base, &f.head);
        let mut part = part(Local::new(&f.r.root));
        let run = if n == 0 {
            bug_run_asked_twice(&mut part, &w)
        } else {
            bug_run(&mut part, &w)
        };
        assert_eq!(run.at_base.outcome, row.at_base, "{case}: {run:?}");
        assert_eq!(run.at_head.outcome, row.at_head, "{case}: {run:?}");
        assert_eq!(run.shows_bug(), row.shows_bug, "{case}: {run:?}");
        assert_eq!(
            (run.base.as_str(), run.head.as_str()),
            (f.base.as_str(), f.head.as_str()),
            "{case}"
        );
        assert_eq!(run.command, row.command, "{case}");
        if let Some(tail) = row.base_tail {
            assert_eq!(run.at_base.tail, tail, "{case}");
        }
        if let Some(tail) = row.head_tail {
            assert_eq!(run.at_head.tail, tail, "{case}");
        }
        assert!(run.at_head.tail.contains(row.head_says), "{case}: {run:?}");
        assert!(back_on_its_branch(f), "{case}");
    }

    let w = world(f, FolderKind::Clone, SHOWS_THE_BUG, Some(&f.base), &f.base);
    let run = bug_run(&mut part(Local::new(&f.r.root)), &w);
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert!(run.at_base.tail.contains("not at the head"), "{run:?}");
    assert!(back_on_its_branch(f));

    let local = Local::new(&f.r.root);
    let mut part = part(local.clone());
    let w = world(f, FolderKind::Main, SHOWS_THE_BUG, Some(&f.base), &f.head);
    let run = bug_run(&mut part, &w);
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert_eq!(
        run.at_base.tail,
        "the work folder is the person's own checkout; the bug test runs only in worktrees \
         and clones",
        "{run:?}"
    );
    let mut w = clone_world(f, SHOWS_THE_BUG);
    w.issues.get_mut(&issue()).expect("issue").folder = None;
    let run = bug_run(&mut part, &w);
    assert_eq!(run.at_head.tail, "the issue holds no work folder");
    assert_eq!(local.runs(), 0, "nothing ran");
    assert!(back_on_its_branch(f));
}

fn busy_and_interrupted_folders(f: &Fix) {
    let watch = &f.r.watch;
    let git_dir = watch.join(".git");
    let lock = git_dir.join("temet-work-bug-test.lock");
    let marker = git_dir.join("temet-work-bug-test");
    let run_in = |runner: Box<dyn Runner>| {
        let mut part = Runners::default();
        part.add(runner);
        bug_run(&mut part, &clone_world(f, SHOWS_THE_BUG))
    };
    let local = || Box::new(Local::new(&f.r.root));

    put(watch, "notes.txt", "Vimes's notes\n");
    let run = run_in(local());
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun, "untracked");
    assert!(
        run.at_base.tail.contains("uncommitted or untracked"),
        "{run:?}"
    );
    assert_eq!(
        local::read(watch, "notes.txt").as_deref(),
        Some("Vimes's notes\n")
    );
    put(watch, "src/watch.txt", "half fixed\n");
    std::fs::remove_file(watch.join("notes.txt")).expect("remove");
    let run = run_in(local());
    assert_eq!(run.at_head.outcome, RunOutcome::NotRun, "uncommitted");
    assert_eq!(
        local::read(watch, "src/watch.txt").as_deref(),
        Some("half fixed\n")
    );
    assert_eq!(git(watch, &["symbolic-ref", "--short", "HEAD"]), "watch-12");
    put(watch, "src/watch.txt", "fixed\n");
    assert!(back_on_its_branch(f), "uncommitted");

    std::fs::create_dir(&lock).expect("lock");
    put(&lock, "pid", std::process::id().to_string());
    put(&git_dir, "temet-work-bug-test", "branch watch-12\n");
    git(watch, &["checkout", "--quiet", "--detach", &f.base]);
    let run = run_in(local());
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun, "live lock");
    assert!(run.at_base.tail.contains("another bug test run"), "{run:?}");
    assert!(lock.join("pid").exists() && marker.exists());
    assert_eq!(git(watch, &["rev-parse", "HEAD"]), f.base, "untouched");

    std::fs::remove_dir_all(&lock).expect("unlock");
    git(
        watch,
        &["checkout", "--quiet", &f.head, "--", "tests/watch_test.txt"],
    );
    std::fs::create_dir(&lock).expect("lock");
    put(&lock, "pid", "999999999");
    let run = run_in(local());
    assert!(run.shows_bug(), "left by a killed run: {run:?}");
    assert!(back_on_its_branch(f), "left by a killed run");

    let run = {
        let mut part = part(Local::new(&f.r.root)).bug_test_limit(Duration::from_millis(300));
        let late = "grep -q fixed src/watch.txt || sleep 5";
        bug_run(&mut part, &clone_world(f, late))
    };
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun, "late: {run:?}");
    assert!(run.at_base.tail.contains("over its limit"), "{run:?}");
    assert_eq!(run.at_head.outcome, RunOutcome::Passed, "late: {run:?}");
    assert!(back_on_its_branch(f), "late");

    let cut = Cut(Local::new(&f.r.root), watch.clone(), f.base.clone());
    let run = run_in(Box::new(cut));
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun, "cut off");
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
    assert!(back_on_its_branch(f), "cut off");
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
            put(&self.1, ".git/temet-work-bug-test", "branch watch-12\n");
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
