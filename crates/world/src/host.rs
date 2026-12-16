//! The daemon's loop, without its I/O: it records and applies each event, and offers each effect to
//! the parts, which hand their I/O back as [`Work`]. The daemon commits a batch and starts its work
//! only once the commit returns; [`Host::new`] runs work in place for tests, the daemon [`Host::defer`]s.

pub use temet_work_model::host::{Back, Batch, Finish, Finished, Flushed, Job, Outcome, Ticket};

/// How problems from an agent stopped at a prompt are keyed.
pub const BLOCKED: &str = "blocked: ";

/// How problems from an agent whose turn ended in an error are keyed.
pub const ERRORED: &str = "errored: ";

/// Whether the problem under `key` is one the host writes for a stopped agent
/// ([`stopped`]).
pub fn of_a_stopped_agent(key: &str) -> bool {
    key.starts_with(BLOCKED) || key.starts_with(ERRORED)
}
