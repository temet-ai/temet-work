use super::{Change, Overlap, Trigger, Verb, gallery, plan::Definition};
use crate::ids::{AgentId, ProjectId};
use crate::version::{Refusal, Version};
use crate::{Command, Event, Host, Reply, World};

impl World {
    /// A schedule by name and whether its file enables it, or why none is meant.
    pub(super) fn schedule_named(
        &self,
        project: &ProjectId,
        name: &str,
    ) -> Result<(&Definition, bool), String> {
        self.configured(project)?;
        let plan = self.schedule_plans.get(project);
        plan.and_then(|plan| plan.named(name)).ok_or_else(|| {
            let named = format!("schedule {name} ");
            plan.into_iter()
                .flat_map(|plan| plan.problems())
                .find(|why| why.starts_with(&named))
                .cloned()
                .unwrap_or_else(|| format!("{project} has no schedule {name}"))
        })
    }

    /// The version of a schedule that `on` and `off` compare.
    pub(crate) fn schedule_version(
        &self,
        project: &ProjectId,
        name: &str,
    ) -> Result<Version, String> {
        let (d, _) = self.schedule_named(project, name)?;
        Ok(self.switch_version(project, name, d))
    }

    /// The event a schedule command becomes, none for a read, or why it is refused.
    pub(crate) fn schedule_event(
        &self,
        by: Option<&AgentId>,
        project: &ProjectId,
        verb: &Verb,
    ) -> Result<Option<Event>, String> {
        if verb.changes()
            && let Some(by) = by
        {
            return Err(format!(
                "changing a schedule is a person's: {by} is an agent"
            ));
        }
        self.configured(project)?;
        let event = |name: &str, change| Some(super::plan::event(project, name, change));
        match verb {
            Verb::List | Verb::Gallery => Ok(None),
            Verb::Test { name, .. } => self.schedule_named(project, name).map(|_| None),
            Verb::Match {
                kind,
                key,
                patterns,
            } => Trigger::of(*kind, key, patterns).map(|_| None),
            Verb::Report { name, run } => self.schedule_run_of(project, name, *run).map(|_| None),
            Verb::Copy { name } => gallery::find(name).map(|_| None),
            Verb::Add { .. } => self.schedule_addition(project, verb).map(|_| None),
            Verb::Switch { name, on, .. } => {
                let (_, enabled) = self.schedule_named(project, name)?;
                if let Some(why) = self.schedule_holder_refusal(project) {
                    return Err(why);
                }
                if !enabled {
                    return Err(format!(
                        "{name} is disabled in the file that defines it: change enabled there"
                    ));
                }
                let off = self
                    .schedule_queues
                    .get(project)
                    .is_some_and(|q| q.off(name));
                Ok((off == *on)
                    .then(|| event(name, Change::Switched { off: !on }))
                    .flatten())
            }
            Verb::Run { name } => {
                self.schedule_run_refusal(project, name)?;
                Ok(event(name, Change::Asked))
            }
        }
    }

    fn schedule_run_refusal(&self, project: &ProjectId, name: &str) -> Result<(), String> {
        let (d, enabled) = self.schedule_named(project, name)?;
        if let Some(why) = self.schedule_holder_refusal(project) {
            return Err(why);
        }
        let queue = self.schedule_queues.get(project);
        if !enabled || queue.is_some_and(|q| q.off(name)) {
            return Err(format!("{name} is off: turn it on to run it"));
        }
        if let Some(why) = self.schedule_blocked(project, d) {
            return Err(format!("{name} cannot run because {why}"));
        }
        let Some(e) = queue
            .and_then(|q| q.entries.get(name))
            .filter(|e| e.key == d.key && !e.dormant)
        else {
            return Err(format!(
                "{name} waits for the zone {} to be read: send this again",
                d.schedule.zone
            ));
        };
        match e.active.keys().next() {
            Some(run) if d.schedule.overlap == Overlap::Skip => Err(format!(
                "{name} skips a start while a run is active, and run {run} has not ended"
            )),
            _ => Ok(()),
        }
    }

    /// The machine file edit an `add` becomes.
    pub fn schedule_addition(
        &self,
        project: &ProjectId,
        verb: &Verb,
    ) -> Result<crate::machine::MachineChange, String> {
        let Verb::Add { name, block } = verb else {
            return Err("only add changes the machine file".into());
        };
        let block = match block {
            Some(block) => block.clone(),
            None => gallery::find(name)?.block.to_owned(),
        };
        gallery::definition(name, &block)?;
        if let Ok((d, _)) = self.schedule_named(project, name) {
            let place = if d.personal {
                "your personal schedules"
            } else {
                "its flow file"
            };
            return Err(format!("{project} already has {name} in {place}"));
        }
        Ok(crate::machine::MachineChange::ScheduleAdd {
            project: project.0.clone(),
            id: name.clone(),
            block: gallery::personal_block(&project.0, &block),
        })
    }
}

