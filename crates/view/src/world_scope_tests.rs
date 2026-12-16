//! An issue that leaves its group's scope: nothing new starts on it until it comes
//! back, and then it resumes at the stage it reached. Work past the agents finishes.

pub(crate) use temet_work_world::fixture::world_scope::{block, moved, pinned, pull_ready};

use std::collections::BTreeMap;

use super::*;

#[test]
fn an_issue_out_of_scope_is_taken_by_another_group_shown_as_out_of_scope_and_returns_without_its_ruled_arbiter()
 {
    let guild = Event::GroupCreated {
        group: GroupId::new("guild"),
        name: "Thieves' Guild".into(),
        projects: vec![pid("ankh")],
        areas: vec![],
        milestones: vec![MilestoneId::new("m2")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    };
    let (mut w, _) = World::replay(&[
        group(&["m1"], 1),
        guild.clone(),
        sync("1", "m1", 1, &[]),
        planned("1"),
    ]);
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("watch")));
    assert_eq!(w.apply(&moved("1", "m2")), vec![], "no folder yet");
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("guild")));
    assert_eq!(
        w.apply(&folder("f1")),
        vec![Effect::StartAgent {
            group: GroupId::new("guild"),
            role: Role::Author,
            issue: issue("1"),
            folder: Some(FolderId::new("f1")),
        }],
        "an author, and no refiner"
    );

    let mut w = in_review();
    w.apply(&guild);
    w.apply(&moved("1", "m2"));
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("watch")));
    assert_eq!(w.apply(&block(1)), vec![]);
    assert_eq!(w.missing(), Missing::default());

    let mut w = World::default();
    w.apply(&group(&["m1"], 1));
    w.apply(&sync("2", "m1", 2, &[]));
    w.apply(&planned("2"));
    w.apply(&pinned("2", "uberwald"));
    assert_eq!(w.machine_waits().len(), 1);
    w.apply(&moved("2", "m9"));
    let status = crate::text::text(&w, &BTreeMap::new());
    assert!(
        status.contains(
            "\n  ankh#2  implement, round 1, waiting to start, out of scope  issue 2 [m9]\n"
        ),
        "{status}"
    );
    assert!(
        status.contains(
            "Waiting\n  ankh#2 waiting, out of scope (m9 is not a milestone of watch)\nAgents\n"
        ),
        "{status}"
    );
    let unread = Err("not read here".into());
    let shown = crate::text::issue(&w, &issue("2"), &unread).unwrap_or_default();
    assert!(
        shown.contains("\nStage: implement, round 1, waiting to start, out of scope\n"),
        "{shown}"
    );

    let mut w = arbitrating();
    w.apply(&started("arbiter-1", Role::Arbiter, "1"));
    let effects = w.apply(&ruling(false));
    assert!(
        effects.contains(&Effect::StopAgent {
            agent: AgentId::new("arbiter-1")
        }),
        "its step is done once its ruling is in: {effects:?}"
    );
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    w.apply(&pull_ready());
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 4 });
    w.apply(&moved("1", "m9"));
    assert_eq!(w.apply(&block(4)), vec![], "no arbiter");
    assert_eq!(stage(&w, "1"), Stage::Arbitration { round: 4 });
    assert!(!waited_on(&w, "arbiter-1"), "it ruled on the last dispute");
    w.apply(&ended("arbiter-1"));
    assert_eq!(w.missing(), Missing::default());
    w.apply(&moved("1", "m1"));
    assert_eq!(
        w.missing().start,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Arbiter,
            issue: issue("1"),
            folder: None
        }]
    );
}
