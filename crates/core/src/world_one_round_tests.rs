//! A review under the rules after [`Event::LoopRulesChanged`]: a recorded block
//! goes to the arbiter, whose ruling is final and reaches every running agent.

use super::*;
use crate::command::Command;
use crate::event::Verdict;
use crate::tell::tests::{agent, in_review, started, watch_12};

const LAMP: &str = "the lamp at the Watch House stays dark: the dusk test fails";
const BELL: &str = "the bell is rung by hand";

fn block(w: &mut World, failed: Option<Vec<usize>>) -> Vec<Effect> {
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Block {
            points: vec![LAMP.into(), BELL.into()],
        },
        failed,
        open: None,
    })
}

fn under_new_rules() -> World {
    let (mut w, _) = in_review();
    w.apply(&Event::LoopRulesChanged);
    w
}

fn arbitrating() -> World {
    let mut w = under_new_rules();
    block(&mut w, Some(vec![1]));
    w.apply(&started("arbiter-1", Role::Arbiter));
    w
}

fn rule(w: &mut World, reason: &str) -> (Vec<Event>, Vec<Effect>) {
    let command = Command::Rule {
        issue: watch_12(),
        approve: false,
        reason: reason.into(),
        question: None,
    };
    let events = w
        .events(Some(&agent("arbiter-1")), &command)
        .expect("ruled");
    let effects = events.iter().flat_map(|e| w.apply(e)).collect();
    (events, effects)
}

fn starts_a_reviewer(e: &Effect) -> bool {
    matches!(
        e,
        Effect::StartReview { .. }
            | Effect::StartAgent {
                role: Role::Reviewer,
                ..
            }
    )
}

#[test]
fn a_block_goes_to_the_arbiter_at_once_and_its_ruling_sends_back_only_the_upheld_points() {
    a_block_whose_points_name_no_done_when_is_taken_as_an_approve();
    a_recorded_block_goes_to_the_arbiter_at_once();
    a_ruling_with_one_point_upheld_and_one_rejected_sends_the_author_only_the_upheld_point();
    a_ruling_with_no_point_upheld_merges();
    a_ruling_that_leaves_a_point_unruled_is_refused();
}

#[test]
fn after_a_fix_ruling_the_next_head_merges_with_no_reviewer_and_nothing_waits_on_a_person() {
    a_fix_ruling_then_the_authors_next_head_passing_ci_tries_the_merge_with_no_reviewer();
    a_ruling_sends_a_message_that_asks_no_answer_to_each_running_agent_of_the_issue();
    a_ruling_waiting_for_a_reviewer_that_ended_starts_no_reviewer();
    ok_done_and_a_ruling_ask_no_answer_and_any_other_message_does();
    an_older_log_with_a_block_in_round_1_then_ready_replays_to_the_same_issue();
    a_fix_ruling_waives_the_review_and_leaves_nothing_waiting_on_a_person();
}

fn a_block_whose_points_name_no_done_when_is_taken_as_an_approve() {
    let mut w = under_new_rules();
    let effects = block(&mut w, None);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Merging);
    assert!(
        effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
    let review = i.reviews.last().expect("recorded");
    assert!(review.approve && !review.blocks(), "{review:?}");
    assert_eq!(review.points, [LAMP, BELL], "the advice is kept");
}

fn a_recorded_block_goes_to_the_arbiter_at_once() {
    let mut w = under_new_rules();
    let effects = block(&mut w, Some(vec![1]));
    assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 1 });
    let arbiters = effects
        .iter()
        .filter(|e| {
            matches!(
                e,
                Effect::StartAgent {
                    role: Role::Arbiter,
                    ..
                }
            )
        })
        .count();
    assert_eq!(arbiters, 1, "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. })),
        "{effects:?}"
    );
}

fn a_ruling_with_one_point_upheld_and_one_rejected_sends_the_author_only_the_upheld_point() {
    let mut w = arbitrating();
    rule(
        &mut w,
        "1 upheld: the dusk test fails at lamp.rs:12\n2 rejected: no done-when asks for a bell",
    );
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    assert_eq!(
        i.fix,
        [format!("{LAMP}\nUpheld: the dusk test fails at lamp.rs:12")]
    );
    let ruling = w.decisions.values().last().expect("ruled");
    assert_eq!(ruling.kind, DecisionKind::Ruling { approve: false });
}

