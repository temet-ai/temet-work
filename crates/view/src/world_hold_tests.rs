//! A held daemon (`temet-work hold`): no issue is taken, and an issue with
//! nothing merged gets no new agent, fix, review round or merge until a person
//! resumes it. An issue with a pull request merged finishes.

use std::collections::BTreeMap;

use super::*;

#[test]
fn a_hold_outlasts_a_replay_and_agents_of_a_merged_issue_are_still_waited_on_while_held() {
    let at = 1_795_000_000_000;
    let log = [
        (at - 60_000, group(&["m1"], 1)),
        (at, Event::Held),
        (at + 60_000, sync("1", "m1", 1, &[])),
    ];
    let (w, effects) = World::default().replay_at(log.iter().map(|(t, e)| (*t, e)));
    assert_eq!(effects, vec![], "nothing started on the way");
    assert!(w.held);
    assert_eq!(w.held_since, Some(at));
    let since = crate::investigation::utc(at);
    let status = crate::text::text(&w, &BTreeMap::new());
    assert!(
        status.starts_with(&format!(
            "Held since {since}: no issue is taken and no investigation starts; an issue with \
             nothing merged gets no new agent, fix, review or merge, and agents at work finish \
             their turn. temet-work resume lifts it.\nProjects\n"
        )),
        "{status}"
    );
    let view = crate::View::new(&w, &BTreeMap::new());
    assert_eq!((view.held, view.held_since), (true, Some(at)));

    let (w, _) = w.replay_at([(at + 120_000, &Event::Resumed)]);
    assert!(!w.held);
    assert_eq!(w.held_since, None);
    assert!(crate::text::text(&w, &BTreeMap::new()).starts_with("Projects\n"));
    let view = crate::View::new(&w, &BTreeMap::new());
    assert_eq!((view.held, view.held_since), (false, None));

    let start = |w: &mut World, agent: &str, role: Role| {
        w.apply(&Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(agent),
            group: GroupId::new("watch"),
            role,
            issue: Some(gld()),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
    };
    let mut w = merging_two();
    merged(&mut w, "ui");
    w.apply(&Event::Held);
    let refused = w.apply(&Event::MergeRefused {
        issue: gld(),
        reason: "api conflicts with main".into(),
    });
    assert!(
        refused
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { issue, .. } if *issue == gld())),
        "the fix still goes out: {refused:?}"
    );
    start(&mut w, "author-9", Role::Author);
    assert!(waited_on(&w, "author-9"), "it finishes the issue");

    let i = w.issues.get_mut(&gld()).expect("there");
    (i.stage, i.review_ok) = (Stage::Arbitration { round: 3 }, false);
    start(&mut w, "arbiter-1", Role::Arbiter);
    assert!(waited_on(&w, "arbiter-1"));
    let start = w.missing().start;
    assert!(
        !start.iter().any(|e| matches!(
            e,
            Effect::StopAgent { .. }
                | Effect::StartAgent {
                    role: Role::Arbiter,
                    ..
                }
        )),
        "{start:?}"
    );
}
