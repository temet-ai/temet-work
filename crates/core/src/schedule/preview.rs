use super::{Action, Cause, Payload, Run, Timing, Waiting, plan::Definition};
use crate::ids::ProjectId;
use crate::repository_change::{Change, Detail, Source};
use crate::schedule_run::{prompt, reference};
use crate::{World, redact};

/// What stands in a preview for the changes a run reads when it starts.
const CHANGES: &str = "[the changes since its last run]";

/// What stands in a preview for the id a run gets when it is admitted.
const RUN: &str = "RUN";

impl World {
    /// The answer to `schedule PROJECT test NAME`: what a run would do, and what keeps it waiting.
    pub(super) fn schedule_preview(
        &self,
        project: &ProjectId,
        name: &str,
        event: Option<&Detail>,
    ) -> Result<String, String> {
        let (d, enabled) = self.schedule_named(project, name)?;
        let timing = &d.schedule.timing;
        let mut out = format!("{name} starts {}\n", timing.words());
        let mut payload = None;
        match (timing, event) {
            (Timing::On(trigger), Some(detail)) => {
                let change = Change {
                    project: project.clone(),
                    id: "test".into(),
                    at_ms: self.clock.now_ms,
                    source: Source::Person,
                    detail: detail.clone(),
                };
                let kind = detail.kind().name();
                match trigger.check(&change) {
                    Err(why) => {
                        out.push_str(&format!(
                            "this {kind} change does not start it: {why}\nnothing was started\n"
                        ));
                        return Ok(out);
                    }
                    Ok(found) => {
                        out.push_str(&format!("this {kind} change starts it\n"));
                        for (key, text) in &found.captures {
                            out.push_str(&format!("  {{match.{key}}} is {text}\n"));
                        }
                        payload = Some(Box::new(found));
                    }
                }
            }
            (Timing::On(trigger), None) => {
                out.push_str(&format!("it waits for {}", trigger.kind.name()));
                for (key, patterns) in trigger.filters() {
                    out.push_str(&format!(", {key} matching {}", patterns.join(" or ")));
                }
                out.push_str("\ngive --event KIND KEY=VALUE... to try a change\n");
            }
            (_, Some(detail)) => {
                out.push_str(&format!(
                    "it does not start on {} changes\nnothing was started\n",
                    detail.kind().name()
                ));
                return Ok(out);
            }
            (Timing::After(previous), None) => {
                out.push_str(&format!("it runs when {previous} ends\n"));
            }
            (_, None) => match self.schedule_next(project, name, d) {
                Some(at) => out.push_str(&format!("its next time is {}\n", self.clock_time(at))),
                None => out.push_str(&format!(
                    "its next time is unknown until the zone {} is read\n",
                    d.schedule.zone
                )),
            },
        }
        let queue = self.schedule_queues.get(project);
        let arrival = queue.map_or(0, |q| q.serial).saturating_add(1);
        let run = Run {
            name: name.to_owned(),
            id: arrival,
            input: Waiting {
                due_ms: self.clock.now_ms,
                arrival,
                attempt: 0,
                causes: vec![Cause::Person],
                payload,
            },
            work: d.schedule.work.clone(),
        };
        out.push_str(&redact::text(&self.schedule_work(project, d, &run)));
        let mut waits = Vec::new();
        if !enabled {
            waits.push("its file disables it".to_owned());
        }
        if queue.is_some_and(|q| q.off(name)) {
            waits.push("a person turned it off".into());
        }
        waits.extend(self.schedule_blocked(project, d));
        waits.extend(
            queue
                .and_then(|q| q.entries.get(name))
                .filter(|e| e.key == d.key)
                .and_then(|e| self.schedule_wait(e, d)),
        );
        if run.work.action.on_machine() {
            let machines = self.schedule_machines(&run);
            let tried: Vec<_> = machines
                .iter()
                .map(|m| self.schedule_place(project, &run, m))
                .collect();
            if !tried.iter().any(Result::is_ok) {
                waits.extend(tried.into_iter().filter_map(Result::err));
            }
        }
        if waits.is_empty() {
            out.push_str("nothing keeps it waiting now\n");
        } else {
            out.push_str(&format!("it would wait: {}\n", waits.join("; ")));
        }
        out.push_str("nothing was started\n");
        Ok(out)
    }

