use serde_json::{Map, Value, json};

use crate::claims::Claims;
use crate::command::{Command, Request};
use crate::event::Event;
use crate::host::Host;
use crate::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
use crate::model::{
    ImportedStep, IssueStep, Role, STEP_BODY_BYTES, STEP_LEASE_MS, StepKind, StepRef, StepResult,
    WasStep,
};
use crate::reply::{Reply, news};
use crate::sender::{Peer, Sender};
use crate::stream::Stream;
use crate::world::World;

const T0: u64 = 1_764_770_000_000;

fn issue(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

fn machine(name: &str) -> MachineId {
    MachineId::new(name)
}

/// Issues 6 and 7 of ankh and 1 of quirm, synced, with author-1 on ankh#6,
/// and the clock at `T0`.
fn world() -> World {
    let mut events = Vec::new();
    for (project, key) in [("ankh", "6"), ("ankh", "7"), ("quirm", "1")] {
        events.push(Event::IssueSynced {
            issue: issue(project, key),
            title: format!("The lamp on Treacle Mine Road {key}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            closed: false,
        });
    }
    events.push(Event::AgentStarted {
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
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let mut w = World::replay(&events).0;
    w.clock.now_ms = T0;
    w
}

fn body(v: Value) -> Map<String, Value> {
    v.as_object().cloned().expect("an object")
}

fn start(on: &IssueId, stage: &str, from: &str, again: bool) -> Command {
    Command::StartStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        issue: on.clone(),
        stage: stage.into(),
        seat: None,
        kind: StepKind::Session,
        machine: machine(from),
        body: body(json!({"prompt": "Sam Vimes walks the beat", "tab": 3})),
        again,
        expect: None,
    }
}

/// Runs `command` from a person on `w`, applying the event it makes, if any.
fn run(w: &mut World, command: &Command) -> Result<Option<Event>, String> {
    let event = w.check(None, command)?;
    if let Some(e) = &event {
        w.apply(e);
    }
    Ok(event)
}

fn started(w: &mut World, command: &Command) -> IssueStep {
    match run(w, command).expect("taken") {
        Some(Event::StepStarted { step }) => step,
        other => panic!("{other:?}"),
    }
}

#[test]
fn two_starts_of_one_stage_from_two_machines_give_one_step_and_one_refusal() {
    let mut w = world();
    let six = issue("ankh", "6");
    let first = started(&mut w, &start(&six, "plan", "morpork", false));
    assert_eq!(first.step, 1);
    assert_eq!(first.machine, machine("morpork"));
    assert_eq!(first.started_ms, T0);
    assert_eq!(first.until_ms, Some(T0 + STEP_LEASE_MS));
    assert_eq!(first.result, None);
    // The second machine, a few seconds on and with again set, is refused
    // while the first step holds its lease, and is told which step it is.
    w.clock.now_ms = T0 + 5_000;
    let why = run(&mut w, &start(&six, "plan", "pseudopolis", true)).expect_err("refused");
    assert!(why.contains("step 1"), "{why}");
    assert_eq!(w.steps_of(Some(&six), None, false), vec![first]);
}

#[test]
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
    // Another stage is not in the way, and a minute on the stage starts again.
    let three = started(&mut w, &start(&six, "review", "morpork", false));
    assert_eq!(three.step, 3);
}

#[test]
fn ids_follow_on_per_issue() {
    let mut w = world();
    let six = issue("ankh", "6");
    let seven = issue("ankh", "7");
    let numbers: Vec<(String, u32)> = [
        (&six, "plan"),
        (&six, "build"),
        (&seven, "plan"),
        (&six, "review"),
        (&seven, "build"),
    ]
    .into_iter()
    .map(|(on, stage)| {
        let s = started(&mut w, &start(on, stage, "morpork", false));
        (s.issue.to_string(), s.step)
    })
    .collect();
    assert_eq!(
        numbers,
        vec![
            ("ankh#6".into(), 1),
            ("ankh#6".into(), 2),
            ("ankh#7".into(), 1),
            ("ankh#6".into(), 3),
            ("ankh#7".into(), 2),
        ]
    );
}

#[test]
fn a_change_to_one_field_keeps_the_others_and_applies_after_the_end() {
    let mut w = world();
    let six = issue("ankh", "6");
    let one = started(&mut w, &start(&six, "plan", "morpork", false));
    let change = |set: Value| Command::ChangeStep {
        issue: six.clone(),
        step: one.step,
        set: body(set),
        expect: None,
    };
    let Some(Event::StepChanged { step }) =
        run(&mut w, &change(json!({"stale": true}))).expect("taken")
    else {
        panic!("no change")
    };
    assert_eq!(
        Value::Object(step.body.clone()),
        json!({"prompt": "Sam Vimes walks the beat", "tab": 3, "stale": true})
    );
    // `null` removes a field; the same set again changes nothing.
    run(&mut w, &change(json!({"tab": null}))).expect("taken");
    assert_eq!(
        run(&mut w, &change(json!({"tab": null}))).expect("taken"),
        None
    );
    w.clock.now_ms = T0 + 10_000;
    run(
        &mut w,
        &Command::EndStep {
            issue: six.clone(),
            step: one.step,
            result: StepResult::Note("0193a0c4-5b6e-7f00-8000-000000000001".into()),
            expect: None,
        },
    )
    .expect("ended");
    run(&mut w, &change(json!({"acted": true}))).expect("taken");
    let kept = &w.steps_of(Some(&six), None, false)[0];
    assert_eq!(
        Value::Object(kept.body.clone()),
        json!({"prompt": "Sam Vimes walks the beat", "stale": true, "acted": true})
    );
    assert_eq!(kept.ended_ms, Some(T0 + 10_000));
    assert_eq!(
        kept.result,
        Some(StepResult::Note(
            "0193a0c4-5b6e-7f00-8000-000000000001".into()
        ))
    );
    // It ends once: the same result again changes nothing, another is refused.
    let end = |result| Command::EndStep {
        issue: six.clone(),
        step: one.step,
        result,
        expect: None,
    };
    assert_eq!(
        run(&mut w, &end(kept.result.clone().expect("a result"))).expect("taken"),
        None
    );
    let why = run(&mut w, &end(StepResult::Stopped(()))).expect_err("refused");
    assert!(why.contains("step 1"), "{why}");
}

#[test]
fn a_step_not_renewed_for_three_minutes_ends_as_lost() {
    let mut w = world();
    let six = issue("ankh", "6");
    let seven = issue("ankh", "7");
    let kept = started(&mut w, &start(&six, "plan", "morpork", false));
    let left = started(&mut w, &start(&seven, "plan", "morpork", false));
    assert_eq!(w.step_due_ms(T0), Some(T0 + STEP_LEASE_MS));
    // Two minutes on, the machine renews ankh#6's step only.
    let renew = Command::RenewSteps {
        machine: machine("morpork"),
        steps: vec![StepRef {
            issue: six.clone(),
            step: kept.step,
        }],
    };
    assert_eq!(run(&mut w, &renew).expect("taken"), None, "no event");
    let text = w
        .renew_steps(
            T0 + 120_000,
            &machine("morpork"),
            &[StepRef {
                issue: six.clone(),
                step: kept.step,
            }],
        )
        .expect("renewed");
    assert!(text.contains("ankh#6 step 1"), "{text}");
    // In memory only: the step's record keeps the lease of its start.
    assert_eq!(w.steps[&(six.clone(), kept.step)], kept);
    assert_eq!(
        w.steps_of(Some(&six), None, false)[0].until_ms,
        Some(T0 + 120_000 + STEP_LEASE_MS)
    );
    assert!(w.lapsed_steps(T0 + STEP_LEASE_MS - 1).is_empty());
    let lapsed = w.lapsed_steps(T0 + STEP_LEASE_MS);
    let mut lost = left.clone();
    lost.ended_ms = Some(T0 + STEP_LEASE_MS);
    lost.result = Some(StepResult::Lost(()));
    lost.version = 2;
    assert_eq!(lapsed, vec![Event::StepLost { step: lost.clone() }]);
    for e in &lapsed {
        w.apply(e);
    }
    assert_eq!(w.steps_of(Some(&seven), None, false), vec![lost]);
    // The lost step is in no one's way: the stage starts again.
    w.clock.now_ms = T0 + STEP_LEASE_MS;
    assert_eq!(
        started(&mut w, &start(&seven, "plan", "morpork", false)).step,
        2
    );
    // The renewed step lapses three minutes after its renewal.
    assert!(w.lapsed_steps(T0 + 120_000 + STEP_LEASE_MS - 1).is_empty());
    assert_eq!(w.lapsed_steps(T0 + 120_000 + STEP_LEASE_MS).len(), 1);
}

#[test]
fn a_renewal_from_another_machine_or_of_an_ended_step_renews_nothing() {
    let mut w = world();
    let six = issue("ankh", "6");
    let one = started(&mut w, &start(&six, "plan", "morpork", false));
    let r = [StepRef {
        issue: six.clone(),
        step: one.step,
    }];
    let why = w
        .renew_steps(T0 + 60_000, &machine("pseudopolis"), &r)
        .expect_err("refused");
    assert!(why.contains("runs on morpork"), "{why}");
    assert_eq!(
        w.steps_of(Some(&six), None, false)[0].until_ms,
        one.until_ms
    );
    let why = w
        .renew_steps(
            T0,
            &machine("morpork"),
            &[StepRef {
                issue: six.clone(),
                step: 9,
            }],
        )
        .expect_err("refused");
    assert!(why.contains("there is no step 9"), "{why}");
    // One it renews, with what it did not: the renewal is taken.
    let text = w
        .renew_steps(
            T0 + 60_000,
            &machine("morpork"),
            &[
                r[0].clone(),
                StepRef {
                    issue: six,
                    step: 9,
                },
            ],
        )
        .expect("renewed");
    assert!(text.contains("there is no step 9"), "{text}");
}

fn imported(step: u32, stage: &str, started_ms: u64) -> ImportedStep {
    ImportedStep {
        step,
        stage: stage.into(),
        seat: None,
        kind: StepKind::Command,
        started_ms,
        ended_ms: Some(started_ms + 1_000),
        result: Some(StepResult::Note(format!(
            "0193a0c4-5b6e-7f00-8000-{started_ms:012}"
        ))),
        body: body(json!({"from": stage})),
    }
}

#[test]
fn two_machines_imports_with_colliding_ids_end_numbered_in_started_order() {
    let mut w = world();
    let six = issue("ankh", "6");
    let import = |from: &str, steps| Command::ImportSteps {
        issue: six.clone(),
        machine: machine(from),
        steps,
    };
    run(
        &mut w,
        &import(
            "morpork",
            vec![imported(1, "plan", 100), imported(2, "build", 300)],
        ),
    )
    .expect("taken");
    let Some(Event::StepsImported { steps, .. }) = run(
        &mut w,
        &import(
            "pseudopolis",
            vec![imported(1, "review", 200), imported(2, "merge", 400)],
        ),
    )
    .expect("taken") else {
        panic!("no import")
    };
    let order = |steps: &[IssueStep]| -> Vec<(u32, String, String, u32)> {
        steps
            .iter()
            .map(|s| {
                let was = s.was.clone().expect("imported");
                (s.step, s.stage.clone(), was.machine.to_string(), was.step)
            })
            .collect()
    };
    let want = vec![
        (1, "plan".to_string(), "morpork".to_string(), 1),
        (2, "review".to_string(), "pseudopolis".to_string(), 1),
        (3, "build".to_string(), "morpork".to_string(), 2),
        (4, "merge".to_string(), "pseudopolis".to_string(), 2),
    ];
    assert_eq!(order(&steps), want);
    assert_eq!(order(&w.steps_of(Some(&six), None, false)), want);
    // The same machine sent again replaces its own steps and adds none.
    run(
        &mut w,
        &import(
            "morpork",
            vec![imported(1, "plan", 100), imported(2, "build", 300)],
        ),
    )
    .expect("taken");
    assert_eq!(order(&w.steps_of(Some(&six), None, false)), want);
    // An imported step is no lease: a stage starts on the issue, as step 5.
    assert_eq!(
        started(&mut w, &start(&six, "plan", "morpork", false)).step,
        5
    );
}

#[test]
fn an_agents_start_is_refused_and_so_is_an_issue_not_held_or_a_body_over_its_cap() {
    let mut w = world();
    let six = issue("ankh", "6");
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
    assert!(
        w.admit(&unproven, &start(&six, "plan", "morpork", false))
            .is_err()
    );
    let read = Command::Steps {
        issue: Some(six.clone()),
        project: None,
        open: false,
    };
    assert_eq!(w.admit(&unproven, &read), Ok(()));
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
    assert!(w.steps.is_empty(), "nothing kept");
}

#[test]
fn a_step_keeps_a_body_as_large_as_a_stages_gathered_context() {
    let mut w = world();
    let six = issue("ankh", "6");
    // TemeT's largest on one issue: 132 KB, most of it the pieces it named.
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

#[test]
fn a_projects_open_steps_are_read_in_one_answer() {
    let mut w = world();
    for (project, key) in [("ankh", "6"), ("ankh", "7"), ("quirm", "1")] {
        started(
            &mut w,
            &start(&issue(project, key), "plan", "morpork", false),
        );
    }
    run(
        &mut w,
        &Command::EndStep {
            issue: issue("ankh", "7"),
            step: 1,
            result: StepResult::Stopped(()),
            expect: None,
        },
    )
    .expect("ended");
    let open = w.steps_of(None, Some(&ProjectId::new("ankh")), true);
    assert_eq!(
        open.iter().map(|s| s.issue.to_string()).collect::<Vec<_>>(),
        vec!["ankh#6"]
    );
    assert_eq!(
        w.steps_of(None, Some(&ProjectId::new("ankh")), false).len(),
        2
    );
    let both = Command::Steps {
        issue: Some(issue("ankh", "6")),
        project: Some(ProjectId::new("ankh")),
        open: false,
    };
    assert!(w.check(None, &both).is_err());
}

#[test]
fn the_steps_are_kept_as_objects_and_a_loaded_world_holds_them() {
    let mut w = world();
    started(
        &mut w,
        &start(&issue("ankh", "6"), "plan", "morpork", false),
    );
    let loaded = World::from_loaded(w.objects(), Default::default());
    assert_eq!(loaded.steps, w.steps);
}

#[test]
fn the_wire_forms_are_the_contracts() {
    let i = r#"{"project":"ankh","key":"6"}"#;
    for line in [
        format!(
            r#"{{"command":"start_step","issue":{i},"stage":"plan","kind":"session","machine":"morpork","body":{{"tab":3}},"again":false}}"#
        ),
        format!(
            r#"{{"command":"change_step","issue":{i},"step":2,"set":{{"stale":true,"tab":null}}}}"#
        ),
        format!(
            r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"note":"0193a0c4-5b6e-7f00-8000-000000000001"}}}}"#
        ),
        format!(r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"lost":null}}}}"#),
        format!(r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"stopped":null}}}}"#),
        format!(r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"failed":"why"}}}}"#),
        format!(
            r#"{{"command":"renew_steps","machine":"morpork","steps":[{{"issue":{i},"step":2}}]}}"#
        ),
        format!(r#"{{"command":"steps","issue":{i}}}"#),
        r#"{"command":"steps","project":"ankh","open":true}"#.to_string(),
        format!(
            r#"{{"command":"import_steps","issue":{i},"machine":"morpork","steps":[{{"step":4,"stage":"plan","kind":"command","started_ms":1,"ended_ms":null,"result":null,"body":{{}}}}]}}"#
        ),
    ] {
        let command: Command = serde_json::from_str(&line).expect(&line);
        assert_eq!(serde_json::to_string(&command).expect("json"), line);
    }
    let request: Request = serde_json::from_str(&format!(
        r#"{{"by":null,"command":{{"command":"start_step","issue":{i},"stage":"plan","kind":"command","machine":"morpork","body":{{}},"again":true}}}}"#
    ))
    .expect("a request");
    assert!(matches!(
        request.command,
        Command::StartStep { again: true, .. }
    ));

    let step = IssueStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        base: None,
        issue_text: None,
        corpus: None,
        feedback: None,
        outcome_sent: None,
        issue: issue("ankh", "6"),
        step: 2,
        stage: "plan".into(),
        seat: None,
        kind: StepKind::Session,
        machine: machine("morpork"),
        started_ms: 1,
        ended_ms: None,
        until_ms: Some(180_001),
        result: None,
        version: 1,
        again: false,
        was: Some(WasStep {
            machine: machine("pseudopolis"),
            step: 7,
        }),
        body: body(json!({"tab": 3})),
    };
    let reply = Reply::Steps {
        steps: vec![step.clone()],
    };
    let text = format!(
        r#"{{"reply":"steps","steps":[{{"issue":{i},"step":2,"stage":"plan","kind":"session","machine":"morpork","started_ms":1,"ended_ms":null,"until_ms":180001,"result":null,"version":1,"again":false,"was":{{"machine":"pseudopolis","step":7}},"body":{{"tab":3}}}}]}}"#
    );
    assert_eq!(serde_json::to_string(&reply).expect("json"), text);
    let back: Reply = serde_json::from_str(&text).expect("a reply");
    assert_eq!(back, reply);
    // A follower hears each step started, changed, ended or lost as the same
    // reply, with the step alone.
    for e in [
        Event::StepStarted { step: step.clone() },
        Event::StepChanged { step: step.clone() },
        Event::StepEnded { step: step.clone() },
        Event::StepLost { step: step.clone() },
    ] {
        assert_eq!(news(&e), Some(reply.clone()));
    }
    // And each import as every step of its issue.
    assert_eq!(
        news(&Event::StepsImported {
            issue: issue("ankh", "6"),
            steps: vec![step.clone()],
        }),
        Some(reply)
    );
}

