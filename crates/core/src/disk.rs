//! The free space on the disk that holds each machine's work folders, and the
//! limit a person sets for it (`disk_free_min` in the machine file). Below its
//! limit a machine starts no new agent; the agents running there go on.

pub use temet_work_model::disk::{GB, STALE_MS, gigabytes, of_disk};
