//! The event log on disk, in cargo's own folder for test files.

use std::io::Write;
use std::path::PathBuf;

use jsonl::store::{Entry, Log, LogError as StoreError};

/// The world `entries` replay to, checked to be the world a daemon starts from
/// the objects the store keeps of it: every log these tests read, rules,
/// decisions and older shapes among them, goes through a start.
fn replay(entries: &[Entry]) -> World {
    let world = jsonl::store::replay(entries);
    let started = World::from_loaded(world.objects(), Default::default());
    assert_eq!(started, world, "a start from the kept objects");
    world
}
use store::core::ids::{FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use store::core::model::Plan;
use store::core::{Event, World};

/// A fresh log path for one test, under the target folder cargo gives tests.
fn path(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("store-tests");
    std::fs::create_dir_all(&dir).expect("test folder");
    let p = dir.join(format!("{name}.jsonl"));
    let _ = std::fs::remove_file(&p);
    p
}

/// The world `events` make when each is applied at `at_ms`, as the daemon
/// applies them as they come.
fn applied(at_ms: u64, events: &[Event]) -> World {
    World::default()
        .replay_at(events.iter().map(|e| (at_ms, e)))
        .0
}

fn events() -> Vec<Event> {
    vec![
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("m1")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("morpork"),
            path: "/srv/ankh/f1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            issue: IssueId::new("ankh", "1"),
            title: "Mend the clock".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: vec![],
            order: 1,
            closed: false,
        },
        Event::PlanWritten {
            issue: IssueId::new("ankh", "1"),
            plan: Plan::default(),
        },
    ]
}

