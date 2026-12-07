//! A reviewer and an author settle review points inside one review round: a
//! commit pushed to the pull request during the review keeps the round, waits
//! for CI on the new head as the round's start does, and only then is the
//! reviewer told what changed, so a verdict before that is refused. CI failing
//! on such a commit goes to the author, and the issue stays in review.

use super::*;
use crate::command::Command;
use crate::event::Verdict;
use crate::tell::tests::{ended, in_review, started, watch_12};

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
    approve_as(w, "reviewer-1")
}

fn approve_as(w: &World, reviewer: &str) -> Result<Vec<Event>, String> {
    w.events(
        Some(&AgentId::new(reviewer)),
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
    crate::brief::review_hearing(i, *round, &w.pulled(i), &[], &[], &Default::default())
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

/// `pushed_during_review` with CI failed on `HEAD_2`: its author fixes it in
/// the review.
fn ci_failed_on_the_push() -> World {
    let mut w = pushed_during_review();
    w.apply(&checks(false));
    assert!(w.issues[&watch_12()].fixing_in_review());
    w
}

fn is_author_start(e: &Effect) -> bool {
    matches!(e, Effect::StartAgent { role: Role::Author, issue, .. } if *issue == watch_12())
}

#[test]
fn an_approval_is_taken_back_when_the_merge_finds_a_commit_pushed_after_it() {
    let (mut w, _) = in_review();
    w.apply(&head(HEAD_1));
    let effects = w.apply(&Event::ReviewFinished {
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    assert!(effects.contains(&Effect::Merge { issue: watch_12() }));
    // The code host's merge read finds a head the review never judged.
    w.apply(&head(HEAD_2));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 }, "the same round");
    assert!(!i.review_ok && !i.told && i.checks_ok.is_none(), "{i:?}");
    assert_eq!(
        i.revised_from,
        [(ProjectId::new("watch"), HEAD_1.to_string())].into()
    );
    assert!(
        !w.missing()
            .start
            .contains(&Effect::Merge { issue: watch_12() })
    );
    // Once CI passes on it, the reviewer judges what changed since it approved.
    let effects = w.apply(&checks(true));
    let text = heard_by_reviewer(&w, &effects[0]);
    assert!(
        text.starts_with("The author pushed feedface0123 during this review")
            && text.contains("judge what changed since c0ffee012345"),
        "{text}"
    );
}

#[test]
fn a_second_ci_failure_on_commits_pushed_in_review_steps_the_author_up() {
    let mut w = pushed_during_review();
    // alpha takes efforts, so a step up raises the author's.
    w.catalog
        .get_mut("runtime")
        .expect("runtimes")
        .takes
        .insert(
            "alpha".into(),
            crate::settings::Takes {
                models: Vec::new(),
                efforts: vec!["low".into(), "medium".into(), "high".into()],
                permissions: Vec::new(),
            },
        );
    let first = w.apply(&checks(false));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.send_backs, 1, "a send-back the change earned");
    assert!(i.escalations.is_empty(), "never before the second");
    assert!(first.iter().any(|e| matches!(e, Effect::RequestFix { .. })));
    w.apply(&head(HEAD_3));
    let second = w.apply(&checks(false));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.send_backs, 2);
    assert_eq!(i.escalations.len(), 1);
    assert_eq!(i.escalations[0].reason, "CI failed");
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    // The running author cannot change what it runs: it is stopped, and a
    // fresh one starts as the step says.
    assert!(
        second.contains(&Effect::StopAgent {
            agent: AgentId::new("author-1")
        }),
        "{second:?}"
    );
}

#[test]
fn a_reviewer_that_starts_while_ci_runs_on_a_pushed_head_hears_the_round_once_ci_passes() {
    let mut w = pushed_during_review();
    w.apply(&ended("reviewer-1"));
    // Asked for while CI had passed, it starts after the push.
    w.apply(&started("reviewer-2", Role::Reviewer));
    assert!(
        !w.issues[&watch_12()].told,
        "no head it judges has passed CI"
    );
    assert!(approve_as(&w, "reviewer-2").is_err());
    let effects = w.apply(&checks(true));
    assert_eq!(
        effects,
        vec![Effect::StartReview {
            issue: watch_12(),
            round: 1
        }]
    );
    // Fresh, it judges the whole change, not what changed since a head it
    // never saw.
    let text = heard_by_reviewer(&w, &effects[0]);
    assert!(
        text.starts_with("The author pushed fixes for watch#12; this is review round 1."),
        "{text}"
    );
}

#[test]
fn missing_starts_an_author_once_the_one_fixing_in_review_has_ended() {
    let mut w = ci_failed_on_the_push();
    assert!(!w.missing().start.iter().any(is_author_start));
    w.apply(&ended("author-1"));
    assert!(
        w.missing().start.iter().any(is_author_start),
        "{:?}",
        w.missing().start
    );
}

#[test]
fn a_ready_in_review_is_refused_with_the_push_and_tell_to_do_instead() {
    let (w, _) = in_review();
    let refused = w
        .events(
            Some(&AgentId::new("author-1")),
            &Command::Ready {
                issue: watch_12(),
                pull: None,
                pulls: Default::default(),
                replies: Vec::new(),
            },
        )
        .expect_err("already in review");
    assert!(
        refused.contains(
            "push the fix to the pull request and tell the reviewer what changed (temet-work \
             tell watch#12 reviewer -); it judges the new head in this review once its checks pass"
        ),
        "{refused}"
    );
}

#[test]
fn a_reviewers_message_to_an_ended_author_fixing_in_review_waits_for_the_fresh_author() {
    let mut w = ci_failed_on_the_push();
    w.apply(&ended("author-1"));
    let tell = Command::Tell {
        issue: watch_12(),
        role: "author".into(),
        text: "rust fails on the Hogswatch rota test; Sam Vimes is still on two shifts".into(),
    };
    let events = w
        .events(Some(&AgentId::new("reviewer-1")), &tell)
        .expect("a tell");
    let effects: Vec<Effect> = events.iter().flat_map(|e| w.apply(e)).collect();
    // No session is resumed only to hear it: the stage needs an author, which
    // the loop starts, and that one hears it.
    assert!(!effects.iter().any(is_author_start), "{effects:?}");
    assert_eq!(w.unheard(&watch_12(), Role::Author).len(), 1);
    w.apply(&started("author-2", Role::Author));
    assert!(!agent(&w, "author-2").called, "it is the issue's author");
}

#[test]
fn the_fresh_author_of_an_issue_fixing_in_review_hears_the_fix_in_its_brief() {
    let mut w = ci_failed_on_the_push();
    w.apply(&ended("author-1"));
    assert!(!w.issues[&watch_12()].told);
    w.apply(&started("author-2", Role::Author));
    assert!(w.issues[&watch_12()].told, "its brief holds the fix");
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. })),
        "{:?}",
        w.missing().start
    );
}