#[test]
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
    // Another stage's step is not the plan stage's last.
    started(&mut w, &start(&six, "review", "morpork", false));
    let steps = w.steps.clone();
    let why = run(&mut w, &with(0, true)).expect_err("refused");
    assert_eq!(why, "the last step of stage plan on ankh#6 is 1, not 0");
    assert_eq!(w.steps, steps, "a refused start changes nothing");
    assert_eq!(started(&mut w, &with(1, true)).step, 3);
}

/// A start of `stage` in `seat` on `on`, of `kind`, reading `expect` as the
/// last step of that stage, seat and kind.
fn start_in(
    on: &IssueId,
    stage: &str,
    seat: Option<&str>,
    kind: StepKind,
    expect: Option<u32>,
) -> Command {
    Command::StartStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        issue: on.clone(),
        stage: stage.into(),
        seat: seat.map(str::to_string),
        kind,
        machine: machine("morpork"),
        body: Map::new(),
        again: false,
        expect,
    }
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

#[test]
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
    // A second start of reviewer-2 is refused while its step runs.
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
    // Once both end, each seat's last step is its own.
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

#[test]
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
    // A stale read of the check's steps is refused in the words TemeT knows.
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

#[test]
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

#[test]
fn a_change_or_an_end_is_refused_unless_the_step_is_at_the_version_the_client_read() {
    let mut w = world();
    let six = issue("ankh", "6");
    let one = started(&mut w, &start(&six, "plan", "morpork", false));
    assert_eq!(one.version, 1);
    let change = |expect: u64| Command::ChangeStep {
        issue: six.clone(),
        step: one.step,
        set: body(json!({"stale": true})),
        expect: Some(expect),
    };
    let Some(Event::StepChanged { step }) = run(&mut w, &change(1)).expect("taken") else {
        panic!("no change")
    };
    assert_eq!(step.version, 2);
    let steps = w.steps.clone();
    let why = run(&mut w, &change(1)).expect_err("refused");
    assert_eq!(why, "step 1 of ankh#6 is at version 2, not 1");
    let end = |expect: u64| Command::EndStep {
        issue: six.clone(),
        step: one.step,
        result: StepResult::Stopped(()),
        expect: Some(expect),
    };
    let why = run(&mut w, &end(1)).expect_err("refused");
    assert_eq!(why, "step 1 of ankh#6 is at version 2, not 1");
    assert_eq!(w.steps, steps, "a refused change or end changes nothing");
    let Some(Event::StepEnded { step }) = run(&mut w, &end(2)).expect("taken") else {
        panic!("no end")
    };
    assert_eq!(step.version, 3);
    // A renewal leaves the version; a loss moves it on.
    let two = started(&mut w, &start(&six, "review", "morpork", false));
    w.renew_steps(
        T0 + 60_000,
        &machine("morpork"),
        &[StepRef {
            issue: six.clone(),
            step: two.step,
        }],
    )
    .expect("renewed");
    assert_eq!(w.steps[&(six.clone(), two.step)].version, 1);
    let lost = w.lapsed_steps(T0 + 60_000 + STEP_LEASE_MS);
    assert!(
        matches!(&lost[..], [Event::StepLost { step }] if step.version == 2),
        "{lost:?}"
    );
}

