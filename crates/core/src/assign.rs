//! A person's `assign` and `unassign` (`docs/commands.md`, "Assigning an agent"):
//! which agent a person may put on which issue, and what an accepted one does to
//! the agents of both issues.

use crate::ids::{AgentId, IssueId};
use crate::model::{AgentState, Role};
use crate::world::World;

/// Why a person may not unassign `agent` from `issue`: it is not an agent
/// this daemon started, has ended, is an investigator, is not on `issue`,
/// or was unassigned from it already. It works on a paused issue too.
pub fn unassignment(world: &World, issue: &IssueId, agent: &AgentId) -> Result<(), String> {
    let Some(a) = world.agents.get(agent) else {
        return Err(format!("{agent} is not an agent this daemon started"));
    };
    if a.discussion.is_some() {
        return Err("stop the discussion to end it".into());
    }
    if a.state == AgentState::Ended {
        return Err(format!("{agent} has ended; there is nothing to unassign"));
    }
    if a.role == Role::Investigator {
        return Err(format!(
            "{agent} is an investigator, which works for its group on no issue, so it is not \
                 unassigned from one"
        ));
    }
    if !world.issues.contains_key(issue) {
        return Err(format!("there is no issue {issue}"));
    }
    if a.issue.as_ref() == Some(issue) && a.unassigned {
        return Err(format!(
            "{agent} was unassigned from {issue} already and is being stopped"
        ));
    }
    match a.issue.as_ref() {
        Some(on) if on == issue => Ok(()),
        Some(on) if a.unassigned => Err(format!(
            "{agent} is not on {issue}: it was unassigned from {on} and is being stopped"
        )),
        Some(on) => Err(format!("{agent} is not on {issue}; it works on {on}")),
        None => Err(format!("{agent} is not on {issue}; it works on no issue")),
    }
}
