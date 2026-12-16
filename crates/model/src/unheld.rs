//! Work seen by this daemon that no live issue holds.

use crate::ids::{FolderId, MachineId, ProjectId};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PullId {
    pub host: String,
    pub repo: String,
    pub number: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Observation {
    /// An open pull from this repository, or a terminal state without a branch.
    Pull { id: PullId, branch: Option<String> },
    Worktree {
        project: ProjectId,
        machine: MachineId,
        folder: FolderId,
        path: String,
        dirty: bool,
    },
}
