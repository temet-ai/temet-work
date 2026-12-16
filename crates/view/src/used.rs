//! What an issue's agents used. A live agent's reading is not logged; the last one is logged as
//! [`Event::AgentUsed`] just before the agent ends, kept on it ([`crate::model::Agent::used`])
//! and added up by role, runtime and model ([`by_role`]).

pub use temet_work_model::used::RoleUse;

use std::collections::BTreeMap;

#[cfg(test)]
use crate::event::Event;
use crate::ids::IssueId;
use crate::model::Role;
use crate::world::World;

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
