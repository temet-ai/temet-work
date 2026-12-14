//! A conversation in memory, which the parts' fake services answer from, and a run driven
//! from its request to its end with no runner.

use super::{Comment, Fault, Made, Recent, has_line};
use crate::ids::{MachineId, ProjectId};
use crate::schedule::{Change, ResultOfRun, Run};
use crate::schedule_run::{Execution, Phase, Target};
use crate::{Effect, Event, Host, Outcome, Part, World};

/// The comments a part's fake service keeps by id, and the calls made on them.
#[derive(Clone, Debug, Default)]
pub struct FakeThreads {
    /// Each comment, with the project and key it is on.
    pub kept: Vec<(String, String, Comment)>,
    /// Each call in order: `create`, `find`, `edit` or `recent`.
    pub calls: Vec<&'static str>,
    /// How many of the next writes are done and then answered with an error.
    pub lose: usize,
    /// What every write answers while set, doing nothing.
    pub refuse: Option<Fault>,
    /// The recent issues its look gives.
    pub recent: Recent,
}

impl FakeThreads {
    /// How many times `call` was made.
    pub fn count(&self, call: &str) -> usize {
        self.calls.iter().filter(|c| **c == call).count()
    }

    fn wrote<T>(&mut self, done: T) -> Result<T, Fault> {
        if self.lose > 0 {
            self.lose -= 1;
            return Err(Fault::Unsure("the answer was lost".into()));
        }
        Ok(done)
    }

    pub fn create(&mut self, project: &str, key: &str, text: &str) -> Result<String, Fault> {
        self.calls.push("create");
        if let Some(why) = &self.refuse {
            return Err(why.clone());
        }
        let id = format!("c{}", self.kept.len() + 1);
        self.kept.push((
            project.into(),
            key.into(),
            Comment {
                id: id.clone(),
                text: text.into(),
            },
        ));
        self.wrote(id)
    }

    pub fn find(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Vec<Comment> {
        self.calls.push("find");
        self.kept
            .iter()
            .filter(|(p, k, c)| {
                p == project
                    && k == key
                    && id.map_or_else(|| has_line(&c.text, marker), |id| c.id == id)
            })
            .map(|(_, _, c)| c.clone())
            .collect()
    }

    pub fn edit(&mut self, project: &str, key: &str, id: &str, text: &str) -> Result<(), Fault> {
        self.calls.push("edit");
        if let Some(why) = &self.refuse {
            return Err(why.clone());
        }
        let comment = self
            .kept
            .iter_mut()
            .find(|(p, k, c)| p == project && k == key && c.id == id)
            .ok_or_else(|| Fault::Missing(format!("comment {id}")))?;
        comment.2.text = text.into();
        self.wrote(())
    }
}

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
