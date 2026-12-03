//! An issue's steps, kept by the daemon so every machine that reaches it sees
//! one numbering and no stage of an issue runs twice at once. A step is one
//! run of a stage of the issue's workflow: one session or one command. A
//! person or an outside client starts, changes, ends, renews and imports
//! steps; anyone may read them. The body is the client's: the core keeps it
//! as it came and reads none of it.
//!
//! A start is refused while a step of the same stage on the issue has no
//! result and its lease has not passed, and, unless a person asked to run
//! the stage again, within a minute of the stage's last start. A machine
//! renews the lease of each step it runs (`renew_steps`), which makes no
//! event; the daemon ends a step whose lease passed as lost
//! ([`World::lapsed_steps`]).

use serde_json::{Map, Value};

use crate::command::Command;
use crate::event::Event;
use crate::ids::{AgentId, IssueId, MachineId, ProjectId};
use crate::model::{
    IssueStep, STEP_BODY_BYTES, STEP_LEASE_MS, STEP_ONCE_MS, StepRef, StepResult, WasStep,
};
use crate::stream::Stream;
use crate::world::World;

/// What a `change_step` or `end_step` the loop takes does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// The step is kept as this.
    Kept(IssueStep),
    /// It changes nothing: the step is this already.
    Same(IssueStep),
}

impl Changed {
    /// The step as it is after the command.
    pub fn step(self) -> IssueStep {
        match self {
            Self::Kept(s) | Self::Same(s) => s,
        }
    }
}

/// Why `command` is refused from `by`: an agent may not start, change, end,
/// renew or import a step.
pub fn writer_refusal(by: Option<&AgentId>, command: &Command) -> Result<(), String> {
    match by {
        Some(by) => Err(format!(
            "{} is a person's or an outside client's: {by} is an agent",
            command.name()
        )),
        None => Ok(()),
    }
}

/// Why a `steps` read naming `issue` or `project` is refused: it names both
/// or neither.
pub fn read_refusal(issue: Option<&IssueId>, project: Option<&ProjectId>) -> Result<(), String> {
    match (issue, project) {
        (Some(_), None) | (None, Some(_)) => Ok(()),
        (Some(_), Some(_)) => Err("steps takes an issue or a project, not both".into()),
        (None, None) => Err("steps needs an issue or a project".into()),
    }
}

/// Why `body` is refused: it takes more than [`STEP_BODY_BYTES`] as JSON.
fn body_refusal(body: &Map<String, Value>) -> Result<(), String> {
    let bytes = serde_json::to_string(body).map_or(0, |s| s.len());
    if bytes > STEP_BODY_BYTES {
        return Err(format!(
            "a step's body takes at most {STEP_BODY_BYTES} bytes as JSON, and this one takes \
             {bytes}"
        ));
    }
    Ok(())
}

/// Why a change or an end with `expect` is refused: the step is no longer
/// at the version the client read.
fn version_refusal(kept: &IssueStep, expect: Option<u64>) -> Result<(), String> {
    match expect {
        Some(expect) if expect != kept.version => Err(format!(
            "step {} of {} is at version {}, not {expect}",
            kept.step, kept.issue, kept.version
        )),
        _ => Ok(()),
    }
}

/// The name a refusal gives a step.
fn named(step: &IssueStep) -> String {
    format!(
        "step {} ({} on {}, {} on {})",
        step.step,
        step.stage,
        step.issue,
        match step.kind {
            crate::model::StepKind::Session => "a session",
            crate::model::StepKind::Command => "a command",
        },
        step.machine
    )
}

impl World {
    /// The issue's step numbered `step`, or why there is none.
    fn step_on(&self, issue: &IssueId, step: u32) -> Result<&IssueStep, String> {
        self.steps
            .get(&(issue.clone(), step))
            .ok_or_else(|| format!("there is no step {step} on {issue}"))
    }

    /// Why a write of a step on `issue` from `by` is refused: an agent sent
    /// it, or the daemon holds no such issue.
    fn step_write_refusal(
        &self,
        by: Option<&AgentId>,
        command: &Command,
        issue: &IssueId,
    ) -> Result<(), String> {
        writer_refusal(by, command)?;
        if !self.issues.contains_key(issue) {
            return Err(format!("there is no issue {issue}"));
        }
        Ok(())
    }

