//! The free space on the disk that holds each machine's work folders, and its two limits in
//! the machine file: below `disk_free_min` only issues with a worktree there go on, and
//! below `disk_free_stop` nothing starts there but a `low_disk` schedule.

#[cfg(test)]
pub(crate) use temet_work_world::disk::PASSES;

pub use temet_work_model::disk::{
    GB, Hold, Limits, STALE_MS, WAITING, gigabytes, named, of_disk, waiting,
};
