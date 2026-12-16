//! What an issue's agents used. A live agent's reading is not logged; the last one is logged as
//! [`Event::AgentUsed`] just before the agent ends, kept on it ([`crate::model::Agent::used`])
//! and added up by role, runtime and model ([`by_role`]).

use crate::ids::AgentId;
use crate::model::Used;
use crate::world::World;
pub use temet_work_model::used::RoleUse;

/// Keeps `tokens` and `cost_cents` as what `agent` used, replacing any figure it had. An agent
/// that carried on a lost agent's session keeps its reading less its predecessor's, never below
/// zero and the cost only when both are known; with no predecessor reading, the whole counts.
pub(crate) fn record(
    world: &mut World,
    agent: &AgentId,
    tokens: u64,
    cost_cents: Option<u64>,
    requests: Option<crate::model::SessionRequests>,
) {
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
            requests,
        });
    }
}
