//! The tests a change removes or skips, and the plan's bug test, as the core
//! holds a review round for them, keeps them in the round's record and tells
//! the reviewer. The runner runs the test and the code-host part reads the
//! change; here their events are given by hand.

use super::*;
use crate::brief::{self, Workplace};
use crate::model::Check;
use crate::tests_changed::{
    BugRun, ReadyTests, RunOutcome, TestChange, TestChangeKind, TestReport, TestRun, is_test_path,
    tail,
};

const BUG_TEST: &str = "grep -q fixed src/watch.txt";
const BASE: &str = "b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0";
const HEAD: &str = "c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0";

/// The plan of watch#12, naming `bug_test` when one is given.
fn plan(bug_test: Option<&str>) -> Plan {
    Plan {
        checks: vec![Check::new("the rota rings at midnight", "the rota test")],
        bug_test: bug_test.map(Into::into),
        ..Plan::default()
    }
}

/// watch#12 worked on by author-1, its plan naming `bug_test` when given.
fn working(bug_test: Option<&str>) -> World {
    let mut w = watch_12_working();
    w.issues.get_mut(&watch_12()).expect("issue").plan = Some(plan(bug_test));
    w
}

/// The ready the code-host part gives for pull request 57 of watch#12, with
/// what it read of the change's tests.
fn ready(changes: Vec<TestChange>) -> Event {
    Event::PullRequestReady {
        issue: watch_12(),
        pull: None,
        pulls: [(pid("watch"), "57".to_string())].into(),
        replies: Vec::new(),
        tests: Some(ReadyTests {
            changes,
            base: BASE.into(),
            head: HEAD.into(),
        }),
    }
}

fn run(base: RunOutcome, head: RunOutcome) -> BugRun {
    BugRun {
        command: BUG_TEST.into(),
        base: BASE.into(),
        head: HEAD.into(),
        at_base: TestRun {
            outcome: base,
            tail: "the bell rang at noon".into(),
        },
        at_head: TestRun {
            outcome: head,
            tail: "the bell rang at midnight".into(),
        },
    }
}

fn ran(round: u8, run: BugRun) -> Event {
    Event::BugTestRan {
        issue: watch_12(),
        round,
        run,
    }
}

/// CI passed on watch#12's change.
fn ci_passed() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
    }
}

fn run_bug_test(round: u8) -> Effect {
    Effect::RunBugTest {
        issue: watch_12(),
        round,
    }
}

/// Whether `e` starts or tells watch#12's reviewer: a review round reaching a
/// part.
fn reviews(e: &Effect) -> bool {
    match e {
        Effect::StartReview { issue, .. } => *issue == watch_12(),
        Effect::StartAgent { issue, role, .. } => *issue == watch_12() && *role == Role::Reviewer,
        _ => false,
    }
}

fn removed_test() -> TestChange {
    TestChange {
        repo: pid("watch"),
        kind: TestChangeKind::TestRemoved,
        path: "tests/watch.rs".into(),
        text: "ankh_morpork_watch_counts_patrols".into(),
    }
}

/// The reviewer's launch brief for watch#12 as the world holds it.
fn reviewer_brief(w: &World) -> String {
    let i = &w.issues[&watch_12()];
    brief::write(
        Role::Reviewer,
        i,
        None,
        &w.repos_of(i),
        Workplace::default(),
        &w.pulled(i),
        &[],
    )
    .task
}

