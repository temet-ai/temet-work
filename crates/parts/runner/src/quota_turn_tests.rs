/// An author on `watched` sent `continue` at 17:05 to test its paused account, and first
/// reported working at the time given back, with a status that says no more than the world
/// already holds.
fn testing_account(watched: &Watched) -> (World, Runners, u64) {
    watched
        .says_no_more
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let mut w = world();
    at_stage(&mut w, temet_work_core::model::Stage::Working);
    let mut part = Runners::default().zone(jiff::tz::TimeZone::UTC);
    part.add(Box::new(watched.clone()));
    run(&mut part, &mut w, &["claude"]);
    let terminal = TerminalId("t1".into());
    let mut fake = watched.fake.clone();
    fake.end_in_error(&terminal, LIMIT);
    fake.keep_working(&terminal);
    still(&mut part, &mut w, nov27(16, 50));
    still(&mut part, &mut w, nov27(17, 5));
    assert!(w.quota_recovering(&AgentId::new("author-1")));
    let at = nov27(17, 5) + 2_000;
    assert_eq!(still(&mut part, &mut w, at), vec![], "an unchanged status");
    (w, part, at)
}

#[test]
fn a_recovery_turn_opens_its_account_only_when_its_terminal_is_read_still_working() {
    use std::sync::atomic::Ordering::SeqCst;
    use temet_work_core::quota::RUNS_MS;
    let id = AgentId::new("author-1");
    let terminal = TerminalId("t1".into());
    let ran = vec![Event::QuotaTurnRan { agent: id.clone() }];
    let seen = |status, turns| Ok(Seen { status, turns });

    for (case, answer) in [
        ("working", None),
        (
            "unreachable",
            Some(Err(RunnerError::Unreached("offline".into()))),
        ),
        ("another turn", Some(seen(Status::Working, Some(9)))),
        ("no count", Some(seen(Status::Working, None))),
        ("not working", Some(seen(Status::Between, Some(2)))),
    ] {
        let watched = Watched::default();
        let (mut w, mut part, at) = testing_account(&watched);
        let opens = answer.is_none();
        *watched.answer.lock().expect("answer") = answer;
        let due = at + RUNS_MS;
        let next = part.due(&w, due - 1).next_ms;
        assert!(next.is_some_and(|n| n <= due), "{case}: {next:?}");
        for (after, reads) in [(0, 1), (59_999, 1), (60_000, 2), (179_999, 2), (180_000, 3)] {
            let events = still(&mut part, &mut w, due + after);
            assert_eq!(
                events == ran,
                opens && after == 0,
                "{case} {after}: {events:?}"
            );
            let reads = if opens { 1 } else { reads };
            assert_eq!(watched.statuses.load(SeqCst), reads, "{case} {after}");
            assert_eq!(w.quotas.is_empty(), opens, "{case} {after}");
        }
        if !opens {
            watched.fake.clone().unblock(&terminal);
            still(&mut part, &mut w, due + 180_001);
            assert!(
                w.quotas.is_empty(),
                "{case}: a turn that ends well still opens it"
            );
        }
    }

    for case in [
        "feed lost",
        "feed lost and back",
        "listed again",
        "new turn",
    ] {
        let watched = Watched::default();
        let (mut w, mut part, at) = testing_account(&watched);
        let mut terminals = watched.fake.clone();
        let asked = at + RUNS_MS;
        let mut late = None;
        for work in part.due(&w, asked).work {
            let before = watched.statuses.load(SeqCst);
            let note = work.wait();
            if watched.statuses.load(SeqCst) > before {
                assert!(late.replace(note).is_none(), "{case}: one status read");
                continue;
            }
            let calls = terminals.calls();
            assert!(
                matches!(calls.lock().expect("calls").last(), Some(fake::Call::Exec { program, .. })
                    if program.argv.get(2).is_some_and(|s| s.contains("df -Pk"))),
                "{case}: the only other work reads the disk"
            );
            assert_eq!(part.settled(note, &w, asked), Outcome::done(), "{case}");
        }
        let late = late.unwrap_or_else(|| panic!("{case}: no status read"));
        let back = asked + 5_000;
        match case {
            "feed lost" => watched.stopped_following.store(true, SeqCst),
            "feed lost and back" => {
                watched.stopped_following.store(true, SeqCst);
                still(&mut part, &mut w, asked + 1_000);
                watched.stopped_following.store(false, SeqCst);
            }
            "listed again" => {
                terminals.reconnect();
                *watched.list.lock().expect("list") = Some(terminals.updates());
                still(&mut part, &mut w, asked + 1_000);
            }
            _ => {
                terminals.block(&terminal, "question");
                still(&mut part, &mut w, asked + 1_000);
                terminals.work(&terminal);
                still(&mut part, &mut w, asked + 2_000);
            }
        }
        assert_eq!(part.settled(late, &w, back), Outcome::done(), "{case}");
        watched.stopped_following.store(false, SeqCst);
        still(&mut part, &mut w, back);
        assert!(!w.quotas.is_empty(), "{case}: the account stays paused");
        assert_eq!(watched.statuses.load(SeqCst), 1, "{case}");
        assert_eq!(still(&mut part, &mut w, back + RUNS_MS), ran, "{case}");
        assert_eq!(
            watched.statuses.load(SeqCst),
            2,
            "{case}: a read of its own"
        );
    }

    let watched = Watched::default();
    let (w, part, at) = testing_account(&watched);
    drop(part);
    let mut w = World::from_loaded(w.objects(), w.catalog.clone());
    let mut part = Runners::default();
    part.add(Box::new(watched.clone()));
    watched.fake.clone().reconnect();
    let again = at + RUNS_MS + 1;
    for now in [again, again + RUNS_MS - 1] {
        assert_eq!(
            still(&mut part, &mut w, now),
            vec![],
            "a restart times it again"
        );
    }
    assert_eq!(watched.statuses.load(SeqCst), 0);
    assert_eq!(still(&mut part, &mut w, again + RUNS_MS), ran);
}
