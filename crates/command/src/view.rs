//! The loop's state as data for a front end and `status --json`. Times are milliseconds since
//! 1970, dates `YYYY-MM-DD`. Left out: agents' secret digests and limit marks, folder paths, a
//! plan's settings and repositories, the fix list, settings, rules and the waiting list.

pub use temet_work_world::view::without_paths;
pub use temet_work_world::view::{Dependency, StopState};

pub use temet_work_model::view::{ReadFailure, StageWord, StateWord, TrackerState, Wait, WaitKind};