#[test]
fn a_ready_with_a_bug_test_runs_it_and_holds_the_review_until_it_has_run() {
    let mut w = working(Some(BUG_TEST));
    let effects = w.apply(&ready(vec![]));
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
    assert!(effects.contains(&run_bug_test(1)), "{effects:?}");
    assert!(!effects.iter().any(reviews), "{effects:?}");
    // A restart or a lost effect asks for the run again, and for no review.
    let missing = w.missing().start;
    assert!(missing.contains(&run_bug_test(1)), "{missing:?}");
    assert!(!missing.iter().any(reviews), "{missing:?}");
    // The run is in, but CI has not passed: nothing asks for the run again,
    // and the round waits for CI.
    let effects = w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    assert!(!effects.iter().any(reviews), "{effects:?}");
    assert!(!w.missing().start.contains(&run_bug_test(1)));
    assert!(!w.missing().start.iter().any(reviews));
    // CI passes: the round starts.
    let effects = w.apply(&ci_passed());
    assert!(effects.iter().any(reviews), "{effects:?}");
    assert_eq!(
        w.issues[&watch_12()]
            .tests
            .as_ref()
            .and_then(|t| t.bug.clone()),
        Some(run(RunOutcome::Failed, RunOutcome::Passed))
    );
}

#[test]
fn ci_passing_first_still_holds_the_review_until_the_bug_test_has_run() {
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    let effects = w.apply(&ci_passed());
    assert!(!effects.iter().any(reviews), "{effects:?}");
    assert!(!w.missing().start.iter().any(reviews));
    let effects = w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    assert!(effects.iter().any(reviews), "{effects:?}");
}

#[test]
fn a_ready_without_a_bug_test_starts_the_review_once_ci_passes() {
    let mut w = working(None);
    let effects = w.apply(&ready(vec![]));
    assert!(!effects.iter().any(reviews), "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::RunBugTest { .. })),
        "{effects:?}"
    );
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RunBugTest { .. }))
    );
    let effects = w.apply(&ci_passed());
    assert!(effects.iter().any(reviews), "{effects:?}");
}

#[test]
fn a_run_for_another_round_changes_nothing() {
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    let before = w.issues[&watch_12()].clone();
    let effects = w.apply(&ran(2, run(RunOutcome::Failed, RunOutcome::Passed)));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(w.issues[&watch_12()], before);
    assert!(w.missing().start.contains(&run_bug_test(1)));
}

#[test]
fn a_run_that_does_not_show_the_bug_or_did_not_run_still_starts_the_review() {
    for outcome in [
        run(RunOutcome::Passed, RunOutcome::Passed),
        BugRun::not_run(
            BUG_TEST,
            BASE,
            HEAD,
            "the work folder has uncommitted files",
        ),
    ] {
        let mut w = working(Some(BUG_TEST));
        w.apply(&ready(vec![]));
        w.apply(&ci_passed());
        let effects = w.apply(&ran(1, outcome));
        assert!(effects.iter().any(reviews), "{effects:?}");
        assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
    }
}

#[test]
fn a_commit_pushed_while_a_person_is_to_merge_runs_the_bug_test_before_the_new_round() {
    let mut w = working(Some(BUG_TEST));
    w.apply(&Event::SettingSet {
        scope: crate::settings::Scope::Global,
        role: None,
        key: "merged_by".into(),
        value: crate::settings::Value::Text("person".into()),
        by: "person".into(),
    });
    w.apply(&ready(vec![]));
    w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    let head = |h: &str| Event::PullHead {
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        head: h.into(),
    };
    w.apply(&head(HEAD));
    approve_12(&mut w, 1);
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
    let effects = w.apply(&head("d0d0"));
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 2 });
    assert!(effects.contains(&run_bug_test(2)), "{effects:?}");
    assert!(!effects.iter().any(reviews), "{effects:?}");
    let report = w.issues[&watch_12()].tests.clone().expect("a report");
    assert_eq!(report.round, 2);
    assert_eq!(report.head.as_deref(), Some("d0d0"));
    assert_eq!(report.changes, None, "no ready check read the change");
    let effects = w.apply(&ran(2, run(RunOutcome::Failed, RunOutcome::Passed)));
    assert!(!effects.iter().any(reviews), "CI first: {effects:?}");
    let effects = w.apply(&ci_passed());
    assert!(effects.iter().any(reviews), "{effects:?}");
}

