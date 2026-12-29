//! The loop's state as data for a front end and `status --json`. Times are milliseconds since
//! 1970, dates `YYYY-MM-DD`. Left out: agents' secret digests and limit marks, folder paths, a
//! plan's settings and repositories, the fix list, settings, rules and the waiting list.

use crate::model::{AgentState, Stage};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerState {
    pub read_ms: Option<u64>,
    pub failed: Option<ReadFailure>,
    pub held_until_ms: Option<u64>,
    pub reading: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadFailure {
    pub why: String,
    pub since_ms: u64,
}

/// A condition that keeps an issue from advancing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    Readiness,
    ComparingPlans,
    OutOfScope,
    Blocker,
    Milestone,
    Held,
    Stopped,
    Slot,
    Disk,
    BranchInUse,
    BugTest,
    MainRed,
    MissingInput,
    PersonMerge,
    PersonIntake,
    WorkflowManual,
    ProjectPaused,
    WorkflowStop,
    NoGroup,
    /// A stage failed after the merge, and a person can start it again.
    StageFailed,
    #[serde(other)]
    Unknown,
}

/// One reason an issue waits and the words a client can show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    pub kind: WaitKind,
    pub words: String,
}

/// Where an issue is in the loop, as one word. They sort in the loop's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageWord {
    /// [`Stage::New`].
    New,
    /// [`Stage::Refining`].
    Refining,
    /// [`Stage::Ready`].
    Ready,
    /// [`Stage::Working`].
    Working,
    /// [`Stage::InReview`].
    InReview,
    /// [`Stage::Fixing`].
    Fixing,
    /// [`Stage::Arbitration`].
    Arbitration,
    /// [`Stage::Merging`].
    Merging,
    /// [`Stage::Done`].
    Done,
    /// A word this build lacks, from a newer daemon. It sorts after the others.
    #[default]
    #[serde(other)]
    Unknown,
}

impl StageWord {
    /// Every word this build knows, in the loop's order.
    pub const ALL: [StageWord; 9] = [
        Self::New,
        Self::Refining,
        Self::Ready,
        Self::Working,
        Self::InReview,
        Self::Fixing,
        Self::Arbitration,
        Self::Merging,
        Self::Done,
    ];

    /// The word as the view, `move` and the command line spell it (`in_review`).
    pub fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Refining => "refining",
            Self::Ready => "ready",
            Self::Working => "working",
            Self::InReview => "in_review",
            Self::Fixing => "fixing",
            Self::Arbitration => "arbitration",
            Self::Merging => "merging",
            Self::Done => "done",
            Self::Unknown => "unknown",
        }
    }

    /// Every word this build knows, as `move` lists them in a refusal.
    pub fn listed() -> String {
        Self::ALL.map(Self::name).join(", ")
    }

    /// Reads a word as [`StageWord::name`] spells it, or says which words there are.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|w| w.name() == s)
            .ok_or_else(|| format!("no stage {s}; the stages are {}", Self::listed()))
    }
}

impl From<Stage> for StageWord {
    fn from(stage: Stage) -> Self {
        match stage {
            Stage::New => Self::New,
            Stage::Refining => Self::Refining,
            Stage::Ready => Self::Ready,
            Stage::Working => Self::Working,
            Stage::InReview { .. } => Self::InReview,
            Stage::Fixing { .. } => Self::Fixing,
            Stage::Arbitration { .. } => Self::Arbitration,
            Stage::Merging => Self::Merging,
            Stage::Done => Self::Done,
        }
    }
}

/// What an agent is doing, as one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateWord {
    /// [`AgentState::Working`].
    Working,
    /// [`AgentState::Idle`].
    Idle,
    /// [`AgentState::Blocked`].
    Blocked,
    /// [`AgentState::Errored`].
    Errored,
    /// [`AgentState::Ended`].
    Ended,
    /// A word this build lacks, from a newer daemon. It sorts after the others.
    #[serde(other)]
    Unknown,
}

impl From<&AgentState> for StateWord {
    fn from(state: &AgentState) -> Self {
        match state {
            AgentState::Working { .. } => Self::Working,
            AgentState::Idle => Self::Idle,
            AgentState::Blocked { .. } => Self::Blocked,
            AgentState::Errored { .. } => Self::Errored,
            AgentState::Ended => Self::Ended,
            AgentState::Unknown => Self::Unknown,
        }
    }
}
