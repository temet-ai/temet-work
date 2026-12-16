//! What an issue's agents used. A live agent's reading is not logged; the last one is logged as
//! [`Event::AgentUsed`] just before the agent ends, kept on it ([`crate::model::Agent::used`])
//! and added up by role, runtime and model ([`by_role`]).

pub use temet_work_model::used::RoleUse;

use std::collections::BTreeMap;

use crate::event::Event;
#[cfg(test)]
#[cfg(test)]
use crate::ids::AgentId;
use crate::ids::IssueId;
use crate::model::{AgentState, Role};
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

/// What the agents of `issue` that reported a reading used, by role in the
/// order the roles are declared, then by runtime and model.
pub fn by_role(world: &World, issue: &IssueId) -> Vec<RoleUse> {
    let mut groups: BTreeMap<(Role, Option<String>, Option<String>), RoleUse> = BTreeMap::new();
    for a in world.agents.values() {
        let (Some(used), true) = (a.used, a.issue.as_ref() == Some(issue)) else {
            continue;
        };
        let g = groups
            .entry((a.role, a.runtime.clone(), a.model.clone()))
            .or_insert_with(|| RoleUse {
                role: a.role.name().into(),
                runtime: a.runtime.clone(),
                model: a.model.clone(),
                agents: 0,
                tokens: 0,
                cost_cents: None,
            });
        g.agents += 1;
        g.tokens += used.added_tokens;
        if let Some(c) = used.added_cents {
            g.cost_cents = Some(g.cost_cents.unwrap_or(0) + c);
        }
    }
    groups.into_values().collect()
}

#[cfg(test)]
#[path = "used_tests.rs"]
pub(crate) mod tests;
