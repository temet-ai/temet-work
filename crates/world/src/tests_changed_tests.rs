//! The tests a change removes or skips, and the plan's bug test, as the core
//! holds a review round for them, keeps them in the round's record and tells
//! the reviewer. The parts' events are given by hand.

pub(crate) use crate::fixture::world_tests_changed::{
    BASE, BUG_TEST, HEAD, change_size, ci_passed, ran, ready, reviews, run, run_bug_test, working,
};

use super::*;
use crate::brief::{self, Workplace};
use crate::tests_changed::{BugRun, RunOutcome, TestChange, TestChangeKind, TestReport};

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
fn the_bug_test_runs_again_for_a_commit_awaiting_a_person_and_holds_the_first_work_folders_build_slot()
 {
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
    assert!(effects.iter().any(reviews), "{effects:?}");

    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    let i = w.issues[&watch_12()].clone();
    assert_eq!(i.folder, Some(FolderId::new("w1")));
    assert_eq!(
        w.start_machine(&run_bug_test(1)),
        Some(MachineId::new("morpork"))
    );
    w.slots.insert(
        MachineId::new("morpork"),
        crate::machine::Limits {
            commands: Some(0),
            ..Default::default()
        },
    );
    assert!(w.waits_for_slot(&run_bug_test(1)));
    w.slots.clear();
    assert!(!w.waits_for_slot(&run_bug_test(1)));
    w.issues.get_mut(&watch_12()).expect("issue").folder = None;
    w.slots.insert(
        MachineId::new("morpork"),
        crate::machine::Limits {
            commands: Some(0),
            ..Default::default()
        },
    );
    assert_eq!(w.start_machine(&run_bug_test(1)), None);
    assert!(!w.waits_for_slot(&run_bug_test(1)));
    w.slots.clear();
    w.issues.get_mut(&watch_12()).expect("issue").folder = Some(FolderId::new("w1"));
    w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    let i = w.issues[&watch_12()].clone();
    assert_eq!(
        w.start_machine(&Effect::StartReview {
            issue: watch_12(),
            round: 1
        }),
        Some(w.reader_place(&i, Role::Reviewer).0)
    );
}

#[test]
fn the_round_keeps_and_the_reviewer_is_told_the_changed_tests_and_bug_test_runs_or_that_none_was_read()
 {
    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![removed_test()]));
    w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    let review = w.issues[&watch_12()].reviews.last().expect("a review");
    assert_eq!(review.reviewer, None);
    assert_eq!(review.opened, None);
    assert_eq!(review.took_ms, None);
    assert!(w.issues[&watch_12()].review_ok);
    assert_eq!(
        review.tests,
        Some(TestReport {
            size: Some(vec![change_size("watch")]),
            started_ms: None,
            round: 1,
            changes: Some(vec![removed_test()]),
            base: Some(BASE.into()),
            head: Some(HEAD.into()),
            bug: Some(run(RunOutcome::Failed, RunOutcome::Passed)),
        })
    );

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
    assert!(
        task.contains("The change: +23 -7 lines in 3 files.\n"),
        "{task}"
    );
    let i = w.issues.get_mut(&watch_12()).expect("issue");
    i.plan.as_mut().expect("plan").repos = vec![pid("watch"), pid("guild")];
    i.tests
        .as_mut()
        .expect("report")
        .size
        .as_mut()
        .expect("size")
        .push(change_size("guild"));
    let task = reviewer_brief(&w);
    assert!(
        task.contains("The change: watch: +23 -7 lines in 3 files.\n"),
        "{task}"
    );
    assert!(
        task.contains("The change: guild: +23 -7 lines in 3 files.\n"),
        "{task}"
    );
    let mut w = working(None);
    w.apply(&ready(vec![]));
    assert!(
        reviewer_brief(&w).contains("The change removes no test or assertion and skips no test.\n")
    );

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
    assert!(reviewer_brief(&w).contains("The change's size was not read for this round.\n"));
    let mut w = working(None);
    w.apply_at(100, &ready(vec![]));
    w.apply_at(200, &ci_passed());
    w.apply_at(
        300,
        &on_watch_12(started("reviewer-1", Role::Reviewer, "12")),
    );
    let began = |w: &World| {
        w.issues[&watch_12()]
            .tests
            .as_ref()
            .expect("report")
            .started_ms
    };
    assert_eq!(began(&w), Some(300));
    w.apply_at(
        400,
        &Event::ReviewFinished {
            issue: watch_12(),
            round: 1,
            verdict: Verdict::Block {
                points: vec!["the bell rings twice".into()],
            },
            failed: None,
            open: None,
            size: None,
            opened: None,
            took_ms: None,
        },
    );
    w.apply_at(500, &ready(vec![]));
    assert_eq!(began(&w), None);
    w.apply_at(600, &ci_passed());
    w.apply_at(
        700,
        &Event::Told {
            issue: watch_12(),
            upto: 0,
        },
    );
    assert_eq!(began(&w), Some(700));
    w.apply_at(
        800,
        &Event::Told {
            issue: watch_12(),
            upto: 0,
        },
    );
    assert_eq!(began(&w), Some(700));
    let restored = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(began(&restored), Some(700));
    let mut w = working(None);
    w.apply(&ready(vec![]));
    w.apply(&ci_passed());
    assert!(w.issues[&watch_12()].tests.as_ref().unwrap().size.is_some());
    w.issues
        .get_mut(&watch_12())
        .unwrap()
        .heads
        .insert(pid("watch"), HEAD.into());
    w.apply(&Event::PullHead {
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        head: "d".repeat(40),
    });
    assert_eq!(w.issues[&watch_12()].tests.as_ref().unwrap().size, None);
    assert!(reviewer_brief(&w).contains("The change's size was not read for this round."));
}