#[test]
fn appends_and_reads_back_in_order_with_numbers_from_one() {
    let p = path("round-trip");
    let (mut log, existing) = Log::open(&p).expect("open");
    assert!(existing.is_empty());
    for (i, e) in events().iter().enumerate() {
        let entry = log.append(1_000 + i as u64, e).expect("append");
        assert_eq!(entry.seq, i as u64 + 1);
    }
    drop(log);
    let (_, entries) = Log::open(&p).expect("reopen");
    assert_eq!(
        entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert_eq!(
        entries.iter().map(|e| e.event.clone()).collect::<Vec<_>>(),
        events()
    );
}

#[test]
fn replaying_the_log_gives_the_same_state_and_change_times_as_applying_the_events() {
    let p = path("replay");
    let (mut log, _) = Log::open(&p).expect("open");
    let mut live = World::default();
    // A minute apart, as the daemon stamps them when it applies them.
    for (n, e) in (0..).zip(events()) {
        let at_ms = 1_795_000_000_000 + n * 60_000;
        log.append(at_ms, &e).expect("append");
        live.apply_at(at_ms, &e);
    }
    drop(log);
    let (_, entries) = Log::open(&p).expect("reopen");
    let replayed = replay(&entries);
    assert_eq!(replayed, live);
    // The plan, the fourth event, was the last change to ankh#1.
    let issue = IssueId::new("ankh", "1");
    assert_eq!(replayed.updated.at(&issue), Some(1_795_000_180_000));
    assert_eq!(replayed.updated.at(&issue), live.updated.at(&issue));
}

#[test]
fn replaying_the_log_gives_the_same_rules_section_after_a_restart() {
    use store::core::ids::{AgentId, DecisionId, GroupId, RuleId};
    use store::core::model::{Decision, DecisionKind, Measure, Rule, RuleState, Tally};
    let rule = |id, state| Rule {
        id: RuleId(id),
        text: "Which connection? Prefer: second. Why: legacy breaks channels".into(),
        decision: DecisionId(id),
        issue: IssueId::new("ankh", "1"),
        decided_by: AgentId::new("refiner-1"),
        overturned_by: "person".into(),
        state,
        trial: None,
    };
    let mut all = events();
    all.extend([
        Event::DecisionMade {
            decision: Decision {
                id: DecisionId(1),
                issue: IssueId::new("ankh", "1"),
                by: AgentId::new("refiner-1"),
                kind: DecisionKind::Choice,
                question: "Which connection?".into(),
                options: vec!["second".into(), "legacy".into()],
                chosen: 1,
                reason: "easiest to undo".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: Some(store::core::model::Outcome::Kept),
                ran_as: Some("vetinari".into()),
                cost: None,
                point: None,
            },
        },
        Event::DecisionOverturned {
            decision: DecisionId(1),
            to: 0,
            reason: "legacy breaks channels".into(),
            by: "person".into(),
        },
        Event::RuleProposed {
            rule: rule(1, RuleState::Proposed),
        },
        Event::RuleAnswered {
            rule: RuleId(1),
            keep: true,
        },
        // A second rule, tried and reverted: its trial and its numbers come
        // back from the log.
        Event::RuleProposed {
            rule: rule(2, RuleState::Proposed),
        },
        Event::RuleTrialStarted {
            rule: RuleId(2),
            group: GroupId::new("night-watch"),
            size: 1,
            measure: Measure::OverturnsAndRounds,
            before: vec![IssueId::new("ankh", "1")],
        },
        Event::RuleTrialEnded {
            rule: RuleId(2),
            issues: vec![IssueId::new("ankh", "2")],
            before: Tally {
                issues: 1,
                overturned: 1,
                rounds: 1,
            },
            during: Tally {
                issues: 1,
                overturned: 1,
                rounds: 3,
            },
            kept: false,
        },
    ]);
    let p = path("rules");
    let (mut log, _) = Log::open(&p).expect("open");
    for e in &all {
        log.append(0, e).expect("append");
    }
    drop(log);
    let (_, entries) = Log::open(&p).expect("reopen");
    let replayed = replay(&entries);
    assert_eq!(replayed.rules[&RuleId(1)].state, RuleState::Kept);
    assert_eq!(replayed.rules[&RuleId(2)].state, RuleState::Reverted);
    assert!(
        store::core::text::text(&replayed, &Default::default()).contains(
            "; trial over 1 issues: 1 overturned and 3 review rounds, against 1 and 1 in the 1 before"
        )
    );
    let none = Default::default();
    let live = store::core::text::text(&World::replay(&all).0, &none);
    let after = store::core::text::text(&replayed, &none);
    assert_eq!(live, after);
    assert!(
        after.contains("1 kept: Which connection? Prefer: second."),
        "{after}"
    );
}

#[test]
fn numbering_carries_on_after_reopening() {
    let p = path("carry-on");
    let (mut log, _) = Log::open(&p).expect("open");
    log.append(0, &events()[0]).expect("append");
    drop(log);
    let (mut log, _) = Log::open(&p).expect("reopen");
    assert_eq!(log.append(0, &events()[1]).expect("append").seq, 2);
}

#[test]
fn a_half_written_last_line_is_left_out() {
    let p = path("crash");
    let (mut log, _) = Log::open(&p).expect("open");
    log.append(0, &events()[0]).expect("append");
    drop(log);
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&p)
        .expect("file");
    write!(f, "{{\"seq\":2,\"at_ms\":0,\"event\":{{\"Folder").expect("write");
    drop(f);
    let (mut log, entries) = Log::open(&p).expect("reopen after a crash");
    assert_eq!(entries.len(), 1);
    // The next entry is numbered after the last complete one.
    assert_eq!(log.append(0, &events()[1]).expect("append").seq, 2);
    drop(log);
    let (_, entries) = Log::open(&p).expect("reopen after appending past the crash");
    assert_eq!(entries.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2]);
}

#[test]
fn a_damaged_line_in_the_middle_is_an_error() {
    let p = path("damaged");
    std::fs::write(&p, "not json\n{\"seq\":1}\n").expect("write");
    assert!(matches!(
        Log::read(&p),
        Err(StoreError::Damaged { line: 1, .. })
    ));
}

#[test]
fn a_second_writer_is_refused_while_the_first_has_the_log() {
    let p = path("one-writer");
    let (first, _) = Log::open(&p).expect("open");
    assert!(matches!(Log::open(&p), Err(StoreError::Busy(_))));
    drop(first);
    assert!(Log::open(&p).is_ok(), "free again once the first closes it");
}

#[test]
fn an_old_pull_request_event_replays_as_the_first_repositorys_pull_request() {
    let p = path("old-pull");
    let lines = [
        r#"{"seq":1,"at_ms":0,"event":{"ProjectAdded":{"project":"ankh","tracker":"fake","name":"city/ankh"}}}"#,
        r#"{"seq":2,"at_ms":0,"event":{"IssueSynced":{"issue":{"project":"ankh","key":"1"},"title":"t","milestone":null,"depends_on":[],"order":1,"closed":false}}}"#,
        r#"{"seq":3,"at_ms":0,"event":{"PullRequestReady":{"issue":{"project":"ankh","key":"1"},"pull":"57"}}}"#,
        r#"{"seq":4,"at_ms":0,"event":{"Merged":{"issue":{"project":"ankh","key":"1"}}}}"#,
    ];
    std::fs::write(&p, lines.join("\n") + "\n").expect("write");
    let entries = Log::read(&p).expect("old entries read");
    let world = replay(&entries[..3]);
    let issue = &world.issues[&IssueId::new("ankh", "1")];
    assert_eq!(
        issue.pulls.get(&ProjectId::new("ankh")).map(String::as_str),
        Some("57")
    );
    assert_eq!(replay(&entries).issues.len(), 1, "an old Merged reads too");
}

