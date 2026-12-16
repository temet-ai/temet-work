use super::*;
use crate::placement::Why;

fn filed(key: &str) -> Event {
    Event::IssueFiled {
        group: GroupId::new("watch"),
        agent: AgentId::new("refiner-1"),
        issue: issue(key),
        title: format!("Piece {key}"),
        milestone: Some(MilestoneId::new("m1")),
        unlabelled: Vec::new(),
        unlinked: Vec::new(),
        part_of: Some(issue("1")),
    }
}

fn closed(key: &str) -> Event {
    let mut event = sync(key, "m1", 2, &[]);
    if let Event::IssueSynced { closed, .. } = &mut event {
        *closed = true;
    }
    event
}

#[test]
fn a_split_waits_for_its_pieces_and_closes_once_after_the_plan_and_last_piece() {
    for (merge, early) in [(false, false), (true, false), (false, true)] {
        let (mut w, _) = World::replay(&[
            group(&["m1"], 3),
            folder("f1"),
            sync("1", "m1", 1, &[]),
            filed("2"),
            sync("2", "m1", 2, &[]),
            filed("3"),
            sync("3", "m1", 3, &[]),
        ]);
        assert_eq!(w.issues[&issue("1")].pieces, [issue("2"), issue("3")]);
        let mut effects = Vec::new();
        if !early {
            effects.extend(w.apply(&planned("1")));
            let waits = w.start_waits(&w.groups[&GroupId::new("watch")], &w.issues[&issue("1")]);
            for key in ["2", "3"] {
                assert!(
                    waits
                        .iter()
                        .any(|wait| matches!(&wait.why, Why::On { on, .. } if *on == issue(key))),
                    "{waits:?}"
                );
            }
        }
        for key in ["2", "3"] {
            let event = if merge {
                w.issues.get_mut(&issue(key)).unwrap().stage = Stage::Merging;
                Event::Merged {
                    snapshot: None,
                    commit: None,
                    issue: issue(key),
                    repo: None,
                }
            } else {
                closed(key)
            };
            effects.extend(w.apply(&event));
            effects.extend(w.apply(&event));
            if key == "2" || early {
                assert_ne!(w.issues[&issue("1")].stage, Stage::Done);
            }
        }
        if early {
            effects.extend(w.apply(&planned("1")));
        }
        effects.extend(w.apply(&planned("1")));
        effects.extend(w.apply(&sync("1", "m1", 1, &[])));
        assert_eq!(w.issues[&issue("1")].pieces, [issue("2"), issue("3")]);
        assert_eq!(w.issues[&issue("1")].stage, Stage::Done);
        assert!(w.issues[&issue("1")].closed_by_loop);
        assert!(w.issues[&issue("1")].folder.is_none());
        assert_eq!(
            effects
                .iter()
                .filter(|e| **e == Effect::Close { issue: issue("1") })
                .count(),
            1
        );
        assert!(!effects.iter().chain(w.missing().start.iter()).any(|e| matches!(e,
            Effect::StartAgent { issue: id, role: Role::Author, .. } | Effect::Prepare { issue: id, .. }
                if *id == issue("1")
        )));
    }

    let (mut w, _) = World::replay(&[
        group(&["m1"], 2),
        sync("1", "m1", 1, &[]),
        filed("2"),
        sync("2", "m1", 2, &[]),
        planned("1"),
        closed("1"),
        sync("1", "m1", 1, &[]),
    ]);
    assert!(w.issues[&issue("1")].pieces.is_empty());
    w.apply(&planned("1"));
    assert_eq!(stage(&w, "1"), Stage::Ready);
    assert!(
        !w.apply(&closed("2"))
            .contains(&Effect::Close { issue: issue("1") })
    );
    assert_eq!(stage(&w, "1"), Stage::Ready);
    assert_eq!(w.apply(&folder("f1")), [author("1", "f1")]);
}
