use super::{Overlap, Queue, ResultOfRun, plan::Definition};
use crate::ids::ProjectId;
use crate::schedule_run::Execution;
use crate::version::{Version, token};
use crate::{Stream, World};
use std::collections::BTreeMap;
use temet_work_model::schedule::summary::{
    Last, Source, State, Summary, Waits, outcome, placement_key,
};

impl World {
    /// A time on this machine's clock, as `2026-12-14 06:30`.
    pub(crate) fn clock_time(&self, ms: u64) -> String {
        let zone = jiff::tz::Offset::from_seconds(self.clock.offset_s)
            .map_or(jiff::tz::TimeZone::UTC, jiff::tz::TimeZone::fixed);
        i64::try_from(ms)
            .ok()
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map_or_else(
                || "unknown".into(),
                |t| {
                    let at = t.to_zoned_datetime(zone);
                    at.strftime("%Y-%m-%d %H:%M").to_string()
                },
            )
    }

    /// Why this daemon decides no schedule of `project`, naming the daemon that does.
    pub fn schedule_holder_refusal(&self, project: &ProjectId) -> Option<String> {
        if self.decides(&Stream::Project(project.clone())) {
            return None;
        }
        Some(match self.claims.as_ref()?.project_holder(project) {
            (_, Some(why)) => format!("work on {project} is paused: {why}"),
            (Some(holder), None) => format!(
                "{project} is worked by {holder}, which holds its claim: send this to that daemon"
            ),
            (None, None) => format!("no daemon holds the claim for {project} yet"),
        })
    }

    fn schedule_decider(&self, project: &ProjectId) -> (Option<&str>, Option<&str>) {
        self.claims
            .as_ref()
            .map_or((Some("this daemon"), None), |c| c.project_holder(project))
    }

    /// Why no run of an enabled schedule can be decided now.
    pub(super) fn schedule_blocked(&self, project: &ProjectId, d: &Definition) -> Option<String> {
        if self.held {
            return Some("the daemon is held".into());
        }
        match self.schedule_decider(project) {
            (None, _) => return Some("no daemon holds its project".into()),
            (_, Some(why)) => return Some(format!("its daemon is paused: {why}")),
            _ => {}
        }
        match self.schedule_zones.get(&d.schedule.zone) {
            Some(Err(_)) => Some(format!("the zone {} cannot be read", d.schedule.zone)),
            _ => None,
        }
    }

    /// The version `on` and `off` compare.
    pub(super) fn switch_version(
        &self,
        project: &ProjectId,
        name: &str,
        d: &Definition,
    ) -> Version {
        let revision = self
            .schedule_queues
            .get(project)
            .and_then(|q| q.switches.get(name))
            .map_or(0, |s| s.revision);
        token(&(project, name, revision, d.personal, &d.schedule))
    }

    /// Every schedule of a project by name. `problems` supplies what keeps a run from a machine.
    pub fn schedule_summaries(
        &self,
        project: &ProjectId,
        problems: &BTreeMap<String, String>,
    ) -> Vec<Summary> {
        let Some(plan) = self.schedule_plans.get(project) else {
            return Vec::new();
        };
        let empty = Queue::default();
        let queue = self.schedule_queues.get(project).unwrap_or(&empty);
        let mut newest: BTreeMap<&str, &Execution> = BTreeMap::new();
        for e in self
            .schedule_runs
            .range((project.clone(), 0)..=(project.clone(), u64::MAX))
            .map(|(_, e)| e)
        {
            newest.insert(&e.run.name, e);
        }
        plan.all()
            .into_iter()
            .map(|(name, d, enabled)| {
                let state = match (enabled, queue.off(name)) {
                    (false, _) => State::Disabled,
                    (true, true) => State::Off,
                    (true, false) => State::On,
                };
                let entry = queue.entries.get(name).filter(|e| e.key == d.key);
                let waiting = entry.and_then(|e| {
                    e.waiting.as_ref()?;
                    Some(Waits {
                        due_ms: e.ready(&d.schedule),
                        why: self
                            .schedule_wait(e, d)
                            .or_else(|| problems.get(&placement_key(project, name)).cloned()),
                    })
                });
                Summary {
                    name: name.clone(),
                    source: if d.personal {
                        Source::Personal
                    } else {
                        Source::Project
                    },
                    starts: d.schedule.timing.words(),
                    does: (&d.schedule.work.action).into(),
                    state,
                    version: self.switch_version(project, name, d),
                    next_ms: entry.and_then(|e| e.next).map(|a| a.wake_ms),
                    last: newest.get(name.as_str()).map(|e| Last {
                        run: e.run.id,
                        at_ms: e.started_ms.unwrap_or(e.admitted_ms),
                        result: outcome(e).into(),
                    }),
                    running: entry
                        .map(|e| e.active.keys().copied().collect())
                        .unwrap_or_default(),
                    waiting,
                    blocked: (state == State::On)
                        .then(|| self.schedule_blocked(project, d))
                        .flatten(),
                    decided_by: self.schedule_decider(project).0.map(str::to_owned),
                }
            })
            .collect()
    }