#[test]
fn pull_requests_by_repository_survive_the_log() {
    let p = path("pulls-by-repo");
    let (mut log, _) = Log::open(&p).expect("open");
    let event = Event::PullRequestReady {
        issue: IssueId::new("guild", "GLD-1"),
        pull: None,
        pulls: [(ProjectId::new("ui"), "12".to_string())].into(),
        replies: Vec::new(),
        tests: None,
    };
    log.append(0, &event).expect("append");
    drop(log);
    let entries = Log::read(&p).expect("read");
    assert_eq!(entries[0].event, event);
}

#[test]
fn an_agent_started_before_secrets_reads_with_no_digest_runtime_or_model_and_each_survives_the_log()
{
    use store::core::ids::AgentId;
    use store::core::sender::Digest;
    let p = path("agent-digest");
    // As a daemon wrote it before agents had secrets, runtimes or models on record.
    let old = r#"{"seq":1,"at_ms":0,"event":{"AgentStarted":{"agent":"author-1","group":"watch","role":"Author","issue":{"project":"ankh","key":"1"},"machine":"local","folder":"ankh-1"}}}"#;
    std::fs::write(&p, format!("{old}\n")).expect("write");
    let (mut log, entries) = Log::open(&p).expect("an old log opens");
    let author = &replay(&entries).agents[&AgentId::new("author-1")];
    assert_eq!(
        (&author.secret_digest, &author.runtime, &author.model),
        (&None, &None, &None)
    );
    let digest = Digest("ab".repeat(32));
    let event = Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("reviewer-1"),
        group: GroupId::new("watch"),
        role: store::core::model::Role::Reviewer,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new("local"),
        folder: None,
        secret_digest: Some(digest.clone()),
        runtime: Some("hex".into()),
        model: Some("anthill".into()),
        session_id: None,
    };
    log.append(1, &event).expect("append");
    drop(log);
    let entries = Log::read(&p).expect("read");
    assert_eq!(entries[1].event, event);
    let reviewer = &replay(&entries).agents[&AgentId::new("reviewer-1")];
    assert_eq!(reviewer.secret_digest, Some(digest));
    assert_eq!(
        (reviewer.runtime.as_deref(), reviewer.model.as_deref()),
        (Some("hex"), Some("anthill"))
    );
}

