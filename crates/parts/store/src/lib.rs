//! The store part: what temet-work keeps between runs. The daemon's writer
//! commits each batch the loop applied ([`Batch`]: its events and the objects
//! they changed) to a [`Store`], and the daemon starts from what the store
//! loads ([`Loaded`]) instead of replaying every event.
//!
//! This crate holds the [`Store`] contract, a [`Fake`] in memory, and the
//! [`tests::check`] every store service runs. It holds no file or database
//! code: a service does, in its module `store`.

pub mod contract;
mod fake;
pub mod history;
pub mod tests;

pub use contract::{Call, Pruned, RecordsPage, Retention, Store, StoreError};
pub use fake::{Fake, LEASE_MS};
/// The core, for a store service, which depends on this part only: its
/// events, the world it replays and the objects it keeps.
pub use temet_work_core as core;
pub use temet_work_core::work::block_on;
pub use temet_work_core::{Batch, Event, Loaded, World};

/// The store part. It carries out no effect: the daemon's writer task calls
/// its [`Store`] once per run of batches.
#[derive(Default)]
pub struct Stores;

impl temet_work_core::Part for Stores {
    fn id(&self) -> &'static str {
        "store"
    }
}