#[test]
fn the_bug_test_holds_the_build_slot_of_the_first_work_folders_machine() {
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    let i = w.issues[&watch_12()].clone();
    assert_eq!(i.folder, Some(FolderId::new("w1")));
    assert_eq!(w.slot_wanted(&i), Some(MachineId::new("morpork")));
    // It keeps the slot its author's work held there.
    assert_eq!(
        w.slot_holders.get(&watch_12()),
        Some(&MachineId::new("morpork"))
    );
    // Holding none, with no slot free on its machine, the run waits for one.
    w.slot_holders.remove(&watch_12());
    w.slots.insert(MachineId::new("morpork"), 0);
    assert!(w.waits_for_slot(&run_bug_test(1)));
    w.slots.clear();
    assert!(!w.waits_for_slot(&run_bug_test(1)));
    // With no work folder there is nothing to hold: the run is not held and
    // reports that it could not run.
    w.issues.get_mut(&watch_12()).expect("issue").folder = None;
    w.slots.insert(MachineId::new("morpork"), 0);
    let i = w.issues[&watch_12()].clone();
    assert_eq!(w.slot_wanted(&i), None);
    assert!(!w.waits_for_slot(&run_bug_test(1)));
    // Once it has run, the review wants the reviewer's machine as before.
    w.slots.clear();
    w.issues.get_mut(&watch_12()).expect("issue").folder = Some(FolderId::new("w1"));
    w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    let i = w.issues[&watch_12()].clone();
    assert_eq!(
        w.slot_wanted(&i),
        Some(w.reader_place(&i, Role::Reviewer).0)
    );
}