#[test]
fn replaying_the_log_keeps_whether_an_ended_agent_had_lost_its_program() {
    use store::core::ids::AgentId;
    use store::core::model::{AgentState, Role, Stage};
    let p = path("agent-lost");
    let author = AgentId::new("author-1");
    let mut events = events();
    events.push(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: author.clone(),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new("morpork"),
        folder: Some(FolderId::new("f1")),
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let working = applied(0, &events);
    assert_eq!(
        working.issues[&IssueId::new("ankh", "1")].stage,
        Stage::Working
    );
    assert!(working.waiting_on(&working.agents[&author]));

    for lost in [true, false] {
        let end = Event::AgentChanged {
            agent: author.clone(),
            state: AgentState::Ended,
            lost,
        };
        let _ = std::fs::remove_file(&p);
        let (mut log, _) = Log::open(&p).expect("open");
        for e in events.iter().chain([&end]) {
            log.append(0, e).expect("append");
        }
        drop(log);
        // An end by the program itself is written as it was before the flag, so
        // a line from an older log reads as one.
        let text = std::fs::read_to_string(&p).expect("the log");
        let line = text.lines().last().expect("a line");
        assert_eq!(line.contains("\"lost\""), lost, "{line}");
        let entries = Log::read(&p).expect("read");
        assert_eq!(entries.last().expect("the end").event, end);
        let agent = &replay(&entries).agents[&author];
        assert_eq!(agent.state, AgentState::Ended);
        assert_eq!(agent.ended_waited_on, !lost, "lost {lost}");
        assert_eq!(agent.lost_waited_on, lost, "lost {lost}");
    }
}

#[test]
fn replaying_the_log_keeps_a_resumed_session_and_when_it_was_lost() {
    use store::core::ids::AgentId;
    use store::core::model::{AgentState, Role};
    const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
    const HOUR: u64 = 60 * 60 * 1000;
    let p = path("agent-resumed");
    let author = |n: u32, session: &str| Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(format!("author-{n}")),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new("morpork"),
        folder: Some(FolderId::new("f1")),
        secret_digest: None,
        runtime: Some("hex".into()),
        model: None,
        session_id: Some(session.into()),
    };
    let lost = |n: u32| Event::AgentChanged {
        agent: AgentId::new(format!("author-{n}")),
        state: AgentState::Ended,
        lost: true,
    };
    let mut timed: Vec<(u64, Event)> = events().into_iter().map(|e| (0, e)).collect();
    timed.extend([
        (0, author(1, SESSION)),
        (HOUR, lost(1)),
        (HOUR, author(2, "0f0e0d0c-0b0a-4908-8706-050403020100")),
        (
            HOUR,
            Event::SessionResumed {
                agent: AgentId::new("author-2"),
                from: AgentId::new("author-1"),
                session_id: SESSION.into(),
            },
        ),
        // Lost again two minutes into its resume.
        (HOUR + 2 * 60 * 1000, lost(2)),
        (
            HOUR + 2 * 60 * 1000,
            Event::SessionNotResumed {
                agent: AgentId::new("author-3"),
                from: AgentId::new("author-2"),
                why: "hex resumes no session".into(),
            },
        ),
    ]);
    let (mut log, _) = Log::open(&p).expect("open");
    for (at, e) in &timed {
        log.append(*at, e).expect("append");
    }
    drop(log);
    let entries = Log::read(&p).expect("read");
    let replayed = replay(&entries);
    let applied = World::default()
        .replay_at(timed.iter().map(|(at, e)| (*at, e)))
        .0;
    assert_eq!(replayed.agents, applied.agents);
    let resumed = &replayed.agents[&AgentId::new("author-2")];
    assert_eq!(resumed.resumed_from, Some(AgentId::new("author-1")));
    assert_eq!(resumed.session_id.as_deref(), Some(SESSION));
    let next = |w: &World| {
        w.launch(
            &GroupId::new("watch"),
            Role::Author,
            &IssueId::new("ankh", "1"),
            Some(&FolderId::new("f1")),
        )
        .expect("a launch")
        .resume
    };
    let first_loss = replay(&entries[..entries.len() - 4]);
    assert_eq!(
        next(&first_loss).map(|r| r.session_id).as_deref(),
        Some(SESSION),
        "author-1's loss is resumed"
    );
    assert_eq!(
        next(&replayed),
        None,
        "lost within five minutes of its resume, after a restart too"
    );
}

#[test]
fn replaying_the_log_keeps_an_agent_whose_terminal_never_started_ended_and_counted_nowhere() {
    use store::core::ids::AgentId;
    use store::core::model::{AgentState, Role};
    let p = path("agent-not-started");
    let author = AgentId::new("author-1");
    let mut events = events();
    events.push(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: author.clone(),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new("morpork"),
        folder: Some(FolderId::new("f1")),
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    events.push(Event::AgentNotStarted {
        agent: author.clone(),
        why: "cannot reach herdr-core at /run/user/1000/herdr-core/default.sock".into(),
    });
    let (mut log, _) = Log::open(&p).expect("open");
    for e in &events {
        log.append(0, e).expect("append");
    }
    drop(log);
    let entries = Log::read(&p).expect("read");
    assert_eq!(
        entries.last().map(|e| &e.event),
        events.last(),
        "it reads back as it was written"
    );
    let replayed = replay(&entries);
    assert_eq!(replayed, applied(0, &events));
    let agent = &replayed.agents[&author];
    assert_eq!(agent.state, AgentState::Ended);
    assert!(!agent.ended_waited_on && !agent.lost_waited_on);
}

#[test]
fn replaying_the_log_keeps_an_agents_limit_and_the_reset_it_was_continued_after() {
    use store::core::ids::AgentId;
    use store::core::model::{AgentState, Role};
    let p = path("agent-limit");
    let author = AgentId::new("author-1");
    let limited = Event::AgentChanged {
        agent: author.clone(),
        state: AgentState::Errored {
            line: "You've hit your 5-hour limit · resets 5:40pm".into(),
            resets_ms: Some(1_796_060_400_000),
        },
        lost: false,
    };
    let mut events = events();
    events.extend([
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: author.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new("morpork"),
            folder: Some(FolderId::new("f1")),
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        },
        limited.clone(),
    ]);
    let (mut log, _) = Log::open(&p).expect("open");
    for e in &events {
        log.append(0, e).expect("append");
    }
    drop(log);
    // A daemon restarted while the agent waits on its limit still knows when it resets.
    let (mut log, entries) = Log::open(&p).expect("reopen");
    let world = replay(&entries);
    assert_eq!(world, applied(0, &events));
    assert_eq!(world.agents[&author].limit_reset(), Some(1_796_060_400_000));

    // Continued, then the same limit again: it is not waited on a second time.
    let more = [
        Event::Continued {
            agent: author.clone(),
            resets_ms: 1_796_060_400_000,
        },
        limited,
    ];
    for e in &more {
        log.append(0, e).expect("append");
    }
    events.extend(more);
    drop(log);
    let world = replay(&Log::read(&p).expect("read"));
    assert_eq!(world, applied(0, &events));
    assert_eq!(world.agents[&author].continued, Some(1_796_060_400_000));
    assert_eq!(world.agents[&author].limit_reset(), None);
}

