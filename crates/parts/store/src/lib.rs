//! The store part: what temet-work keeps between runs. The daemon commits each
//! batch the loop applied ([`Batch`]) to a [`Store`] and starts from what it
//! loads ([`Loaded`]). This crate holds the contract, a [`Fake`] and its checks.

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

pub use temet_work_core::pane::{Entry, TimelineRead};
