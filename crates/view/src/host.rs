//! The daemon's loop, without its I/O: it records and applies each event, and offers each effect to
//! the parts, which hand their I/O back as [`Work`]. The daemon commits a batch and starts its work
//! only once the commit returns; [`Host::new`] runs work in place for tests, the daemon [`Host::defer`]s.

pub use temet_work_world::host::of_a_stopped_agent;
use temet_work_world::host::{BLOCKED, ERRORED};

use crate::model::{Agent, AgentState};
use crate::world::World;
pub use temet_work_model::host::{Back, Batch, Finish, Finished, Flushed, Job, Outcome, Ticket};

/// The problem an agent stopped at a prompt or on an error is listed as, with
/// its key; none for an agent in any other state. `place` says where it runs, as
/// ` in PATH`, or is empty.
pub fn stopped(
    world: &World,
    agent: &Agent,
    place: impl FnOnce() -> String,
) -> Option<(String, String)> {
    match &agent.state {
        AgentState::Blocked { reason } => Some((
            format!("{BLOCKED}{}", agent.id),
            format!(
                "{}{} is blocked: {reason}; the daemon cannot answer it",
                agent.id,
                place()
            ),
        )),
        AgentState::Errored { line, .. } => {
            let line = if line.is_empty() {
                String::new()
            } else {
                format!(": {line}")
            };
            let next = if crate::quota::Key::of(agent)
                .and_then(|key| world.quotas.get(&key))
                .is_some_and(|q| q.sent)
            {
                "waiting for the account recovery turn".to_string()
            } else if agent.state.on_limit() {
                format!(
                    "the daemon sends continue {} min after it",
                    crate::limit::wait_ms(agent.limits_in_row) / 60_000
                )
            } else {
                "the daemon reminds it and stops it as it does an idle agent".to_string()
            };
            Some((
                format!("{ERRORED}{}", agent.id),
                format!("{}{} stopped on an error{line}; {next}", agent.id, place()),
            ))
        }
        _ => None,
    }
}
