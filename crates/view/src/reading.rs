//! Whether the daemon is answering a request of a read-only run ([`crate::Request::read_only`]).
//! A part looks while it makes its answer, on the daemon's loop, and refuses there what the run
//! may not do, so the answer's own threads and futures need not know.

pub use temet_work_model::reading::{read_only, within};
