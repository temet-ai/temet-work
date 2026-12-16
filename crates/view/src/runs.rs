//! The runs of one issue: each agent's work, and the loop's merge, under the stage
//! it belonged to, built from the issue's events ([`runs`]).

#[cfg(test)]
use crate::ids::AgentId;
#[cfg(test)]
use crate::model::AgentState;
pub use temet_work_model::runs::{KINDS, RunVerdict, is_read};
pub use temet_work_world::runs::{Fold, Run, RunEnd, StageRuns, stage_of};

#[cfg(test)]
#[path = "runs_tests.rs"]
pub(crate) mod tests;
