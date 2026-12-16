use super::{Verb, gallery};
use crate::command::Commands as _;
use crate::ids::{AgentId, ProjectId};
use crate::version::Refusal;
use crate::{Command, Host, Reply};
pub(super) use temet_work_command::schedule::control::schedule_named;
use temet_work_command::schedule::control::schedule_version;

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
        if verb.changes()
            && crate::schedule::summary::schedule_holder_refusal(self.world(), project).is_none()
        {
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
            Verb::Test { name, event } => {
                crate::schedule::preview::schedule_preview(world, project, name, event.as_ref())
            }
            Verb::Gallery => Ok(gallery::list()),
            Verb::Copy { name } => gallery::find(name).map(|e| e.block.to_owned()),
            Verb::Report { name, run } => {
                crate::schedule::summary::schedule_run_of(world, project, name, *run)
                    .map(|e| world.schedule_report(e))
            }
            Verb::Match { .. } => Ok(String::new()),
            Verb::Add { .. } => Err("this daemon applies no machine file".into()),
            Verb::Switch { name, on, .. } => {
                self.advance_schedules(now_ms)?;
                let word = if *on { "on" } else { "off" };
                let already = if changed { "" } else { "already " };
                return Ok(Reply::Applied {
                    text: format!("{name} is {already}{word}"),
                    version: schedule_version(self.world(), project, name)?,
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
