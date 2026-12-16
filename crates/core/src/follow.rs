//! The state as keyed items for a front end that follows a summary: a line per project and no
//! issue. A followed project adds its issues without their heavy fields, and a followed issue
//! adds those. [`Snapshot::diff`] names what changed; [`Following`] says which items are heard.

pub use temet_work_view::follow::{
    AtWork, Change, DaemonLine, Following, IssueDetail, IssueLine, Item, Key, Mirror,
    ProjectSummary, Snapshot, StageCount,
};

pub use temet_work_world::follow::{CommandProgress, CommandState};

pub use temet_work_model::follow::Followed;

#[cfg(test)]
use std::collections::BTreeMap;

#[cfg(test)]
use crate::ids::{AgentId, GroupId, IssueId, ProjectId};
#[cfg(test)]
use crate::view::View;

#[cfg(test)]
#[path = "follow_tests.rs"]
pub(crate) mod tests;
