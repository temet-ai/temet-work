use serde_json::{Map, Value, json};

use crate::command::{Command, Request};
use crate::event::Event;
use crate::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
use crate::model::{
    ImportedStep, IssueStep, Role, STEP_BODY_BYTES, STEP_LEASE_MS, StepKind, StepRef, StepResult,
    WasStep,
};
use crate::reply::{Reply, news};
use crate::sender::{Peer, Sender};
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
        issue: on.clone(),
        stage: stage.into(),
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
    let text = w.renew_steps(
        T0 + 120_000,
        &machine("morpork"),
        &[StepRef {
            issue: six.clone(),
            step: kept.step,
        }],
    );
    assert!(text.contains("ankh#6 step 1"), "{text}");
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
    let text = w.renew_steps(T0 + 60_000, &machine("pseudopolis"), &r);
    assert!(text.contains("runs on morpork"), "{text}");
    assert_eq!(
        w.steps_of(Some(&six), None, false)[0].until_ms,
        one.until_ms
    );
    let text = w.renew_steps(
        T0,
        &machine("morpork"),
        &[StepRef {
            issue: six,
            step: 9,
        }],
    );
    assert!(text.contains("there is no step 9"), "{text}");
}

fn imported(step: u32, stage: &str, started_ms: u64) -> ImportedStep {
    ImportedStep {
        step,
        stage: stage.into(),
        kind: StepKind::Command,
        started_ms,
        ended_ms: Some(started_ms + 1_000),
        result: Some(StepResult::Note(format!("note-{step}-{started_ms}"))),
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
    // Once a step was started on the daemon, the issue takes no import.
    let why = run(&mut w, &import("morpork", vec![imported(3, "plan", 500)])).expect_err("refused");
    assert!(why.contains("step 5"), "{why}");
}

#[test]
fn an_agents_start_is_refused_and_so_is_an_issue_not_held_or_a_body_over_64_kb() {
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
        issue: six.clone(),
        stage: "plan".into(),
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
    let i = r#"{"project":"p1","key":"6"}"#;
    for line in [
        format!(
            r#"{{"command":"start_step","issue":{i},"stage":"plan","kind":"session","machine":"omit","body":{{"tab":3}},"again":false}}"#
        ),
        format!(
            r#"{{"command":"change_step","issue":{i},"step":2,"set":{{"stale":true,"tab":null}}}}"#
        ),
        format!(r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"note":"0193a0c4"}}}}"#),
        format!(r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"lost":null}}}}"#),
        format!(r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"stopped":null}}}}"#),
        format!(r#"{{"command":"end_step","issue":{i},"step":2,"result":{{"failed":"why"}}}}"#),
        format!(
            r#"{{"command":"renew_steps","machine":"omit","steps":[{{"issue":{i},"step":2}}]}}"#
        ),
        format!(r#"{{"command":"steps","issue":{i}}}"#),
        r#"{"command":"steps","project":"p1","open":true}"#.to_string(),
        format!(
            r#"{{"command":"import_steps","issue":{i},"machine":"omit","steps":[{{"step":4,"stage":"plan","kind":"command","started_ms":1,"ended_ms":null,"result":null,"body":{{}}}}]}}"#
        ),
    ] {
        let command: Command = serde_json::from_str(&line).expect(&line);
        assert_eq!(serde_json::to_string(&command).expect("json"), line);
    }
    let request: Request = serde_json::from_str(&format!(
        r#"{{"by":null,"command":{{"command":"start_step","issue":{i},"stage":"plan","kind":"command","machine":"omit","body":{{}},"again":true}}}}"#
    ))
    .expect("a request");
    assert!(matches!(
        request.command,
        Command::StartStep { again: true, .. }
    ));

    let step = IssueStep {
        issue: issue("p1", "6"),
        step: 2,
        stage: "plan".into(),
        kind: StepKind::Session,
        machine: machine("omit"),
        started_ms: 1,
        ended_ms: None,
        until_ms: Some(180_001),
        result: None,
        version: 1,
        again: false,
        was: Some(WasStep {
            machine: machine("mac"),
            step: 7,
        }),
        body: body(json!({"tab": 3})),
    };
    let reply = Reply::Steps {
        steps: vec![step.clone()],
    };
    let text = format!(
        r#"{{"reply":"steps","steps":[{{"issue":{i},"step":2,"stage":"plan","kind":"session","machine":"omit","started_ms":1,"ended_ms":null,"until_ms":180001,"result":null,"version":1,"again":false,"was":{{"machine":"mac","step":7}},"body":{{"tab":3}}}}]}}"#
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
    );
    assert_eq!(w.steps[&(six.clone(), two.step)].version, 1);
    let lost = w.lapsed_steps(T0 + 60_000 + STEP_LEASE_MS);
    assert!(
        matches!(&lost[..], [Event::StepLost { step }] if step.version == 2),
        "{lost:?}"
    );
}
