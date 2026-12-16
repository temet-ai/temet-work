//! An issue's steps, each one run of a stage, numbered by the daemon that decides for the issue
//! ([`World::decides`]). A start is refused while a step of that stage, seat and kind is open
//! under a lease, or within a minute of its last start unless a person asked to run it again.

use temet_work_command::steps::not_keeping;
pub use temet_work_command::steps::{
    Changed, change_step, end_step, import_steps, not_deciding, read_refusal, seat_refusal,
    start_step, writer_refusal,
};

use crate::command::Commands as _;
pub use temet_work_model::steps::Leases;

use crate::command::Command;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, MachineId};
use crate::model::{STEP_LEASE_MS, StepRef};
use crate::reply::Reply;
use crate::world::World;

/// Renews in memory the lease of each of `steps` that `machine` runs on an
/// issue this daemon decides for, to [`STEP_LEASE_MS`] after `now_ms`, and says
/// which it renewed and why not the others. Refused when it renews none.
pub fn renew_steps(
    world: &mut World,
    now_ms: u64,
    machine: &MachineId,
    steps: &[StepRef],
) -> Result<String, String> {
    if steps.is_empty() {
        return Err("renew_steps names no step".into());
    }
    let mut renewed = Vec::new();
    let mut not = Vec::new();
    for r in steps {
        let key = (r.issue.clone(), r.step);
        if let Some(why) = not_keeping(world, &r.issue) {
            not.push(why);
            continue;
        }
        match world.steps.get(&key) {
            None => not.push(format!("there is no step {} on {}", r.step, r.issue)),
            Some(s) if s.by_loop.is_some() => {
                not.push(format!(
                    "step {} on {} belongs to the loop",
                    r.step, r.issue
                ));
            }
            Some(s) if !s.is_open() => {
                not.push(format!("step {} on {} has ended", r.step, r.issue));
            }
            Some(s) if s.machine != *machine => not.push(format!(
                "step {} on {} runs on {}",
                r.step, r.issue, s.machine
            )),
            Some(_) => {
                world.leases.raise(&key, now_ms + STEP_LEASE_MS);
                renewed.push(format!("{} step {}", r.issue, r.step));
            }
        }
    }
    if renewed.is_empty() {
        return Err(format!("no step is renewed: {}", not.join("; ")));
    }
    let mut text = format!(
        "renewed until {}: {}",
        now_ms + STEP_LEASE_MS,
        renewed.join(", ")
    );
    for why in not {
        text.push_str("; ");
        text.push_str(&why);
    }
    Ok(text)
}

impl crate::Host {
    /// The answer to a step command from `by`: the steps a write wrote as kept, or every step of an
    /// import's issue; none for another command. A write on an issue whose events wait for its rows
    /// is refused. The error stops the daemon: an event could not be logged.
    pub fn step_command(
        &mut self,
        now_ms: u64,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Option<Result<Reply, String>> {
        let refused = |why| {
            Some(Ok(Reply::Refused {
                conflict: None,
                why,
            }))
        };
        self.raise_leases(now_ms);
        let issue = match command {
            Command::Steps {
                issue,
                project,
                before,
                open,
            } => {
                return Some(Ok(match read_refusal(issue.as_ref(), project.as_ref()) {
                    Err(why) => Reply::Refused {
                        conflict: None,
                        why,
                    },
                    Ok(()) => match (issue, before) {
                        (Some(i), Some(_)) => Reply::Steps {
                            steps: self.world().recent_steps(i, *before, *open),
                        },
                        (None, Some(_)) => Reply::Refused {
                            conflict: None,
                            why: "before needs one issue".into(),
                        },
                        (_, None) => Reply::Steps {
                            steps: self
                                .world()
                                .steps_of(issue.as_ref(), project.as_ref(), *open),
                        },
                    },
                }));
            }
            Command::RenewSteps { machine, steps } => {
                let renewed = writer_refusal(by, command)
                    .and_then(|()| self.renew_steps(now_ms, machine, steps));
                return Some(Ok(match renewed {
                    Ok(text) => Reply::Done { text },
                    Err(why) => Reply::Refused {
                        conflict: None,
                        why,
                    },
                }));
            }
            Command::StartStep { issue, .. }
            | Command::ChangeStep { issue, .. }
            | Command::EndStep { issue, .. }
            | Command::ImportSteps { issue, .. } => issue.clone(),
            _ => return None,
        };
        if let Some(why) = self.rows_wait(by, command) {
            return refused(why);
        }
        let mut events = match self.world().events(by, command) {
            Ok(events) => events,
            Err(why) => return refused(why),
        };
        if let Command::StartStep {
            brief, issue: on, ..
        } = command
        {
            let mut texts = Vec::new();
            if let Some(brief) = brief {
                texts.push((crate::records::text_key(brief), brief.clone()));
            }
            let kept = self.issue_text_kept(on);
            for event in &mut events {
                if let Event::StepStarted { step } = event {
                    step.issue_text = kept.as_ref().map(|(key, _)| key.clone());
                }
            }
            texts.extend(kept);
            self.put_texts(&on.project.clone(), texts, now_ms);
        }
        let number = match command {
            Command::ChangeStep { step, .. } | Command::EndStep { step, .. } => Some(*step),
            Command::StartStep { .. } => events.iter().find_map(|e| match e {
                Event::StepStarted { step } => Some(step.step),
                _ => None,
            }),
            _ => None,
        };
        let mut reads = Vec::new();
        for event in events {
            if let Event::StepStarted { step } = &event
                && let Some(runtime) = &step.runtime
            {
                reads.push(Effect::ReadCorpus {
                    ask: Box::new(crate::corpus::Ask {
                        subject: crate::corpus::Subject::Step {
                            issue: step.issue.clone(),
                            step: step.step,
                        },
                        project: step.issue.project.clone(),
                        runtime: runtime.clone(),
                        machine: step.machine.clone(),
                        env: Vec::new(),
                        folder: None,
                        base: step.base.clone(),
                    }),
                });
            }
            if let Err(why) = self.handle(now_ms, event) {
                return Some(Err(why));
            }
        }
        if let Err(why) = self.run_effects(now_ms, reads) {
            return Some(Err(why));
        }
        let w = self.world();
        Some(Ok(Reply::Steps {
            steps: w
                .steps_on(&issue)
                .filter(|s| number.is_none_or(|n| s.step == n))
                .map(|s| w.held(s))
                .collect(),
        }))
    }
}

#[cfg(test)]
#[path = "steps_tests.rs"]
pub(crate) mod tests;
