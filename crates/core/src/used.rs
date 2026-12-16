//! What an issue's agents used. A live agent's reading is not logged; the last one is logged as
//! [`Event::AgentUsed`] just before the agent ends, kept on it ([`crate::model::Agent::used`])
//! and added up by role, runtime and model ([`by_role`]).

pub use temet_work_view::used::by_role;

pub use temet_work_model::used::RoleUse;

use crate::event::Event;
#[cfg(test)]
use crate::ids::AgentId;
use crate::model::AgentState;
#[cfg(test)]
use crate::model::Role;
use crate::world::World;

/// The `AgentUsed` event to log just before `event` when it ends an agent that
/// is still live, has no `used` yet and has a reading in the world; none
/// otherwise.
pub(crate) fn at_end(world: &World, event: &Event) -> Option<Event> {
    let Event::AgentChanged {
        agent,
        state: AgentState::Ended,
        ..
    } = event
    else {
        return None;
    };
    let a = world.agents.get(agent)?;
    if a.state == AgentState::Ended || a.used.is_some() {
        return None;
    }
    let reading = world.readings.get(agent)?;
    Some(Event::AgentUsed {
        agent: agent.clone(),
        tokens: reading.total_tokens,
        cost_cents: reading.cost_cents,
        requests: reading.requests,
    })
}

#[cfg(test)]
#[path = "used_tests.rs"]
pub(crate) mod tests;