/// The claims of a daemon named `daemon` that holds `mine`, with ankh#6 held
/// by `holder` when it is not among them.
fn claims(daemon: &str, mine: &[IssueId], holder: &str) -> Claims {
    let six = issue("ankh", "6");
    Claims {
        daemon: daemon.into(),
        issues: mine.iter().cloned().collect(),
        others: if mine.contains(&six) {
            Default::default()
        } else {
            [(Stream::Issue(six), holder.to_string())].into()
        },
        ..Claims::default()
    }
}

/// The events `host` logged in the batch its flush at `now_ms` hands out,
/// with when it is next called.
fn flushed(host: &mut Host, now_ms: u64) -> (Vec<Event>, Option<u64>) {
    let f = host.flush(now_ms).expect("flushed");
    (
        f.batch.events.into_iter().map(|(_, e)| e).collect(),
        f.next_ms,
    )
}

fn lost(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::StepLost { .. }))
        .count()
}

#[test]
fn the_lease_loop_is_called_when_a_lease_passes_and_loses_its_step_once() {
    let mut host = Host::new(world(), Vec::new());
    let six = issue("ankh", "6");
    let reply = host
        .step_command(T0, None, &start(&six, "plan", "morpork", false))
        .expect("a step command")
        .expect("logged");
    assert!(
        matches!(&reply, Reply::Steps { steps } if steps.len() == 1),
        "{reply:?}"
    );
    let (events, next) = flushed(&mut host, T0);
    assert!(
        matches!(&events[..], [Event::StepStarted { .. }]),
        "{events:?}"
    );
    assert_eq!(next, Some(T0 + STEP_LEASE_MS));
    let (events, _) = flushed(&mut host, T0 + STEP_LEASE_MS);
    assert_eq!(lost(&events), 1, "{events:?}");
    let (events, next) = flushed(&mut host, T0 + STEP_LEASE_MS + 1);
    assert_eq!(lost(&events), 0, "{events:?}");
    assert_eq!(next, None);
}

