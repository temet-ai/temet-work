//! Messages between the agents of one issue (`temet-work tell`): who may
//! send one, how it reaches a running agent or the resumed session of an ended
//! one, and the wait of an agent whose question is not answered yet.

pub(crate) use crate::fixture::tell::{answer, ask, send};

pub use temet_work_command::fixture::tell::{heard, in_review, started, told};

use crate::command::Commands as _;

pub use temet_work_model::fixture::tell::{agent, watch_12};

use crate::command::Command;
use crate::effect::Effect;
use crate::model::{Role, Stage};
use crate::world::World;

fn issue_text(w: &World) -> String {
    crate::text::issue(w, &watch_12(), &Err("not read".into())).expect("watch#12")
}

#[test]
fn messages_wait_for_a_turn_or_resume_the_addressed_session() {
    a_reviewers_question_reaches_the_running_author_after_its_turn_and_is_listed();
}

fn a_reviewers_question_reaches_the_running_author_after_its_turn_and_is_listed() {
    let (mut w, mut log) = in_review();
    let effects = told(
        &mut w,
        &mut log,
        "reviewer-1",
        "author",
        "Why does the rota skip Sam Vimes on Hogswatch night?",
    );
    assert_eq!(
        effects,
        vec![Effect::Tell {
            agent: agent("author-1"),
            issue: watch_12(),
            message: 1,
        }],
        "the runner part types it into the author once its turn ends"
    );
    let m = w.message(&watch_12(), 1).expect("message 1").clone();
    assert_eq!(
        (m.from.clone(), m.from_role, m.to),
        (agent("reviewer-1"), Role::Reviewer, Role::Author)
    );
    let typed = crate::brief::told(&m);
    assert!(
        typed.starts_with("Message 1 on watch#12 from reviewer-1, its reviewer:")
            && typed.contains("temet-work tell watch#12 reviewer -"),
        "headed with the sender and the reply command: {typed}"
    );
    let listed = issue_text(&w);
    assert!(
        listed.contains("1. reviewer-1 (reviewer) to the author, waiting:")
            && listed.contains("skip Sam Vimes"),
        "{listed}"
    );
    heard(&mut w, &mut log, 1, "author-1", false);
    assert!(
        issue_text(&w).contains("to the author, heard by author-1:"),
        "{}",
        issue_text(&w)
    );
    assert_eq!(
        w.issues[&watch_12()].stage,
        Stage::InReview { round: 1 },
        "a message moves no stage"
    );
    let (replayed, _) = World::replay(&log);
    assert_eq!(
        replayed.messages_on(&watch_12()),
        w.messages_on(&watch_12()),
        "a replay of the log gives the same messages"
    );
    let view = crate::view::View::new(&w, &Default::default());
    let on = view
        .issues
        .iter()
        .find(|i| i.id == "watch#12")
        .expect("watch#12 in the view");
    assert_eq!(on.messages.len(), 1);
    assert_eq!(on.messages[0].heard_by, Some(agent("author-1")));
}

#[test]
fn peer_questions_are_delivered_linked_and_paged_by_number() {
    peer_questions_page_by_number();
}

pub(crate) fn many_questions() -> World {
    let (mut w, mut log) = in_review();
    for n in 1..=43 {
        let text = if n == 43 {
            "é".repeat(1001)
        } else {
            format!("Gate {n}?")
        };
        send(&mut w, &mut log, "author-1", ask("reviewer", &text));
    }
    send(&mut w, &mut log, "reviewer-1", answer(2, "East"));
    send(&mut w, &mut log, "reviewer-1", answer(43, "West"));
    w
}

pub fn peer_questions_page_by_number() {
    let mut w = many_questions();
    let id = watch_12();
    let before = w.objects();
    let row = serde_json::to_string(&w.issues[&id]).unwrap();
    w.issues
        .insert(id.clone(), serde_json::from_str(&row).unwrap());
    let again = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(again.issues[&id].peers, w.issues[&id].peers);
    let mut numbers = Vec::new();
    for (cursor, next) in [(None, Some(24)), (Some(24), Some(4)), (Some(4), None)] {
        let page = crate::text::questions(&again.issues[&id], cursor);
        assert_eq!(page, crate::text::questions(&w.issues[&id], cursor));
        assert_eq!(page.contains("Earlier questions:"), next.is_some());
        if let Some(n) = next {
            assert!(page.contains(&format!("temet-work questions watch#12 --before {n}")));
        }
        assert_eq!(page.contains("East"), cursor == Some(4));
        assert_eq!(page.contains(&"é".repeat(1001)), cursor.is_none());
        numbers.extend(
            page.lines()
                .filter_map(|l| l.strip_prefix("Question "))
                .map(|s| s.split_once(' ').unwrap().0.parse::<u32>().unwrap()),
        );
    }
    assert_eq!(numbers, (1..=43).rev().collect::<Vec<_>>());
    assert!(
        w.events(
            None,
            &Command::Questions {
                issue: id.clone(),
                before: Some(0)
            }
        )
        .is_err()
    );
    assert!(crate::objects::Changes::between(&before, &w.objects()).is_empty());
}
