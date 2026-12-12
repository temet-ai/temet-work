use super::*;
use temet_work_core::Host;
use temet_work_core::ids::MachineId;
use temet_work_core::ids::OfferingId;
use temet_work_core::model::{IssueStep, NoteKind, StepKind, StepResult};

const SESSION: &str = "5c1d6e2a-8b3f-4c7d-9e0a-1f2b3c4d5e6f";
const OTHER: &str = "7e2f8a3b-9c4d-4e5f-8a6b-2c3d4e5f6a7b";
const T: u64 = 1_764_770_000_000;
const MINUTE: u64 = 60 * 1000;

fn ankh() -> IssueId {
    IssueId::new("ankh", "1")
}

fn noted(n: u32, session: Option<&str>) -> Event {
    Event::NoteWritten {
        note: Written {
            id: format!("0193a1b2-7c3d-7e4f-8a5b-{n:012x}"),
            issue: ankh(),
            kind: NoteKind::Finding,
            by: None,
            stage: None,
            round: None,
            step: None,
            session: session.map(String::from),
            heads: Default::default(),
            replaces: None,
            at: 0,
            at_ms: 0,
            text: "The clock is wound backwards".into(),
        },
    }
}

/// Step `n` of ankh#1, of `stage`, in `session`, started at `at`.
fn step(n: u32, stage: &str, session: Option<&str>, at: u64) -> IssueStep {
    serde_json::from_value(serde_json::json!({
        "issue": ankh(),
        "step": n,
        "stage": stage,
        "kind": StepKind::Session,
        "machine": MachineId::new("morpork"),
        "started_ms": at,
        "ended_ms": null,
        "until_ms": at + 3 * MINUTE,
        "result": null,
        "version": 1,
        "was": null,
        "body": {},
        "session": session,
    }))
    .expect("a step")
}

/// Starts `step` on `host` and ends it a minute later; returns its end.
fn run_step(host: &mut Host, step: IssueStep) -> Event {
    let at = step.started_ms;
    host.handle(at, Event::StepStarted { step: step.clone() })
        .expect("started");
    let ended = Event::StepEnded {
        step: IssueStep {
            ended_ms: Some(at + MINUTE),
            result: Some(StepResult::Note(
                "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b".into(),
            )),
            version: 2,
            ..step
        },
    };
    host.handle(at + MINUTE, ended.clone()).expect("ended");
    ended
}

fn synced(closed: bool) -> Event {
    Event::IssueSynced {
        issue: ankh(),
        title: "Mend the tower clock".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed,
    }
}

fn host(part: Mike) -> Host {
    let mut host = Host::new(World::default(), vec![Box::new(part)]);
    host.handle(T - MINUTE, synced(false)).expect("synced");
    host
}

fn with(fake: &FakeMike) -> Mike {
    Mike::with(Arc::new(fake.clone()))
}

/// What the fake holds of a session a person corrected twice: two
/// corrections, a verdict, a lesson, the arm `mod`, and its tokens, rewrites
/// and wait.
fn judged() -> SessionFeedback {
    SessionFeedback {
        judged: true,
        corrections: vec![
            Correction {
                turn: "41".into(),
                prompt: "No, the other clock tower".into(),
                evidence: Some("the person named another tower".into()),
            },
            Correction {
                turn: "44".into(),
                prompt: "Stop winding it backwards".into(),
                evidence: None,
            },
        ],
        verdicts: vec![SessionVerdict {
            judge: "judge-model".into(),
            rubric: Some("session-end".into()),
            verdict: "partial".into(),
            score_hundredths: Some(62),
            reason: "It mended the wrong clock first".into(),
        }],
        lessons: vec![GivenLesson {
            id: "3728".into(),
            text: "Read the issue before the code".into(),
        }],
        arm: Some("mod".into()),
        tokens: Some(3_340),
        rewrites: Some(5),
        waited_ms: Some(3_383),
        ..SessionFeedback::default()
    }
}