    /// The step a `start_step` from `by` starts now, or why it is refused.
    pub fn start_step(&self, by: Option<&AgentId>, command: &Command) -> Result<IssueStep, String> {
        let Command::StartStep {
            issue,
            stage,
            kind,
            machine,
            body,
            again,
            expect,
        } = command
        else {
            return Err(format!("{} is not start_step", command.name()));
        };
        self.step_write_refusal(by, command, issue)?;
        if stage.is_empty() {
            return Err("a step names the stage it runs".into());
        }
        body_refusal(body)?;
        let now_ms = self.clock.now_ms;
        let of_stage = || self.steps_on(issue).filter(|s| s.stage == *stage);
        // A compare-and-set: the client read the stage's last step as
        // `expect`, or none when 0, and the start is refused unless it still is.
        let last = of_stage().map(|s| s.step).max().unwrap_or(0);
        if let Some(expect) = *expect
            && expect != last
        {
            return Err(format!(
                "the last step of stage {stage} on {issue} is {last}, not {expect}"
            ));
        }
        if let Some(running) = of_stage().find(|s| s.holds(now_ms)) {
            return Err(format!(
                "{} runs, and its lease holds until {}: a stage runs one step at a time",
                named(running),
                running.until_ms.unwrap_or_default()
            ));
        }
        if !again
            && let Some(last) = of_stage().max_by_key(|s| s.started_ms)
            && now_ms.saturating_sub(last.started_ms) < STEP_ONCE_MS
        {
            return Err(format!(
                "{} started under {} s ago: a person runs the stage again with again set",
                named(last),
                STEP_ONCE_MS / 1000
            ));
        }
        Ok(IssueStep {
            issue: issue.clone(),
            step: self.steps_on(issue).map(|s| s.step).max().unwrap_or(0) + 1,
            stage: stage.clone(),
            kind: *kind,
            machine: machine.clone(),
            started_ms: now_ms,
            ended_ms: None,
            until_ms: Some(now_ms + STEP_LEASE_MS),
            result: None,
            version: 1,
            again: *again,
            was: None,
            body: body.clone(),
        })
    }

    /// What a `change_step` from `by` makes of its step, or why it is
    /// refused.
    pub fn change_step(&self, by: Option<&AgentId>, command: &Command) -> Result<Changed, String> {
        let Command::ChangeStep {
            issue,
            step,
            set,
            expect,
        } = command
        else {
            return Err(format!("{} is not change_step", command.name()));
        };
        self.step_write_refusal(by, command, issue)?;
        let kept = self.step_on(issue, *step)?;
        version_refusal(kept, *expect)?;
        let mut changed = kept.clone();
        for (k, v) in set {
            if v.is_null() {
                changed.body.remove(k);
            } else {
                changed.body.insert(k.clone(), v.clone());
            }
        }
        body_refusal(&changed.body)?;
        Ok(if changed == *kept {
            Changed::Same(changed)
        } else {
            changed.version += 1;
            Changed::Kept(changed)
        })
    }

    /// What an `end_step` from `by` makes of its step, or why it is refused:
    /// a step ended already ends again only with the same result, which
    /// changes nothing.
    pub fn end_step(&self, by: Option<&AgentId>, command: &Command) -> Result<Changed, String> {
        let Command::EndStep {
            issue,
            step,
            result,
            expect,
        } = command
        else {
            return Err(format!("{} is not end_step", command.name()));
        };
        self.step_write_refusal(by, command, issue)?;
        let kept = self.step_on(issue, *step)?;
        version_refusal(kept, *expect)?;
        match &kept.result {
            Some(r) if r == result => Ok(Changed::Same(kept.clone())),
            Some(r) => Err(format!(
                "{} ended already, as {}",
                named(kept),
                serde_json::to_string(r).unwrap_or_default()
            )),
            None => {
                let mut ended = kept.clone();
                ended.ended_ms = Some(self.clock.now_ms.max(kept.started_ms));
                ended.result = Some(result.clone());
                ended.version += 1;
                Ok(Changed::Kept(ended))
            }
        }
    }

