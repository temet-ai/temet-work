//! One request for a verdict when a review round passes its budget.

use crate::ids::{AgentId, IssueId};

/// The start time passed to a continued review's session reader.
pub const REVIEW_STARTED_MS: &str = "TEMET_WORK_REVIEW_STARTED_MS";

/// The review step that owned a usage read when it began.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewRead {
    pub stage: String,
    pub seat: Option<String>,
    pub generation: Option<u32>,
    /// The issue under review.
    pub issue: IssueId,
    /// The agent doing the review.
    pub agent: AgentId,
    /// The round of the review.
    pub round: u8,
    /// The open step of that reviewer.
    pub step: u32,
}
