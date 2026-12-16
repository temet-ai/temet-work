use super::{Action, ResultOfRun};
use crate::ids::ProjectId;
use crate::repository_change::Change;
use crate::schedule_run::Execution;
use crate::version::Version;
use serde::{Deserialize, Serialize};

/// One schedule as lists, the view and followers show it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub name: String,
    pub source: Source,
    /// When it starts, in a few words.
    pub starts: String,
    pub does: Kind,
    pub state: State,
    /// The version to send with `on` and `off`.
    pub version: Version,
    /// Its next timed start, in milliseconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<Last>,
    /// Its admitted runs that have not ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub running: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Waits>,
    /// Why no run of it is decided now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
    /// The daemon that decides its runs; none while no daemon holds the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
}

/// The file that defines a schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Project,
    Personal,
}

/// What a run of a schedule is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Command,
    Session,
    Issue,
    Workflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    On,
    /// A person turned it off.
    Off,
    /// Its file disables it.
    Disabled,
}

/// The newest run of a schedule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Last {
    pub run: u64,
    pub at_ms: u64,
    /// `running`, `passed`, `skipped`, `failed`, `refused` or `unavailable`.
    pub result: String,
}

/// The one run that waits in a schedule's queue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waits {
    /// The earliest it can start; none while another run must end first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl From<&Action> for Kind {
    fn from(action: &Action) -> Self {
        match action {
            Action::Run(_) => Self::Command,
            Action::Session { .. } => Self::Session,
            Action::Issue(_) | Action::Open(_) => Self::Issue,
            Action::Workflow { .. } | Action::Milestone(_) => Self::Workflow,
        }
    }
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Command => "a command",
            Self::Session => "a session",
            Self::Issue => "an issue",
            Self::Workflow => "a workflow change",
        }
    }
}

/// A run's outcome in one word.
pub fn outcome(e: &Execution) -> &'static str {
    match &e.result {
        None => "running",
        Some(ResultOfRun::Passed) => "passed",
        Some(ResultOfRun::Skipped(_)) => "skipped",
        Some(ResultOfRun::Failed(_)) => "failed",
        Some(ResultOfRun::Refused(_)) => "refused",
        Some(ResultOfRun::Unavailable) => "unavailable",
    }
}

/// The Problems key of what keeps a run of a schedule from every machine.
pub fn placement_key(project: &ProjectId, name: &str) -> String {
    format!("schedule placement {project}/{name}")
}

/// The newest changes a filter is tried on.
pub const MATCH_PAGE: usize = 40;

/// The answer to `schedule PROJECT match`, over changes of one kind, newest first.
pub fn match_text(
    kind: crate::repository_change::Kind,
    key: &str,
    patterns: &[String],
    changes: &[Change],
) -> Result<String, String> {
    let trigger = super::Trigger::of(kind, key, patterns)?;
    let mut rows = String::new();
    let mut accepted = 0;
    for change in changes {
        let fields = serde_json::to_value(change).map_err(|e| e.to_string())?;
        let value = match &fields[key] {
            serde_json::Value::Null => "none".into(),
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let verdict = match trigger.check(change) {
            Ok(payload) => {
                accepted += 1;
                let found: Vec<_> = payload
                    .captures
                    .iter()
                    .map(|(name, text)| format!("{name}={text}"))
                    .collect();
                match found.is_empty() {
                    true => "matches".to_owned(),
                    false => format!("matches, {}", found.join(", ")),
                }
            }
            Err(why) => format!("no, {why}"),
        };
        rows.push_str(&format!("{} {key} {value}: {verdict}\n", change.id));
    }
    let kind = kind.name();
    if changes.is_empty() {
        return Ok(format!("no {kind} change has been recorded to try it on\n"));
    }
    Ok(format!(
        "{accepted} of the last {} {kind} changes match\n{rows}",
        changes.len()
    ))
}
