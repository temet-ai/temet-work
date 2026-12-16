//! When each agent's state word changed, from the times events were applied at:
//! how long an agent has been in its state, and which state it held in each of
//! the last [`SERIES_MINUTES`] minutes.

pub use temet_work_model::activity::{Activity, SERIES_MINUTES, Track};
