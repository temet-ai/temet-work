//! Account-wide quota waits. One persisted recovery probe may start a turn
//! after the cooldown; other sessions and new launches stay paused.

pub use temet_work_model::quota::{Key, Quota, RUNS_MS};
