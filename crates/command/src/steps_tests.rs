use crate::command::Command;
use crate::command::Commands as _;
use crate::event::Event;
pub(crate) use crate::fixture::steps::{
    T0, body, claims, ended, feedback, imported, issue, machine, run, session_start, setup_start,
    start, start_in, started, world,
};
use crate::ids::{AgentId, GroupId, IssueId};
use crate::model::{
    ImportedStep, IssueStep, Role, STEP_BODY_BYTES, STEP_LEASE_MS, Stage, StepKind, StepResult,
};
use crate::sender::{Peer, Sender};
use crate::world::World;
use serde_json::{Value, json};

#[test]
fn starting_a_step_checks_the_machine_sender_stage_and_seat() {
    a_stages_start_is_refused_after_another_machines_a_recent_or_one_newer_than_the_client_read();
    a_start_is_refused_for_an_agent_an_unheld_issue_a_bad_seat_or_a_field_over_its_cap();
    seats_of_one_stage_start_their_own_steps_and_a_check_is_no_second_start();
}

pub fn a_stages_start_is_refused_after_another_machines_a_recent_or_one_newer_than_the_client_read()
{
    two_starts_of_one_stage_from_two_machines_give_one_step_and_one_refusal();
    a_start_within_a_minute_of_the_stages_last_is_refused_unless_again();
    a_start_is_refused_unless_the_stages_last_step_is_the_one_the_client_read();
}

fn two_starts_of_one_stage_from_two_machines_give_one_step_and_one_refusal() {
    let mut w = world();
    let six = issue("ankh", "6");
    let first = started(&mut w, &start(&six, "plan", "morpork", false));
    assert_eq!(first.step, 1);
    assert_eq!(first.machine, machine("morpork"));
    assert_eq!(first.started_ms, T0);
    assert_eq!(first.until_ms, Some(T0 + STEP_LEASE_MS));
    assert_eq!(first.result, None);
    w.clock.now_ms = T0 + 5_000;
    let why = run(&mut w, &start(&six, "plan", "pseudopolis", true)).expect_err("refused");
    assert!(why.contains("step 1"), "{why}");
    assert_eq!(w.steps_of(Some(&six), None, false), vec![first]);
}

fn a_start_within_a_minute_of_the_stages_last_is_refused_unless_again() {
    let mut w = world();
    let six = issue("ankh", "6");
    let one = started(&mut w, &start(&six, "plan", "morpork", false));
    run(
        &mut w,
        &Command::EndStep {
            issue: six.clone(),
            step: one.step,
            result: StepResult::Failed("the clacks went down".into()),
            expect: None,
        },
    )
    .expect("ended");
    w.clock.now_ms = T0 + 30_000;
    let why = run(&mut w, &start(&six, "plan", "morpork", false)).expect_err("refused");
    assert!(why.contains("step 1"), "{why}");
    assert!(why.contains("again"), "{why}");
    let two = started(&mut w, &start(&six, "plan", "morpork", true));
    assert_eq!((two.step, two.again), (2, true));
    let three = started(&mut w, &start(&six, "review", "morpork", false));
    assert_eq!(three.step, 3);
}

pub fn a_start_is_refused_for_an_agent_an_unheld_issue_a_bad_seat_or_a_field_over_its_cap() {
    an_agents_start_is_refused_and_so_is_an_issue_not_held_or_a_body_over_its_cap();
    a_step_keeps_a_body_as_large_as_a_stages_gathered_context();
    a_seat_is_refused_when_empty_or_too_long();
    a_brief_or_setup_field_over_its_limit_is_refused();
}

fn author(w: &mut World) {
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(issue("ankh", "6")),
        machine: machine("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
}

fn an_agents_start_is_refused_and_so_is_an_issue_not_held_or_a_body_over_its_cap() {
    let mut w = world();
    let six = issue("ankh", "6");
    author(&mut w);
    let before = w.steps.clone();
    let why = w
        .check(
            Some(&AgentId::new("author-1")),
            &start(&six, "plan", "morpork", false),
        )
        .expect_err("refused");
    assert!(why.contains("author-1 is an agent"), "{why}");
    let unproven = Sender {
        by: None,
        proof: None,
        peer: Peer::NONE,
    };
    assert!(crate::sender::admit(&w, &unproven, &start(&six, "plan", "morpork", false)).is_err());
    let read = Command::Steps {
        before: None,
        issue: Some(six.clone()),
        project: None,
        open: false,
    };
    assert_eq!(crate::sender::admit(&w, &unproven, &read), Ok(()));
    assert!(!read.changes());

    let missing = start(&issue("ankh", "99"), "plan", "morpork", false);
    assert_eq!(
        run(&mut w, &missing).expect_err("refused"),
        "there is no issue ankh#99"
    );

    let big = Command::StartStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        agent: None,
        base: None,
        issue: six.clone(),
        stage: "plan".into(),
        seat: None,
        kind: StepKind::Session,
        machine: machine("morpork"),
        body: body(json!({"prompt": "x".repeat(STEP_BODY_BYTES)})),
        again: false,
        expect: None,
    };
    let bytes = STEP_BODY_BYTES + r#"{"prompt":""}"#.len();
    let why = run(&mut w, &big).expect_err("refused");
    assert!(why.contains(&bytes.to_string()), "{why}");
    assert_eq!(w.steps, before, "nothing kept");
}

