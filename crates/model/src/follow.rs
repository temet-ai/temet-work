//! The state as keyed items for a front end that follows a summary: a line per project and no
//! issue. A followed project adds its issues without their heavy fields, and a followed issue
//! adds those. [`Snapshot::diff`] names what changed; [`Following`] says which items are heard.

use serde::{Deserialize, Serialize};

use crate::ids::{IssueId, ProjectId};

/// What a connection follows besides the summary.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Followed {
    /// Every open issue of one project, without their heavy fields.
    Project(ProjectId),
    /// One issue's heavy fields.
    Issue(IssueId),
    /// The open tracker rows of one project, with pending edits.
    List(ProjectId),
}
