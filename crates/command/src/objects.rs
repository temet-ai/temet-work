//! The objects the world keeps between runs, each under a key of its own, and
//! what a batch changed among them ([`Snapshot`]). A daemon starts from them
//! ([`World::from_loaded`]) instead of replaying every event.

pub use temet_work_model::objects::{AfterLoad, Changes, HeldOut, Loaded, Object, ObjectKey};
