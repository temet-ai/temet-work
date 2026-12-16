//! The work loop: state built from events, and the effects each event asks for.
//! [`World::apply`] takes one event, changes the state and returns what the daemon
//! must do. Nothing here reads a clock, a file or the network.

pub use temet_work_world::world::World;

pub use temet_work_model::world::{
    Counters, LOCAL, LOST_PER_START, Missing, OLD_REVIEW_ROUNDS, RESUME_LOST_WITHIN_MS, Updated,
};

#[cfg(test)]
use crate::effect::Effect;
#[cfg(test)]
use crate::event::{Event, Verdict};
#[cfg(test)]
use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId,
};
#[cfg(test)]
use crate::model::{
    Agent, AgentState, DecisionKind, FolderKind, Issue, PointState, Role, Stage, Step,
};
#[cfg(test)]
use crate::settings::{Scope, Value};
#[cfg(test)]
use std::collections::BTreeMap;

/// The number the next decision takes.
pub fn next_decision(world: &World) -> u64 {
    let held = world.decisions.keys().next_back().map_or(0, |d| d.0);
    crate::claims::decision_number(world, held.max(world.counters.last_decision) + 1)
}

#[cfg(test)]
#[path = "world_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "world_settings_tests.rs"]
mod settings_scope;

#[cfg(test)]
#[path = "world_states_tests.rs"]
mod states;

#[cfg(test)]
#[path = "world_stops_tests.rs"]
mod stops;

#[cfg(test)]
#[path = "world_moves_tests.rs"]
mod moves;

#[cfg(test)]
#[path = "world_channel_tests.rs"]
mod channel;

#[cfg(test)]
#[path = "world_removal_tests.rs"]
mod removal;

#[cfg(test)]
#[path = "world_stages_tests.rs"]
mod stages_run;

#[cfg(test)]
#[path = "world_switch_back_tests.rs"]
mod switch_back;

#[cfg(test)]
#[path = "world_escalation_tests.rs"]
mod escalation;

#[cfg(test)]
#[path = "world_resume_tests.rs"]
mod resume;

#[cfg(test)]
#[path = "world_rounds_tests.rs"]
mod rounds;

#[cfg(test)]
#[path = "world_one_round_tests.rs"]
mod one_round;

#[cfg(test)]
#[path = "world_revision_tests.rs"]
mod revision;

#[cfg(test)]
#[path = "world_slots_tests.rs"]
mod slots;

#[cfg(test)]
#[path = "world_main_red_tests.rs"]
mod main_red_tests;
