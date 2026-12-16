//! The tests a change removes or skips, and the plan's bug test, as the core
//! holds a review round for them, keeps them in the round's record and tells
//! the reviewer. The parts' events are given by hand.

pub(crate) use temet_work_world::fixture::world_tests_changed::{
    BASE, BUG_TEST, HEAD, ci_passed, plan, ran, ready, reviews, run, run_bug_test, working,
};

use super::*;
use crate::brief::{self, Workplace};
use crate::tests_changed::{BugRun, RunOutcome};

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