/// The step events `host` logged since its last batch.
fn logged(host: &mut Host) -> Vec<Event> {
    host.take_batch()
        .events
        .into_iter()
        .map(|(_, e)| e)
        .filter(|e| {
            matches!(
                e,
                Event::StepFeedback { .. } | Event::StepOutcomeSent { .. }
            )
        })
        .collect()
}

fn kept(host: &Host, n: u32) -> IssueStep {
    host.world()
        .steps
        .get(&(ankh(), n))
        .cloned()
        .expect("a step")
}

#[test]
fn a_step_that_ends_in_a_session_brings_its_corrections_and_lesson_arm_once() {
    let fake = FakeMike::default();
    fake.hold(SESSION, judged());
    let mut host = host(with(&fake));
    let end = run_step(&mut host, step(1, "implement", Some(SESSION), T));
    let ended = T + MINUTE;
    logged(&mut host);

    host.advance(ended + READ_AFTER_MS - 1).expect("advanced");
    assert_eq!(fake.requests(), 0);
    assert_eq!(logged(&mut host), Vec::new());

    host.advance(ended + READ_AFTER_MS).expect("advanced");
    let events = logged(&mut host);
    let [
        Event::StepFeedback {
            step: 1, feedback, ..
        },
    ] = events.as_slice()
    else {
        panic!("one StepFeedback: {events:?}");
    };
    assert_eq!(feedback.corrections, judged().corrections);
    assert_eq!(feedback.arm.as_deref(), Some("mod"));
    assert_eq!(
        (feedback.tokens, feedback.rewrites, feedback.waited_ms),
        (Some(3_340), Some(5), Some(3_383))
    );
    assert_eq!(feedback.read_ms, ended + READ_AFTER_MS);
    assert_eq!(kept(&host, 1).feedback.as_ref(), Some(feedback));
    assert_eq!(fake.requests(), 3);

    host.handle(ended + READ_AFTER_MS + 1, end).expect("ended");
    host.advance(ended + 2 * READ_AFTER_MS).expect("advanced");
    assert_eq!(kept(&host, 1).feedback.as_ref(), Some(feedback));
    assert_eq!(fake.requests(), 3);
    assert_eq!(logged(&mut host), Vec::new());
    assert!(host.problems().is_empty(), "{:?}", host.problems());
}

#[test]
fn a_session_not_judged_yet_is_read_again_and_the_last_try_keeps_what_it_found() {
    let fake = FakeMike::default();
    let found = SessionFeedback {
        judged: false,
        arm: Some("control".into()),
        ..SessionFeedback::default()
    };
    fake.hold(SESSION, found.clone());
    let mut host = host(with(&fake));
    run_step(&mut host, step(1, "implement", Some(SESSION), T));
    run_step(&mut host, step(2, "review", Some(OTHER), T));
    let first = T + MINUTE + READ_AFTER_MS;
    host.advance(first).expect("advanced");
    assert_eq!(fake.requests(), 6);
    assert_eq!(kept(&host, 2).feedback.map(|f| f.read), Some(Read::Missing));
    assert_eq!(kept(&host, 1).feedback, None);

    let mut at = first;
    for (n, wait) in AGAIN_MS.into_iter().enumerate() {
        host.advance(at + wait - 1).expect("advanced");
        assert_eq!(fake.requests(), 6 + 3 * n, "before try {}", n + 2);
        at += wait;
        host.advance(at).expect("advanced");
        assert_eq!(fake.requests(), 6 + 3 * (n + 1), "try {}", n + 2);
    }
    let last = kept(&host, 1).feedback.expect("kept at the last try");
    assert_eq!(
        last,
        SessionFeedback {
            read_ms: at,
            ..found
        }
    );
    host.advance(at + AGAIN_MS[2]).expect("advanced");
    assert_eq!(fake.requests(), 15);
}

