//! A review under the rules after [`Event::LoopRulesChanged`]: a recorded block
//! goes to the arbiter, whose ruling is final and reaches every running agent.

use super::*;
use crate::fixture::tell::{agent, watch_12};

#[test]
fn after_a_fix_ruling_the_next_head_merges_with_no_reviewer_and_nothing_waits_on_a_person() {
    ok_done_and_a_ruling_ask_no_answer_and_any_other_message_does();
}

pub fn ok_done_and_a_ruling_ask_no_answer_and_any_other_message_does() {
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
        change: None,
        not_heard: None,
        peer: None,
    };
    assert!(crate::brief::told(&question).contains("Answer it before you go on"));
}
