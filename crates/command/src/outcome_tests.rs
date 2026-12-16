//! What came of a verdict or a ruling: when an issue settles
//! each, what is counted on the issue, and which `[[agent]]` it is counted
//! under.

pub(crate) use crate::fixture::outcome::{Run, watch44};

use super::*;
use crate::event::Event;
use crate::model::Stage;
use crate::settings::{Scope, Value};

#[test]
fn a_block_reads_borne_out_or_overruled_and_a_ruling_overturned_even_after_its_merge_reads_overturned()
 {
    let mut run = Run::new(9);
    run.review(false);
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Fixing { round: 1 });
    assert_eq!(run.reviews(), [None], "nothing settles a block yet");
    run.review(true);
    assert_eq!(run.review_at(0).outcome, Some(Outcome::BorneOut));
    assert_eq!(
        run.count(Role::Reviewer, Some("vimes"), Outcome::BorneOut),
        1
    );
    assert_eq!(run.review_at(1).outcome, None);
    run.checks(true);
    run.merge();
    assert_eq!(run.review_at(1).outcome, Some(Outcome::Merged));
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Merged, 1),
            (Role::Reviewer, Some("vimes".into()), Outcome::BorneOut, 1),
        ]
    );

    let mut run = Run::new(1);
    run.review(false);
    assert_eq!(
        run.w.issues[&watch44()].stage,
        Stage::Arbitration { round: 1 }
    );
    run.checks(true);
    let ruling = run.arbitrated(true);
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Merging);
    assert_eq!(run.reviews(), [None]);
    assert_eq!(run.w.decisions[&ruling].outcome, None);
    assert_eq!(run.w.decisions[&ruling].ran_as.as_deref(), Some("vetinari"));
    run.merge();
    assert_eq!(run.review_at(0).outcome, Some(Outcome::Overruled));
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Overruled, 1),
            (Role::Arbiter, Some("vetinari".into()), Outcome::Kept, 1),
        ]
    );

    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    let ruling = run.arbitrated(true);
    run.overturn(ruling);
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Overturned));
    assert_eq!(
        run.count(Role::Arbiter, Some("vetinari"), Outcome::Overturned),
        1
    );
    assert!(matches!(
        run.w.issues[&watch44()].stage,
        Stage::Fixing { .. }
    ));
    assert_eq!(run.reviews(), [None]);
    run.review(true);
    assert_eq!(run.review_at(0).outcome, Some(Outcome::BorneOut));
    run.checks(true);
    run.merge();
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Merged, 1),
            (Role::Reviewer, Some("vimes".into()), Outcome::BorneOut, 1),
            (
                Role::Arbiter,
                Some("vetinari".into()),
                Outcome::Overturned,
                1
            ),
        ]
    );

    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    let ruling = run.arbitrated(true);
    run.merge();
    assert_eq!(run.count(Role::Arbiter, Some("vetinari"), Outcome::Kept), 1);
    run.overturn(ruling);
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Overturned));
    assert_eq!(run.count(Role::Arbiter, Some("vetinari"), Outcome::Kept), 0);
    assert_eq!(
        run.count(Role::Arbiter, Some("vetinari"), Outcome::Overturned),
        1
    );
    assert_eq!(run.w.issues[&watch44()].stage, Stage::Done);
    run.overturn(ruling);
    assert_eq!(
        run.count(Role::Arbiter, Some("vetinari"), Outcome::Overturned),
        1
    );
}