fn a_step_keeps_a_body_as_large_as_a_stages_gathered_context() {
    let mut w = world();
    let six = issue("ankh", "6");
    let gathered = json!({"gathered": {"by_name": "x".repeat(132_000)}, "acted": {"text": "y"}});
    let step = ImportedStep {
        body: body(gathered.clone()),
        ..imported(1, "plan", 100)
    };
    let import = Command::ImportSteps {
        issue: six.clone(),
        machine: machine("morpork"),
        steps: vec![step],
    };
    assert!(
        matches!(run(&mut w, &import), Ok(Some(Event::StepsImported { .. }))),
        "imported"
    );
    let kept = w.steps_of(Some(&six), None, false);
    assert_eq!(Value::Object(kept[0].body.clone()), gathered);
}

fn a_start_is_refused_unless_the_stages_last_step_is_the_one_the_client_read() {
    let mut w = world();
    let six = issue("ankh", "6");
    let with = |expect: u32, again: bool| {
        let mut c = start(&six, "plan", "morpork", again);
        if let Command::StartStep { expect: e, .. } = &mut c {
            *e = Some(expect);
        }
        c
    };
    let one = started(&mut w, &with(0, false));
    run(
        &mut w,
        &Command::EndStep {
            issue: six.clone(),
            step: one.step,
            result: StepResult::Stopped(()),
            expect: None,
        },
    )
    .expect("ended");
    started(&mut w, &start(&six, "review", "morpork", false));
    let steps = w.steps.clone();
    let why = run(&mut w, &with(0, true)).expect_err("refused");
    assert_eq!(why, "the last step of stage plan on ankh#6 is 1, not 0");
    assert_eq!(w.steps, steps, "a refused start changes nothing");
    assert_eq!(started(&mut w, &with(1, true)).step, 3);
}

fn end(w: &mut World, on: &IssueId, step: u32) {
    run(
        w,
        &Command::EndStep {
            issue: on.clone(),
            step,
            result: StepResult::Stopped(()),
            expect: None,
        },
    )
    .expect("ended");
}

pub fn seats_of_one_stage_start_their_own_steps_and_a_check_is_no_second_start() {
    two_seats_of_one_stage_each_start_a_step_and_a_seat_starts_one_at_a_time();
    a_stages_check_is_no_second_start_of_its_session();
}

fn two_seats_of_one_stage_each_start_a_step_and_a_seat_starts_one_at_a_time() {
    let mut w = world();
    let six = issue("ankh", "6");
    let one = started(
        &mut w,
        &start_in(&six, "review", Some("reviewer-1"), StepKind::Session, None),
    );
    let two = started(
        &mut w,
        &start_in(&six, "review", Some("reviewer-2"), StepKind::Session, None),
    );
    assert_eq!((one.step, two.step), (1, 2));
    assert_eq!(two.stage, "review");
    assert_eq!(two.seat.as_deref(), Some("reviewer-2"));
    w.clock.now_ms = T0 + 5_000;
    let mut again = start_in(&six, "review", Some("reviewer-2"), StepKind::Session, None);
    if let Command::StartStep { again: a, .. } = &mut again {
        *a = true;
    }
    let why = run(&mut w, &again).expect_err("refused");
    assert!(
        why.contains("step 2 (review, seat reviewer-2 on ankh#6"),
        "{why}"
    );
    end(&mut w, &six, 1);
    end(&mut w, &six, 2);
    w.clock.now_ms = T0 + STEP_LEASE_MS;
    let why = run(
        &mut w,
        &start_in(
            &six,
            "review",
            Some("reviewer-1"),
            StepKind::Session,
            Some(2),
        ),
    )
    .expect_err("refused");
    assert_eq!(
        why,
        "the last step of stage review, seat reviewer-1 on ankh#6 is 1, not 2"
    );
    let three = started(
        &mut w,
        &start_in(
            &six,
            "review",
            Some("reviewer-1"),
            StepKind::Session,
            Some(1),
        ),
    );
    assert_eq!(three.step, 3);
}