fn a_ruling_with_no_point_upheld_merges() {
    let mut w = arbitrating();
    let (_, effects) = rule(&mut w, "1 rejected: the lamp is lit\n2 rejected: no bell");
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
    assert!(
        effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
}

fn a_ruling_that_leaves_a_point_unruled_is_refused() {
    let w = arbitrating();
    let command = Command::Rule {
        issue: watch_12(),
        approve: false,
        reason: "1 upheld: the dusk test fails".into(),
        question: None,
    };
    let why = w
        .events(Some(&agent("arbiter-1")), &command)
        .expect_err("refused");
    assert!(
        why.contains("rules 1 points and watch#12's block has 2"),
        "{why}"
    );
}

fn a_fix_ruling_then_the_authors_next_head_passing_ci_tries_the_merge_with_no_reviewer() {
    let mut w = arbitrating();
    let (_, mut seen) = rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    let ready = Command::Ready {
        issue: watch_12(),
        pull: None,
        pulls: Default::default(),
        replies: vec!["lit the lamp".into(), "rejected by the ruling".into()],
    };
    for e in w.events(Some(&agent("author-1")), &ready).expect("ready") {
        seen.extend(w.apply(&e));
    }
    assert!(!w.missing().start.iter().any(starts_a_reviewer));
    let passed = w.apply(&Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    });
    assert!(
        passed.contains(&Effect::Merge { issue: watch_12() }),
        "{passed:?}"
    );
    seen.extend(passed);
    assert!(!seen.iter().any(starts_a_reviewer), "{seen:?}");
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
}

fn a_ruling_sends_a_message_that_asks_no_answer_to_each_running_agent_of_the_issue() {
    let mut w = arbitrating();
    let (events, effects) = rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    let sent: Vec<Role> = events
        .iter()
        .filter_map(|e| match e {
            Event::MessageSent { message } if message.from_role == Role::Arbiter => {
                Some(message.to)
            }
            _ => None,
        })
        .collect();
    assert_eq!(sent, [Role::Author, Role::Reviewer]);
    for to in ["author-1", "reviewer-1"] {
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::Tell { agent: a, .. } if *a == agent(to))),
            "{to}: {effects:?}"
        );
    }
    let message = &w.issues[&watch_12()].messages[0];
    assert!(
        message.text.contains("1 upheld: the dusk test fails"),
        "{}",
        message.text
    );
    let typed = crate::brief::told(message);
    assert!(typed.contains("which asks for no answer"), "{typed}");
    assert!(!typed.contains("Answer it before you go on"), "{typed}");
}

fn a_ruling_waiting_for_a_reviewer_that_ended_starts_no_reviewer() {
    let mut w = arbitrating();
    rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    w.apply(&crate::tell::tests::ended("reviewer-1"));
    assert!(!w.missing().start.iter().any(starts_a_reviewer));
    assert!(!w.deliveries(&watch_12()).iter().any(|e| matches!(
        e,
        Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }
    )));
}

fn ok_done_and_a_ruling_ask_no_answer_and_any_other_message_does() {
    for text in [
        "ok",
        "OK.",
        "done 1a2b3c",
        "Done: 1a2b3c",
        "The arbiter's ruling on watch#12, final: it merges.",
    ] {
        assert!(!crate::brief::asks_answer(text), "{text}");
    }
    for text in [
        "okay, why the bell?",
        "no: the dusk test passes",
        "Is the lamp lit at dusk?",
    ] {
        assert!(crate::brief::asks_answer(text), "{text}");
    }
    let question = crate::model::Message {
        n: 1,
        issue: watch_12(),
        from: agent("arbiter-1"),
        from_role: Role::Arbiter,
        to: Role::Author,
        text: "Is the lamp lit at dusk?".into(),
        at: 0,
        heard_by: None,
        not_heard: None,
    };
    assert!(crate::brief::told(&question).contains("Answer it before you go on"));
}

fn an_older_log_with_a_block_in_round_1_then_ready_replays_to_the_same_issue() {
    let (mut w, mut log) = in_review();
    let blocked = Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Block {
            points: vec![LAMP.into()],
        },
        failed: None,
        open: None,
    };
    w.apply(&blocked);
    log.push(blocked);
    let ready = Command::Ready {
        issue: watch_12(),
        pull: None,
        pulls: Default::default(),
        replies: vec!["lit the lamp".into()],
    };
    for e in w.events(Some(&agent("author-1")), &ready).expect("ready") {
        w.apply(&e);
        log.push(e);
    }
    let mut replayed = World::default();
    replayed.catalog.clone_from(&w.catalog);
    for e in &log {
        replayed.apply(e);
    }
    let before = replayed.issues[&watch_12()].clone();
    assert_eq!(before.stage, Stage::InReview { round: 2 });
    assert_eq!(before.reviews.len(), 1);
    assert!(before.reviews[0].blocks());
    assert_eq!(before.reviews[0].replies, ["lit the lamp"]);
    replayed.apply(&Event::LoopRulesChanged);
    assert_eq!(replayed.issues[&watch_12()], before);
}

fn a_fix_ruling_waives_the_review_and_leaves_nothing_waiting_on_a_person() {
    let mut w = arbitrating();
    rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    let i = &w.issues[&watch_12()];
    assert!(i.review_waived);
    assert_eq!(w.waits(i), None);
}
