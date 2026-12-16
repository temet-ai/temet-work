//! The runs of one issue: each agent's work, and the loop's merge, under the stage
//! it belonged to, built from the issue's events ([`runs`]).

use crate::event::Event;
use crate::model::AgentState;
use serde::{Deserialize, Serialize};

/// What a reviewer or an arbiter decided in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunVerdict {
    /// The reviewer approved.
    Approve,
    /// The reviewer blocked.
    Revise,
    /// The arbiter sent the change back to its author.
    Fix,
}

/// The event kinds [`runs`] reads: what a store returns for it.
pub const KINDS: &[&str] = &[
    "StageStartRequested",
    "AgentStarted",
    "AgentChanged",
    "SessionResumed",
    "SessionNotResumed",
    "SessionFound",
    "NoteWritten",
    "AgentNotStarted",
    "AgentStoppedByPerson",
    "PlanWritten",
    "SeatReviewRecorded",
    "PullRequestReady",
    "ReviewFinished",
    "ChecksFinished",
    "DecisionMade",
    "Merged",
    "FindingProgress",
    "FindingClosed",
    "StageMoved",
    "Moved",
    "PullHead",
];

/// Whether `event` is a row [`runs`] reads: of a kind in [`KINDS`], and an
/// agent change only where the agent ends or its turn errors.
pub fn is_read(event: &Event) -> bool {
    match event {
        Event::AgentChanged { state, .. } => {
            matches!(state, AgentState::Ended | AgentState::Errored { .. })
        }
        other => KINDS.contains(&other.kind()),
    }
}
