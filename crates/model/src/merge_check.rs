//! One issue at a time checks its change and merges in each repository.

use crate::ids::IssueId;

/// A project's current check, held until this issue merges or leaves merging.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MergeCheck {
    /// The issue holding the worktree.
    pub issue: IssueId,
    /// The pull request head under review.
    pub head: String,
    /// The default branch head the check passed on, absent while running.
    pub main: Option<String>,
    #[serde(default)]
    pub execution: u32,
    #[serde(default)]
    pub attempt: u32,
}