#[test]
fn a_failed_read_is_tried_again_and_its_last_failure_is_kept() {
    let fake = FakeMike::default();
    fake.hold(SESSION, judged());
    fake.fail(Some("mike did not answer"));
    let mut host = host(with(&fake));
    run_step(&mut host, step(1, "implement", Some(SESSION), T));
    let mut at = T + MINUTE + READ_AFTER_MS;
    host.advance(at).expect("advanced");
    let problem = "step 1 of ankh#1 was not read from mike: mike did not answer";
    assert_eq!(
        host.problems().get("mike").map(String::as_str),
        Some(problem)
    );
    for wait in AGAIN_MS {
        assert_eq!(kept(&host, 1).feedback, None);
        at += wait;
        host.advance(at).expect("advanced");
    }
    assert_eq!(fake.requests(), 12);
    let last = kept(&host, 1).feedback.expect("kept at the last try");
    assert_eq!(last.read, Read::Failed);
    assert_eq!(last.why.as_deref(), Some("mike did not answer"));
    assert_eq!(last.read_ms, at);
    assert_eq!(
        host.problems().get("mike").map(String::as_str),
        Some(problem)
    );
    host.advance(at + AGAIN_MS[2]).expect("advanced");
    assert_eq!(fake.requests(), 12);
}

#[test]
fn a_restarted_part_reads_what_the_world_has_not_read() {
    let mut before = host(Mike::default());
    run_step(&mut before, step(1, "implement", Some(SESSION), T));
    let fake = FakeMike::default();
    fake.hold(SESSION, judged());
    let mut after = Host::new(before.world().clone(), vec![Box::new(with(&fake))]);
    after.advance(T + MINUTE + READ_AFTER_MS).expect("advanced");
    assert_eq!(fake.requests(), 3);
    assert_eq!(
        kept(&after, 1).feedback.map(|f| f.corrections),
        Some(judged().corrections)
    );
}

#[test]
fn at_most_four_reads_run_at_once() {
    let fake = FakeMike::default();
    let mut host = host(with(&fake));
    for n in 1..=5 {
        let stage = format!("review-{n}");
        run_step(&mut host, step(n, &stage, Some(SESSION), T));
    }
    host.advance(T + MINUTE + READ_AFTER_MS).expect("advanced");
    assert_eq!(fake.requests(), 12);
    host.advance(T + MINUTE + READ_AFTER_MS + 1)
        .expect("advanced");
    assert_eq!(fake.requests(), 15);
}

/// plan, plan-review, plan, plan-review and implement on ankh#1, each a
/// minute apart and ended; the plans in sessions.
fn plan_twice(host: &mut Host) {
    let stages = [
        ("plan", Some(SESSION)),
        ("plan-review", None),
        ("plan", Some(OTHER)),
        ("plan-review", None),
        ("implement", None),
    ];
    for (n, (stage, session)) in (1..).zip(stages) {
        run_step(host, step(n, stage, session, T + u64::from(n) * 2 * MINUTE));
    }
}

#[test]
fn a_step_outcome_is_posted_under_its_session_when_its_issue_is_done() {
    let fake = FakeMike::default();
    let mut host = host(with(&fake));
    plan_twice(&mut host);
    let open = T + 20 * MINUTE;
    host.advance(open).expect("advanced");
    assert_eq!(fake.posted(), Vec::new());

    host.handle(open, synced(true)).expect("closed");
    host.advance(open + 1).expect("advanced");
    let posted = fake.posted();
    let sessions: Vec<&str> = posted.iter().map(|(s, _)| s.as_str()).collect();
    assert_eq!(sessions, [SESSION, OTHER]);
    let (first, third) = (&posted[0].1, &posted[1].1);
    assert_eq!((first.step, first.stage_round), (1, 1));
    assert!(first.stage_ran_again);
    assert_eq!(
        first.stages,
        [("implement", 1), ("plan", 2), ("plan-review", 2)]
            .map(|(s, n)| (s.to_string(), n))
            .into()
    );
    assert_eq!(first.loop_counts, None);
    assert_eq!((third.step, third.stage_round), (3, 2));
    assert!(!third.stage_ran_again);
    assert_eq!(third.loop_counts, None);
    for n in [1, 3] {
        let sent = kept(&host, n).outcome_sent.expect("sent");
        assert_eq!((sent.at_ms, sent.failed), (open + 1, None));
    }
    assert_eq!(kept(&host, 2).outcome_sent, None);

    host.advance(open + 2).expect("advanced");
    assert_eq!(fake.posted().len(), 2);
}

