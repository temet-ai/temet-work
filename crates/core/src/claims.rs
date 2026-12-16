//! What this daemon may write and decide when several daemons share one
//! store: each writes the rows of the streams it holds, and starts agents,
//! merges and investigations only under its own claims.

pub(crate) use temet_work_command::claims::decision_number;

pub use temet_work_model::claims::Claims;
