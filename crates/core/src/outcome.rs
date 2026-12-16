//! What came of a review verdict or an arbiter's ruling once its issue settles
//! it ([`Outcome`]), set once on the verdict or ruling and counted on its issue
//! ([`Issue::outcomes`]) by role and by the `[[agent]]` the agent ran as.

#[cfg(test)]
#[cfg(test)]
use crate::model::{Outcome, Role};
#[cfg(test)]
#[cfg(test)]
use crate::world::World;
#[cfg(test)]
#[cfg(test)]
use temet_work_model::outcome::count;

#[cfg(test)]
#[path = "outcome_tests.rs"]
mod tests;
