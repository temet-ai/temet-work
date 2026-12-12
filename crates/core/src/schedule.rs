//! Schedules read from a project's flow and from a person's machine file.

mod calendar;
mod parse;
mod trigger;

use crate::ids::ProjectId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use calendar::{Tick, Timing};
pub use parse::{personal, project};
pub use trigger::{Payload, Trigger};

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

mod plan;
mod queue;
pub use plan::Plan;
pub use plan::{Resolved, ZoneRequest};
pub use queue::{
    Activation, Alarm, Cause, Change, Diagnostic, Entry, Missed, Problem, Queue, ResultOfRun, Run,
    Start, Waiting,
};

#[cfg(test)]
#[path = "schedule_tests.rs"]
pub(crate) mod tests;
