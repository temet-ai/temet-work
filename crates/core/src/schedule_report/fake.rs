//! A conversation in memory, which the parts' fake services answer from, and a run driven
//! from its request to its end with no runner.

pub use temet_work_model::schedule_report::fake::FakeThreads;

use super::Made;
use crate::ids::{MachineId, ProjectId};
use crate::schedule::{Change, ResultOfRun, Run};
use crate::schedule_run::{Execution, Phase, Target};
use crate::{Effect, Event, Host, Outcome, Part, World};

/// A part that takes every run it is asked for and does nothing with it.
pub struct Bells;

impl Part for Bells {
    fn id(&self) -> &'static str {
        "bells"
    }
    fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
        match effect {
            Effect::RunSchedule { .. } => Outcome::done(),
            _ => Outcome::NotMine,
        }
    }
}

/// The event for `change` of the schedule `name`.
pub fn changed(project: &ProjectId, name: &str, change: Change) -> Event {
    Event::ScheduleChanged {
        project: project.clone(),
        name: name.into(),
        change: Box::new(change),
    }
}

/// Asks for the waiting run of `name`, gives it a target and starts it, on a host with [`Bells`].
pub fn begin(h: &mut Host, project: &ProjectId, name: &str, at: u64) -> Result<Execution, String> {
    let target = Box::new(Target {
        machine: MachineId::new("local"),
        runner: "bells".into(),
        account: None,
        plugins: vec![],
        session: false,
        routed: None,
    });
    h.handle(at, changed(project, name, Change::Placed { target }))?;
    let w = h.world();
    let queue = w.schedule_queues.get(project).ok_or("no queue")?;
    let waiting = queue.entries.get(name).and_then(|e| e.waiting.clone());
    let plan = w.schedule_plans.get(project).ok_or("no plan")?;
    let run = Run {
        name: name.into(),
        id: queue.serial + 1,
        input: waiting.ok_or("no waiting run")?,
        work: plan
            .entries
            .get(name)
            .ok_or("no schedule")?
            .schedule
            .work
            .clone(),
    };
    h.handle(at, changed(project, name, Change::Requested { id: run.id }))?;
    let mut e = h.world().execution(project, &run, at)?;
    e.phase = Phase::Running;
    e.started_ms = Some(at);
    e.commit = Some("b".repeat(40));
    e.log = Some(e.log_key());
    h.handle(at, e.event())?;
    Ok(e)
}

/// Ends the run `e` with `result`, having made nothing, and gives its row as it then is.
pub fn end(
    h: &mut Host,
    mut e: Execution,
    result: ResultOfRun,
    at: u64,
) -> Result<Execution, String> {
    for event in e.finish(result, at) {
        h.handle(at, event)?;
    }
    let made = Made::default();
    h.handle(at, e.change(Change::Made { id: e.run.id, made }))?;
    if let Some(mut kept) = h.world().schedule_runs.get(&e.key()).cloned() {
        (kept.cleaned, kept.phase) = (true, Phase::Ended);
        h.handle(at, kept.event())?;
        return Ok(kept);
    }
    Ok(e)
}
