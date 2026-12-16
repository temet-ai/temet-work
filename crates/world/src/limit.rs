//! Agents whose turn ended on a usage limit. The daemon keeps no limit of its
//! own: it sends such an agent `continue` after a wait that grows with each turn
//! in a row that ends on a limit ([`wait_ms`]).

pub use temet_work_model::limit::wait_ms;

use crate::event::Event;
use crate::ids::AgentId;
use crate::model::AgentState;
use crate::world::World;

impl World {
    /// The agent whose state `event` may change, and whether its turn ended on
    /// a usage limit before it ([`World::note_limit`]).
    pub(crate) fn on_limit_before(&self, event: &Event) -> Option<(AgentId, bool)> {
        let Event::AgentChanged { agent, .. } = event else {
            return None;
        };
        self.agents
            .get(agent)
            .map(|a| (a.id.clone(), a.state.on_limit()))
    }

    /// Counts the turns in a row of the agent `before` names that end on a
    /// usage limit, with `at_ms`, when the last did: a turn that goes through,
    /// an error of another kind or its end sets the count back to 0.
    pub(crate) fn note_limit(&mut self, before: Option<(AgentId, bool)>, at_ms: Option<u64>) {
        let Some((id, was)) = before else {
            return;
        };
        let Some(a) = self.agents.get_mut(&id) else {
            return;
        };
        match &a.state {
            AgentState::Errored { limit: true, .. } => {
                if !was {
                    a.limits_in_row = a.limits_in_row.saturating_add(1);
                    a.limited_ms = at_ms;
                }
            }
            AgentState::Working { .. } | AgentState::Unknown => {}
            _ => {
                a.limits_in_row = 0;
                a.limited_ms = None;
            }
        }
    }
}

#[cfg(test)]
#[path = "limit_tests.rs"]
mod tests;
