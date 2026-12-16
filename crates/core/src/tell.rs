//! Messages between the agents of one issue (`temet-work tell`). A message moves
//! no stage; it is taken by a working recipient ([`crate::tell::hear`]), else typed once
//! its turn ends, or resumes the role's last session when none runs.

use crate::model::{Agent, Message, Stage};
use crate::world::World;
pub(crate) use temet_work_model::tell::PAGE;
use temet_work_model::tell::{HEAR_BYTES, SEPARATOR};

/// The messages `agent` takes while its turn goes on, oldest first: those waiting for
/// its role, up to [`HEAR_BYTES`] of the text it would be typed. None for an agent a
/// person stopped, one not yet briefed, or one that no longer works on a live issue.
pub fn hear<'w>(world: &'w World, agent: &Agent) -> Vec<&'w Message> {
    let Some(issue) = agent.issue.as_ref() else {
        return Vec::new();
    };
    let Some(i) = world.issues.get(issue) else {
        return Vec::new();
    };
    let reaches = agent.discussion.is_none()
        && i.stage != Stage::Done
        && !world.paused(i)
        && !world.person_stops.contains_key(&agent.id)
        && !agent.awaits_brief()
        && crate::command::taken_off(agent, issue).is_none()
        && world
            .running(issue, agent.role)
            .is_some_and(|a| a.id == agent.id);
    if !reaches {
        return Vec::new();
    }
    let mut used = 0;
    let mut taken = Vec::new();
    for m in world.unheard(issue, agent.role) {
        if m.change.is_some() {
            continue;
        }
        used += crate::brief::told_on(i, m).len() + SEPARATOR.len();
        if used > HEAR_BYTES {
            break;
        }
        taken.push(m);
    }
    taken
}

#[cfg(test)]
#[path = "tell_tests.rs"]
pub(crate) mod tests;
