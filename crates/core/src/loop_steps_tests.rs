use super::*;
use crate::follow::{Item, Key, Snapshot};
use crate::launch::Fresh;
use crate::model::{StepKind, StepResult, StepStart};
use crate::{Command, Host, Reply, View};

#[test]
fn loop_steps_share_the_issue_history_with_clients() {
    let issue = watch_12();
    let mut log: Vec<_> = setup().into_iter().map(|e| (0, e)).collect();
    let note = "0193a1b2-7c3d-4e4f-8a5b-000000000012";
    let mut w = world();
    for (at, mut event) in rows() {
        match &mut event {
            Event::AgentStarted {
                agent, session_id, ..
            } if *agent == AgentId::new("carrot") => {
                *session_id = Some("night-watch".into());
            }
            Event::AgentChanged { agent, .. } if *agent == AgentId::new("carrot") => continue,
            Event::Merged { .. } => break,
            _ => {}
        }
        w.apply_at(at, &event);
        log.push((at, event));
        let extra = match at {
            1_000 => w
                .events(
                    Some(&AgentId::new("vimes")),
                    &Command::Note {
                        issue: issue.clone(),
                        id: note.into(),
                        kind: "result".into(),
                        text: "The rota covers the night watch".into(),
                        replaces: None,
                        step: None,
                    },
                )
                .expect("a result"),
            4_000 => vec![ended("carrot")],
            5_100 => vec![
                start("carrot-2", Role::Author, "morpork", "sonnet"),
                Event::SessionResumed {
                    agent: AgentId::new("carrot-2"),
                    from: AgentId::new("carrot"),
                    session_id: "night-watch".into(),
                },
            ],
            6_000 => vec![ended("carrot-2")],
            _ => Vec::new(),
        };
        for e in extra {
            w.apply_at(at + 1, &e);
            log.push((at + 1, e));
        }
    }

    let steps = w.steps_of(Some(&issue), None, false);
    let fresh = StepStart::Fresh(Fresh::FirstOfRole);
    let resumed = StepStart::Resumed {
        from: AgentId::new("carrot"),
        session: "night-watch".into(),
    };
    let seen: Vec<_> = steps
        .iter()
        .map(|s| {
            let l = s.by_loop.as_ref().expect("a loop step");
            assert_eq!(s.until_ms, None);
            (
                s.step,
                s.stage.as_str(),
                l.agent.as_ref().map(|a| a.0.as_str()),
                l.round,
                l.verdict,
                &l.start,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (1, "plan", Some("vimes"), 0, None, &fresh),
            (2, "implement", Some("carrot"), 0, None, &fresh),
            (
                3,
                "review",
                Some("angua"),
                1,
                Some(RunVerdict::Revise),
                &fresh
            ),
            (4, "implement", Some("carrot-2"), 1, None, &resumed),
            (
                5,
                "review",
                Some("angua-2"),
                2,
                Some(RunVerdict::Approve),
                &fresh
            ),
            (6, "merge", None, 0, None, &StepStart::Merge),
        ]
    );
    assert_eq!(w.notes[note].step, Some(1));
    assert_eq!(steps[0].result, Some(StepResult::Note(note.into())));
    assert_eq!(steps[3].session.as_deref(), Some("night-watch"));
    assert!(w.sessions_to_read().next().is_none());
    assert!(w.lapsed_steps(u64::MAX).is_empty());

    let client = |expect| Command::StartStep {
        issue: issue.clone(),
        stage: "review".into(),
        seat: None,
        kind: StepKind::Session,
        machine: MachineId::new("ankh"),
        body: Default::default(),
        again: true,
        expect: Some(expect),
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        agent: None,
        base: None,
    };
    assert!(
        w.start_step(None, &client(3))
            .unwrap_err()
            .contains("is 5, not 3")
    );
    let step = w.start_step(None, &client(5)).expect("the next step");
    assert_eq!(step.step, 7);
    for command in [
        Command::ChangeStep {
            issue: issue.clone(),
            step: 3,
            set: Default::default(),
            expect: None,
        },
        Command::EndStep {
            issue: issue.clone(),
            step: 3,
            result: StepResult::Done(()),
            expect: None,
        },
    ] {
        assert!(
            w.check(None, &command)
                .unwrap_err()
                .contains("belongs to the loop")
        );
    }
    let mut first = step.clone();
    first.step = 1;
    let logged = Event::StepStarted {
        step: first.clone(),
    };
    let mut old = world();
    old.apply_at(7_200, &logged);
    let mut fold = Fold::default();
    for (at, event) in &log {
        fold.apply(*at, event);
    }
    let recovered = old.folded_steps(issue.clone(), fold);
    old.apply_at(7_300, &recovered);
    let mut from_log = w.clone();
    from_log.apply_at(7_200, &logged);
    assert_eq!(
        from_log.steps, w.steps,
        "a live start cannot replace a loop step"
    );
    from_log.replay_event_at(7_200, &logged);
    assert_eq!(from_log.steps[&(issue.clone(), 1)], first);
    for mut expected in steps {
        expected.step += 1;
        assert_eq!(from_log.steps[&(issue.clone(), expected.step)], expected);
    }
    from_log.replay_event_at(7_300, &recovered);
    assert_eq!(old.steps, from_log.steps);
    assert_eq!(old.steps[&(issue.clone(), 1)], first);
    assert_eq!(old.steps[&(issue.clone(), 2)].stage, "plan");
    assert_eq!(old.steps[&(issue.clone(), 7)].stage, "merge");

    let event = Event::StepStarted { step };
    w.apply_at(7_200, &event);
    log.push((7_200, event));
    let replay = World::default()
        .replay_at(log.iter().map(|(at, e)| (*at, e)))
        .0;
    let loaded = World::from_loaded(w.objects(), Default::default());
    for other in [replay, loaded] {
        assert_eq!(
            w.steps_of(Some(&issue), None, false),
            other.steps_of(Some(&issue), None, false)
        );
    }

    let mut host = Host::new(w, Vec::new());
    for n in 8..=30 {
        host.handle(
            7_300,
            start(&format!("angua-{n}"), Role::Reviewer, "ankh", "opus"),
        )
        .expect("started");
    }
    let view = View::new(host.world(), host.problems());
    let snapshot = Snapshot::of(&view, 1);
    let Item::Detail(detail) = &snapshot.items[&Key::Detail(issue.to_string())] else {
        panic!("no issue detail")
    };
    let all = host.world().steps_of(Some(&issue), None, false);
    assert_eq!(detail.steps, all[10..]);
    let read = Command::Steps {
        issue: Some(issue.clone()),
        project: None,
        before: Some(27),
        open: false,
    };
    let reply = host.step_command(7_400, None, &read).unwrap().unwrap();
    assert_eq!(
        reply,
        Reply::Steps {
            steps: host.world().steps_of(Some(&issue), None, false)[6..26].to_vec()
        }
    );
    host.handle(
        8_000,
        Event::Merged {
            snapshot: None,
            issue: issue.clone(),
            repo: None,
            commit: None,
        },
    )
    .expect("merged");
    assert_eq!(host.world().steps[&(issue, 6)].ended_ms, Some(8_000));
    assert!(host.world().outcomes_to_send().next().is_none());
}
