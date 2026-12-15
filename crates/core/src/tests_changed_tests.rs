//! The tests a change removes or skips, and the plan's bug test, as the core
//! holds a review round for them, keeps them in the round's record and tells
//! the reviewer. The parts' events are given by hand.

use super::*;
use crate::brief::{self, Workplace};
use crate::model::Check;
use crate::tests_changed::{
    BugRun, ChangeSize, ReadyTests, RunOutcome, TestChange, TestChangeKind, TestReport, TestRun,
    is_test_path, tail,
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
            paths: Default::default(),
            preparation: Vec::new(),
            size: vec![change_size("watch")],
            changes,
            base: BASE.into(),
            head: HEAD.into(),
        }),
    }
}

fn change_size(repo: &str) -> ChangeSize {
    ChangeSize {
        repo: pid(repo),
        added: 23,
        removed: 7,
        files: 3,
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
        on_main: Vec::new(),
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
fn a_bug_test_holds_the_review_until_its_run_for_the_round_whatever_it_shows_and_without_one_it_starts_at_the_ready()
 {
    let id = IssueId::new("ankh", "12");
    let mut log = crate::world::tests::review_submission();
    for e in &mut log {
        if let Event::PlanWritten { plan, .. } = e {
            plan.bug_test = Some(BUG_TEST.into());
        }
    }
    let (mut manual, _) = World::replay(&log);
    let request = manual
        .events(None, &crate::world::tests::named(&manual, &id, "review"))
        .unwrap();
    assert!(
        !manual
            .missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RunBugTest { .. }))
    );
    assert!(matches!(
        manual.apply(&request[0]).as_slice(),
        [Effect::RunBugTest { round: 1, .. }]
    ));
    let result = Event::BugTestRan {
        issue: id.clone(),
        round: 1,
        run: run(RunOutcome::Failed, RunOutcome::Passed),
    };
    manual.apply(&result);
    assert!(manual.apply(&result).is_empty());
    assert!(matches!(
        manual.missing().start.as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    use crate::stage_check::{
        Action,
        tests::{add_check, check, finish},
    };
    use crate::world::tests::{named, observed};
    add_check(&mut log, &id, "implement", false);
    let (mut waiting, _) = World::replay(&log);
    assert!(
        !waiting
            .missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::PrepareReview { .. } | Effect::RunBugTest { .. }))
    );
    waiting.apply(&Event::PullHead {
        issue: id.clone(),
        repo: id.project.clone(),
        number: "57".into(),
        head: HEAD.into(),
    });
    waiting.apply(&observed(&id, HEAD));
    let request = waiting
        .events(None, &named(&waiting, &id, "review"))
        .unwrap();
    assert!(matches!(
        waiting.apply(&request[0]).as_slice(),
        [Effect::PrepareReview { .. }]
    ));
    let job = waiting.issues[&id].preparing().unwrap();
    assert_eq!(job.head, HEAD);
    assert!(matches!(job.action, Action::Check { session: true, .. }));
    assert!(matches!(
        finish(&mut waiting, &id, check(HEAD, true)).as_slice(),
        [Effect::RunBugTest { round: 1, .. }]
    ));
    assert_eq!(
        waiting.issues[&id].tests.as_ref().unwrap().head.as_deref(),
        Some(HEAD)
    );
    let mut unfinished = waiting.clone();
    unfinished.issues.get_mut(&id).unwrap().checks_ok = None;
    assert!(
        unfinished.apply(&result).is_empty() && unfinished.missing().start.is_empty(),
        "a review a person asks for waits for CI after the bug test"
    );
    waiting.apply(&result);
    assert!(matches!(
        waiting.missing().start.as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    let mut w = working(Some(BUG_TEST));
    let effects = w.apply(&ready(vec![]));
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
    assert!(effects.contains(&run_bug_test(1)), "{effects:?}");
    assert!(!effects.iter().any(reviews), "{effects:?}");
    let missing = w.missing().start;
    assert!(missing.contains(&run_bug_test(1)), "{missing:?}");
    assert!(!missing.iter().any(reviews), "{missing:?}");
    w.apply(&crate::tell::tests::started("angua", Role::Reviewer));
    assert!(
        !w.issues[&watch_12()].told,
        "a reviewer recorded during the bug test has not heard its run"
    );
    let effects = w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    assert_eq!(effects.iter().filter(|e| reviews(e)).count(), 1);
    assert!(!w.missing().start.contains(&run_bug_test(1)));
    w.apply(&Event::Told {
        issue: watch_12(),
        upto: 0,
    });
    let effects = w.apply(&ci_passed());
    assert!(!effects.iter().any(reviews), "{effects:?}");
    assert_eq!(
        w.issues[&watch_12()]
            .tests
            .as_ref()
            .and_then(|t| t.bug.clone()),
        Some(run(RunOutcome::Failed, RunOutcome::Passed))
    );

    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    let effects = w.apply(&ci_passed());
    assert!(!effects.iter().any(reviews), "{effects:?}");
    assert!(!w.missing().start.iter().any(reviews));
    let effects = w.apply(&ran(1, run(RunOutcome::Failed, RunOutcome::Passed)));
    assert!(effects.iter().any(reviews), "{effects:?}");

    let mut w = working(None);
    let effects = w.apply(&ready(vec![]));
    assert!(effects.iter().any(reviews), "{effects:?}");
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

    let mut w = working(Some(BUG_TEST));
    w.apply(&ready(vec![]));
    let before = w.issues[&watch_12()].clone();
    let effects = w.apply(&ran(2, run(RunOutcome::Failed, RunOutcome::Passed)));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(w.issues[&watch_12()], before);
    assert!(w.missing().start.contains(&run_bug_test(1)));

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

#[test]
fn a_plan_may_name_a_bug_test_an_empty_one_is_refused_and_the_refiner_is_asked_for_one() {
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
    match w.check(Some(&refiner), &command(plan(None))) {
        Ok(Some(Event::PlanWritten { plan, .. })) => assert_eq!(plan.bug_test, None),
        other => panic!("{other:?}"),
    }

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
fn test_files_are_known_by_folder_and_name_and_a_runs_tail_is_thirty_lines_and_four_kilobytes() {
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

    let lines: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
    let t = tail(&lines.join("\n"));
    assert_eq!(t.lines().count(), 30);
    assert!(t.starts_with("line 11\n") && t.ends_with("line 40"), "{t}");
    let long = "é".repeat(5000);
    let t = tail(&long);
    assert!(t.len() <= 4096 && t.chars().all(|c| c == 'é'));
}