    /// A schedule's next timed start, from its queue or else from its rule.
    fn schedule_next(&self, project: &ProjectId, name: &str, d: &Definition) -> Option<u64> {
        let kept = self
            .schedule_queues
            .get(project)
            .and_then(|q| q.entries.get(name))
            .filter(|e| e.key == d.key)
            .and_then(|e| e.next);
        kept.or_else(|| {
            let zone = d.zone(&self.schedule_zones)?;
            d.initial(project, name, &zone, self.clock.now_ms)
        })
        .map(|alarm| alarm.wake_ms)
    }

    fn schedule_work(&self, project: &ProjectId, d: &Definition, run: &Run) -> String {
        let mut out = String::new();
        let date = d
            .zone(&self.schedule_zones)
            .zip(i64::try_from(self.clock.now_ms).ok())
            .and_then(|(zone, now)| {
                let at = jiff::Timestamp::from_millisecond(now).ok()?;
                Some(at.to_zoned_datetime(zone).date().to_string())
            })
            .unwrap_or_default();
        let repo = self.projects.get(project).map_or("", |p| p.repo.as_str());
        match &run.work.action {
            Action::Run(command) => {
                out.push_str(&format!("it would run the command {command}\n"));
                for (name, value) in run.values() {
                    out.push_str(&format!("  {name}={value}\n"));
                }
            }
            Action::Session { brief, .. } => {
                let marker = crate::schedule_report::made_marker(project, &run.name, RUN);
                let made = crate::schedule_run::made_note(&marker, None);
                let text = prompt(run, &date, repo, CHANGES, &made, RUN);
                out.push_str("it would start a session with this prompt\n");
                for line in text.lines() {
                    out.push_str(&format!("  {line}\n"));
                }
                let empty = missing(brief.as_deref().unwrap_or_default(), &run.input.payload);
                if !empty.is_empty() {
                    out.push_str(&format!("these have no value: {}\n", empty.join(", ")));
                }
            }
            Action::Issue(template) => {
                out.push_str(&format!("it would open an issue from {template}\n"));
            }
            Action::Open(template) => {
                let none = Default::default();
                let open = self.milestones.get(project).unwrap_or(&none);
                let value = |key: &str| reference(run, &date, repo, key);
                match template.draft(value, CHANGES, open) {
                    Err(why) => out.push_str(&format!("it would fail: {why}\n")),
                    Ok(draft) => {
                        out.push_str(
                            "it would open this issue, unless the last one it opened is open\n",
                        );
                        out.push_str(&format!("  title = {}\n", draft.title));
                        if !draft.labels.is_empty() {
                            out.push_str(&format!("  labels = {}\n", draft.labels.join(", ")));
                        }
                        if let Some(m) = &draft.milestone {
                            out.push_str(&format!("  milestone = {}\n", m.title));
                        }
                        for line in draft.body.lines() {
                            out.push_str(&format!("  {line}\n"));
                        }
                    }
                }
            }
            Action::Milestone(work) => {
                out.push_str(&format!("it would {}\n", work.words()));
            }
            Action::Workflow { run, milestone } => {
                let word = if *run { "run" } else { "wait" };
                out.push_str(&format!("it would set milestone {milestone} to {word}\n"));
            }
        }
        for (key, value) in &run.work.options {
            out.push_str(&format!("  {key} = {value}\n"));
        }
        out
    }
}

/// The event and match fields `brief` names that the change does not give.
fn missing(brief: &str, payload: &Option<Box<Payload>>) -> Vec<String> {
    let mut out = Vec::new();
    for part in brief.split('{').skip(1) {
        let Some((key, _)) = part.split_once('}') else {
            continue;
        };
        if (key.starts_with("event.") || key.starts_with("match."))
            && payload.as_ref().and_then(|p| p.lookup(key)).is_none()
            && !out.iter().any(|seen| seen == key)
        {
            out.push(key.to_owned());
        }
    }
    out
}