    /// Every step of `issue` once an `import_steps` from `by` is merged in,
    /// numbered again from 1 in the order they started, or why it is
    /// refused: the issue has a step started on the daemon.
    pub fn import_steps(
        &self,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Result<Vec<IssueStep>, String> {
        let Command::ImportSteps {
            issue,
            machine,
            steps,
        } = command
        else {
            return Err(format!("{} is not import_steps", command.name()));
        };
        self.step_write_refusal(by, command, issue)?;
        if let Some(live) = self.steps_on(issue).find(|s| s.was.is_none()) {
            return Err(format!(
                "{} was started on the daemon, so {issue} takes no imported steps",
                named(live)
            ));
        }
        let mut all: Vec<IssueStep> = self
            .steps_on(issue)
            .filter(|s| s.was.as_ref().is_none_or(|w| w.machine != *machine))
            .cloned()
            .collect();
        for s in steps {
            body_refusal(&s.body)?;
            all.push(IssueStep {
                issue: issue.clone(),
                step: s.step,
                stage: s.stage.clone(),
                kind: s.kind,
                machine: machine.clone(),
                started_ms: s.started_ms,
                ended_ms: s.ended_ms,
                until_ms: None,
                result: s.result.clone(),
                version: 1,
                again: false,
                was: Some(WasStep {
                    machine: machine.clone(),
                    step: s.step,
                }),
                body: s.body.clone(),
            });
        }
        all.sort_by(|a, b| {
            let was = |s: &IssueStep| s.was.as_ref().map(|w| (w.machine.clone(), w.step));
            (a.started_ms, was(a)).cmp(&(b.started_ms, was(b)))
        });
        for (n, s) in all.iter_mut().enumerate() {
            s.step = u32::try_from(n + 1).unwrap_or(u32::MAX);
        }
        Ok(all)
    }

    /// Renews the lease of each of `steps` that `machine` runs on an issue
    /// this daemon writes, to [`STEP_LEASE_MS`] after `now_ms`, and says
    /// which it renewed and which it did not, with why. It makes no event:
    /// the step's row is written with the batch.
    pub fn renew_steps(&mut self, now_ms: u64, machine: &MachineId, steps: &[StepRef]) -> String {
        let mut renewed = Vec::new();
        let mut not = Vec::new();
        for r in steps {
            let writes = self.writes(&Stream::Issue(r.issue.clone()));
            match self.steps.get_mut(&(r.issue.clone(), r.step)) {
                None => not.push(format!("there is no step {} on {}", r.step, r.issue)),
                Some(s) if !s.is_open() => {
                    not.push(format!("step {} on {} has ended", r.step, r.issue));
                }
                Some(s) if s.machine != *machine => not.push(format!(
                    "step {} on {} runs on {}",
                    r.step, r.issue, s.machine
                )),
                Some(_) if !writes => not.push(format!(
                    "{} is worked by another daemon, which renews its steps",
                    r.issue
                )),
                Some(s) => {
                    let until = now_ms + STEP_LEASE_MS;
                    s.until_ms = Some(s.until_ms.map_or(until, |u| u.max(until)));
                    renewed.push(format!("{} step {}", r.issue, r.step));
                }
            }
        }
        let mut text = if renewed.is_empty() {
            "no step is renewed".to_string()
        } else {
            format!(
                "renewed until {}: {}",
                now_ms + STEP_LEASE_MS,
                renewed.join(", ")
            )
        };
        for why in not {
            text.push_str("; ");
            text.push_str(&why);
        }
        text
    }

    /// The steps of `issue`, in order.
    pub fn steps_on<'a>(&'a self, issue: &'a IssueId) -> impl Iterator<Item = &'a IssueStep> + 'a {
        self.steps
            .range((issue.clone(), 0)..=(issue.clone(), u32::MAX))
            .map(|(_, s)| s)
    }

    /// The steps of `issue`, or of every issue of `project`, by issue and
    /// number; with `open`, only those with no result.
    pub fn steps_of(
        &self,
        issue: Option<&IssueId>,
        project: Option<&ProjectId>,
        open: bool,
    ) -> Vec<IssueStep> {
        self.steps
            .values()
            .filter(|s| issue.is_none_or(|i| s.issue == *i))
            .filter(|s| project.is_none_or(|p| s.issue.project == *p))
            .filter(|s| !open || s.is_open())
            .cloned()
            .collect()
    }

    /// A [`Event::StepLost`] for each step whose lease has passed at
    /// `now_ms`, on an issue this daemon decides for.
    pub fn lapsed_steps(&self, now_ms: u64) -> Vec<Event> {
        self.steps
            .values()
            .filter(|s| s.is_open() && s.until_ms.is_some_and(|u| u <= now_ms))
            .filter(|s| self.decides(&Stream::Issue(s.issue.clone())))
            .map(|s| {
                let mut lost = s.clone();
                lost.ended_ms = Some(now_ms.max(s.started_ms));
                lost.result = Some(StepResult::Lost(()));
                lost.version += 1;
                Event::StepLost { step: lost }
            })
            .collect()
    }

    /// When the next lease after `now_ms` passes, so the daemon is called
    /// then; `None` when no step runs under a lease.
    pub fn step_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.steps
            .values()
            .filter(|s| s.is_open())
            .filter_map(|s| s.until_ms)
            .filter(|at| *at > now_ms)
            .min()
    }

    /// Keeps `step` as an event brings it. A daemon commits a stream only at
    /// the version it has applied, so an event never brings an older step
    /// than the one kept.
    pub(crate) fn keep_step(&mut self, step: &IssueStep) {
        self.steps
            .insert((step.issue.clone(), step.step), step.clone());
    }
}

#[cfg(test)]
#[path = "steps_tests.rs"]
mod tests;
