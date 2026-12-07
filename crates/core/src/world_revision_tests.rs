//! A reviewer and an author settle review points inside one review round: a
//! commit pushed to the pull request during the review keeps the round, waits
//! for CI on the new head as the round's start does, and only then is the
//! reviewer told what changed, so a verdict before that is refused. CI failing
//! on such a commit goes to the author, and the issue stays in review.

use super::*;
use crate::command::Command;
use crate::event::Verdict;
use crate::tell::tests::{in_review, watch_12};

const HEAD_1: &str = "c0ffee0123456789abcdef0123456789abcdef01";
const HEAD_2: &str = "feedface0123456789abcdef0123456789abcdef";
const HEAD_3: &str = "deadbeef0123456789abcdef0123456789abcdef";

fn head(sha: &str) -> Event {
    Event::PullHead {
        issue: watch_12(),
        repo: ProjectId::new("watch"),
        number: "57".into(),
        head: sha.into(),
    }
}

fn checks(passed: bool) -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed,
        failing: if passed { vec![] } else { vec!["rust".into()] },
    }
}

/// watch#12 in review round 1 at `HEAD_1`, its CI passed and reviewer-1
/// told of the round, then a commit `HEAD_2` pushed to pull request 57.
fn pushed_during_review() -> World {
    let (mut w, _) = in_review();
    w.apply(&head(HEAD_1));
    let i = &w.issues[&watch_12()];
    assert!(i.told && i.checks_ok == Some(true), "{i:?}");
    w.apply(&head(HEAD_2));
    w
}

fn approve(w: &World) -> Result<Vec<Event>, String> {
    w.events(
        Some(&AgentId::new("reviewer-1")),
        &Command::Review {
            issue: watch_12(),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        },
    )
}

fn agent<'a>(w: &'a World, id: &str) -> &'a Agent {
    &w.agents[&AgentId::new(id)]
}

/// What the running reviewer hears for `effect`, as the runner part words it.
fn heard_by_reviewer(w: &World, effect: &Effect) -> String {
    let Effect::StartReview { round, .. } = effect else {
        panic!("not a review: {effect:?}");
    };
    let i = &w.issues[&watch_12()];
    crate::brief::review_hearing(i, *round, &w.pulled(i), &[], &[])
}

#[test]
fn a_commit_pushed_during_the_review_keeps_the_round_and_waits_for_ci_on_it() {
    let w = pushed_during_review();
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert_eq!(i.round, 1, "a revision inside a review is not a new round");
    assert_eq!(i.checks_ok, None, "CI is awaited on the new head");
    assert!(!i.told, "the reviewer has not heard of the new head");
    assert_eq!(
        i.revised_from,
        [(ProjectId::new("watch"), HEAD_1.to_string())].into()
    );
    // Nothing tells the reviewer before CI has passed on the new head.
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::StartReview { .. })),
        "{:?}",
        w.missing().start
    );
}

#[test]
fn a_verdict_before_the_reviewer_is_told_of_the_pushed_head_is_refused() {
    let (w, _) = in_review();
    assert!(approve(&w).is_ok(), "told of the round, it may judge");
    let w = pushed_during_review();
    let refused = approve(&w).expect_err("judged the head before the push");
    assert!(
        refused.contains("a commit was pushed to watch#12 during review round 1"),
        "{refused}"
    );
    // A message about the head before the push, arriving after it, is not the
    // tell of the new head: the verdict stays refused.
    let mut stale = w.clone();
    stale.apply(&Event::Told {
        issue: watch_12(),
        upto: w.issues[&watch_12()].tells_from - 1,
    });
    assert!(!stale.issues[&watch_12()].told);
    assert!(approve(&stale).is_err());
}

