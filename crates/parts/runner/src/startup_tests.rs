#[test]
fn first_prompt_delivery_is_bounded() {
    use crate::fake::{Call, Keyed};
    use std::fs;
    use temet_work_core::launch::InitialInput;
    let files = || prompt::CALLS.with_borrow_mut(std::mem::take);
    let dir = std::env::temp_dir().join(format!("watch-start-{}", std::process::id()));
    let terminal = TerminalId("t1".into());
    let id = AgentId::new("author-1");
    for case in [
        "ready", "quota", "timeout", "refused", "stuck", "slow", "unseen", "cancel", "late", "gone", "missing", "restart",
        "failed", "fallback", "resumed", "message",
    ] {
        let mut w = world();
        let mut watched = Watched::default();
        let mut fake = watched.fake.clone();
        let mut run = if case == "message" {
            message_run(&mut w)
        } else {
            author_run(&w)
        };
        let Effect::Run { launch, resume, .. } = &mut run else {
            unreachable!()
        };
        launch.initial = Some(InitialInput {
            check: fake::CHECK,
            definition: None,
        });
        w.folders.clear();
        launch.brief.task = "Mend the clock\n".into();
        if matches!(case, "fallback" | "resumed") {
            *resume = Some(Box::new(resume_lost()));
        }
        if matches!(case, "fallback" | "message") {
            watched.fake = fake
                .clone()
                .exec_fails(RunnerError::Other("missing".into()));
        }
        if case == "failed" {
            fake.fail_next_start(RunnerError::Unreached("no terminal".into()));
        }
        let mut part = Runners::default()
            .prompt_dir(dir.clone())
            .pauses(deliver::Pauses::none());
        part.add(Box::new(watched.clone()));
        files();
        still(&mut part, &mut w, 0);
        assert_eq!(watched.count(), 0, "{case}: idle");
        assert!(files().is_empty());
        let Outcome::Later { events, work } = part.carry_out(&run, &w, 1) else {
            panic!("{case}")
        };
        apply(&mut w, &events);
        let note = work.wait();
        let stop = Effect::StopAgent { agent: id.clone() };
        if case == "late" {
            assert_eq!(part.carry_out(&stop, &w, 2), Outcome::done());
        }
        if case == "ready" {
            fake.reconnect();
            still(&mut part, &mut w, 2);
            assert_eq!(watched.count(), 1);
            assert!(w.launch_pending(&id));
        }
        let events = match part.settled(note, &w, 3) {
            Outcome::Done { events, .. } => events,
            Outcome::Later { mut events, work } => {
                events.extend(settle_all(&mut part, &w, 3, work));
                events
            }
            other => panic!("{case}: {other:?}"),
        };
        apply(&mut w, &events);
        assert_eq!(
            fake.starts().lock().unwrap().len(),
            usize::from(case != "message"),
            "{case}"
        );
        match case {
            "message" | "resumed" => {
                assert!(files().is_empty(), "{case}");
                assert!(part.first.is_empty());
                continue;
            }
            "failed" | "late" => {
                assert_eq!(files(), ["write", "discard"], "{case}");
                assert!(!w.launch_pending(&id));
                continue;
            }
            _ => {}
        }
        assert_eq!(files(), ["write"], "{case}");
        let path = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
        let before = watched.count();
        if case == "quota" {
            fake.show_input(&terminal, Some(""));
            fake.keep_working(&terminal);
            let mut due = part.due(&w, 4);
            assert_eq!(due.work.len(), 1);
            let delivery_note = due.work.pop().unwrap().wait();
            fake.end_in_error(&terminal, "Usage limit reached");
            let pending = part.due(&w, 5);
            assert!(pending.events.iter().any(|event| matches!(
                event,
                Event::AgentChanged { agent, state: AgentState::Working { .. }, .. }
                    if agent == &id
            )));
            apply(&mut w, &pending.events);
            assert_eq!(w.agents[&id].state, AgentState::Working { doing: "reading: Mend the clock\n".into() });
            let mut events = match part.settled(delivery_note, &w, 6) {
                Outcome::Done { events, .. } => events,
                Outcome::Later { events, work } => {
                    let mut events = events;
                    events.extend(settle_all(&mut part, &w, 6, work));
                    events
                }
                other => panic!("quota delivery: {other:?}"),
            };
            events.extend(settle_all(&mut part, &w, 6, pending.work.into_iter().next().unwrap()));
            apply(&mut w, &events);
            assert!(matches!(w.agents[&id].state, AgentState::Errored { limit: true, ref line, .. } if line == "Usage limit reached"));
            assert!(!w.launch_pending(&id));
            assert_eq!(fake.typed().lock().unwrap().iter().filter(|key| matches!(key, Keyed::Send(..))).count(), 1);
            assert_eq!(watched.count(), before + 3);
        } else if case == "ready" {
            still(&mut part, &mut w, 4);
            assert_eq!(watched.count(), before + 1);
            fake.reconnect();
            fake.reconnect();
            still(&mut part, &mut w, 1003);
            assert_eq!(watched.count(), before + 1);
            fake.show_input(&terminal, Some("dialog: trust"));
            still(&mut part, &mut w, 1004);
            fake.show_input(&terminal, Some("draft"));
            still(&mut part, &mut w, 2004);
            fake.block(&terminal, "trust");
            still(&mut part, &mut w, 3004);
            fake.work(&terminal);
            still(&mut part, &mut w, 4004);
            assert_eq!(watched.count(), before + 3);
            assert!(fake.typed().lock().unwrap().is_empty());
            assert!(files().is_empty());
            fake.no_status(&terminal);
            fake.show_input(&terminal, Some(""));
            let mut due = part.due(&w, 5004);
            assert_eq!(due.work.len(), 1);
            assert!(part.due(&w, 6005).work.is_empty());
            let events = settle_all(&mut part, &w, 6005, due.work.pop().unwrap());
            apply(&mut w, &events);
            assert_eq!(watched.count(), before + 5);
            assert_eq!(files(), ["unlink", "read"]);
            assert!(!w.launch_pending(&id));
            fake.reconnect();
            still(&mut part, &mut w, 7000);
            assert_eq!(watched.count(), before + 5);
        } else if case == "restart" {
            let stale = dir.join(format!("{}.prompt", "a".repeat(64)));
            fs::write(&stale, "abandoned").unwrap();
            let mut restarted = Runners::default().prompt_dir(dir.clone());
            assert_eq!(files(), ["scan", "reclaim"]);
            assert!(path.exists() && !stale.exists());
            restarted.add(Box::new(watched.clone()));
            drop(part);
            fake.reconnect();
            still(&mut restarted, &mut w, 5);
            assert_eq!(watched.count(), before + 1);
            assert!(!w.launch_pending(&id));
        } else if case == "timeout" {
            fake.block(&terminal, "trust");
            still(&mut part, &mut w, 60_002);
            assert_eq!(watched.count(), before);
            still(&mut part, &mut w, 60_003);
            assert_eq!(watched.count(), before + 1);
            assert!(part.problem().unwrap().contains("60 seconds"));
        } else if case == "cancel" {
            let due = part.due(&w, 4);
            let Outcome::Done { events, .. } = carry(&mut part, &stop, &w) else {
                panic!("stop")
            };
            apply(&mut w, &events);
            for work in due.work {
                assert!(settle_all(&mut part, &w, 5, work).is_empty());
            }
            assert_eq!(watched.count(), before + 1);
        } else {
            fake.show_input(&terminal, Some(""));
            match case {
                "gone" => fake.end_program(&terminal),
                "refused" => fake.fail_sends(RunnerError::Busy),
                "missing" => fs::remove_file(&path).unwrap(),
                "stuck" | "slow" => {
                    fake.answer_sends(Delivery::NotStarted);
                    fake.leave_sent_text(None);
                    if case == "slow" {
                        watched.started_up_at.store(before + 12, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                "unseen" => fake.answer_sends(Delivery::NotStarted),
                "fallback" => assert!(
                    events
                        .iter()
                        .any(|e| matches!(e, Event::SessionNotResumed { .. }))
                ),
                _ => unreachable!(),
            }
            still(&mut part, &mut w, 4);
            let calls = match case {
                "gone" => 1,
                "missing" | "fallback" => 2,
                "refused" => 3,
                "stuck" => 8 + deliver::STARTUP_LOOKS,
                "slow" => 12,
                "unseen" => 4 + deliver::STARTUP_LOOKS,
                _ => unreachable!(),
            };
            assert_eq!(watched.count(), before + calls, "{case}");
        }
        let success = matches!(case, "ready" | "quota" | "fallback" | "slow");
        assert_eq!(
            fake.calls()
                .lock()
                .unwrap()
                .iter()
                .filter(|c| matches!(c, Call::Stop(_)))
                .count(),
            usize::from(!success),
            "{case}"
        );
        let typed = fake.typed();
        let typed = typed.lock().unwrap();
        assert_eq!(
            typed
                .iter()
                .filter(|k| matches!(k, Keyed::Send(..)))
                .count(),
            usize::from(success || matches!(case, "stuck" | "unseen")),
            "{case}"
        );
        assert_eq!(
            typed
                .iter()
                .filter(|k| matches!(k, Keyed::Enter(_)))
                .count(),
            if matches!(case, "stuck" | "slow") { 2 } else { 0 },
            "{case}"
        );
        assert!(!path.exists(), "{case}");
        assert!(!w.launch_pending(&id), "{case}");
    }
    fs::remove_dir(dir).unwrap();
}
