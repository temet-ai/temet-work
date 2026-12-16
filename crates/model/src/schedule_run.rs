use crate::capacity::Slot;
use crate::ids::{MachineId, ProjectId};
use crate::model::Account;
use crate::schedule::{Action, Change, ResultOfRun, Run, fill, shortened};
use crate::schedule_report::{Made, Place};
use crate::{Event, Stream};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type Read = Arc<dyn Fn(&Window) -> Result<String, String> + Send + Sync>;
pub type Key = (ProjectId, u64);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub machine: MachineId,
    pub runner: String,
    pub account: Option<Account>,
    pub plugins: Vec<String>,
    pub session: bool,
    /// What a route gave its session in place of what the schedule and the defaults say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed: Option<Given>,
}

/// The agent a route gave a scheduled session; its runtime is the target's account's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Given {
    /// The route's id.
    pub route: String,
    /// The agent's id.
    pub agent: String,
    /// The model the session runs.
    pub model: String,
    /// Its effort; none for a runtime that takes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

impl Target {
    /// The model and effort its session runs, for a schedule that does `work`.
    pub fn runs(&self, work: &crate::schedule::Work) -> (Option<String>, Option<String>) {
        match &self.routed {
            Some(g) => (Some(g.model.clone()), g.effort.clone()),
            None => {
                let named = |key: &str| work.option(key).map(String::from);
                (named("model"), named("effort"))
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub project: ProjectId,
    pub after: Option<String>,
    pub through: Option<String>,
    pub from_ms: u64,
    pub since: Option<String>,
    pub date: String,
    pub repo: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub status: Option<i32>,
    pub cpu_ms: Option<u64>,
    pub peak_bytes: Option<u64>,
    pub timed_out: bool,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Preparing,
    Setup,
    Launching,
    Running,
    Stopping,
    Retry(u64),
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Execution {
    pub run: Run,
    pub target: Target,
    pub window: Window,
    pub slot: Slot,
    pub definition: String,
    pub server: String,
    pub id: String,
    pub admitted_ms: u64,
    pub started_ms: Option<u64>,
    pub ended_ms: Option<u64>,
    pub retry_reason: Option<String>,
    pub attempt: u32,
    pub phase: Phase,
    pub checkout: String,
    pub cwd: String,
    pub scratch: String,
    pub commit: Option<String>,
    pub terminal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_pending: Option<u64>,
    pub secret: Option<crate::sender::Digest>,
    pub result: Option<ResultOfRun>,
    pub log: Option<String>,
    pub verdict: Option<Verdict>,
    pub cleaned: bool,
    /// The text key of its report, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// Where its report goes, settled as it was admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_on: Option<Place>,
    /// What earlier runs made, as this one was given it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Made>,
    /// Whether what it made is still to be looked for.
    #[serde(default)]
    pub looking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Made>,
    /// What the daemon says the run did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Execution {
    pub fn holds_slot(&self) -> bool {
        self.run.work.action.on_machine() && !matches!(self.phase, Phase::Ended | Phase::Retry(_))
    }
    pub fn setup_slot(&self) -> Slot {
        Slot {
            command: true,
            job: format!("{} setup", self.slot.job),
            ..self.slot.clone()
        }
    }

    pub fn key(&self) -> Key {
        (self.window.project.clone(), self.run.id)
    }
    pub fn event(&self) -> Event {
        self.change(Change::Execution(Box::new(self.clone())))
    }
    pub fn change(&self, change: Change) -> Event {
        Event::ScheduleChanged {
            project: self.window.project.clone(),
            name: self.run.name.clone(),
            change: Box::new(change),
        }
    }
    pub fn finish(&mut self, result: ResultOfRun, now: u64) -> Vec<Event> {
        self.secret = None;
        let first = self.result.is_none();
        self.result.get_or_insert_with(|| result.clone());
        if first {
            self.report = Some(self.report_key());
            self.looking = self.run.work.action.on_machine()
                && self.started_ms.is_some()
                && result != ResultOfRun::Unavailable;
        }
        self.ended_ms = Some(now);
        self.phase = if self.phase != Phase::Ended
            && (self.terminal.is_some() || self.phase == Phase::Launching)
        {
            Phase::Stopping
        } else {
            Phase::Ended
        };
        let mut events = vec![self.event()];
        if first {
            events.push(self.change(Change::Finished {
                id: self.run.id,
                result,
            }));
        }
        events
    }
    pub fn log_key(&self) -> String {
        format!("schedule/{}/log", self.id)
    }
    pub fn command(&self) -> bool {
        matches!(self.run.work.action, Action::Run(_))
    }
    pub fn session(&self) -> bool {
        matches!(self.run.work.action, Action::Session { .. })
    }
    /// Whether the next run reads the changes after this one's.
    pub fn read_on(&self) -> bool {
        self.commit.is_some()
            || matches!(self.run.work.action, Action::Open(_))
                && self.result == Some(ResultOfRun::Passed)
    }
    pub fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            ("TEMET_WORK_SCHEDULE".into(), self.run.name.clone()),
            ("TEMET_WORK_PROJECT".into(), self.window.project.0.clone()),
            ("TEMET_WORK_REPO".into(), self.window.repo.clone()),
            ("TEMET_WORK_FOLDER".into(), self.cwd.clone()),
            (
                "TEMET_WORK_SINCE".into(),
                self.window.since.clone().unwrap_or_default(),
            ),
            (
                "TEMET_WORK_CHANGES".into(),
                format!("{}/changes", self.scratch),
            ),
            ("TEMET_WORK_RUN".into(), self.id.clone()),
            ("TEMET_WORK_RUN_MARKER".into(), self.marker()),
            (
                "TEMET_WORK_MADE".into(),
                self.found.as_ref().map(Made::shown).unwrap_or_default(),
            ),
        ];
        env.extend(self.run.values());
        env
    }

    /// What the reference `{key}` stands for, empty for a field this run lacks; none for a name
    /// that is no reference.
    pub fn reference(&self, key: &str) -> Option<String> {
        reference(&self.run, &self.window.date, &self.window.repo, key)
    }

    pub fn prompt(&self, changes: &str) -> String {
        prompt(
            &self.run,
            &self.window.date,
            &self.window.repo,
            changes,
            &made_note(&self.marker(), self.found.as_ref()),
            &self.id,
        )
    }
}

/// What a session reads of the work earlier runs made and of the marker for its own.
pub fn made_note(marker: &str, found: Option<&Made>) -> String {
    let mut out = String::new();
    if let Some(found) = found.filter(|f| !f.links.is_empty()) {
        out.push_str(&format!(
            "\nEarlier runs of this schedule made {}.",
            found.shown()
        ));
    }
    out.push_str(&format!(
        "\nPut this line on its own in the text of each issue and pull request you open. \
         Later runs find them by it.\n{marker}"
    ));
    out
}

/// As [`Execution::reference`], for a run of `date` in `repo`.
pub fn reference(run: &Run, date: &str, repo: &str, key: &str) -> Option<String> {
    match key {
        "date" => Some(date.to_owned()),
        "repo" => Some(repo.to_owned()),
        k if k.starts_with("match.") || k.starts_with("event.") => {
            Some(run.lookup(k).unwrap_or_default())
        }
        _ => None,
    }
}

/// The text a session run starts with, its placeholders filled and `made` after them.
pub fn prompt(run: &Run, date: &str, repo: &str, changes: &str, made: &str, id: &str) -> String {
    let Action::Session { skill, brief } = &run.work.action else {
        return String::new();
    };
    let mut out = String::new();
    if let Some(skill) = skill {
        out.push('/');
        out.push_str(skill.trim_start_matches('/'));
        out.push('\n');
    }
    out.push_str(&fill(brief.as_deref().unwrap_or_default(), |key| {
        if key == "changes" {
            return Some(shortened(changes, "\n[Full list in $TEMET_WORK_CHANGES]"));
        }
        reference(run, date, repo, key)
    }));
    out.push_str(made);
    out.push_str(&format!(
        "\nSend your result on standard input to temet-work note --run {id} -"
    ));
    out
}

impl Run {
    /// The variables that carry the change's fields and captures.
    pub fn values(&self) -> Vec<(String, String)> {
        let mut env = Vec::new();
        let Some(payload) = &self.input.payload else {
            return env;
        };
        for (prefix, fields) in [
            ("event", serde_json::to_value(&payload.event)),
            ("match", serde_json::to_value(&payload.captures)),
        ] {
            let Ok(serde_json::Value::Object(map)) = fields else {
                continue;
            };
            for key in map.keys() {
                if let Some(value) = self.lookup(&format!("{prefix}.{key}")) {
                    let name = format!("{prefix}_{key}")
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() {
                                c.to_ascii_uppercase()
                            } else {
                                '_'
                            }
                        })
                        .collect::<String>();
                    env.push((format!("TEMET_WORK_{name}"), value));
                }
            }
        }
        env
    }
    pub fn low_disk(&self) -> bool {
        matches!(self.work.action, Action::Run(_))
            && self.lookup("event.kind").as_deref() == Some("low_disk")
    }
    pub fn slot(&self, p: &ProjectId, machine: MachineId) -> Slot {
        Slot {
            owner: Stream::Project(p.clone()),
            machine,
            command: matches!(self.work.action, Action::Run(_)),
            job: format!("{p} schedule {} ({})", self.name, self.input.arrival),
        }
    }
}
