//! The work loop: state built from events, and the effects each event asks for.
//! [`World::apply`] takes one event, changes the state and returns what the daemon
//! must do. Nothing here reads a clock, a file or the network.

pub use temet_work_command::world::next_decision;

pub use temet_work_world::world::World;

pub use temet_work_model::world::{
    Counters, LOCAL, LOST_PER_START, Missing, OLD_REVIEW_ROUNDS, RESUME_LOST_WITHIN_MS, Updated,
};

#[cfg(test)]
use crate::effect::Effect;
#[cfg(test)]
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "world_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "world_moves_tests.rs"]
mod moves;

#[cfg(test)]
#[path = "world_slots_tests.rs"]
mod slots;