#[test]
fn replaying_an_investigation_gives_the_same_state_as_applying_its_events() {
    use store::core::ids::AgentId;
    let watch = GroupId::new("watch");
    let me = AgentId::new("investigator-1");
    let mut all = events();
    all.extend([
        Event::InvestigationStarted {
            group: watch.clone(),
            agent: me.clone(),
            at_ms: 1_795_784_700_000,
        },
        Event::IssueSynced {
            issue: IssueId::new("ankh", "2"),
            title: "Wind the clock".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: vec![IssueId::new("ankh", "1")],
            order: 2,
            closed: false,
        },
        Event::IssueFiled {
            group: watch.clone(),
            agent: me,
            issue: IssueId::new("ankh", "2"),
            title: "Wind the clock".into(),
            milestone: Some(MilestoneId::new("m1")),
            unlinked: Vec::new(),
        },
        Event::InvestigationEnded {
            group: watch.clone(),
            at_ms: 1_795_784_760_000,
            filed: 1,
        },
    ]);
    let p = path("investigation");
    let (mut log, _) = Log::open(&p).expect("open");
    for e in &all {
        log.append(0, e).expect("append");
    }
    drop(log);
    let (_, entries) = Log::open(&p).expect("reopen");
    let replayed = replay(&entries);
    assert_eq!(replayed, applied(0, &all));
    let investigation = &replayed.investigations[&watch];
    assert_eq!(
        (
            investigation.started_ms,
            investigation.ended_ms,
            investigation.filed.as_slice()
        ),
        (
            1_795_784_700_000,
            Some(1_795_784_760_000),
            [IssueId::new("ankh", "2")].as_slice()
        )
    );
}

#[test]
fn an_older_logs_group_replays_with_the_default_queue_low_and_investigate_every() {
    let p = path("older-group");
    let line = r#"{"seq":1,"at_ms":0,"event":{"GroupCreated":{"group":"watch","name":"Night watch","projects":["ankh"],"milestones":[],"refining_at_once":1}}}"#;
    std::fs::write(&p, format!("{line}\n")).expect("write");
    let (_, entries) = Log::open(&p).expect("open");
    let world = replay(&entries);
    let group = &world.groups[&GroupId::new("watch")];
    assert_eq!(group.queue_low, None, "twice its work folders");
    assert_eq!(world.queue_low(group), 2, "it has none");
    assert_eq!(group.investigate_every, 120);
    // And a group written now leaves the defaults out, so older daemons read it.
    let (mut log, _) = Log::open(&path("new-group")).expect("open");
    let entry = log.append(0, &events()[0]).expect("append");
    let text = serde_json::to_string(&entry).expect("json");
    assert!(!text.contains("queue_low"), "{text}");
}