fn a_stages_check_is_no_second_start_of_its_session() {
    let mut w = world();
    let six = issue("ankh", "6");
    started(
        &mut w,
        &start_in(&six, "implement", None, StepKind::Session, None),
    );
    let check = started(
        &mut w,
        &start_in(&six, "implement", None, StepKind::Command, Some(0)),
    );
    assert_eq!(
        (check.step, check.kind, check.seat),
        (2, StepKind::Command, None)
    );
    end(&mut w, &six, 2);
    w.clock.now_ms = T0 + STEP_LEASE_MS;
    let why = run(
        &mut w,
        &start_in(&six, "implement", None, StepKind::Command, Some(0)),
    )
    .expect_err("refused");
    assert_eq!(
        why,
        "the last step of stage implement on ankh#6, of its command steps, is 2, not 0"
    );
}

fn a_seat_is_refused_when_empty_or_too_long() {
    let mut w = world();
    let six = issue("ankh", "6");
    let why = run(
        &mut w,
        &start_in(&six, "review", Some(""), StepKind::Session, None),
    )
    .expect_err("refused");
    assert!(why.contains("not empty"), "{why}");
    let long = "r".repeat(crate::model::STEP_SEAT_CHARS + 1);
    let why = run(
        &mut w,
        &start_in(&six, "review", Some(&long), StepKind::Session, None),
    )
    .expect_err("refused");
    assert!(why.contains("at most 64 characters"), "{why}");
    let mut empty = imported(1, "review", 100);
    empty.seat = Some(String::new());
    let why = run(
        &mut w,
        &Command::ImportSteps {
            issue: six.clone(),
            machine: machine("morpork"),
            steps: vec![empty],
        },
    )
    .expect_err("refused");
    assert!(
        why.contains("step 1 from morpork") && why.contains("not empty"),
        "{why}"
    );
    assert!(
        w.steps.is_empty(),
        "a refused start or import keeps no step"
    );
}

fn a_brief_or_setup_field_over_its_limit_is_refused() {
    let mut w = world();
    let six = issue("ankh", "6");
    let Command::StartStep { .. } = setup_start(&six, "plan", "x") else {
        unreachable!()
    };
    let mut command = setup_start(&six, "plan", "x");
    if let Command::StartStep { session, .. } = &mut command {
        *session = Some("s".repeat(101));
    }
    let why = run(&mut w, &command).expect_err("refused");
    assert!(why.contains("session"), "{why}");
}

#[test]
fn a_steps_outcome_and_feedback_are_counted_and_kept_where_this_daemon_keeps_the_steps() {
    a_steps_outcome_counts_runs_of_its_stage_whatever_the_seats();
    sessions_and_outcomes_due_are_listed_only_where_this_daemon_keeps_the_steps();
    a_steps_outcome_counts_its_issues_steps();
}

pub fn a_steps_outcome_counts_runs_of_its_stage_whatever_the_seats() {
    let seven = issue("ankh", "7");
    let mut w = world();
    let steps = [
        ("plan", None),
        ("plan-review", Some("reviewer-1")),
        ("plan-review", Some("reviewer-2")),
        ("plan", None),
        ("plan-review", Some("reviewer-1")),
        ("plan-review", Some("reviewer-2")),
        ("plan-review", Some("arbiter")),
        ("plan", None),
        ("plan-review", Some("reviewer-1")),
        ("plan-review", Some("reviewer-2")),
    ];
    for (n, (stage, seat)) in steps.into_iter().enumerate() {
        w.clock.now_ms = T0 + n as u64 * 60_000;
        let mut command = session_start(&seven, stage, &format!("c1b2c3d{n}"));
        if let Command::StartStep { seat: s, .. } = &mut command {
            *s = seat.map(Into::into);
        }
        let number = started(&mut w, &command).step;
        ended(
            &mut w,
            &seven,
            number,
            StepResult::Note(format!("0193a1b2-7c3d-7e4f-8a5b-00000000001{n}")),
        );
    }
    let all: Vec<IssueStep> = w.steps_on(&seven).cloned().collect();
    let run = |n: usize| {
        let o = w.step_outcome(&all[n]);
        (o.stage_round, o.stage_ran_again)
    };
    assert_eq!(run(1), (1, true));
    assert_eq!(run(2), (1, true));
    assert_eq!(run(6), (2, true));
    assert_eq!(run(9), (3, false));
    assert_eq!(run(7), (1, false));
    assert_eq!(run(0), (1, false));
    w.apply(&Event::SettingSet {
        scope: crate::settings::Scope::Project(seven.project.clone()),
        role: None,
        key: crate::flow::FLOW_SETTING.into(),
        value: crate::settings::Value::Text(crate::flow::tests::PARALLEL.into()),
        by: "person".into(),
    });
    let mut parallel = Vec::new();
    for (n, stage) in [
        "implement",
        "security",
        "review",
        "security",
        "review",
        "implement",
        "security",
        "review",
        "merge",
        "security",
        "implement",
        "review",
    ]
    .into_iter()
    .enumerate()
    {
        if n == 10 {
            w.issues.get_mut(&seven).unwrap().stage = Stage::Working;
            w.apply(&Event::Moved {
                issue: seven.clone(),
                stage: Stage::Ready,
            });
        }
        w.clock.now_ms += 60_000;
        let step = started(&mut w, &start(&seven, stage, "morpork", true));
        ended(&mut w, &seven, step.step, StepResult::Done(()));
        parallel.push(step);
    }
    assert_eq!(
        parallel
            .iter()
            .map(|s| w.step_outcome(s).stage_round)
            .collect::<Vec<_>>(),
        [1, 1, 1, 1, 1, 1, 2, 2, 1, 2, 2, 3]
    );
}

