//! Schedules read from a project's flow and from a person's machine file.

mod action;
mod allow;
mod calendar;
mod parse;
mod trigger;

use crate::ids::ProjectId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use action::{Catalog, Draft, DraftMilestone, Handover, Selector, Template};
pub(crate) use action::{fill, shortened};
pub use calendar::{Tick, Timing};
pub use parse::{personal, project};
pub use trigger::{Payload, Trigger};

impl Work {
    pub fn option(&self, name: &str) -> Option<&str> {
        self.options.get(name)?.as_str()
    }
    pub fn list(&self, name: &str) -> Vec<String> {
        self.options
            .get(name)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_owned()))
            .collect()
    }
    /// How many ended runs are kept with their logs and reports.
    pub fn keep(&self) -> usize {
        self.options
            .get("keep")
            .and_then(serde_json::Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(50)
    }
    pub fn timeout_ms(&self) -> u64 {
        self.option("timeout")
            .and_then(|s| {
                parse::duration(
                    &toml::Table::from_iter([("timeout".into(), toml::Value::String(s.into()))]),
                    "timeout",
                )
                .ok()
            })
            .unwrap_or(3_600_000)
    }
}

pub type Definitions = BTreeMap<String, Schedule>;
pub type Personal = BTreeMap<ProjectId, Definitions>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    pub entries: Definitions,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedule {
    pub timing: Timing,
    pub enabled: bool,
    pub zone: String,
    pub jitter_ms: u64,
    pub debounce_ms: u64,
    pub overlap: Overlap,
    pub limit: Option<Limit>,
    pub retries: u8,
    pub priority: u8,
    pub work: Work,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    pub action: Action,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Run(String),
    Session {
        skill: Option<String>,
        brief: Option<String>,
    },
    Issue(String),
    Workflow {
        run: bool,
        milestone: String,
    },
    /// Opens an issue, one at a time.
    Open(Box<Template>),
    /// Runs or pauses milestones.
    Milestone(Box<Handover>),
}

impl Action {
    /// Whether it runs a command or a session on a machine.
    pub fn on_machine(&self) -> bool {
        matches!(self, Self::Run(_) | Self::Session { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overlap {
    Queue,
    Skip,
    Allow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    pub count: u32,
    pub period_ms: u64,
}

mod control;
pub mod gallery;
mod plan;
mod preview;
mod queue;
mod summary;
mod verb;
pub use control::with_log;
pub(crate) use plan::LAST_RUN;
pub use plan::Plan;
pub(crate) use plan::WAITING;
pub use plan::{Resolved, ZoneRequest};
pub use queue::{
    Activation, Alarm, Cause, Change, Diagnostic, Entry, Missed, Problem, Queue, Reached,
    ResultOfRun, Run, Start, Switch, Waiting,
};
pub(crate) use summary::placement_key;
pub use summary::{Kind, Last, MATCH_PAGE, Source, State, Summary, Waits, match_text};
pub use verb::{USAGE, Verb};

#[cfg(test)]
#[path = "schedule_tests.rs"]
pub(crate) mod tests;
