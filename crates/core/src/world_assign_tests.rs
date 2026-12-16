//! A person's `assign` and `unassign`: which agent may be put on which issue,
//! what moves with it, and what an issue gets once the agent a person took off
//! it has ended.

pub(crate) use temet_work_command::fixture::world_assign::{
    agent, approve, assign, brief, by, person, ready, round, stop, two_in_review,
    two_in_review_events, two_refining, unassign,
};

use std::collections::BTreeMap;

use super::*;

#[test]
fn assigns_and_unassigns_replay_show_in_the_view_and_count_starts_from_the_assign() {
    let mut events = two_in_review_events();
    let mut w = World::replay(&events).0;
    for command in [assign("2", "reviewer-1"), unassign("1", "author-1")] {
        let logged = w.events(None, &command).expect("taken");
        apply_all(&mut w, &logged);
        events.extend(logged);
    }
    let (replayed, _) = World::replay(&events);
    assert_eq!(replayed, w);
    let start = replayed.missing().start;
    for effect in [
        stop("author-1"),
        stop("reviewer-2"),
        brief("reviewer-1", "2"),
        round("1", 1),
    ] {
        assert!(start.contains(&effect), "{effect:?} in {start:?}");
    }
    assert!(replayed.events(Some(&by("author-1")), &ready("1")).is_err());
    assert!(
        replayed
            .events(Some(&by("reviewer-1")), &approve("2"))
            .is_err(),
        "still waiting for its brief"
    );
    assert!(
        replayed
            .events(Some(&by("reviewer-2")), &approve("2"))
            .is_err()
    );

    let mut w = two_in_review();
    let of = |v: &crate::View, key: &str| {
        v.issues
            .iter()
            .find(|i| i.id == format!("ankh#{key}"))
            .expect("listed")
            .assignable
            .clone()
    };
    let view = crate::View::new(&w, &BTreeMap::new());
    assert_eq!(of(&view, "1"), vec![by("reviewer-2")]);
    assert_eq!(of(&view, "2"), vec![by("reviewer-1")]);

    person(&mut w, &assign("2", "reviewer-1"));
    let view = crate::View::new(&w, &BTreeMap::new());
    let seen = |id: &str| {
        let a = view.agents.iter().find(|a| a.id == by(id)).expect("listed");
        (a.issue.clone(), a.assigned, a.unassigned)
    };
    assert_eq!(seen("reviewer-1"), (Some("ankh#2".into()), true, false));
    assert_eq!(seen("reviewer-2"), (Some("ankh#2".into()), false, true));
    assert_eq!(of(&view, "1"), vec![by("reviewer-1")], "it may go back");
    assert_eq!(of(&view, "2"), Vec::<AgentId>::new());

    let status = crate::text::text(&w, &BTreeMap::new());
    assert!(
        status.contains("  reviewer-1 on ankh#2, assigned by a person: idle (on morpork)\n"),
        "{status}"
    );
    assert!(
        status.contains(
            "  reviewer-2 unassigned from ankh#2 by a person, stopping: idle (on morpork)\n"
        ),
        "{status}"
    );
    let issue_text =
        crate::text::issue(&w, &issue("2"), &Err("not read".into())).expect("an issue");
    assert!(
        issue_text.contains("  reviewer-1 (reviewer) on ankh#2, assigned by a person: idle\n"),
        "{issue_text}"
    );
    assert!(
        issue_text.contains(
            "  reviewer-2 (reviewer) unassigned from ankh#2 by a person, stopping: idle\n"
        ),
        "{issue_text}"
    );
    assert!(
        issue_text.contains("  author-2 (author): idle\n"),
        "{issue_text}"
    );

    w.apply(&ended("reviewer-2"));
    let status = crate::text::text(&w, &BTreeMap::new());
    assert!(
        status.contains("  reviewer-2 unassigned from ankh#2 by a person: ended (on morpork)\n"),
        "{status}"
    );
    let view = crate::View::new(&w, &BTreeMap::new());
    assert!(
        !view
            .agents
            .iter()
            .any(|a| a.id == by("reviewer-2") && a.unassigned),
        "an ended one is no longer being stopped"
    );

    let mut w = two_refining();
    person(
        &mut w,
        &Command::Move {
            guard: crate::version::Guard::FORCE,
            issue: issue("1"),
            stage: "new".into(),
        },
    );
    assert!(w.before_move(agent(&w, "refiner-1")));
    apply_all(
        &mut w,
        &[Event::Assigned {
            issue: issue("1"),
            agent: by("refiner-2"),
            from: issue("2"),
        }],
    );
    assert!(!w.before_move(agent(&w, "refiner-2")));
    assert_eq!(
        w.running(&issue("1"), Role::Refiner).map(|a| a.id.clone()),
        Some(by("refiner-2")),
        "it works on ankh#1, and its step there is not over"
    );
}