#[test]
fn a_daemon_that_gains_an_issues_claim_gives_its_open_steps_a_whole_lease() {
    let six = issue("ankh", "6");
    let renew = [StepRef {
        issue: six.clone(),
        step: 1,
    }];
    // Daemon a decides for ankh#6 and starts a step at T0.
    let mut a = Host::new(world(), Vec::new());
    a.set_claims(Some(claims("vimes", std::slice::from_ref(&six), "")));
    a.step_command(T0, None, &start(&six, "plan", "morpork", false))
        .expect("a step command")
        .expect("logged");
    let f = a.flush(T0).expect("flushed");
    let started: Vec<Event> = f.batch.events.into_iter().map(|(_, e)| e).collect();
    // Daemon b follows it, and refuses a renewal, naming the holder.
    let mut b = Host::new(world(), Vec::new());
    b.set_claims(Some(claims("carrot", &[], "vimes")));
    for e in &started {
        b.follow(T0, e).expect("followed");
    }
    let why = b
        .renew_steps(T0 + 60_000, &machine("morpork"), &renew)
        .expect_err("refused");
    assert!(why.contains("worked by vimes"), "{why}");
    // The machine renews with a every two minutes: in memory only, so no
    // batch writes the step's row.
    for m in [2, 4, 6, 8] {
        let at = T0 + m * 60_000;
        a.renew_steps(at, &machine("morpork"), &renew)
            .expect("renewed");
        let f = a.flush(at).expect("flushed");
        assert!(f.batch.events.is_empty(), "{:?}", f.batch.events);
        assert!(
            !f.batch
                .changes
                .put
                .contains_key(&crate::ObjectKey::Step(six.clone(), 1)),
            "a renewal writes no row"
        );
    }
    // At T0 + 10 min the claim moves to b, which loses no step and takes the
    // next renewal.
    let at = T0 + 10 * 60_000;
    b.set_claims(Some(claims("carrot", std::slice::from_ref(&six), "")));
    // A start sent before b's next flush sees the step its machine renewed
    // with a, though its record's lease passed seven minutes ago.
    refused_in_the_way(&mut b, at);
    let (events, next) = flushed(&mut b, at);
    assert_eq!(lost(&events), 0, "{events:?}");
    assert_eq!(next, Some(at + STEP_LEASE_MS));
    let text = b
        .renew_steps(at + 1_000, &machine("morpork"), &renew)
        .expect("renewed");
    assert!(text.contains("ankh#6 step 1"), "{text}");
    // A daemon that loads the world does the same.
    let loaded = World::from_loaded(b.world().objects(), Default::default());
    let mut c = Host::new(loaded, Vec::new());
    let (events, next) = flushed(&mut c, at + 20 * 60_000);
    assert_eq!(lost(&events), 0, "{events:?}");
    assert_eq!(next, Some(at + 20 * 60_000 + STEP_LEASE_MS));
    c.renew_steps(at + 21 * 60_000, &machine("morpork"), &renew)
        .expect("renewed");
    // And one that loads it again after a failed commit, before its flush.
    let reloaded = World::from_loaded(c.world().objects(), Default::default());
    c.reload(reloaded);
    refused_in_the_way(&mut c, at + 30 * 60_000);
}

/// Sends `host` a start of ankh#6's plan stage at `now_ms`, with again, and
/// checks it is refused for step 1, which runs.
fn refused_in_the_way(host: &mut Host, now_ms: u64) {
    let reply = host
        .step_command(
            now_ms,
            None,
            &start(&issue("ankh", "6"), "plan", "pseudopolis", true),
        )
        .expect("a step command")
        .expect("answered");
    assert!(
        matches!(&reply, Reply::Refused { why } if why.contains("step 1 ")),
        "{reply:?}"
    );
}

#[test]
fn a_daemon_that_does_not_decide_for_an_issue_neither_takes_nor_lapses_its_steps() {
    let six = issue("ankh", "6");
    let mut w = world();
    started(&mut w, &start(&six, "plan", "morpork", false));
    w.claims = Some(claims("carrot", &[], "vimes"));
    w.drop_undecided_leases();
    let why = run(&mut w, &start(&six, "review", "morpork", false)).expect_err("refused");
    assert_eq!(
        why,
        "ankh#6 is worked by vimes, which holds its claim: send this to that daemon"
    );
    let end = Command::EndStep {
        issue: six.clone(),
        step: 1,
        result: StepResult::Stopped(()),
        expect: None,
    };
    assert!(run(&mut w, &end).is_err());
    assert!(w.lapsed_steps(T0 + 10 * STEP_LEASE_MS).is_empty());
    // A paused daemon holds the claim and still decides nothing.
    let mut paused = claims("carrot", std::slice::from_ref(&six), "");
    paused.paused = Some("its claims went unrenewed".into());
    w.claims = Some(paused);
    let why = run(&mut w, &end).expect_err("refused");
    assert!(why.contains("decides nothing now"), "{why}");
    // Holding the claim, it takes them.
    w.claims = Some(claims("carrot", std::slice::from_ref(&six), ""));
    assert!(run(&mut w, &end).expect("taken").is_some());
}

#[test]
fn a_step_written_while_its_issues_events_wait_for_its_rows_is_refused() {
    let seven = issue("ankh", "7");
    let mut w = world();
    w.apply(&Event::IssueSynced {
        issue: seven.clone(),
        title: "The lamp on Treacle Mine Road 7".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        closed: true,
    });
    let mut host = Host::new(w, Vec::new());
    host.rows_left_in_store();
    host.handle(
        T0,
        Event::IssueSynced {
            issue: seven.clone(),
            title: "The lamp on Treacle Mine Road 7".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            closed: false,
        },
    )
    .expect("handled");
    assert!(host.wanted_rows().contains(&seven), "parked");
    let reply = host
        .step_command(T0, None, &start(&seven, "plan", "morpork", false))
        .expect("a step command")
        .expect("answered");
    assert!(
        matches!(&reply, Reply::Refused { why } if why.contains("wait for its rows")),
        "{reply:?}"
    );
}

#[test]
fn a_done_issues_steps_are_imported_and_changed_under_its_projects_holder_and_none_starts_there() {
    let seven = issue("ankh", "7");
    let ankh = ProjectId::new("ankh");
    let mut w = world();
    w.apply(&Event::IssueSynced {
        issue: seven.clone(),
        title: "The lamp on Treacle Mine Road 7".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        closed: true,
    });
    let import = Command::ImportSteps {
        issue: seven.clone(),
        machine: machine("morpork"),
        steps: vec![
            imported(1, "plan", 100),
            imported(2, "build", 300),
            ImportedStep {
                ended_ms: None,
                result: None,
                ..imported(3, "review", 500)
            },
        ],
    };
    // Another daemon holds the project, which covers its done issues.
    w.claims = Some(Claims {
        daemon: "carrot".into(),
        others: [(Stream::Project(ankh.clone()), "vimes".to_string())].into(),
        ..Claims::default()
    });
    let why = run(&mut w, &import).expect_err("held by vimes");
    assert!(
        why.contains("ankh#7 is worked by vimes, which holds its claim"),
        "{why}"
    );
    // Paused, the holder imports nothing.
    let mut held = Claims {
        daemon: "carrot".into(),
        projects: [ankh.clone()].into(),
        ..Claims::default()
    };
    held.paused_projects
        .insert(ankh.clone(), "an event this build cannot read".into());
    w.claims = Some(held.clone());
    let why = run(&mut w, &import).expect_err("paused");
    assert!(why.contains("paused ankh's work"), "{why}");
    // The holder imports them, though no daemon claims the issue.
    held.paused_projects.clear();
    w.claims = Some(held);
    assert!(
        matches!(run(&mut w, &import), Ok(Some(Event::StepsImported { .. }))),
        "imported"
    );
    assert_eq!(w.steps_of(Some(&seven), None, false).len(), 3);
    // The holder changes and ends them, as a client moving its files does.
    let change = Command::ChangeStep {
        issue: seven.clone(),
        step: 1,
        set: body(json!({"file": "ankh/7/1-plan.context.md"})),
        expect: None,
    };
    assert!(
        matches!(run(&mut w, &change), Ok(Some(Event::StepChanged { .. }))),
        "changed"
    );
    assert_eq!(
        w.steps_of(Some(&seven), None, false)[0].body["file"],
        json!("ankh/7/1-plan.context.md")
    );
    let end = Command::EndStep {
        issue: seven.clone(),
        step: 3,
        result: StepResult::Stopped(()),
        expect: None,
    };
    assert!(
        matches!(run(&mut w, &end), Ok(Some(Event::StepEnded { .. }))),
        "ended"
    );
    // Under another holder, a change is refused naming it.
    w.claims = Some(Claims {
        daemon: "carrot".into(),
        others: [(Stream::Project(ankh.clone()), "vimes".to_string())].into(),
        ..Claims::default()
    });
    let why = run(&mut w, &change).expect_err("held by vimes");
    assert!(why.contains("worked by vimes"), "{why}");
    w.claims = Some(Claims {
        daemon: "carrot".into(),
        projects: [ankh.clone()].into(),
        ..Claims::default()
    });
    // A stage starts on no done issue, which no daemon decides for.
    let why = run(&mut w, &start(&seven, "plan", "morpork", false)).expect_err("done");
    assert!(why.contains("does not hold the claim on ankh#7"), "{why}");
}

