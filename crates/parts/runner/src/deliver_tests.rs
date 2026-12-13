//! A send's checks of the agent's input box, with the fake runner: held while
//! the box holds text or a dialog, listed under Problems after
//! [`deliver::HOLD_POLLS`] holds, and Enter pressed again, never typed twice.

use super::*;
use crate::fake::{FakeRunner, Keyed};
use temet_work_core::host::{carry_out_here, due_here};
use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId};

const T1: &str = "t1";

fn issue() -> IssueId {
    IssueId::new("ankh", "1")
}

/// A world with issue ankh#1, a work folder for it, and the fake runtime's
/// check of the input box, unless `checked` is false.
fn world(checked: bool) -> World {
    let mut w = World::default();
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("f1"),
        project: ProjectId::new("ankh"),
        machine: MachineId::new(LOCAL),
        path: ".".into(),
        kind: Default::default(),
    });
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue(),
        title: "Mend the clock".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    if checked {
        w.input_checks.insert("fake".into(), fake::CHECK);
    }
    w
}

/// The part with a fake runner, whose handle drives the same terminals, and
/// an author started on ankh#1 with the runtime `fake`.
fn started(w: &mut World) -> (Runners, FakeRunner) {
    let fake = FakeRunner::default();
    let mut part = Runners::default().pauses(deliver::Pauses::none());
    part.add(Box::new(fake.clone()));
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &issue(),
            Some(&FolderId::new("f1")),
        )
        .expect("launch");
    let run = Effect::Run {
        launch: Box::new(launch),
        before: None,
        resume: None,
        program: Program {
            argv: vec!["cat".into()],
            env: vec![],
        },
        runtime: "fake".into(),
    };
    let Outcome::Done { events, .. } = carry_out_here(&mut part, &run, w, 0) else {
        panic!("not started");
    };
    for e in &events {
        w.apply(e);
    }
    due_here(&mut part, w, 0);
    (part, fake)
}

fn fix() -> Effect {
    Effect::RequestFix {
        issue: issue(),
        points: vec!["no test for a stopped clock".into()],
    }
}

fn delivered(w: &World) -> Outcome {
    let Effect::RequestFix { points, .. } = fix() else {
        unreachable!()
    };
    let author = w.running(&issue(), Role::Author).unwrap();
    let mut out = told(w);
    if let Outcome::Done { effects, .. } = &mut out {
        effects.push(Effect::KeepPrompt {
            issue: issue(),
            agent: author.id.clone(),
            upto: w.applied,
            prompt: Box::new(w.continuation(author, &w.issues[&issue()], None, &points)),
        });
    }
    out
}

fn told(w: &World) -> Outcome {
    Outcome::Done {
        events: vec![Event::Told {
            issue: issue(),
            upto: w.applied,
        }],
        effects: vec![],
    }
}

fn typed(fake: &FakeRunner) -> Vec<Keyed> {
    fake.typed().lock().expect("typed").clone()
}

fn sends(fake: &FakeRunner) -> usize {
    typed(fake)
        .iter()
        .filter(|k| matches!(k, Keyed::Send(..)))
        .count()
}

fn enters(fake: &FakeRunner) -> usize {
    typed(fake)
        .iter()
        .filter(|k| matches!(k, Keyed::Enter(_)))
        .count()
}

#[test]
fn unreachable_delivery_backs_off_despite_fresh_reports_then_pauses() {
    let mut w = world(false);
    let (mut part, mut fake) = started(&mut w);
    let terminal = TerminalId(T1.into());
    fake.fail_sends(RunnerError::Unreached("the clacks is down".into()));
    carry_out_here(&mut part, &fix(), &w, 0);
    let failed = |part: &Runners, attempts| {
        let problem = part.problem().expect("a visible delivery failure");
        assert!(problem.contains("author-1 on ankh#1"), "{problem}");
        assert!(
            problem.contains(&format!("failed {attempts} time(s)")),
            "{problem}"
        );
        assert!(problem.contains("the clacks is down"), "{problem}");
    };
    failed(&part, 1);
    fake.unblock(&terminal);
    due_here(&mut part, &w, 1);
    failed(&part, 1);
    due_here(&mut part, &w, SEND_AGAIN_MS);
    failed(&part, 2);
    fake.unblock(&terminal);
    due_here(&mut part, &w, 2 * SEND_AGAIN_MS);
    failed(&part, 2);
    due_here(&mut part, &w, 3 * SEND_AGAIN_MS);
    failed(&part, 3);
    assert!(
        part.problem()
            .expect("paused")
            .contains("automatic delivery paused")
    );
    fake.unblock(&terminal);
    due_here(&mut part, &w, 3_600_000);
    failed(&part, 3);
    assert_eq!(sends(&fake), 0);
}