#[test]
fn an_approval_or_ruling_that_failed_ci_an_arbiter_or_a_person_moved_back_reads_sent_back_or_by_what_it_ruled()
 {
    let mut run = Run::new(9);
    run.review(true);
    assert_eq!(run.reviews(), [None]);
    run.checks(false);
    assert_eq!(run.review_at(0).outcome, Some(Outcome::SentBack));
    run.review(true);
    run.checks(true);
    run.merge();
    assert_eq!(
        run.reviews(),
        [Some(Outcome::SentBack), Some(Outcome::Merged)]
    );
    assert_eq!(
        run.counts(),
        [
            (Role::Reviewer, Some("vimes".into()), Outcome::Merged, 1),
            (Role::Reviewer, Some("vimes".into()), Outcome::SentBack, 1),
        ]
    );

    let mut run = Run::new(1);
    run.review(false);
    let ruling = run.arbitrated(true);
    run.checks(false);
    assert_eq!(run.reviews(), [None], "the failed CI settles no block");
    assert_eq!(run.w.decisions[&ruling].outcome, None);
    run.review(true);
    assert_eq!(run.reviews(), [Some(Outcome::BorneOut), None]);
    run.checks(true);
    run.merge();
    assert_eq!(
        run.reviews(),
        [Some(Outcome::BorneOut), Some(Outcome::Merged)]
    );
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));

    let mut run = Run::new(1);
    run.review(true);
    run.verdict(1, false);
    assert_eq!(run.reviews(), [Some(Outcome::SentBack), None]);
    let ruling = run.arbitrated(false);
    assert_eq!(run.w.decisions[&ruling].outcome, None);
    run.review(true);
    run.checks(true);
    run.merge();
    assert_eq!(
        run.reviews(),
        [
            Some(Outcome::SentBack),
            Some(Outcome::BorneOut),
            Some(Outcome::Merged)
        ]
    );
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));

    for send in [false, true] {
        let mut run = Run::new(9);
        run.review(true);
        assert_eq!(run.reviews(), [None]);
        if send {
            run.apply(Event::Refined {
                issue: watch44(),
                title: None,
                checks: None,
                send: true,
            });
        } else {
            run.apply(Event::Moved {
                issue: watch44(),
                stage: Stage::Ready,
            });
        }
        assert!(run.w.issues[&watch44()].reviews.is_empty(), "{send}");
        assert_eq!(
            run.counts(),
            [(Role::Reviewer, Some("vimes".into()), Outcome::SentBack, 1)],
            "{send}"
        );
    }

    for (approve, outcome) in [(true, Outcome::Overturned), (false, Outcome::Kept)] {
        let mut run = Run::new(1);
        run.review(false);
        let ruling = run.arbitrated(approve);
        run.apply(Event::Moved {
            issue: watch44(),
            stage: Stage::Ready,
        });
        assert_eq!(run.w.decisions[&ruling].outcome, Some(outcome), "{approve}");
        assert_eq!(
            run.counts(),
            [(Role::Arbiter, Some("vetinari".into()), outcome, 1)],
            "{approve}"
        );
    }
}

#[test]
fn a_conflict_settles_nothing_a_persons_ruling_counts_under_no_agent_and_a_verdict_under_its_reviewers()
 {
    let mut run = Run::new(9);
    run.review(true);
    run.apply(Event::PullConflicts {
        issue: watch44(),
        repo: None,
    });
    assert_eq!(run.reviews(), [None]);
    assert!(run.w.issues[&watch44()].outcomes.is_empty());

    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    let ruling = run.rule("person", true);
    assert_eq!(run.w.decisions[&ruling].ran_as, None);
    run.merge();
    assert_eq!(run.w.decisions[&ruling].outcome, Some(Outcome::Kept));
    assert_eq!(run.count(Role::Arbiter, None, Outcome::Kept), 1);

    let mut run = Run::new(9);
    run.review(false);
    assert_eq!(run.review_at(0).ran_as.as_deref(), Some("vimes"));
    let mut other = Run::new(9);
    other.apply(Event::SettingSet {
        scope: Scope::Task(watch44()),
        role: None,
        key: "model".into(),
        value: Value::Text("haiku".into()),
        by: "person".into(),
    });
    other.start("reviewer-9", Role::Reviewer, Some("haiku"));
    other.review(false);
    assert_eq!(other.review_at(0).ran_as, None);
    let mut person = Run::new(9);
    person.ready();
    person.verdict(1, false);
    assert_eq!(person.review_at(0).reviewer, None);
    assert_eq!(person.review_at(0).ran_as, None);
}
