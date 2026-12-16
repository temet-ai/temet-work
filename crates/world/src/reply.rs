//! What the daemon answers a [`Request`](crate::Request) with.

use crate::version::Version;
use serde::{Deserialize, Serialize};

/// The current revision on a changed refusal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub code: ConflictCode,
    pub current: Version,
}

/// The reason a precondition failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictCode {
    Changed,
}
