//! An eval case's tests run by the runner part in the project's case worktree at the
//! case's base and merged head, on real git repositories in a temporary folder, by the
//! runner of `tests/local` that runs each program on this machine.

use temet_work_core::Part;
use temet_work_core::cases::{self, Case};
use temet_work_core::host::carry_out_here;
use temet_work_core::ids::{FolderId, MachineId, ProjectId};
use temet_work_core::model::FolderKind;
use temet_work_core::tests_changed::{BugRun, RunOutcome};
use temet_work_core::world::LOCAL;
use temet_work_core::{Effect, Event, Outcome, World};

mod local;

use local::{Local, Repos, git, part, put};

/// Fails where the bug is (`src/watch.txt` says broken) and passes once it is
/// fixed, and needs the test file the fix adds.
const SHOWS_THE_BUG: &str = "test -f tests/watch_test.txt && grep -q fixed src/watch.txt";

/// Fails unless it is told the case's tests and finds each of them, and
/// passes where `src/watch.txt` says fixed.
const TOLD_THE_TESTS: &str = r#"test -n "$TEMET_WORK_CASE_TESTS" || { echo "no case tests named"; exit 3; }
for t in $TEMET_WORK_CASE_TESTS; do test -f "$t" || exit 4; echo "testing $t"; done
grep -q fixed src/watch.txt"#;

/// The case's key.
const KEY: &str = "watch#12";

/// [`Repos`] with the fix pushed from another clone as `refs/pull/1/head`,
/// and the base and head commits of the case.
fn repos(case: &str) -> (Repos, String, String) {
    let r = Repos::new("case-run", case);
    let carrot = r.root.join("carrot");
    git(&r.root, &["clone", "--quiet", "origin.git", "carrot"]);
    let base = git(&r.watch, &["rev-parse", "HEAD"]);
    put(&carrot, "src/watch.txt", "fixed\n");
    put(&carrot, "tests/watch_test.txt", "the bell rings\n");
    git(&carrot, &["add", "."]);
    git(&carrot, &["commit", "--quiet", "-m", "Fix the bell"]);
    let head = git(&carrot, &["rev-parse", "HEAD"]);
    git(
        &carrot,
        &["push", "--quiet", "origin", "HEAD:refs/pull/1/head"],
    );
    (r, base, head)
}

fn project() -> ProjectId {
    ProjectId::new("watch")
}

/// The project `watch` with its person's checkout as its work folder, the
/// worktrees folder under the case's root, and case [`KEY`] at `base` and
/// `head` whose command is `command`.
fn world(r: &Repos, base: &str, head: &str, command: &str) -> World {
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
    case.base = Some(base.into());
    case.head = Some(head.into());
    case.pull_ref = Some("refs/pull/1/head".into());
    case.tests = vec!["tests/watch_test.txt".into()];
    case.command = Some(command.into());
    w.cases.insert((project(), KEY.into()), case);
    w
}

fn effect() -> Effect {
    Effect::RunCase {
        project: project(),
        key: KEY.into(),
    }
}

/// The one case run in a finished outcome.
fn the_run(outcome: Outcome) -> BugRun {
    match outcome {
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
fn a_case_runs_in_its_worktree_at_both_commits_kept_warm_and_cleaned_between_runs() {
    let (r, base, head) = repos("case");
    let mut part = part(Local::new(&r.root));
    let w = world(&r, &base, &head, SHOWS_THE_BUG);
    let run = the_run(carry_out_here(&mut part, &effect(), &w, 0));
    assert_eq!(run.at_base.outcome, RunOutcome::Failed, "{run:?}");
    assert_eq!(run.at_head.outcome, RunOutcome::Passed, "{run:?}");
    assert_eq!(cases::judge(&run), Ok(()));
    assert_eq!(
        (run.base.as_str(), run.head.as_str()),
        (base.as_str(), head.as_str())
    );
    assert_eq!(git(&r.watch, &["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(git(&r.watch, &["rev-parse", "HEAD"]), base);
    assert!(git(&r.watch, &["status", "--porcelain"]).is_empty());
    let case_worktree = r.root.join("worktrees/cases-watch");
    assert_eq!(git(&case_worktree, &["rev-parse", "HEAD"]), head);
    put(&case_worktree, "target/warm", "built\n");
    put(&case_worktree, "notes.txt", "Nobby's notes\n");

    let w = world(&r, &base, &head, TOLD_THE_TESTS);
    let Outcome::Later { work, .. } = part.carry_out(&effect(), &w, 0) else {
        panic!("the run is work");
    };
    assert!(
        matches!(
            part.carry_out(&effect(), &w, 0),
            Outcome::Done { ref events, .. } if events.is_empty()
        ),
        "a case asked again while its run runs is left to it"
    );
    let again = the_run(part.settled(work.wait(), &w, 0));
    assert_eq!(again.at_base.outcome, RunOutcome::Failed, "{again:?}");
    assert_eq!(again.at_base.tail, "testing tests/watch_test.txt");
    assert_eq!(again.at_head.outcome, RunOutcome::Passed, "{again:?}");
    assert_eq!(again.at_head.tail, "testing tests/watch_test.txt");
    assert_eq!(cases::judge(&again), Ok(()), "{again:?}");
    assert!(case_worktree.join("target/warm").exists(), "kept warm");
    assert!(!case_worktree.join("notes.txt").exists(), "cleaned");

    let local = Local::new(&r.root);
    let mut part = local::part(local.clone());
    let mut w = world(&r, &base, &head, SHOWS_THE_BUG);
    w.folders.clear();
    let run = the_run(carry_out_here(&mut part, &effect(), &w, 0));
    assert_eq!(run.at_base.outcome, RunOutcome::NotRun);
    assert_eq!(run.at_head.tail, "the project has no work folder");
    assert_eq!(local.runs(), 0, "nothing ran");
}