#[test]
fn an_import_gives_versions_above_any_the_issue_held_and_refuses_a_step_that_disagrees() {
    let mut w = world();
    let six = issue("ankh", "6");
    let import = |steps| Command::ImportSteps {
        issue: six.clone(),
        machine: machine("morpork"),
        steps,
    };
    run(&mut w, &import(vec![imported(1, "plan", 100)])).expect("taken");
    assert_eq!(w.steps[&(six.clone(), 1)].version, 1);
    run(
        &mut w,
        &Command::ChangeStep {
            issue: six.clone(),
            step: 1,
            set: body(json!({"acted": true})),
            expect: None,
        },
    )
    .expect("changed");
    assert_eq!(w.steps[&(six.clone(), 1)].version, 2);
    // Imported again, it is the import's record, at a version above 2, so
    // an `expect` read before the import never matches it.
    run(&mut w, &import(vec![imported(1, "plan", 100)])).expect("taken");
    assert_eq!(w.steps[&(six.clone(), 1)].version, 3);

    let steps = w.steps.clone();
    let mut no_end = imported(2, "build", 200);
    no_end.ended_ms = None;
    let why = run(&mut w, &import(vec![no_end])).expect_err("refused");
    assert!(why.contains("a result and no end"), "{why}");
    let mut no_stage = imported(2, "", 200);
    no_stage.stage = String::new();
    let why = run(&mut w, &import(vec![no_stage])).expect_err("refused");
    assert!(why.contains("names no stage"), "{why}");
    let mut not_a_note = imported(2, "build", 200);
    not_a_note.result = Some(StepResult::Note("the-lamp".into()));
    let why = run(&mut w, &import(vec![not_a_note])).expect_err("refused");
    assert!(why.contains("the-lamp is not one"), "{why}");
    assert_eq!(w.steps, steps, "a refused import changes nothing");
    // An end names a note by its uuid too.
    started(&mut w, &start(&six, "review", "morpork", false));
    let why = run(
        &mut w,
        &Command::EndStep {
            issue: six.clone(),
            step: 2,
            result: StepResult::Note("the-lamp".into()),
            expect: None,
        },
    )
    .expect_err("refused");
    assert!(why.contains("the-lamp is not one"), "{why}");
}

/// A step as its number, stage and the machine and number it was.
type Numbered = (u32, String, Option<(String, u32)>);

/// Each step of `w` on ankh#6 as its number, stage and where it was.
fn numbered(w: &World) -> Vec<Numbered> {
    w.steps_on(&issue("ankh", "6"))
        .map(|s| {
            (
                s.step,
                s.stage.clone(),
                s.was.as_ref().map(|w| (w.machine.to_string(), w.step)),
            )
        })
        .collect()
}

#[test]
fn an_import_after_a_live_start_is_put_after_it_and_numbers_nothing_again() {
    let mut w = world();
    let six = issue("ankh", "6");
    let import = |from: &str, steps| Command::ImportSteps {
        issue: six.clone(),
        machine: machine(from),
        steps,
    };
    run(&mut w, &import("morpork", vec![imported(1, "plan", 100)])).expect("taken");
    let live = started(&mut w, &start(&six, "build", "pseudopolis", false));
    assert_eq!(live.step, 2);
    // Morpork's import, the step it sent before with another, older one.
    let Some(Event::StepsImported { steps, .. }) = run(
        &mut w,
        &import(
            "morpork",
            vec![imported(1, "plan", 100), imported(0, "refine", 50)],
        ),
    )
    .expect("taken") else {
        panic!("no import")
    };
    let was = |m: &str, n: u32| Some((m.to_string(), n));
    let want = vec![
        (1, "plan".to_string(), was("morpork", 1)),
        (2, "build".to_string(), None),
        (3, "refine".to_string(), was("morpork", 0)),
    ];
    assert_eq!(numbered(&w), want);
    // The reply's import holds every step of the issue, the live one as it is.
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[1], w.steps[&(six.clone(), 2)]);
    assert!(w.steps[&(six.clone(), 2)].until_ms.is_some());
    // The same import again changes nothing.
    let all = w.steps.clone();
    assert_eq!(
        run(
            &mut w,
            &import(
                "morpork",
                vec![imported(1, "plan", 100), imported(0, "refine", 50)],
            ),
        )
        .expect("taken"),
        None
    );
    assert_eq!(w.steps, all);
    // Another machine's import goes after it, in the order its steps started.
    run(
        &mut w,
        &import(
            "quirm",
            vec![imported(4, "merge", 400), imported(3, "review", 300)],
        ),
    )
    .expect("taken");
    let mut want = want;
    want.push((4, "review".to_string(), was("quirm", 3)));
    want.push((5, "merge".to_string(), was("quirm", 4)));
    assert_eq!(numbered(&w), want);
    // The live step is still step 2, and its machine renews it as that.
    w.renew_steps(
        T0 + 60_000,
        &machine("pseudopolis"),
        &[StepRef {
            issue: six,
            step: 2,
        }],
    )
    .expect("renewed");
}

#[test]
fn an_import_that_numbers_a_step_again_gives_it_a_version_no_earlier_read_matches() {
    let mut w = world();
    let six = issue("ankh", "6");
    let import = |from: &str, steps| Command::ImportSteps {
        issue: six.clone(),
        machine: machine(from),
        steps,
    };
    run(&mut w, &import("morpork", vec![imported(1, "plan", 100)])).expect("taken");
    run(
        &mut w,
        &import("pseudopolis", vec![imported(1, "build", 200)]),
    )
    .expect("taken");
    // Morpork's step is changed once, so both are at version 2.
    run(
        &mut w,
        &Command::ChangeStep {
            issue: six.clone(),
            step: 1,
            set: body(json!({"acted": true})),
            expect: None,
        },
    )
    .expect("changed");
    let read: Vec<(u32, u64)> = w.steps_on(&six).map(|s| (s.step, s.version)).collect();
    assert_eq!(read, vec![(1, 2), (2, 2)]);
    // Quirm's earlier step moves morpork's to 2 and pseudopolis's to 3, each
    // at a version above every one read.
    run(&mut w, &import("quirm", vec![imported(1, "refine", 50)])).expect("taken");
    for s in w.steps_on(&six) {
        assert!(s.version > 2, "step {} at version {}", s.step, s.version);
    }
    for (step, version) in read {
        let why = run(
            &mut w,
            &Command::ChangeStep {
                issue: six.clone(),
                step,
                set: body(json!({"acted": true})),
                expect: Some(version),
            },
        )
        .expect_err("refused");
        assert!(why.contains(&format!("not {version}")), "{why}");
    }
}

