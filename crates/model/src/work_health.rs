//! Per-issue session, review and worktree measurements.

use crate::ids::{AgentId, FolderId, IssueId, MachineId};
use crate::model::SessionRequests;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The prepared worktree a machine was asked to measure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub folder: FolderId,
    pub machine: MachineId,
    pub issue: IssueId,
    pub path: String,
    pub daemon: Option<String>,
    pub commit: Option<String>,
}

/// A worktree's allocated space when readable, and the time it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeSample {
    pub tree: Worktree,
    pub bytes: Option<u64>,
    pub at_ms: u64,
}

/// The limits that report a problem without changing a stage's behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub requests: u64,
    pub rounds: u64,
    pub gb: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            requests: 200,
            rounds: 3,
            gb: 50,
        }
    }
}

/// One live session's counts or the observation kept when its step ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub agent: AgentId,
    pub step: Option<u32>,
    pub stage: String,
    pub live: bool,
    pub requests: SessionRequests,
}

/// Space allocated to an issue's worktree, when the machine could read it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub machine: MachineId,
    pub folder: FolderId,
    pub bytes: Option<u64>,
    pub at_ms: u64,
}

/// The issue's observed session counts, completed review rounds and worktree sizes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkHealth {
    pub sessions: Vec<Session>,
    pub rounds: BTreeMap<String, u64>,
    pub trees: Vec<Size>,
}

/// Prefix of the problems derived from per-issue readings.
pub const KEY: &str = "health: work ";

impl Session {
    pub fn label(&self) -> String {
        match self.step {
            Some(step) => format!("step {step} {} ({})", self.stage, self.agent),
            None => format!("{} ({})", self.stage, self.agent),
        }
    }
}

impl WorkHealth {
    /// Lines printed for this issue, including readings within the limits.
    pub fn lines(&self, id: &str, now_ms: u64) -> Vec<String> {
        let age = |at_ms| match now_ms.saturating_sub(at_ms) / 60_000 {
            0 => "less than a minute ago".to_owned(),
            1 => "one minute ago".to_owned(),
            n => format!("{n} minutes ago"),
        };
        let mut lines = Vec::new();
        for session in &self.sessions {
            let r = session.requests;
            let hour = r
                .hour
                .map(|n| n.to_string())
                .unwrap_or_else(|| "unknown".into());
            let state = if session.live {
                "read"
            } else {
                "final reading"
            };
            let noun = if r.total == 1 { "request" } else { "requests" };
            lines.push(format!(
                "{id} {} {} {noun}, {hour} in the last hour ({state} {})",
                session.label(),
                r.total,
                age(r.at_ms)
            ));
        }
        for (name, rounds) in &self.rounds {
            let noun = if *rounds == 1 { "round" } else { "rounds" };
            lines.push(format!("{id} {name} {rounds} review {noun}"));
        }
        for tree in &self.trees {
            let size = tree
                .bytes
                .map(|n| format!("{n} bytes"))
                .unwrap_or_else(|| "unavailable".into());
            lines.push(format!(
                "{id} worktree {} on {} {size} (read {})",
                tree.folder,
                tree.machine,
                age(tree.at_ms)
            ));
        }
        lines
    }
}