#[test]
fn replaying_the_log_gives_the_same_check_states_replies_and_point_states_as_applying_them() {
    use store::core::Command;
    use store::core::Verdict;
    use store::core::ids::AgentId;
    use store::core::model::{Check, CheckState, PointState, Role};

    let issue = IssueId::new("ankh", "1");
    let started = |agent: &str, role| Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue.clone()),
        machine: MachineId::new("morpork"),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    };
    let mut setup = events();
    // The issue is being refined; its plan comes from the refiner's command.
    setup.pop();
    setup.push(started("refiner-1", Role::Refiner));
    let ready = |replies: &[&str]| Command::Ready {
        issue: issue.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: replies.iter().map(ToString::to_string).collect(),
    };
    let block = |points: &[&str], failed: Vec<usize>, open: Vec<usize>| Command::Review {
        issue: issue.clone(),
        verdict: Verdict::Block {
            points: points.iter().map(ToString::to_string).collect(),
        },
        failed,
        open,
    };
    let steps = [
        (
            "refiner-1",
            Command::Plan {
                issue: issue.clone(),
                plan: Plan {
                    checks: vec![
                        Check::new("the clock strikes thirteen", "listening at midnight"),
                        Check::new("the hands point up", "looking at the face"),
                    ],
                    ..Plan::default()
                },
            },
        ),
        ("author-1", ready(&[])),
        (
            "reviewer-1",
            block(
                &["the spring is weak", "the face is dusty"],
                vec![2],
                vec![],
            ),
        ),
        ("author-1", ready(&["a new spring", "dusted it"])),
        ("reviewer-1", block(&[], vec![1], vec![2])),
    ];

    // The lines are written as the log writes them, in one write: syncing each
    // of them would take most of a second.
    let mut written = Vec::new();
    let mut live = World::default();
    let mut record = |live: &mut World, e: &Event| {
        let entry = jsonl::store::Entry {
            seq: written.len() as u64 + 1,
            at_ms: 1_795_000_000_000 + 60_000 * written.len() as u64,
            event: e.clone(),
        };
        live.apply_at(entry.at_ms, e);
        written.push(serde_json::to_string(&entry).expect("a line"));
    };
    for e in &setup {
        record(&mut live, e);
    }
    for (by, command) in steps {
        if by == "refiner-1" {
            record(&mut live, &started("author-1", Role::Author));
            record(&mut live, &started("reviewer-1", Role::Reviewer));
        }
        if matches!(command, Command::Review { .. }) {
            record(
                &mut live,
                &Event::Told {
                    issue: issue.clone(),
                    upto: 0,
                },
            );
        }
        let made = live
            .events(Some(&AgentId::new(by)), &command)
            .unwrap_or_else(|e| panic!("{by} is refused: {e}"));
        for e in &made {
            record(&mut live, e);
        }
    }
    let p = path("states");
    std::fs::write(&p, written.join("\n") + "\n").expect("write");
    let (_, entries) = Log::open(&p).expect("open");
    let replayed = replay(&entries);
    assert_eq!(replayed, live);
    // What the loop learned is all there after the restart.
    let i = &replayed.issues[&issue];
    let states: Vec<_> = i
        .plan
        .iter()
        .flat_map(|p| &p.checks)
        .map(|c| c.state)
        .collect();
    assert_eq!(states, [Some(CheckState::Failed), Some(CheckState::Passed)]);
    assert_eq!(i.reviews[0].replies, ["a new spring", "dusted it"]);
    assert_eq!(
        i.reviews[0].states,
        [PointState::Resolved, PointState::Open]
    );
    assert_eq!(i.reviews[1].points, ["the face is dusty"]);
    assert_eq!(i.reviews[1].states, [PointState::Open]);
}

#[test]
fn a_persons_refine_survives_the_log_and_replays_to_the_same_state() {
    use store::core::model::{Check, Stage};
    let p = path("refined");
    let (mut log, _) = Log::open(&p).expect("open");
    let mut events = events();
    // Sent back once its plan is in, with a new title and a check of the person's.
    events.push(Event::Refined {
        issue: IssueId::new("ankh", "1"),
        title: Some("Mend the clock before dusk".into()),
        checks: Some(vec![
            Check::new("the clock strikes six at dusk", "listening at dusk"),
            Check::new("Sam Vimes signs the log", ""),
        ]),
        send: true,
    });
    // A save that removes the person's checks.
    events.push(Event::Refined {
        issue: IssueId::new("ankh", "1"),
        title: None,
        checks: Some(vec![]),
        send: false,
    });
    for e in &events {
        log.append(5, e).expect("append");
    }
    drop(log);
    let entries = Log::read(&p).expect("read");
    let read: Vec<Event> = entries.iter().map(|e| e.event.clone()).collect();
    assert_eq!(read, events, "each event reads back as written");
    let replayed = replay(&entries);
    assert_eq!(replayed, applied(5, &events));
    let i = &replayed.issues[&IssueId::new("ankh", "1")];
    assert_eq!(i.title, "Mend the clock before dusk");
    assert_eq!(i.stage, Stage::Refining);
    assert!(i.person_checks.is_empty());
    // A save writes no `send`, nor a title or checks it does not change.
    let line = std::fs::read_to_string(&p).expect("log");
    let last = line.lines().last().expect("a line");
    assert!(!last.contains("send") && !last.contains("title"), "{last}");
}

