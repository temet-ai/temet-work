//! The runs of one issue: each agent's work, and the loop's merge, under the stage
//! it belonged to, built from the issue's events ([`runs`]).

pub use temet_work_world::runs::{Fold, Run, RunEnd, StageRuns, stage_of};

use crate::event::Event;
#[cfg(test)]
#[cfg(test)]
use crate::ids::AgentId;
#[cfg(test)]
#[cfg(test)]
use crate::model::AgentState;
pub use temet_work_model::runs::{KINDS, RunVerdict, is_read};

/// The runs of one issue from its `(at_ms, event)` rows, oldest first, of the
/// kinds [`is_read`] says. A run's stage is the issue's when its agent started;
/// a block that goes to arbitration reads as such from the arbiter's start.
pub fn runs(rows: &[(u64, Event)]) -> Vec<StageRuns> {
    let mut fold = Fold::default();
    for (at, event) in rows {
        fold.apply(*at, event);
    }
    fold.finish()
}

#[cfg(test)]
#[path = "runs_tests.rs"]
pub(crate) mod tests;