#[test]
fn a_busy_agent_waits_without_failing_and_hears_the_message_after_its_turn() {
    let mut w = world(false);
    let (mut part, mut fake) = started(&mut w);
    let terminal = TerminalId(T1.into());
    fake.work(&terminal);
    due_applied(&mut part, &mut w, 0);
    carry_out_here(&mut part, &fix(), &w, 0);
    fake.work(&terminal);
    due_applied(&mut part, &mut w, 1);
    assert_eq!(sends(&fake), 0);
    assert!(part.send_failures.is_empty());
    fake.unblock(&terminal);
    due_applied(&mut part, &mut w, 2);
    assert_eq!(sends(&fake), 1);
    assert!(part.send_failures.is_empty());
}

fn delivery_message(w: &mut World, peer: bool) -> Effect {
    w.apply(&Event::MessageSent {
        message: temet_work_core::model::Message {
            n: 1,
            issue: issue(),
            from: AgentId::new("reviewer-9"),
            from_role: Role::Reviewer,
            to: Role::Author,
            text: "Why does the clock skip Hogswatch?".into(),
            at: 0,
            heard_by: None,
            change: (!peer).then_some(temet_work_core::model::ResultChange {
                reader: AgentId::new("author-1"),
                step: 2,
                session: None,
                edit: "clock".into(),
            }),
            not_heard: None,
            peer: peer.then_some(temet_work_core::model::PeerMessage::Question(1)),
        },
    });
    Effect::Tell {
        agent: AgentId::new("author-1"),
        issue: issue(),
        message: 1,
    }
}

#[test]
fn peer_question_delivery_counts_sends_and_failures() {
    for failure in [false, true] {
        let mut w = world(false);
        let (mut part, mut fake) = started(&mut w);
        let terminal = TerminalId(T1.into());
        due_applied(&mut part, &mut w, 0);
        assert_eq!(fake.send_attempts(), 0);
        fake.work(&terminal);
        due_applied(&mut part, &mut w, 1);
        let tell = delivery_message(&mut w, true);
        for now in [2, 3, 4] {
            carry_out_here(&mut part, &tell, &w, now);
            due_applied(&mut part, &mut w, now);
        }
        assert_eq!(fake.send_attempts(), 0);
        assert_eq!(part.waiting(), 1);
        if failure {
            fake.fail_sends(RunnerError::Unreached("the clacks is down".into()));
        }
        fake.unblock(&terminal);
        let mut receipts = Vec::new();
        for (time, tries) in [
            (5, 1),
            (6, 1),
            (5 + SEND_AGAIN_MS, 2),
            (5 + 2 * SEND_AGAIN_MS, 2),
            (5 + 3 * SEND_AGAIN_MS, 3),
            (3_600_000, 3),
        ] {
            let events = due_here(&mut part, &w, time).events;
            for e in events {
                w.apply(&e);
                if matches!(
                    e,
                    Event::MessageHeard { .. } | Event::MessageNotHeard { .. }
                ) {
                    receipts.push(e);
                }
            }
            assert_eq!(
                fake.send_attempts(),
                if failure { tries } else { 1 },
                "failure={failure} at {time}"
            );
        }
        assert_eq!(receipts.len(), 1);
        if failure {
            assert!(
                matches!(&receipts[0], Event::MessageNotHeard { message:1,why,.. } if why.contains("3 attempts"))
            );
            assert!(part.problem().unwrap().contains("clacks"));
            assert_eq!(sends(&fake), 0);
        } else {
            assert!(matches!(
                &receipts[0],
                Event::MessageHeard { message: 1, .. }
            ));
            assert!(
                matches!(typed(&fake).as_slice(), [Keyed::Send(_, text)] if text.contains("temet-work answer ankh#1 1 -"))
            );
        }
        assert!(w.unheard(&issue(), Role::Author).is_empty());
    }
}