#[test]
fn a_persons_assign_and_unassign_and_a_moved_agents_brief_survive_the_log_and_replay_the_same() {
    let p = path("assign");
    let (mut log, _) = Log::open(&p).expect("open");
    let issue = |key: &str| IssueId::new("ankh", key);
    let agent = |id: &str| store::core::ids::AgentId::new(id);
    let reader = |id: &str, role, key: &str| Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    };
    let mut events = events();
    events.extend([
        Event::IssueSynced {
            issue: issue("2"),
            title: "Ring the bell".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: vec![],
            order: 2,
            closed: false,
        },
        reader("refiner-1", store::core::model::Role::Refiner, "2"),
        reader("refiner-2", store::core::model::Role::Refiner, "3"),
    ]);
    let person = [
        Event::Assigned {
            issue: issue("2"),
            agent: agent("refiner-2"),
            from: issue("3"),
        },
        Event::Briefed {
            agent: agent("refiner-2"),
            issue: issue("2"),
        },
        Event::Unassigned {
            issue: issue("2"),
            agent: agent("refiner-2"),
        },
    ];
    events.extend(person.iter().cloned());
    let mut live = World::default();
    for e in &events {
        log.append(0, e).expect("append");
        live.apply_at(0, e);
    }
    drop(log);
    let (_, entries) = Log::open(&p).expect("reopen");
    let read: Vec<&Event> = entries.iter().map(|e| &e.event).collect();
    assert_eq!(
        read[read.len() - 3..],
        person.iter().collect::<Vec<_>>()[..]
    );
    assert_eq!(replay(&entries), live);
}

#[test]
fn a_batch_written_then_synced_once_reads_back() {
    let path = path("batch");
    let (mut log, _) = Log::open(&path).expect("open");
    for (i, e) in events().iter().enumerate() {
        log.write(i as u64, e).expect("write");
    }
    log.sync().expect("sync");
    log.sync().expect("a second sync has nothing to do");
    drop(log);
    let read = Log::read(&path).expect("read");
    assert_eq!(read.len(), events().len());
    assert_eq!(
        read.iter().map(|e| e.seq).collect::<Vec<_>>(),
        (1..=events().len() as u64).collect::<Vec<_>>()
    );
}

