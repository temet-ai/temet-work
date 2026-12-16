//! Where an agent runs: an author's work folders on its machine, the issues
//! waiting for one, a reader's folder and the checkout it shares, and why a ready
//! issue does not start (`docs/settings.md`, `docs/configuration.md`).

pub use temet_work_model::placement::{
    Checkout, Hold, ReadersCheckout, ReadersFolder, StartWait, Unlisted, Waiting, Why,
};