#[test]
fn an_ambiguous_delivery_error_is_recorded_on_the_message_and_not_typed_again() {
    for peer in [false, true] {
        let mut w = world(false);
        let (mut part, mut fake) = started(&mut w);
        let tell = delivery_message(&mut w, peer);
        fake.fail_sends(RunnerError::Other("the answer was lost after send".into()));
        let outcome = carry_out_here(&mut part, &tell, &w, 0);
        let Outcome::Done { events, .. } = outcome else {
            panic!("not settled");
        };
        assert!(
            matches!(events.as_slice(), [Event::MessageNotHeard { issue: i, message: 1, why }]
        if *i == issue() && why.contains("the answer was lost after send"))
        );
        for event in events {
            w.apply(&event);
        }
        fake.unblock(&TerminalId(T1.into()));
        due_here(&mut part, &w, 3_600_000);
        assert_eq!(fake.send_attempts(), 1);
        let problem = part.problem().expect("delivery remains paused");
        assert!(problem.contains("failed 1 time(s)"), "{problem}");
        assert!(problem.contains("automatic delivery paused"), "{problem}");
        assert_eq!(sends(&fake), 0);
    }
}

#[test]
fn a_draft_holds_the_message_and_the_third_hold_in_a_row_is_a_problem() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    let t1 = TerminalId(T1.into());
    fake.show_input(&t1, Some("Write a long essay about the clacks"));
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), Outcome::done());
    assert_eq!(part.waiting(), 1, "the message waits");
    assert_eq!(
        due_here(&mut part, &w, 10_000).problem,
        None,
        "not polled before 30 s"
    );
    let second = due_here(&mut part, &w, SEND_AGAIN_MS);
    assert_eq!((second.events, second.problem), (vec![], None));
    let third = due_here(&mut part, &w, 3 * SEND_AGAIN_MS);
    assert_eq!(third.events, vec![]);
    assert_eq!(
        third.problem.as_deref(),
        Some(
            "author-1 on ankh#1: input box holds unsent text; automatic input checks paused after 3 holds; send the draft or restart the agent"
        )
    );
    assert_eq!(typed(&fake), vec![], "nothing was typed");

    fake.show_input(&t1, Some(""));
    fake.work(&t1);
    due_here(&mut part, &w, 4 * SEND_AGAIN_MS);
    fake.unblock(&t1);
    let sent = due_here(&mut part, &w, 4 * SEND_AGAIN_MS + 1);
    assert_eq!(
        sent.events,
        vec![Event::Told {
            issue: issue(),
            upto: w.applied,
        }]
    );
    assert_eq!(sent.problem, None);
    assert_eq!(sends(&fake), 1);
}

#[test]
fn an_open_dialog_holds_the_message_and_is_listed_with_its_reason() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    fake.show_input(
        &TerminalId(T1.into()),
        Some("dialog: an update dialog is open"),
    );
    carry_out_here(&mut part, &fix(), &w, 0);
    due_here(&mut part, &w, SEND_AGAIN_MS);
    let third = due_here(&mut part, &w, 3 * SEND_AGAIN_MS);
    assert_eq!(
        third.problem.as_deref(),
        Some(
            "author-1 on ankh#1: an update dialog is open; automatic input checks paused after 3 holds; send the draft or restart the agent"
        )
    );
    assert_eq!(typed(&fake), vec![]);
}

#[test]
fn a_send_that_started_no_turn_with_its_text_left_gets_one_more_enter() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    let t1 = TerminalId(T1.into());
    fake.show_input(&t1, Some(""));
    fake.answer_sends(Delivery::NotStarted);
    fake.leave_sent_text(Some(1));
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), delivered(&w));
    assert_eq!((sends(&fake), enters(&fake)), (1, 1));
    assert_eq!(part.problem(), None);
    assert_eq!(part.waiting(), 0);
}

#[test]
fn a_send_whose_runner_cannot_tell_gets_the_same_check() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    fake.show_input(&TerminalId(T1.into()), Some(""));
    fake.answer_sends(Delivery::Unknown);
    fake.leave_sent_text(Some(2));
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), delivered(&w));
    assert_eq!((sends(&fake), enters(&fake)), (1, 2));
    assert_eq!(part.problem(), None);
}