#[test]
fn an_imported_open_step_holds_a_lease_and_ends_as_lost_when_not_renewed() {
    let mut w = world();
    let six = issue("ankh", "6");
    let mut open = imported(1, "plan", 100);
    open.ended_ms = None;
    open.result = None;
    let import = Command::ImportSteps {
        issue: six.clone(),
        machine: machine("morpork"),
        steps: vec![open],
    };
    run(&mut w, &import).expect("taken");
    assert_eq!(
        w.steps[&(six.clone(), 1)].until_ms,
        Some(T0 + STEP_LEASE_MS)
    );
    assert_eq!(w.steps_of(Some(&six), None, true).len(), 1);
    // The same import a minute on changes nothing, its lease too.
    w.clock.now_ms = T0 + 60_000;
    assert_eq!(run(&mut w, &import).expect("taken"), None);
    // While it holds, its stage's command does not start again; unrenewed,
    // it is lost.
    let why = run(
        &mut w,
        &start_in(&six, "plan", None, StepKind::Command, None),
    )
    .expect_err("refused");
    assert!(why.contains("step 1"), "{why}");
    let lapsed = w.lapsed_steps(T0 + STEP_LEASE_MS);
    assert!(
        matches!(&lapsed[..], [Event::StepLost { step }] if step.step == 1),
        "{lapsed:?}"
    );
}

#[test]
fn an_open_step_on_a_done_issue_ends_as_lost_under_its_projects_holder_alone() {
    let seven = issue("ankh", "7");
    let ankh = ProjectId::new("ankh");
    let mut w = world();
    w.apply(&Event::IssueSynced {
        issue: seven.clone(),
        title: "The lamp on Treacle Mine Road 7".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        closed: true,
    });
    let open = ImportedStep {
        ended_ms: None,
        result: None,
        ..imported(1, "plan", 100)
    };
    let import = Command::ImportSteps {
        issue: seven.clone(),
        machine: machine("morpork"),
        steps: vec![open],
    };
    run(&mut w, &import).expect("taken");
    let mut host = Host::new(w, Vec::new());
    // Another daemon holds the project: it ends the step, not this one.
    host.set_claims(Some(Claims {
        daemon: "carrot".into(),
        others: [(Stream::Project(ankh.clone()), "vimes".to_string())].into(),
        ..Claims::default()
    }));
    let (events, _) = flushed(&mut host, T0 + 2 * STEP_LEASE_MS);
    assert_eq!(lost(&events), 0);
    // Given the project, this daemon gives the step a whole lease, then
    // ends it as lost when its machine does not renew it.
    host.set_claims(Some(Claims {
        daemon: "carrot".into(),
        projects: [ankh].into(),
        ..Claims::default()
    }));
    let (events, _) = flushed(&mut host, T0 + 2 * STEP_LEASE_MS + 1);
    assert_eq!(lost(&events), 0);
    let (events, _) = flushed(&mut host, T0 + 3 * STEP_LEASE_MS + 1);
    assert_eq!(lost(&events), 1);
    assert!(host.world().steps_of(Some(&seven), None, true).is_empty());
}

#[test]
fn an_import_that_moves_a_renewed_step_moves_its_lease_with_it() {
    let six = issue("ankh", "6");
    let mut host = Host::new(world(), Vec::new());
    let import = |from: &str, step: ImportedStep| Command::ImportSteps {
        issue: six.clone(),
        machine: machine(from),
        steps: vec![step],
    };
    let mut open = imported(1, "plan", 100);
    open.ended_ms = None;
    open.result = None;
    let answer = |host: &mut Host, now_ms: u64, command: &Command| {
        host.step_command(now_ms, None, command)
            .expect("a step command")
            .expect("logged")
    };
    answer(&mut host, T0, &import("morpork", open));
    flushed(&mut host, T0);
    // Renewed at two minutes, its lease runs to five; its record says three.
    host.renew_steps(
        T0 + 120_000,
        &machine("morpork"),
        &[StepRef {
            issue: six.clone(),
            step: 1,
        }],
    )
    .expect("renewed");
    // Quirm's earlier step moves it to number 2.
    answer(
        &mut host,
        T0 + 150_000,
        &import("quirm", imported(7, "refine", 50)),
    );
    let w = host.world();
    assert_eq!(w.steps[&(six.clone(), 2)].stage, "plan");
    assert_eq!(
        w.steps[&(six.clone(), 2)].until_ms,
        Some(T0 + STEP_LEASE_MS)
    );
    assert_eq!(
        w.leases.of(&(six.clone(), 2)),
        Some(T0 + 120_000 + STEP_LEASE_MS)
    );
    assert_eq!(
        w.leases.of(&(six.clone(), 1)),
        None,
        "quirm's step has none"
    );
    // Past the record's lease and inside the renewed one, nothing is lost.
    let (events, _) = flushed(&mut host, T0 + 240_000);
    assert_eq!(lost(&events), 0, "{events:?}");
    assert!(host.world().steps[&(six, 2)].is_open());
}

#[test]
fn history_naming_an_issue_never_taken_in_asks_for_its_read_from_the_projects_tracker() {
    use crate::effect::Effect;

    let ankh = ProjectId::new("ankh");
    let mut w = world();
    w.apply(&Event::ProjectAdded {
        project: ankh.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    let nine = issue("ankh", "9");
    let import = |on: &IssueId| Command::ImportSteps {
        issue: on.clone(),
        machine: machine("morpork"),
        steps: vec![imported(1, "plan", 100)],
    };
    let note = Command::Note {
        issue: nine.clone(),
        id: "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b".into(),
        kind: "finding".into(),
        text: "The lamp was out before the watch came".into(),
        replaces: None,
        step: None,
    };
    let read = Some(Effect::ReadIssue {
        issue: nine.clone(),
    });
    let workflow = Command::SetWorkflow {
        issue: nine.clone(),
        stages: None,
        planned: false,
        runs: false,
        until: None,
        at_ms: 100,
        expect: None,
    };
    let agent = AgentId::new("author-1");
    assert_eq!(w.unread_issue(None, &import(&nine)), read);
    assert_eq!(w.unread_issue(None, &note), read);
    assert_eq!(w.unread_issue(None, &workflow), read, "a workflow set");
    assert_eq!(w.unread_issue(Some(&agent), &note), None, "an agent's");
    assert_eq!(
        w.unread_issue(None, &start(&nine, "plan", "morpork", false)),
        None,
        "a start"
    );
    assert_eq!(
        w.unread_issue(None, &import(&issue("ankh", "7"))),
        None,
        "known"
    );
    assert_eq!(
        w.unread_issue(None, &import(&issue("quirm", "2"))),
        None,
        "no tracker"
    );
    // Only the daemon that takes in the project's issues reads one, and not
    // while its work there is paused.
    let holds = Claims {
        daemon: "carrot".into(),
        projects: [ankh.clone()].into(),
        ..Claims::default()
    };
    w.claims = Some(holds.clone());
    assert_eq!(w.unread_issue(None, &import(&nine)), read);
    w.claims = Some(Claims {
        paused_projects: [(ankh.clone(), "Dorfl".to_string())].into(),
        ..holds
    });
    assert_eq!(w.unread_issue(None, &import(&nine)), None, "paused");
    w.claims = Some(Claims {
        daemon: "carrot".into(),
        others: [(Stream::Project(ankh), "vimes".to_string())].into(),
        ..Claims::default()
    });
    assert_eq!(w.unread_issue(None, &import(&nine)), None, "another's");
}

// A step's setup and its manifest (temet-work#385).

use crate::corpus::{self, Corpus, CorpusFile, Half, Side, Subject, Texts};
use crate::effect::Effect;
use crate::host::Outcome;
use crate::model::Agent;
use crate::records::text_key;
use crate::{IssueText, ObjectKey, Part};
use std::sync::{Arc, Mutex};

const DEFAULT_HEAD: &str = "c0ffee0000000000000000000000000000000000";
const ISSUE_TEXT: &str = "The Watch needs a new clock";
const NIGHT_MD: &str = "Sam Vimes writes the tests first";
const AGENTS_MD: &str = "Take names from Discworld";

/// A part that answers issue text, and a manifest read with one config file and
/// one work file, as the parts that read them would, and keeps what it was
/// offered.
struct Probe {
    offered: Arc<Mutex<Vec<Effect>>>,
    /// How many texts each read sent.
    sent: Arc<Mutex<Vec<usize>>>,
}

fn file_of(path: &str, text: &str) -> CorpusFile {
    CorpusFile {
        path: path.into(),
        sha256: corpus::hash_of(text.as_bytes()),
        size: text.len() as u64,
        kept: true,
    }
}

impl Part for Probe {
    fn id(&self) -> &'static str {
        "probe"
    }

    fn issue_text(&self, _: &World, _: &IssueId) -> Option<Result<IssueText, String>> {
        Some(Ok(IssueText {
            from: "the last sync".into(),
            text: ISSUE_TEXT.into(),
        }))
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, _: u64) -> Outcome {
        self.offered.lock().expect("lock").push(effect.clone());
        let Effect::ReadCorpus { ask } = effect else {
            return Outcome::NotMine;
        };
        let halves = [
            (Side::Config, "NIGHT.md", NIGHT_MD),
            (Side::Work, "AGENTS.md", AGENTS_MD),
        ];
        let mut events = Vec::new();
        let mut texts = Vec::new();
        for (side, path, text) in halves {
            let files = vec![file_of(path, text)];
            for f in corpus::unkept(world, &ask.project, &files) {
                texts.push((f.key(), text.to_string()));
            }
            events.push(Event::CorpusRead {
                subject: ask.subject.clone(),
                side,
                half: Half {
                    from: format!("the {} half", side.name()),
                    files,
                    why: None,
                },
            });
        }
        self.sent.lock().expect("lock").push(texts.len());
        let effects = if texts.is_empty() {
            Vec::new()
        } else {
            vec![Effect::KeepTexts {
                project: ask.project.clone(),
                texts: Texts(texts),
            }]
        };
        Outcome::Done { events, effects }
    }
}

type Probed = (Host, Arc<Mutex<Vec<Effect>>>, Arc<Mutex<Vec<usize>>>);

/// A host over `world()` with a probe, and the default branch of ankh read at
/// `DEFAULT_HEAD`.
fn probed() -> Probed {
    let mut w = world();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "fake".into(),
        name: "city/ankh".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: ProjectId::new("ankh"),
        commit: DEFAULT_HEAD.into(),
        text: None,
        briefs: Default::default(),
    });
    let offered = Arc::new(Mutex::new(Vec::new()));
    let sent = Arc::new(Mutex::new(Vec::new()));
    let probe = Probe {
        offered: offered.clone(),
        sent: sent.clone(),
    };
    (Host::new(w, vec![Box::new(probe)]), offered, sent)
}