#[test]
fn the_rounds_record_keeps_what_the_change_did_to_its_tests() {
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![removed_test()]));
    w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    w.apply(&Event::ReviewFinished {
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    let review = w.issues[&watch_12()].reviews.last().expect("a review");
    assert_eq!(
        review.tests,
        Some(TestReport {
            round: 1,
            changes: Some(vec![removed_test()]),
            base: Some(BASE.into()),
            head: Some(HEAD.into()),
            bug: Some(run(RunOutcome::Failed, RunOutcome::Passed)),
        })
    );
}

#[test]
fn the_reviewer_is_told_what_the_change_removes_and_skips() {
    let mut w = working(None);
    let assertion = TestChange {
        kind: TestChangeKind::AssertionRemoved,
        text: "assert_eq!(patrols, 3);".into(),
        ..removed_test()
    };
    let skip = TestChange {
        kind: TestChangeKind::TestSkipped,
        path: "tests/test_rota.py".into(),
        text: "@pytest.mark.skip".into(),
        ..removed_test()
    };
    w.apply(&ready(vec![removed_test(), assertion, skip]));
    let task = reviewer_brief(&w);
    assert!(
        task.contains(
            "The change removes or skips these tests; judge each:\n\
             - removes the test ankh_morpork_watch_counts_patrols in tests/watch.rs\n\
             - removes the assertion `assert_eq!(patrols, 3);` in tests/watch.rs\n\
             - skips a test in tests/test_rota.py: `@pytest.mark.skip`\n"
        ),
        "{task}"
    );
    assert!(!task.contains("bug test"), "no plan names one: {task}");
    let mut w = working(None);
    w.apply(&ready(vec![]));
    assert!(
        reviewer_brief(&w).contains("The change removes no test or assertion and skips no test.\n")
    );
}

#[test]
fn the_reviewer_is_told_both_runs_of_the_bug_test_and_whether_it_shows_the_bug() {
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    assert!(
        reviewer_brief(&w).contains("The plan's bug test was not run for this round.\n"),
        "{}",
        reviewer_brief(&w)
    );
    w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    let task = reviewer_brief(&w);
    assert!(
        task.contains(&format!(
            "The bug test `{BUG_TEST}` FAILED at the merge base {BASE} and PASSED at the head \
             {HEAD}. It shows the bug.\n\
             The last lines it printed at the merge base:\n    the bell rang at noon\n\
             The last lines it printed at the head:\n    the bell rang at midnight\n"
        )),
        "{task}"
    );
    // One that passes at the merge base, told in the next round's message too.
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    w.apply(&ran(1, run(RunOutcome::Passed, RunOutcome::Passed)));
    let i = &w.issues[&watch_12()];
    let message = brief::next_round(i, 1, &w.pulled(i), &[]);
    assert!(
        message.contains(&format!(
            "The bug test `{BUG_TEST}` PASSED at the merge base {BASE} and PASSED at the head \
             {HEAD}. It does not show the bug: it passes at the merge base.\n"
        )),
        "{message}"
    );
    // One that could not run says why.
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    w.apply(&ran(
        1,
        BugRun::not_run(BUG_TEST, BASE, HEAD, "the issue holds no work folder"),
    ));
    let task = reviewer_brief(&w);
    assert!(
        task.contains(&format!(
            "The bug test `{BUG_TEST}` was not run at the merge base {BASE} and was not run at \
             the head {HEAD}. It does not show the bug.\n\
             Why it was not run at the merge base:\n    the issue holds no work folder\n"
        )),
        "{task}"
    );
}

#[test]
fn a_round_whose_change_was_not_read_says_so() {
    let mut w = working(None);
    w.apply(&Event::PullRequestReady {
        issue: watch_12(),
        pull: None,
        pulls: [(pid("watch"), "57".to_string())].into(),
        replies: Vec::new(),
        tests: None,
    });
    assert!(
        reviewer_brief(&w)
            .contains("The change's removed and skipped tests were not read for this round.\n")
    );
}

#[test]
fn a_plan_may_name_a_bug_test_and_an_empty_one_is_refused() {
    let mut w = watch_12_working();
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.stage = Stage::Refining;
    i.plan = None;
    w.apply(&on_watch_12(started("refiner-1", Role::Refiner, "12")));
    let refiner = AgentId::new("refiner-1");
    let command = |plan| Command::Plan {
        issue: watch_12(),
        plan,
    };
    let err = w
        .check(Some(&refiner), &command(plan(Some("  \n"))))
        .expect_err("refused");
    assert!(err.contains("bug_test is empty"), "{err}");
    match w.check(
        Some(&refiner),
        &command(plan(Some(" cargo nextest run -p watch rota \n"))),
    ) {
        Ok(Some(Event::PlanWritten { plan, .. })) => assert_eq!(
            plan.bug_test.as_deref(),
            Some("cargo nextest run -p watch rota")
        ),
        other => panic!("{other:?}"),
    }
    // A plan with none is as before.
    match w.check(Some(&refiner), &command(plan(None))) {
        Ok(Some(Event::PlanWritten { plan, .. })) => assert_eq!(plan.bug_test, None),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_refiners_brief_asks_for_the_bug_test_of_a_fix() {
    let w = watch_12_working();
    let task = brief::write(
        Role::Refiner,
        &w.issues[&watch_12()],
        None,
        &[],
        Workplace::default(),
        &[],
        &[],
    )
    .task;
    assert!(
        task.contains("When the issue is a fix, add bug_test: beside checks:"),
        "{task}"
    );
}

#[test]
fn test_files_are_known_by_their_folder_and_name() {
    for path in [
        "tests/watch.rs",
        "crates/core/tests/parts.rs",
        "crates/core/src/world_tests.rs",
        "src/rota_test.rs",
        "watch/test_rota.py",
        "watch/rota_test.py",
        "conftest.py",
        "tests/fixtures/data.json",
    ] {
        assert!(is_test_path(path), "{path}");
    }
    for path in [
        "src/lib.rs",
        "src/testing.rs",
        "watch/rota.py",
        "contest.py",
    ] {
        assert!(!is_test_path(path), "{path}");
    }
}

#[test]
fn a_runs_tail_is_its_last_thirty_lines_and_at_most_four_kilobytes() {
    let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
    let t = tail(&lines.join("\n"));
    assert_eq!(t.lines().count(), 30);
    assert!(t.starts_with("line 11\n") && t.ends_with("line 40"), "{t}");
    let long = "é".repeat(5000);
    let t = tail(&long);
    assert!(t.len() <= 4096 && t.chars().all(|c| c == 'é'));
}
