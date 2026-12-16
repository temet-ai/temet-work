use crate::command::Commands as _;
use serde_json::Map;
use serde_json::Value;
use serde_json::json;
use temet_work_model::claims::Claims;
use temet_work_model::command::Command;
use temet_work_model::event::Event;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::model::ImportedStep;
use temet_work_model::model::IssueStep;
use temet_work_model::model::StepKind;
use temet_work_model::model::StepResult;
use temet_work_model::stream::Stream;
use temet_work_world::world::World;

pub const T0: u64 = 1_764_770_000_000;

pub fn issue(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

pub fn machine(name: &str) -> MachineId {
    MachineId::new(name)
}

/// Issues 6 and 7 of ankh and 1 of quirm, synced,
/// and the clock at `T0`.
pub fn world() -> World {
    let mut events = Vec::new();
    for (project, key) in [("ankh", "6"), ("ankh", "7"), ("quirm", "1")] {
        events.push(Event::IssueSynced {
            labels: None,
            issue: issue(project, key),
            title: format!("The lamp on Treacle Mine Road {key}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        });
    }
    let mut w = World::replay(&events).0;
    w.clock.now_ms = T0;
    w
}

pub fn body(v: Value) -> Map<String, Value> {
    v.as_object().cloned().expect("an object")
}

pub fn start(on: &IssueId, stage: &str, from: &str, again: bool) -> Command {
    Command::StartStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        agent: None,
        base: None,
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
pub fn run(w: &mut World, command: &Command) -> Result<Option<Event>, String> {
    let event = w.check(None, command)?;
    if let Some(e) = &event {
        w.apply(e);
    }
    Ok(event)
}

pub fn started(w: &mut World, command: &Command) -> IssueStep {
    match run(w, command).expect("taken") {
        Some(Event::StepStarted { step }) => step,
        other => panic!("{other:?}"),
    }
}

pub fn imported(step: u32, stage: &str, started_ms: u64) -> ImportedStep {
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

/// A start of `stage` in `seat` on `on`, of `kind`, reading `expect` as the
/// last step of that stage, seat and kind.
pub fn start_in(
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
        agent: None,
        base: None,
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

/// The claims of a daemon named `daemon` that holds `mine`, with ankh#6 held
/// by `holder` when it is not among them.
pub fn claims(daemon: &str, mine: &[IssueId], holder: &str) -> Claims {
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

pub fn setup_start(on: &IssueId, stage: &str, brief: &str) -> Command {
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
        agent: None,
        base: None,
    }
}

/// A start of a session step of `stage` on `on`, in the session `session`.
pub fn session_start(on: &IssueId, stage: &str, session: &str) -> Command {
    let mut command = start(on, stage, "morpork", true);
    if let Command::StartStep { session: s, .. } = &mut command {
        *s = Some(session.into());
    }
    command
}

/// Ends step `step` of `on` with `result`, returning its event.
pub fn ended(w: &mut World, on: &IssueId, step: u32, result: StepResult) -> Event {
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

pub fn feedback(read_ms: u64) -> crate::model::SessionFeedback {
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