#[test]
fn a_session_step_that_ends_on_a_done_issue_gets_its_outcome() {
    let fake = FakeMike::default();
    let mut host = host(with(&fake));
    host.handle(T, synced(true)).expect("closed");
    run_step(&mut host, step(1, "retro", Some(SESSION), T));
    host.advance(T + 2 * MINUTE).expect("advanced");
    let posted = fake.posted();
    assert_eq!(posted.len(), 1, "{posted:?}");
    assert_eq!(posted[0].0, SESSION);
    assert_eq!(posted[0].1.stage, "retro");
    assert!(kept(&host, 1).outcome_sent.is_some());
}

#[test]
fn a_failed_post_is_tried_again_and_its_last_failure_is_kept() {
    let fake = FakeMike::default();
    fake.fail(Some("mike did not answer"));
    let mut host = host(with(&fake));
    host.handle(T, synced(true)).expect("closed");
    run_step(&mut host, step(1, "retro", Some(SESSION), T));
    let mut at = T + 2 * MINUTE;
    host.advance(at).expect("advanced");
    for wait in AGAIN_MS {
        assert_eq!(kept(&host, 1).outcome_sent, None);
        at += wait;
        host.advance(at).expect("advanced");
    }
    let sent = kept(&host, 1).outcome_sent.expect("kept at the last try");
    assert_eq!(sent.failed.as_deref(), Some("mike did not answer"));
    assert_eq!(
        host.problems().get("mike").map(String::as_str),
        Some("the outcome of step 1 of ankh#1 was not sent to mike: mike did not answer")
    );
}

#[test]
fn without_a_service_nothing_is_asked_and_nothing_is_reported() {
    let mut host = host(Mike::default());
    run_step(&mut host, step(1, "implement", Some(SESSION), T));
    host.handle(T + 2 * MINUTE, synced(true)).expect("closed");
    let late = T + 2 * READ_AFTER_MS;
    host.advance(late).expect("advanced");
    assert_eq!(logged(&mut host), Vec::new());
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    let due = Mike::default().due(host.world(), late);
    assert!(due.work.is_empty() && due.events.is_empty());
    assert_eq!(due.next_ms, None);

    let fake = FakeMike::default();
    let mut host = self::host(with(&fake));
    run_step(&mut host, step(1, "implement", None, T));
    host.handle(T + 2 * MINUTE, synced(true)).expect("closed");
    host.advance(late).expect("advanced");
    assert_eq!(fake.requests(), 0);
    assert_eq!(logged(&mut host), Vec::new());
}

#[test]
fn a_note_written_in_a_session_becomes_one_session_note_on_it() {
    let fake = FakeMike::default();
    let mut host = Host::new(World::default(), vec![Box::new(with(&fake))]);
    host.handle(1, noted(1, Some(SESSION))).expect("handled");
    host.handle(2, noted(1, Some(SESSION))).expect("handled");
    host.handle(3, noted(2, None)).expect("handled");
    let written = fake.written();
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(written[0].0, SESSION);
    assert_eq!(written[0].1.text, "The clock is wound backwards");
    assert!(host.problems().is_empty(), "{:?}", host.problems());
}