#[test]
fn once_checks_pass_on_the_pushed_head_the_running_reviewer_is_told_what_changed() {
    let mut w = pushed_during_review();
    let effects = w.apply(&checks(true));
    let tell = Effect::StartReview {
        issue: watch_12(),
        round: 1,
    };
    assert_eq!(effects, vec![tell.clone()]);
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
    let text = heard_by_reviewer(&w, &tell);
    assert!(
        text.starts_with(
            "The author pushed feedface0123 during this review, and its checks passed: judge \
             what changed since c0ffee012345, then give your verdict."
        ),
        "{text}"
    );
    // Asked again after each batch until it has reached the reviewer.
    assert!(w.missing().start.contains(&tell), "{:?}", w.missing().start);
    // Its arrival is the tell: the verdict is taken from now on.
    let upto = w.applied;
    w.apply(&Event::Told {
        issue: watch_12(),
        upto,
    });
    let i = &w.issues[&watch_12()];
    assert!(i.told && i.revised_from.is_empty(), "{i:?}");
    assert!(approve(&w).is_ok());
}

#[test]
fn ci_failing_on_the_pushed_head_goes_to_the_author_and_the_issue_stays_in_review() {
    let mut w = pushed_during_review();
    let effects = w.apply(&checks(false));
    assert_eq!(
        effects,
        vec![Effect::RequestFix {
            issue: watch_12(),
            points: vec!["CI check rust failed".into()],
        }]
    );
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert!(i.fixing_in_review());
    // The author is the one waited on, and the reviewer judges nothing yet.
    assert!(w.waiting_on(agent(&w, "author-1")));
    assert!(!w.waiting_on(agent(&w, "reviewer-1")));
    assert!(approve(&w).unwrap_err().contains("CI failed"));
    // The fix reaching the author does not tell the reviewer anything.
    let upto = w.applied;
    w.apply(&Event::Told {
        issue: watch_12(),
        upto,
    });
    assert!(approve(&w).is_err());
    assert!(!w.waiting_on(agent(&w, "reviewer-1")));
    // The author pushes its fix; CI passes on it, and the reviewer judges what
    // changed since the head it last heard of.
    w.apply(&head(HEAD_3));
    let i = &w.issues[&watch_12()];
    assert!(i.fix.is_empty() && i.checks_ok.is_none() && !i.fixing_in_review());
    let effects = w.apply(&checks(true));
    let text = heard_by_reviewer(&w, &effects[0]);
    assert!(
        text.starts_with("The author pushed deadbeef0123 during this review")
            && text.contains("judge what changed since c0ffee012345"),
        "{text}"
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
}

#[test]
fn no_reminder_for_the_reviewer_while_ci_runs_on_a_head_pushed_during_the_review() {
    let (mut w, _) = in_review();
    w.apply(&head(HEAD_1));
    assert!(
        w.reminds(agent(&w, "reviewer-1")),
        "told of the round, it is waited on"
    );
    w.apply(&head(HEAD_2));
    let reviewer = agent(&w, "reviewer-1");
    assert!(!w.waiting_on(reviewer) && !w.reminds(reviewer));
    // Neither is the author, which has pushed and waits as the reviewer does.
    assert!(!w.waiting_on(agent(&w, "author-1")));
}

#[test]
fn the_head_a_ready_brings_starts_the_round_and_is_not_a_change_inside_it() {
    let (mut w, _) = in_review();
    w.apply(&head(HEAD_1));
    w.apply(&Event::ReviewFinished {
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Block {
            points: vec!["Sam Vimes is missing from the Hogswatch night shift".into()],
        },
        failed: None,
        open: None,
    });
    let ready = Command::Ready {
        issue: watch_12(),
        pull: None,
        pulls: Default::default(),
        replies: vec!["added him back".into()],
    };
    for e in w
        .events(Some(&AgentId::new("author-1")), &ready)
        .expect("ready")
    {
        w.apply(&e);
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 2 });
    // The first read of the round finds the head the author pushed before it.
    w.apply(&head(HEAD_2));
    assert!(w.issues[&watch_12()].revised_from.is_empty());
    let effects = w.apply(&checks(true));
    let text = heard_by_reviewer(&w, &effects[0]);
    assert!(
        text.starts_with("The author pushed fixes for watch#12; this is review round 2."),
        "{text}"
    );
}