pub fn sessions_and_outcomes_due_are_listed_only_where_this_daemon_keeps_the_steps() {
    let six = issue("ankh", "6");
    let mut w = world();
    started(&mut w, &session_start(&six, "plan", "a1b2c3d4"));
    ended(&mut w, &six, 1, StepResult::Stopped(()));
    started(&mut w, &session_start(&six, "review", "e5f6a7b8"));
    started(&mut w, &session_start(&six, "implement", "c9d0e1f2"));
    ended(
        &mut w,
        &six,
        3,
        StepResult::Failed("the clacks went down".into()),
    );
    w.apply(&Event::StepFeedback {
        issue: six.clone(),
        step: 3,
        feedback: feedback(T0),
    });
    started(&mut w, &start(&six, "check", "morpork", true));
    ended(&mut w, &six, 4, StepResult::Stopped(()));
    let numbers = |steps: Vec<&IssueStep>| steps.iter().map(|s| s.step).collect::<Vec<_>>();
    assert_eq!(numbers(w.sessions_to_read().collect()), vec![1]);
    assert_eq!(numbers(w.outcomes_to_send().collect()), Vec::<u32>::new());
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: six.clone(),
        title: "The lamp on Treacle Mine Road 6".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: true,
    });
    assert_eq!(numbers(w.outcomes_to_send().collect()), vec![1, 3]);
    w.apply(&Event::StepOutcomeSent {
        issue: six.clone(),
        step: 1,
        sent: crate::model::OutcomeSent {
            at_ms: T0,
            failed: None,
        },
    });
    assert_eq!(numbers(w.outcomes_to_send().collect()), vec![3]);
    w.claims = Some(claims("carrot", &[], "vimes"));
    assert_eq!(numbers(w.sessions_to_read().collect()), Vec::<u32>::new());
    assert_eq!(numbers(w.outcomes_to_send().collect()), Vec::<u32>::new());
}

pub fn a_steps_outcome_counts_its_issues_steps() {
    let seven = issue("ankh", "7");
    let mut w = world();
    for (n, stage) in ["plan", "plan-review", "plan", "plan-review", "implement"]
        .into_iter()
        .enumerate()
    {
        w.clock.now_ms = T0 + n as u64 * 60_000;
        let number = u32::try_from(n + 1).expect("small");
        if n == 2 {
            w.issues.get_mut(&seven).unwrap().stage = Stage::Refining;
            w.apply(&Event::Moved {
                issue: seven.clone(),
                stage: Stage::New,
            });
        }
        started(
            &mut w,
            &session_start(&seven, stage, &format!("a1b2c3d{n}")),
        );
        let result = if n == 4 {
            StepResult::Failed("the clacks went down".into())
        } else {
            StepResult::Note(format!("0193a1b2-7c3d-7e4f-8a5b-00000000000{n}"))
        };
        ended(&mut w, &seven, number, result);
    }
    let steps: Vec<IssueStep> = w.steps_on(&seven).cloned().collect();
    let first = w.step_outcome(&steps[0]);
    assert_eq!(first.stage_round, 1);
    assert!(first.stage_ran_again);
    assert_eq!(
        first.stages,
        [("implement", 1), ("plan", 2), ("plan-review", 2)]
            .map(|(s, n)| (s.to_string(), n))
            .into()
    );
    assert_eq!((first.run_again, first.unfinished), (5, 1));
    assert_eq!(first.loop_counts, None);
    let third = w.step_outcome(&steps[2]);
    assert_eq!((third.stage_round, third.stage_ran_again), (2, false));
    author(&mut w);
    started(
        &mut w,
        &session_start(&issue("ankh", "6"), "plan", "b1b2c3d4"),
    );
    let six: Vec<IssueStep> = w.steps_on(&issue("ankh", "6")).cloned().collect();
    let counts = w.step_outcome(&six[1]).loop_counts.expect("the loop's");
    assert_eq!(
        (counts.merged, counts.review_rounds, counts.send_backs),
        (false, 0, 0)
    );
}