impl Host {
    /// The answer to a schedule command the world can give, empty for `match`, which a store
    /// answers; none for any other command.
    pub fn schedule_command(
        &mut self,
        now_ms: u64,
        by: Option<&AgentId>,
        command: &Command,
    ) -> Option<Result<Reply, String>> {
        let Command::Schedule { project, verb } = command else {
            return None;
        };
        Some(self.schedule_reply(now_ms, by, command, project, verb))
    }

    fn schedule_reply(
        &mut self,
        now_ms: u64,
        by: Option<&AgentId>,
        command: &Command,
        project: &ProjectId,
        verb: &Verb,
    ) -> Result<Reply, String> {
        if verb.changes() && self.world().schedule_holder_refusal(project).is_none() {
            self.advance_schedules(now_ms)?;
        }
        let events = match self.world().versioned_events(by, command) {
            Ok(events) => events,
            Err(refusal) => return Ok(Reply::version_refused(refusal)),
        };
        let changed = !events.is_empty();
        for event in events {
            self.handle(now_ms, event)?;
        }
        let world = self.world();
        let text = match verb {
            Verb::List => Ok(world.schedule_list(project, self.problems())),
            Verb::Test { name, event } => world.schedule_preview(project, name, event.as_ref()),
            Verb::Gallery => Ok(gallery::list()),
            Verb::Copy { name } => gallery::find(name).map(|e| e.block.to_owned()),
            Verb::Report { name, run } => world
                .schedule_run_of(project, name, *run)
                .map(|e| world.schedule_report(e)),
            Verb::Match { .. } => Ok(String::new()),
            Verb::Add { .. } => Err("this daemon applies no machine file".into()),
            Verb::Switch { name, on, .. } => {
                self.advance_schedules(now_ms)?;
                let word = if *on { "on" } else { "off" };
                let already = if changed { "" } else { "already " };
                return Ok(Reply::Applied {
                    text: format!("{name} is {already}{word}"),
                    version: self.world().schedule_version(project, name)?,
                });
            }
            Verb::Run { name } => return self.schedule_asked(now_ms, project, name),
        };
        Ok(match text {
            Ok(text) => Reply::Done { text },
            Err(why) => Reply::version_refused(Refusal::from(why)),
        })
    }

    /// Starts what the queue allows after a person's request, and says what became of it.
    fn schedule_asked(
        &mut self,
        now_ms: u64,
        project: &ProjectId,
        name: &str,
    ) -> Result<Reply, String> {
        let entry = |host: &Self| {
            let queue = host.world().schedule_queues.get(project)?;
            queue.entries.get(name).cloned()
        };
        let before = entry(self).map(|e| e.active).unwrap_or_default();
        self.advance_schedules(now_ms)?;
        let refused = |why: String| Ok(Reply::version_refused(Refusal::from(why)));
        let Some(e) = entry(self) else {
            return refused(format!("{name} is no longer a schedule of {project}"));
        };
        if let Some(run) = e.active.keys().find(|run| !before.contains_key(run)) {
            return Ok(Reply::Done {
                text: format!("run {run} of {name} is starting"),
            });
        }
        if e.waiting.is_none() {
            let why = e.problem.as_ref().map(|problem| problem.description());
            return refused(format!(
                "{name} could not start. {}",
                why.unwrap_or_default().trim()
            ));
        }
        let world = self.world();
        let waits = world
            .schedule_summaries(project, self.problems())
            .into_iter()
            .find(|s| s.name == name)
            .and_then(|s| s.waiting);
        let due = waits
            .as_ref()
            .and_then(|w| w.due_ms)
            .filter(|at| *at > now_ms)
            .map(|at| format!(" until {}", world.clock_time(at)));
        let why = waits.and_then(|w| w.why).map(|why| format!(": {why}"));
        Ok(Reply::Done {
            text: format!(
                "one run of {name} waits{}{}",
                due.unwrap_or_default(),
                why.unwrap_or_default()
            ),
        })
    }
}

/// The answer to `report` once its log was looked for.
pub fn with_log(report: &str, log: Result<Option<String>, String>) -> String {
    match log {
        Ok(Some(text)) => format!("{report}\n{}\n", text.trim_end()),
        Ok(None) => format!("{report}its log is no longer kept\n"),
        Err(why) => format!("{report}its log could not be read: {why}\n"),
    }
}