fn setup_start(on: &IssueId, stage: &str, brief: &str) -> Command {
    let Command::StartStep {
        issue,
        stage,
        kind,
        machine,
        body,
        again,
        expect,
        ..
    } = start(on, stage, "morpork", false)
    else {
        unreachable!()
    };
    Command::StartStep {
        seat: None,
        issue,
        stage,
        kind,
        machine,
        body,
        again,
        expect,
        brief: Some(brief.into()),
        runtime: Some("night".into()),
        model: Some("deep".into()),
        effort: Some("high".into()),
        session: Some("vimes-1".into()),
    }
}

fn started_on(host: &mut Host, command: &Command) -> IssueStep {
    match host
        .step_command(T0, None, command)
        .expect("a step command")
        .expect("logged")
    {
        Reply::Steps { mut steps } => steps.remove(0),
        other => panic!("{other:?}"),
    }
}

/// The texts a batch puts, by key.
fn texts_put(host: &mut Host) -> std::collections::BTreeMap<String, String> {
    host.take_batch()
        .changes
        .put
        .into_iter()
        .filter_map(|(k, o)| match (k, o) {
            (ObjectKey::Text(_, key), crate::Object::Text(t)) => Some((key, t.text?)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_step_start_keeps_its_setup() {
    let (mut host, _, _) = probed();
    let six = issue("ankh", "6");
    let step = started_on(&mut host, &setup_start(&six, "plan", "Walk the beat"));
    assert_eq!(step.brief, Some(text_key("Walk the beat")));
    assert_eq!(step.runtime.as_deref(), Some("night"));
    assert_eq!(step.model.as_deref(), Some("deep"));
    assert_eq!(step.effort.as_deref(), Some("high"));
    assert_eq!(step.session.as_deref(), Some("vimes-1"));
    assert_eq!(step.base.as_deref(), Some(DEFAULT_HEAD));
    assert_eq!(step.issue_text, Some(text_key(ISSUE_TEXT)));
    // The reads of the two halves are applied, and the world's step holds them.
    let kept = &host.world().steps[&(six.clone(), step.step)];
    let corpus = kept.corpus.as_ref().expect("a manifest");
    assert_eq!(
        corpus.config.as_ref().map(|h| h.files.clone()),
        Some(vec![file_of("NIGHT.md", NIGHT_MD)])
    );
    assert_eq!(
        corpus.work.as_ref().map(|h| h.files.clone()),
        Some(vec![file_of("AGENTS.md", AGENTS_MD)])
    );
    // The first batch holds every text, whole, with the start.
    let texts = texts_put(&mut host);
    for text in ["Walk the beat", ISSUE_TEXT, NIGHT_MD, AGENTS_MD] {
        assert_eq!(texts.get(&text_key(text)).map(String::as_str), Some(text));
    }
    assert_eq!(texts.len(), 4, "{:?}", texts.keys());
}

#[test]
fn two_steps_with_one_brief_share_one_text() {
    let (mut host, _, _) = probed();
    let six = issue("ankh", "6");
    let one = started_on(&mut host, &setup_start(&six, "plan", "Walk the beat"));
    assert!(texts_put(&mut host).contains_key(&text_key("Walk the beat")));
    let two = started_on(&mut host, &setup_start(&six, "review", "Walk the beat"));
    assert_eq!(one.brief, two.brief);
    let second = texts_put(&mut host);
    assert!(
        !second.contains_key(&text_key("Walk the beat")),
        "{second:?}"
    );
    // Another brief is a text of its own.
    started_on(
        &mut host,
        &setup_start(&six, "arbitrate", "Walk another beat"),
    );
    let third = texts_put(&mut host);
    assert!(
        third.contains_key(&text_key("Walk another beat")),
        "{third:?}"
    );
}

#[test]
fn two_steps_that_loaded_one_file_share_one_text() {
    let (mut host, _, sent) = probed();
    let six = issue("ankh", "6");
    let one = started_on(&mut host, &setup_start(&six, "plan", "Walk the beat"));
    let first = texts_put(&mut host);
    assert_eq!(
        first.get(&text_key(NIGHT_MD)).map(String::as_str),
        Some(NIGHT_MD)
    );
    let two = started_on(&mut host, &setup_start(&six, "review", "Walk the beat"));
    let second = texts_put(&mut host);
    assert!(!second.contains_key(&text_key(NIGHT_MD)), "{second:?}");
    assert!(!second.contains_key(&text_key(AGENTS_MD)), "{second:?}");
    // The second read, filtered by `unkept`, sent nothing, and both manifests
    // name the file.
    assert_eq!(*sent.lock().expect("lock"), vec![2, 0]);
    let w = host.world();
    let names = |n: u32| -> Vec<String> {
        w.steps[&(six.clone(), n)]
            .corpus
            .as_ref()
            .map(Corpus::files)
            .into_iter()
            .flatten()
            .map(CorpusFile::key)
            .collect()
    };
    assert!(names(one.step).contains(&text_key(NIGHT_MD)));
    assert_eq!(names(one.step), names(two.step));
}

#[test]
fn a_daemon_that_holds_only_the_issue_keeps_its_texts() {
    let (mut host, _, _) = probed();
    let six = issue("ankh", "6");
    host.set_claims(Some(claims("vimes", std::slice::from_ref(&six), "")));
    started_on(&mut host, &setup_start(&six, "plan", "Walk the beat"));
    let batch = host.take_batch();
    let texts: Vec<&ObjectKey> = batch
        .changes
        .put
        .keys()
        .filter(|k| matches!(k, ObjectKey::Text(..)))
        .collect();
    assert_eq!(texts.len(), 4, "{texts:?}");
    assert!(
        !batch
            .writes()
            .contains(&Stream::Project(ProjectId::new("ankh"))),
        "{:?}",
        batch.writes()
    );
}

#[test]
fn a_step_start_and_its_manifest_start_no_agent() {
    let (mut host, offered, _) = probed();
    let six = issue("ankh", "6");
    started_on(&mut host, &setup_start(&six, "plan", "Walk the beat"));
    let offered = offered.lock().expect("lock");
    assert!(!offered.is_empty());
    assert!(
        offered
            .iter()
            .all(|e| matches!(e, Effect::ReadCorpus { ask }
            if matches!(&ask.subject, Subject::Step { issue, step: 1 } if *issue == six))),
        "{offered:?}"
    );
}

#[test]
fn a_step_with_no_runtime_reads_no_manifest() {
    let (mut host, offered, _) = probed();
    let six = issue("ankh", "6");
    let step = started_on(&mut host, &start(&six, "plan", "morpork", false));
    assert_eq!((step.brief, step.runtime, step.corpus), (None, None, None));
    assert_eq!(step.base.as_deref(), Some(DEFAULT_HEAD));
    assert!(offered.lock().expect("lock").is_empty());
}

#[test]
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

#[allow(dead_code)]
fn unused(_: Agent) {}

/// A start of a session step of `stage` on `on`, in the session `session`.
#[test]
fn a_steps_outcome_counts_runs_of_its_stage_whatever_the_seats() {
    // Three plan-review rounds: two reviewers in each, and an arbiter only in
    // the second. Each unbroken stretch of plan-review steps is one run.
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
    // reviewer-1 of round 1, reviewer-2 of round 1 (not a run again of
    // reviewer-1), the arbiter of round 2 and reviewer-2 of round 3.
    assert_eq!(run(1), (1, true));
    assert_eq!(run(2), (1, true));
    assert_eq!(run(6), (2, true));
    assert_eq!(run(9), (3, false));
    assert_eq!(run(7), (3, false));
    assert_eq!(run(0), (1, true));
}

fn session_start(on: &IssueId, stage: &str, session: &str) -> Command {
    let mut command = start(on, stage, "morpork", true);
    if let Command::StartStep { session: s, .. } = &mut command {
        *s = Some(session.into());
    }
    command
}

/// Ends step `step` of `on` with `result`, returning its event.
fn ended(w: &mut World, on: &IssueId, step: u32, result: StepResult) -> Event {
    run(
        w,
        &Command::EndStep {
            issue: on.clone(),
            step,
            result,
            expect: None,
        },
    )
    .expect("taken")
    .expect("an end")
}

fn feedback(read_ms: u64) -> crate::model::SessionFeedback {
    crate::model::SessionFeedback {
        read_ms,
        judged: true,
        corrections: vec![crate::model::Correction {
            turn: "41".into(),
            prompt: "No, the other clock tower".into(),
            evidence: None,
        }],
        arm: Some("mod".into()),
        ..Default::default()
    }
}

#[test]
fn a_steps_feedback_is_kept_on_its_record_and_a_replay_gives_the_same() {
    let six = issue("ankh", "6");
    let mut w = world();
    let base = w.clone();
    let mut log = vec![Event::StepStarted {
        step: started(&mut w, &session_start(&six, "plan", "a1b2c3d4")),
    }];
    log.push(ended(&mut w, &six, 1, StepResult::Stopped(())));
    let version = w.steps_on(&six).next().expect("a step").version;
    let read = Event::StepFeedback {
        issue: six.clone(),
        step: 1,
        feedback: feedback(T0 + 1),
    };
    let sent = Event::StepOutcomeSent {
        issue: six.clone(),
        step: 1,
        sent: crate::model::OutcomeSent {
            at_ms: T0 + 2,
            failed: None,
        },
    };
    for e in [&read, &sent] {
        assert_eq!(w.stream(e), Stream::Issue(six.clone()));
        assert_eq!(news(e), None, "{e:?}");
        w.apply(e);
        log.push(e.clone());
    }
    let kept = w.steps_on(&six).next().expect("a step").clone();
    assert_eq!(kept.version, version);
    assert_eq!(kept.feedback, Some(feedback(T0 + 1)));
    assert_eq!(kept.outcome_sent.as_ref().map(|s| s.at_ms), Some(T0 + 2));

    // A replay of the log gives an equal record.
    let replayed = base.replay_onto(&log).0;
    assert_eq!(replayed.steps_on(&six).next(), Some(&kept));

    // A second read, one for an unknown step, and the end applied again
    // change nothing.
    w.apply(&Event::StepFeedback {
        issue: six.clone(),
        step: 1,
        feedback: feedback(T0 + 9),
    });
    w.apply(&Event::StepFeedback {
        issue: six.clone(),
        step: 9,
        feedback: feedback(T0 + 9),
    });
    w.apply(&Event::StepOutcomeSent {
        issue: six.clone(),
        step: 1,
        sent: crate::model::OutcomeSent {
            at_ms: T0 + 9,
            failed: None,
        },
    });
    w.apply(&log[1]);
    assert_eq!(w.steps_on(&six).collect::<Vec<_>>(), vec![&kept]);
}

#[test]
fn sessions_and_outcomes_due_are_listed_only_where_this_daemon_keeps_the_steps() {
    let six = issue("ankh", "6");
    let mut w = world();
    // 1 ended in a session; 2 still runs; 3 ended and was read; 4 ended
    // with no session.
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
    // Not done: no outcome yet.
    assert_eq!(numbers(w.outcomes_to_send().collect()), Vec::<u32>::new());
    w.apply(&Event::IssueSynced {
        issue: six.clone(),
        title: "The lamp on Treacle Mine Road 6".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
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
    // Another daemon holds the issue: it reads and sends, not this one.
    w.claims = Some(claims("carrot", &[], "vimes"));
    assert_eq!(numbers(w.sessions_to_read().collect()), Vec::<u32>::new());
    assert_eq!(numbers(w.outcomes_to_send().collect()), Vec::<u32>::new());
}

#[test]
fn a_steps_outcome_counts_its_issues_steps() {
    let seven = issue("ankh", "7");
    let mut w = world();
    for (n, stage) in ["plan", "plan-review", "plan", "plan-review", "implement"]
        .into_iter()
        .enumerate()
    {
        w.clock.now_ms = T0 + n as u64 * 60_000;
        let number = u32::try_from(n + 1).expect("small");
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
    // Every start was a run again, and one step failed.
    assert_eq!((first.run_again, first.unfinished), (5, 1));
    // No loop agent worked ankh#7, so the loop kept no counts.
    assert_eq!(first.loop_counts, None);
    let third = w.step_outcome(&steps[2]);
    assert_eq!((third.stage_round, third.stage_ran_again), (2, false));
    // author-1 works ankh#6: its counts are the loop's, even at nought.
    started(
        &mut w,
        &session_start(&issue("ankh", "6"), "plan", "b1b2c3d4"),
    );
    let six: Vec<IssueStep> = w.steps_on(&issue("ankh", "6")).cloned().collect();
    let counts = w.step_outcome(&six[0]).loop_counts.expect("the loop's");
    assert_eq!(
        (counts.merged, counts.review_rounds, counts.send_backs),
        (false, 0, 0)
    );
}
