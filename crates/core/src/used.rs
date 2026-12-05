//! What an issue's agents used, kept after each agent ends. A live agent's
//! reading ([`crate::model::Reading`]) is not logged, and is gone when its
//! agent ends or the daemon restarts. The host logs the last one just before
//! the end, as [`Event::AgentUsed`], which is in no prune; the world keeps it
//! on the agent ([`crate::model::Agent::used`]) and adds it up by role, runtime
//! and model ([`by_role`]), for `temet-work issue` and `status --json`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::event::Event;
use crate::ids::{AgentId, IssueId};
use crate::model::{AgentState, Role, Used};
use crate::world::World;

/// What the ended agents of one role on an issue used, with one runtime and
/// model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleUse {
    /// The role, in the one lower-case word agent ids use.
    pub role: String,
    /// The runtime the agents were started with; none for an agent from an
    /// older log.
    pub runtime: Option<String>,
    /// The model their brief named; none when it named none.
    pub model: Option<String>,
    /// How many agents of this group reported a reading.
    pub agents: u64,
    /// The tokens they added, cached input included: a resumed agent counts
    /// only what it used after its predecessor's last reading.
    pub tokens: u64,
    /// The cost they added, in cents of a US dollar; none when no agent in the
    /// group reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_cents: Option<u64>,
}

/// The `AgentUsed` event for `event` when it ends an agent that is still live,
/// has no `used` yet and has a reading in the world; none otherwise. The host
/// logs it right before the end, so the reading is taken while the world still
/// has it, and applying it sets `used`, so the end that follows builds no
/// second one.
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
    })
}

/// Keeps `tokens` and `cost_cents` as what `agent` used, replacing any figure
/// it had. An agent that carried on a lost agent's session reads that session
/// from its start, so what it added is its reading less its predecessor's
/// (never below zero; the cost only when both are known). With no reading of
/// the predecessor's, the whole reading counts.
pub(crate) fn record(world: &mut World, agent: &AgentId, tokens: u64, cost_cents: Option<u64>) {
    let Some(from) = world.agents.get(agent).map(|a| a.resumed_from.clone()) else {
        return;
    };
    let before = from.and_then(|p| world.agents.get(&p)).and_then(|p| p.used);
    let (added_tokens, added_cents) = match before {
        Some(p) => (
            tokens.saturating_sub(p.tokens),
            match (cost_cents, p.cost_cents) {
                (Some(c), Some(pc)) => Some(c.saturating_sub(pc)),
                (c, _) => c,
            },
        ),
        None => (tokens, cost_cents),
    };
    if let Some(a) = world.agents.get_mut(agent) {
        a.used = Some(Used {
            tokens,
            cost_cents,
            added_tokens,
            added_cents,
        });
    }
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
