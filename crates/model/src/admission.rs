//! Launch attempts kept independently of session outcomes. Each work item,
//! machine and account has a bounded start rate, including cancelled starts.

use crate::ids::{AgentId, GroupId, IssueId, MachineId};
use crate::launch::Launch;
use crate::model::Role;

/// The period in which one work item and role may start three sessions.
pub const WINDOW_MS: u64 = 15 * 60_000;
/// The most launches of one work item and role within [`WINDOW_MS`].
pub const STARTS: usize = 3;
/// The period of the machine and account burst limits.
pub const BURST_MS: u64 = 60_000;
/// The most launches on a machine or account within [`BURST_MS`].
pub const BURST: usize = 30;

/// What a runner says when it refuses a start because an earlier one failed.
pub const RESTS: &str = " starts no terminal on ";

/// The work whose launch attempts share a limit and an in-flight slot.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Key {
    /// One role on an issue, across stage changes and replacement agents.
    Issue { issue: IssueId, role: Role },
    /// One role scoped to a named flow stage and optional reviewer seat.
    Seat {
        issue: IssueId,
        role: Role,
        stage: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<String>,
    },
    /// One role that works for a whole group.
    Group { group: GroupId, role: Role },
}

impl Launch {
    pub fn same_target(&self, other: &Self) -> bool {
        self.discussion == other.discussion
            && self.machine == other.machine
            && self.account == other.account
            && self.execution == other.execution
            && self.variant == other.variant
            && self.brief.runtime == other.brief.runtime
            && self.brief.model == other.brief.model
            && self.brief.folder == other.brief.folder
    }
}

impl Key {
    /// The key for an issue's role or a role that works for its group.
    pub fn new(group: &GroupId, issue: Option<&IssueId>, role: Role) -> Self {
        match issue {
            Some(issue) => Self::Issue {
                issue: issue.clone(),
                role,
            },
            None => Self::Group {
                group: group.clone(),
                role,
            },
        }
    }

    /// The key for a launch, scoped to its flow stage and reviewer seat when present.
    pub fn for_launch(launch: &Launch) -> Self {
        match (&launch.brief.issue, &launch.stage) {
            (Some(issue), Some(stage)) => Self::Seat {
                issue: issue.clone(),
                role: launch.brief.role,
                stage: stage.clone(),
                seat: launch.seat.clone(),
            },
            _ => Self::new(
                &launch.group,
                launch.brief.issue.as_ref(),
                launch.brief.role,
            ),
        }
    }

    /// The stream that owns these attempts.
    pub fn stream(&self) -> crate::Stream {
        match self {
            Self::Issue { issue, .. } | Self::Seat { issue, .. } => {
                crate::Stream::Issue(issue.clone())
            }
            Self::Group { .. } => crate::Stream::Global,
        }
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Issue { issue, role } => write!(f, "{issue} {}", role.name()),
            Self::Seat {
                issue,
                role,
                stage,
                seat: Some(seat),
            } => write!(f, "{issue} {} ({stage}/{seat})", role.name()),
            Self::Seat {
                issue,
                role,
                stage,
                seat: None,
            } => write!(f, "{issue} {} ({stage})", role.name()),
            Self::Group { group, role } => write!(f, "{group} {}", role.name()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadinessWait {
    pub key: Key,
    pub execution: Option<u32>,
    pub until_ms: u64,
    pub resume: Option<AgentId>,
    pub reason: String,
}

/// Whether a recorded launch is awaiting a definite terminal outcome.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Phase {
    /// A start recorded without an in-flight reservation.
    Recorded,
    /// The start or cancellation has not been resolved.
    Pending,
    /// The terminal started, definitely did not start, or was stopped.
    Settled,
}

/// A launch counted before its program runs, regardless of its eventual outcome.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Attempt {
    /// The agent id, also the attempt's stable identity.
    pub agent: AgentId,
    /// When the start was recorded, in milliseconds since 1970.
    pub at_ms: u64,
    /// Where the terminal is started.
    pub machine: MachineId,
    /// The account whose quota and burst limit it uses.
    pub account: Option<crate::quota::Key>,
    /// Whether the external start has been resolved.
    pub phase: Phase,
}

/// Why a launch waits, and when its rate limit next allows a start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wait {
    pub reason: String,
    pub until_ms: Option<u64>,
}

pub fn rate(mut times: Vec<u64>, now: u64, window: u64, max: usize) -> Option<u64> {
    times.retain(|at| at.saturating_add(window) > now);
    times.sort_unstable();
    (times.len() >= max).then(|| times[times.len() - max].saturating_add(window))
}