#[test]
fn text_that_stays_after_two_more_enters_is_listed_and_never_typed_again() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    fake.show_input(&TerminalId(T1.into()), Some(""));
    fake.answer_sends(Delivery::NotStarted);
    fake.leave_sent_text(None);
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), told(&w));
    assert_eq!((sends(&fake), enters(&fake)), (1, deliver::ENTERS));
    assert_eq!(part.waiting(), 0, "nothing is kept to send again");
    let later = due_here(&mut part, &w, 10 * SEND_AGAIN_MS);
    assert_eq!(
        later.problem.as_deref(),
        Some("author-1: the message stays unsent in its input box after 2 more Enter presses")
    );
    assert_eq!(sends(&fake), 1, "typed once");

    for (number, expected) in [(1, "Closed without an answer"), (2, "Answer to question 1")] {
        use temet_work_core::model::{Message, PeerMessage};
        let mut w = world(true);
        let (mut part, mut fake) = started(&mut w);
        let tell = if number == 1 {
            delivery_message(&mut w, true)
        } else {
            let author = AgentId::new("author-1");
            let question = Message {
                n: 1,
                issue: issue(),
                from: author.clone(),
                from_role: Role::Author,
                to: Role::Reviewer,
                text: "Which bell?".into(),
                at: 0,
                heard_by: None,
                change: None,
                not_heard: None,
                peer: Some(PeerMessage::Question(1)),
            };
            let answer = Message {
                n: number,
                from: AgentId::new("reviewer-9"),
                from_role: Role::Reviewer,
                to: Role::Author,
                text: "The first bell.".into(),
                peer: Some(PeerMessage::Answer(1)),
                ..question.clone()
            };
            w.apply(&Event::MessageSent { message: question });
            w.apply(&Event::MessageSent { message: answer });
            Effect::Tell {
                agent: author,
                issue: issue(),
                message: number,
            }
        };
        fake.show_input(&TerminalId(T1.into()), Some(""));
        fake.answer_sends(Delivery::NotStarted);
        fake.leave_sent_text(None);
        let Outcome::Done { events, .. } = carry_out_here(&mut part, &tell, &w, 0) else {
            panic!("message {number} did not settle")
        };
        assert!(
            matches!(events.as_slice(), [Event::MessageNotHeard { message, why, .. }]
            if *message == number && why.contains("input box")),
            "{number}: {events:?}"
        );
        for event in &events {
            w.apply(event);
        }
        assert!(part.problem().unwrap().contains("message stays unsent"));
        let m = w.message(&issue(), number).unwrap();
        assert!(m.heard_by.is_none() && m.not_heard.is_some(), "{number}");
        let text = temet_work_core::text::questions(&w.issues[&issue()], None);
        assert!(
            text.contains(expected) && text.contains("input box"),
            "{number}: {text}"
        );
        assert!(
            !w.issues[&issue()].peers.waits_for(Role::Reviewer),
            "{number}"
        );
        assert!(
            !w.issues[&issue()].peers.waits_for(Role::Author),
            "{number}"
        );
        assert!(w.unheard(&issue(), Role::Author).is_empty());
        carry_out_here(&mut part, &tell, &w, 1);
        let later = due_here(&mut part, &w, 10 * SEND_AGAIN_MS);
        assert_eq!(
            (fake.send_attempts(), sends(&fake), enters(&fake)),
            (1, 1, deliver::ENTERS),
            "{number}"
        );
        assert_eq!(part.waiting(), 0);
        assert!(
            later.events.iter().all(|e| !matches!(
                e,
                Event::MessageHeard { .. } | Event::MessageNotHeard { .. }
            )),
            "{number}"
        );
    }
}

#[test]
fn an_enter_that_fails_after_the_send_types_nothing_again() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    fake.show_input(&TerminalId(T1.into()), Some(""));
    fake.answer_sends(Delivery::NotStarted);
    fake.leave_sent_text(None);
    fake.fail_enter(RunnerError::NotBuilt("pressing Enter on its own".into()));
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), told(&w));
    assert_eq!(sends(&fake), 1);
    assert_eq!(part.waiting(), 0);
    due_here(&mut part, &w, 10 * SEND_AGAIN_MS);
    assert_eq!(sends(&fake), 1);
}

