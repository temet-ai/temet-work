//! The event log in one file, one JSON line per event: it serves the store
//! part (`jsonl::store`) until the database takes over, and is then read only
//! to import an existing log.

#[cfg(feature = "store")]
pub mod store;