#[test]
fn without_a_service_nothing_is_written_and_nothing_is_wrong() {
    let mut host = Host::new(World::default(), vec![Box::new(Mike::default())]);
    host.handle(1, noted(1, Some(SESSION))).expect("handled");
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    assert_eq!(host.world().notes.len(), 1);
}

#[test]
fn a_failed_write_is_the_parts_problem_until_one_succeeds() {
    let fake = FakeMike::default();
    let mut host = Host::new(World::default(), vec![Box::new(with(&fake))]);
    fake.fail(Some("mike did not answer"));
    host.handle(1, noted(1, Some(SESSION))).expect("handled");
    host.advance(2).expect("advanced");
    assert_eq!(
        host.problems().get("mike").map(String::as_str),
        Some("the last note was not written to mike: mike did not answer")
    );
    fake.fail(None);
    host.handle(3, noted(2, Some(SESSION))).expect("handled");
    host.advance(4).expect("advanced");
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    assert_eq!(fake.written().len(), 1);
}

fn lesson() -> NewLesson {
    NewLesson {
        project_path: "/home/vimes/ankh-morpork/watch".into(),
        kind: "convention".into(),
        text: "Wind the tower clock forwards".into(),
        session: Some(SESSION.into()),
    }
}

fn send_lesson() -> Effect {
    Effect::Lesson {
        offering: OfferingId(7),
        lesson: lesson(),
    }
}

/// The events `outcome` came back with, when it is done.
fn events_of(outcome: Outcome) -> Vec<Event> {
    match outcome {
        Outcome::Done { events, .. } => events,
        _ => panic!("not done"),
    }
}

#[test]
fn a_lesson_is_posted_and_its_id_kept() {
    let fake = FakeMike::default();
    let mut part = with(&fake);
    assert!(part.takes_lessons());
    let world = World::default();
    let events = events_of(temet_work_core::host::carry_out_here(
        &mut part,
        &send_lesson(),
        &world,
        T,
    ));
    assert_eq!(fake.lessons(), vec![lesson()]);
    assert_eq!(
        events,
        vec![Event::OfferingLessonSent {
            id: OfferingId(7),
            lesson: "1".into(),
        }]
    );

    fake.fail(Some("mike did not answer"));
    let events = events_of(temet_work_core::host::carry_out_here(
        &mut part,
        &send_lesson(),
        &world,
        T,
    ));
    assert_eq!(
        events,
        vec![Event::OfferingLessonFailed {
            id: OfferingId(7),
            why: "mike did not answer".into(),
        }]
    );
    assert_eq!(fake.requests(), 2);
}

#[test]
fn a_lesson_with_no_service_fails_at_once() {
    let mut part = Mike::default();
    assert!(part.takes_lessons());
    let events = events_of(part.carry_out(&send_lesson(), &World::default(), T));
    assert_eq!(
        events,
        vec![Event::OfferingLessonFailed {
            id: OfferingId(7),
            why: "MIKE_INSPECT_URL is not set".into(),
        }]
    );
}

#[test]
fn a_withdrawn_lesson_is_deleted_in_mike() {
    let fake = FakeMike::default();
    let mut part = with(&fake);
    let world = World::default();
    let forget = Effect::ForgetLesson {
        offering: OfferingId(7),
        lesson: "3728".into(),
    };
    fake.fail(Some("mike did not answer"));
    let events = events_of(temet_work_core::host::carry_out_here(
        &mut part, &forget, &world, T,
    ));
    assert_eq!(events, Vec::new());
    assert_eq!(
        part.problem().as_deref(),
        Some("offering 7's lesson 3728 was not deleted in mike: mike did not answer")
    );
    fake.fail(None);
    let events = events_of(temet_work_core::host::carry_out_here(
        &mut part, &forget, &world, T,
    ));
    assert_eq!(events, Vec::new());
    assert_eq!(fake.forgotten(), vec!["3728".to_string()]);
    assert_eq!(part.problem(), None);
}