#[test]
fn a_screen_read_that_fails_after_the_send_types_nothing_again() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    fake.show_input(&TerminalId(T1.into()), Some(""));
    fake.answer_sends(Delivery::NotStarted);
    fake.leave_sent_text(None);
    fake.fail_screens(RunnerError::Other("no answer within 10 s".into()), true);
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), delivered(&w));
    assert_eq!((sends(&fake), enters(&fake)), (1, 0));
    assert_eq!(part.waiting(), 0);
    due_here(&mut part, &w, 10 * SEND_AGAIN_MS);
    assert_eq!(sends(&fake), 1);
}

#[test]
fn a_screen_read_that_fails_before_the_send_sends_as_before() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    fake.fail_screens(RunnerError::Other("no answer within 10 s".into()), false);
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), delivered(&w));
    assert_eq!(sends(&fake), 1);
}

#[test]
fn a_terminal_gone_at_the_screen_read_types_nothing_and_ends_the_agent() {
    let mut w = world(true);
    let (mut part, mut fake) = started(&mut w);
    fake.fail_screens(RunnerError::Gone, false);
    assert_eq!(
        carry_out_here(&mut part, &fix(), &w, 0),
        Outcome::Done {
            events: vec![Event::AgentChanged {
                agent: AgentId::new("author-1"),
                state: AgentState::Ended,
                lost: false,
            }],
            effects: vec![],
        }
    );
    assert_eq!(typed(&fake), vec![]);
}

#[test]
fn a_screen_the_check_does_not_recognise_is_sent_to() {
    let mut w = world(true);
    let (mut part, fake) = started(&mut w);
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), delivered(&w));
    assert_eq!(sends(&fake), 1);
}

#[test]
fn an_agent_whose_runtime_has_no_check_is_sent_to_without_one() {
    let mut w = world(false);
    let (mut part, mut fake) = started(&mut w);
    fake.show_input(&TerminalId(T1.into()), Some("a person's draft"));
    assert_eq!(carry_out_here(&mut part, &fix(), &w, 0), delivered(&w));
    assert_eq!(sends(&fake), 1);
}

/// 27 November 2026 at `hh:mm` in UTC, the zone tests run in, in
/// milliseconds since 1970.
fn nov27(hh: i8, mm: i8) -> u64 {
    let ms = jiff::tz::TimeZone::UTC
        .to_zoned_datetime(jiff::civil::date(2026, 11, 27).at(hh, mm, 0, 0))
        .expect("a time")
        .timestamp()
        .as_millisecond();
    u64::try_from(ms).expect("after 1970")
}

/// The part's due at `now_ms`, with its events applied to `w`.
fn due_applied(part: &mut Runners, w: &mut World, now_ms: u64) -> Option<String> {
    for e in w.quota_events(now_ms) {
        w.apply_at(now_ms, &e);
    }
    let due = due_here(part, w, now_ms);
    for e in &due.events {
        w.apply_at(now_ms, e);
    }
    due.problem
}

#[test]
fn a_held_continue_is_no_problem_once_a_person_sends_the_box_and_the_agent_works() {
    let mut w = world(true);
    w.issues.get_mut(&issue()).unwrap().stage = temet_work_core::model::Stage::Working;
    let (mut part, mut fake) = started(&mut w);
    let t1 = TerminalId(T1.into());
    fake.end_in_error(&t1, "You've hit your 5-hour limit · resets 5:40pm");
    due_applied(&mut part, &mut w, nov27(16, 50));
    fake.show_input(&t1, Some("a person's draft"));
    let due = nov27(17, 41);
    let mut problem = None;
    for n in 0..u64::from(deliver::HOLD_POLLS) {
        problem = due_applied(&mut part, &mut w, due + ((1 << n) - 1) * SEND_AGAIN_MS);
    }
    assert_eq!(
        problem.as_deref(),
        Some(
            "author-1 on ankh#1: input box holds unsent text; automatic input checks paused after 3 holds; send the draft or restart the agent"
        ),
        "the continue was held each time"
    );
    assert_eq!(typed(&fake), vec![], "no continue was typed");

    fake.show_input(&t1, Some(""));
    fake.work(&t1);
    let after = due_applied(&mut part, &mut w, due + 3 * SEND_AGAIN_MS);
    assert_eq!(after, None, "the box was sent, so the hold is over");
    assert_eq!(
        typed(&fake),
        vec![],
        "and no continue follows the person's turn"
    );
}
