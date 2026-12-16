//! Each check's state and each review point's reply and state, as the loop
//! learns them: from the plan, the author's ready, the reviewer's verdict and a
//! change that goes back to its author before it was judged.

pub(crate) use crate::fixture::world_states::{block, plan, ready, refining, run, started, watch4};

use super::*;
use crate::command::Command;
use crate::ids::AgentId;

#[test]
fn an_authors_replies_answer_each_point_and_reach_the_next_round_and_every_arbiter() {
    an_arbiter_is_given_every_review_round_with_each_reply_and_state();
    a_second_arbiter_is_given_every_review_round_with_the_replies_to_the_ruled_one();
}

/// The arbiter's brief as the world writes it when `effects` ask for one, which
/// must be for `agent`, who then starts.
fn arbiter_brief(w: &mut World, effects: &[Effect], agent: &str) -> String {
    let group = effects
        .iter()
        .find_map(|e| match e {
            Effect::StartAgent {
                group,
                role: Role::Arbiter,
                ..
            } => Some(group.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no arbiter is asked for: {effects:?}"));
    let launch = w
        .launch(&group, Role::Arbiter, &watch4(), None)
        .expect("a launch");
    assert_eq!(launch.agent, AgentId::new(agent));
    w.apply(&started(agent, Role::Arbiter));
    launch.brief.task
}

/// `watch#4` blocked in each of its three rounds, round 2 keeping a point of
/// round 1 open and round 3 one of round 2, with what the third block asks for.
fn blocked_three_times() -> (World, Vec<Effect>) {
    let mut w = refining(3);
    run(&mut w, "refiner-1", &plan());
    w.apply(&started("author-2", Role::Author));
    w.apply(&started("reviewer-3", Role::Reviewer));
    run(&mut w, "author-2", &ready(&[]));
    run(
        &mut w,
        "reviewer-3",
        &block(&["the bell is cracked", "the rope is frayed"], &[], &[]),
    );
    run(
        &mut w,
        "author-2",
        &ready(&["recast the bell", "the rope stays: it was checked"]),
    );
    run(
        &mut w,
        "reviewer-3",
        &block(&["the clapper is loose"], &[], &[2]),
    );
    run(
        &mut w,
        "author-2",
        &ready(&["tightened it", "a new rope is on order"]),
    );
    let effects = run(
        &mut w,
        "reviewer-3",
        &block(&["the tower leans"], &[], &[1]),
    );
    (w, effects)
}

/// Rounds 1 and 2 of [`blocked_three_times`] as an arbiter's brief lists them.
const FIRST_TWO_ROUNDS: &str = "Review rounds:\n  \
    Round 1: blocked\n    Change: unread; files opened: unread; took: unread\n    \
    1. the bell is cracked\n       The author's reply: recast the bell\n       \
    State: resolved by round 2\n    \
    2. the rope is frayed\n       The author's reply: the rope stays: it was checked\n       \
    State: kept open by round 2\n  \
    Round 2: blocked\n    Change: unread; files opened: unread; took: unread\n    \
    1. the clapper is loose\n       The author's reply: tightened it\n       \
    State: kept open by round 3\n    \
    2. the rope is frayed\n       The author's reply: a new rope is on order\n       \
    State: resolved by round 3\n";

pub fn an_arbiter_is_given_every_review_round_with_each_reply_and_state() {
    let (mut w, effects) = blocked_three_times();
    let brief = arbiter_brief(&mut w, &effects, "arbiter-1");
    let third = "  Round 3: blocked\n    Change: unread; files opened: unread; took: unread\n    \
        1. the tower leans\n       The author's reply: none on record\n       \
        State: not judged by a later round\n    \
        2. the clapper is loose\n       The author's reply: none on record\n       \
        State: not judged by a later round\n  \
        The points of round 3 are the dispute: the author's answers to them are in the \
        issue's messages, not here.\n";
    assert!(
        brief.contains(&format!("{FIRST_TWO_ROUNDS}{third}")),
        "{brief}"
    );
    let (_, last) = brief.split_once("Round 3: blocked").expect("round 3");
    assert!(!last.contains("kept open"), "{brief}");
    assert!(!last.contains("resolved by"), "{brief}");
    assert!(
        brief.contains(
            "Read the pull request with temet-work change watch#4 (with --by-commit for each \
             commit), its files with temet-work show PROJECT PATH --at watch#4, and CI's results \
             with temet-work ci watch#4. Read the review rounds listed above, with the author's \
             replies; temet-work issue watch#4 lists the rounds again. Decide whether it merges."
        ),
        "{brief}"
    );
    assert!(
        !brief.contains("the review points and the author's answers"),
        "{brief}"
    );
}

pub fn a_second_arbiter_is_given_every_review_round_with_the_replies_to_the_ruled_one() {
    let (mut w, effects) = blocked_three_times();
    arbiter_brief(&mut w, &effects, "arbiter-1");
    run(
        &mut w,
        "arbiter-1",
        &Command::Rule {
            issue: watch4(),
            approve: false,
            reason: "a leaning tower drops its bell".into(),
            question: None,
        },
    );
    w.apply(&Event::AgentChanged {
        agent: AgentId::new("arbiter-1"),
        state: AgentState::Ended,
        lost: false,
    });
    run(
        &mut w,
        "author-2",
        &ready(&["propped the tower", "pinned the clapper"]),
    );
    let effects = run(
        &mut w,
        "reviewer-3",
        &block(&["the prop is rotten"], &[], &[2]),
    );
    let brief = arbiter_brief(&mut w, &effects, "arbiter-2");
    let later = "  Round 3: blocked\n    Change: unread; files opened: unread; took: unread\n    \
        1. the tower leans\n       The author's reply: propped the tower\n       \
        State: resolved by round 4\n    \
        2. the clapper is loose\n       The author's reply: pinned the clapper\n       \
        State: kept open by round 4\n  \
        Round 4: blocked\n    Change: unread; files opened: unread; took: unread\n    \
        1. the prop is rotten\n       The author's reply: none on record\n       \
        State: not judged by a later round\n    \
        2. the clapper is loose\n       The author's reply: none on record\n       \
        State: not judged by a later round\n  \
        The points of round 4 are the dispute: the author's answers to them are in the \
        issue's messages, not here.\n";
    assert!(
        brief.contains(&format!("{FIRST_TWO_ROUNDS}{later}")),
        "{brief}"
    );
}
