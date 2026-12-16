use super::{Action, Run, plan::Definition};
use crate::World;
use crate::ids::ProjectId;
use crate::schedule_run::{prompt, reference};
use temet_work_model::schedule::preview::{CHANGES, RUN, missing};

impl World {
    /// A schedule's next timed start, from its queue or else from its rule.
    pub fn schedule_next(&self, project: &ProjectId, name: &str, d: &Definition) -> Option<u64> {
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

    pub fn schedule_work(&self, project: &ProjectId, d: &Definition, run: &Run) -> String {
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
