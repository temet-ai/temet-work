use crate::command::Commands as _;
use crate::command::{Command, Request};
use crate::event::Event;
use crate::ids::ProjectId;
use crate::model::{IssueStep, StepKind, StepResult, WasStep};
use crate::reply::{Reply, news};
use crate::stream::Stream;
use crate::world::World;
use serde_json::json;
pub use temet_work_command::fixture::steps::{
    T0, body, issue, machine, run, start, started, world,
};
pub(crate) use temet_work_command::fixture::steps::{ended, feedback, session_start};

#[test]
fn step_numbers_versions_and_text_survive_import_and_readback() {
    steps_are_objects_a_project_reads_in_one_answer_in_their_wire_forms();
}

pub fn steps_are_objects_a_project_reads_in_one_answer_in_their_wire_forms() {
    a_projects_open_steps_are_read_in_one_answer();
    the_steps_are_kept_as_objects_and_a_loaded_world_holds_them();
    the_wire_forms_are_the_contracts();
}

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
        before: None,
        issue: Some(issue("ankh", "6")),
        project: Some(ProjectId::new("ankh")),
        open: false,
    };
    assert!(w.check(None, &both).is_err());
}

fn the_steps_are_kept_as_objects_and_a_loaded_world_holds_them() {
    let mut w = world();
    started(
        &mut w,
        &start(&issue("ankh", "6"), "plan", "morpork", false),
    );
    let loaded = World::from_loaded(w.objects(), Default::default());
    assert_eq!(loaded.steps, w.steps);
}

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
        by_loop: None,
        outcome_sent: None,
        agent: None,
        base_given: false,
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
    for e in [
        Event::StepStarted { step: step.clone() },
        Event::StepChanged { step: step.clone() },
        Event::StepEnded { step: step.clone() },
        Event::StepLost { step: step.clone() },
    ] {
        assert_eq!(news(&e), Some(reply.clone()));
    }
    assert_eq!(
        news(&Event::StepsImported {
            issue: issue("ankh", "6"),
            steps: vec![step.clone()],
        }),
        Some(reply)
    );
}

#[test]
fn a_steps_outcome_and_feedback_are_counted_and_kept_where_this_daemon_keeps_the_steps() {
    a_steps_feedback_is_kept_on_its_record_and_a_replay_gives_the_same();
}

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

    let replayed = base.replay_onto(&log).0;
    assert_eq!(replayed.steps_on(&six).next(), Some(&kept));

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
