//! Rules on trial: a proposed rule ends the briefs of the next issues its
//! group starts, and is kept or reverted by how those issues compare with as
//! many the group merged before it ([`crate::model::Measured`]).

pub use temet_work_command::trial::trial_before;

pub use temet_work_model::trial::TRIAL_ISSUES;

#[cfg(test)]
use crate::event::Event;
#[cfg(test)]
use crate::ids::RuleId;
#[cfg(test)]
use crate::model::RuleState;
#[cfg(test)]
use crate::world::World;

#[cfg(test)]
#[path = "trial_tests.rs"]
mod tests;