/// temet-work once deployed what merged and checked the deploy. A log written
/// then holds deploy commands and settings, deploys, verifies, retries and a
/// stage of deploying or verifying; it still reads, and they change nothing.
#[test]
fn an_older_log_from_when_temet_work_deployed_replays_with_its_deploys_changing_nothing() {
    let p = path("old-deploy");
    let ankh1 = r#"{"project":"ankh","key":"1"}"#;
    let ankh2 = r#"{"project":"ankh","key":"2"}"#;
    let lines = [
        r#"{"seq":1,"at_ms":0,"event":{"ProjectAdded":{"project":"ankh","tracker":"fake","name":"city/ankh"}}}"#.to_string(),
        r#"{"seq":2,"at_ms":0,"event":{"ProjectCommandsSet":{"project":"ankh","deploy":"make deploy","verify":"make smoke","run_in":"/srv/ankh","ci":false}}}"#.to_string(),
        r#"{"seq":3,"at_ms":0,"event":{"SettingSet":{"scope":{"Project":"ankh"},"role":null,"key":"deploy","value":"make install","by":"person"}}}"#.to_string(),
        r#"{"seq":4,"at_ms":0,"event":{"SettingUnset":{"scope":{"Project":"ankh"},"role":null,"key":"verify","by":"person"}}}"#.to_string(),
        format!(r#"{{"seq":5,"at_ms":0,"event":{{"IssueSynced":{{"issue":{ankh1},"title":"Mend the clock","milestone":null,"depends_on":[],"order":1,"closed":false}}}}}}"#),
        format!(r#"{{"seq":6,"at_ms":0,"event":{{"IssueSynced":{{"issue":{ankh2},"title":"Wind the clock","milestone":null,"depends_on":[],"order":2,"closed":false}}}}}}"#),
        format!(r#"{{"seq":7,"at_ms":0,"event":{{"PullRequestReady":{{"issue":{ankh1},"pull":"57"}}}}}}"#),
        format!(r#"{{"seq":8,"at_ms":0,"event":{{"Deployed":{{"issue":{ankh1}}}}}}}"#),
        format!(r#"{{"seq":9,"at_ms":0,"event":{{"Verified":{{"issue":{ankh1},"passed":false,"output":"the clock struck thirteen"}}}}}}"#),
        format!(r#"{{"seq":10,"at_ms":0,"event":{{"Retried":{{"issue":{ankh1}}}}}}}"#),
        format!(r#"{{"seq":11,"at_ms":0,"event":{{"Moved":{{"issue":{ankh2},"stage":"Deploying"}}}}}}"#),
        format!(r#"{{"seq":12,"at_ms":0,"event":{{"Moved":{{"issue":{ankh2},"stage":"Verifying"}}}}}}"#),
    ];
    std::fs::write(&p, lines.join("\n") + "\n").expect("write");
    let entries = Log::read(&p).expect("an older log reads");
    assert_eq!(entries.len(), lines.len());
    for e in &entries[10..] {
        assert!(
            matches!(
                e.event,
                Event::Moved {
                    stage: store::core::model::Stage::Done,
                    ..
                }
            ),
            "{:?}",
            e.event
        );
    }
    let world = replay(&entries);
    // The deploy, verify and retry left ankh#1 as its ready did, and a move to
    // a stage that reads as done is refused, as a move to done is.
    let before = replay(&entries[..7]);
    assert_eq!(world.issues, before.issues);
    assert_eq!(
        world.issues[&IssueId::new("ankh", "2")].stage,
        before.issues[&IssueId::new("ankh", "2")].stage
    );
    // Of the commands only `ci` is read; deploy, verify and run_in are not kept.
    let keys: Vec<&str> = world.settings.keys().map(|(_, _, k)| k.as_str()).collect();
    assert_eq!(keys, ["ci"]);
}

/// The write lines outside clients read from the log keep the shape published
/// on temet-ai/temet-work#306, and replay into the world's writes.
#[test]
fn write_lines_keep_their_published_shape() {
    use store::core::write::{Progress, Write, Written};
    let p = path("writes");
    let (mut log, _) = Log::open(&p).expect("open");
    let events = [
        Event::WriteAsked {
            id: "omit-1".into(),
            repo: "ankh-morpork/watch".into(),
            write: Write::Issue {
                title: "Nobby's ferret".into(),
                body: String::new(),
                labels: vec!["area: watch".into()],
                milestone: Some(3),
            },
        },
        Event::WriteDone {
            id: "omit-1".into(),
            repo: "ankh-morpork/watch".into(),
            done: Written::Issue {
                issue: 161,
                url: "https://example.com/ankh-morpork/watch/issues/161".into(),
            },
        },
        Event::WriteFailed {
            id: "omit-2".into(),
            repo: "ankh-morpork/watch".into(),
            kind: "merge".into(),
            why: "Pull Request is not mergeable".into(),
            status: Some(405),
        },
    ];
    for (i, e) in events.iter().enumerate() {
        log.append(1_000 + i as u64, e).expect("append");
    }
    log.sync().expect("sync");
    drop(log);
    let text = std::fs::read_to_string(&p).expect("read");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            r#"{"seq":1,"at_ms":1000,"event":{"WriteAsked":{"id":"omit-1","repo":"ankh-morpork/watch","write":{"kind":"issue","title":"Nobby's ferret","body":"","labels":["area: watch"],"milestone":3}}}}"#,
            r#"{"seq":2,"at_ms":1001,"event":{"WriteDone":{"id":"omit-1","repo":"ankh-morpork/watch","kind":"issue","issue":161,"url":"https://example.com/ankh-morpork/watch/issues/161"}}}"#,
            r#"{"seq":3,"at_ms":1002,"event":{"WriteFailed":{"id":"omit-2","repo":"ankh-morpork/watch","kind":"merge","why":"Pull Request is not mergeable","status":405}}}"#,
        ]
    );
    let entries = Log::read(&p).expect("entries");
    let world = replay(&entries);
    let w = &world.writes["omit-1"];
    assert_eq!(w.asked_ms, 1_000);
    assert_eq!(w.finished_ms, Some(1_001));
    assert!(matches!(w.progress, Progress::Done { .. }));
}