    /// Which of its own rules keeps a schedule's next run waiting.
    pub(super) fn schedule_wait(&self, e: &super::Entry, d: &Definition) -> Option<String> {
        let s = &d.schedule;
        if s.overlap != Overlap::Allow
            && let Some(run) = e.active.keys().next()
        {
            return Some(format!("run {run} has not ended"));
        }
        let due = e.waiting.as_ref().map_or(self.clock.now_ms, |w| w.due_ms);
        if let (Some(until), Some(limit)) = (e.limited_until(s), s.limit)
            && until > due
        {
            let per = if limit.period_ms == 3_600_000 {
                "an hour"
            } else {
                "a day"
            };
            return Some(format!("it starts at most {} time(s) {per}", limit.count));
        }
        e.waits.as_ref().map(|why| why.text().to_owned())
    }

    /// The answer to `schedule PROJECT`.
    pub(super) fn schedule_list(
        &self,
        project: &ProjectId,
        problems: &BTreeMap<String, String>,
    ) -> String {
        let lines = self.schedule_summaries(project, problems);
        let mut out = String::new();
        if lines.is_empty() {
            out.push_str(&format!(
                "{project} has no schedules. temet-work schedule {project} gallery lists some to add.\n"
            ));
        }
        for s in &lines {
            let source = match s.source {
                Source::Project => "project",
                Source::Personal => "personal",
            };
            let state = match s.state {
                State::On => "on",
                State::Off => "off",
                State::Disabled => "disabled in its file",
            };
            out.push_str(&format!(
                "{} ({source}, {state}): {}, starts {}\n",
                s.name,
                s.starts,
                s.does.word()
            ));
            let mut facts = Vec::new();
            facts.push(match (s.state, s.next_ms) {
                (State::On, Some(at)) => format!("next {}", self.clock_time(at)),
                (State::On, None) => "no next time".into(),
                _ => "no next run".into(),
            });
            facts.push(s.last.as_ref().map_or_else(
                || "never run".into(),
                |l| {
                    format!(
                        "last run {} {} {}",
                        l.run,
                        l.result,
                        self.clock_time(l.at_ms)
                    )
                },
            ));
            if let Some(w) = &s.waiting {
                let due = w.due_ms.map(|at| format!(" for {}", self.clock_time(at)));
                let why = w.why.as_ref().map(|why| format!(" ({why})"));
                facts.push(format!(
                    "one run waits{}{}",
                    due.unwrap_or_default(),
                    why.unwrap_or_default()
                ));
            }
            if let Some(why) = &s.blocked {
                facts.push(format!("blocked because {why}"));
            }
            facts.push(format!(
                "decided by {}",
                s.decided_by.as_deref().unwrap_or("no daemon")
            ));
            out.push_str(&format!("  {}\n", facts.join(", ")));
        }
        for why in self
            .schedule_plans
            .get(project)
            .into_iter()
            .flat_map(|plan| plan.problems())
        {
            out.push_str(&format!("problem: {why}\n"));
        }
        out
    }

    /// One run of a schedule, by the number `schedule PROJECT` shows.
    pub fn schedule_run_of(
        &self,
        project: &ProjectId,
        name: &str,
        run: u64,
    ) -> Result<&Execution, String> {
        match self.schedule_runs.get(&(project.clone(), run)) {
            Some(e) if e.run.name == name => Ok(e),
            Some(e) => Err(format!(
                "run {run} of {project} belongs to {}, not {name}",
                e.run.name
            )),
            None => Err(format!("{project} keeps no run {run} of {name}")),
        }
    }

    /// What is known of one run, without its log.
    pub(super) fn schedule_report(&self, e: &Execution) -> String {
        use super::Cause;
        let mut out = format!("run {} of {}: {}", e.run.id, e.run.name, outcome(e));
        match &e.result {
            Some(
                ResultOfRun::Failed(why) | ResultOfRun::Refused(why) | ResultOfRun::Skipped(why),
            ) => out.push_str(&format!(", {}", why.text())),
            _ => out.extend(e.note.iter().map(|note| format!(", {note}"))),
        }
        out.push('\n');
        let causes: Vec<String> = e
            .run
            .input
            .causes
            .iter()
            .map(|cause| match cause {
                Cause::Time(at) => format!("its time {}", self.clock_time(*at)),
                Cause::Signal(id) => format!("change {id}"),
                Cause::Retry(run) => format!("a retry of run {run}"),
                Cause::After { name, run, .. } => format!("the end of {name} run {run}"),
                Cause::Person => "a person".into(),
            })
            .collect();
        out.push_str(&format!("asked for by {}\n", causes.join(", ")));
        out.push_str(&format!("admitted {}", self.clock_time(e.admitted_ms)));
        if e.run.work.action.on_machine() {
            out.push_str(&format!(" on {}", e.target.machine));
        }
        for (word, at) in [("started", e.started_ms), ("ended", e.ended_ms)] {
            if let Some(at) = at {
                out.push_str(&format!(", {word} {}", self.clock_time(at)));
            }
        }
        out.push('\n');
        if let Some(v) = &e.verdict {
            let mut facts = Vec::new();
            facts.extend(v.status.map(|s| format!("exit status {s}")));
            facts.extend(v.timed_out.then(|| "timed out".to_owned()));
            facts.extend(v.truncated.then(|| "log cut to its last part".to_owned()));
            facts.extend(v.cpu_ms.map(|ms| format!("{ms} ms of CPU")));
            facts.extend(v.peak_bytes.map(|b| format!("{b} bytes at its peak")));
            if !facts.is_empty() {
                out.push_str(&format!("{}\n", facts.join(", ")));
            }
        }
        out
    }
}
