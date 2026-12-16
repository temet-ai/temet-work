//! The daemon's loop, without its I/O: it records and applies each event, and offers each effect to
//! the parts, which hand their I/O back as [`Work`]. The daemon commits a batch and starts its work
//! only once the commit returns; [`Host::new`] runs work in place for tests, the daemon [`Host::defer`]s.

pub use temet_work_world::host::of_a_stopped_agent;

pub use temet_work_model::host::{Back, Batch, Finish, Finished, Flushed, Job, Outcome, Ticket};
