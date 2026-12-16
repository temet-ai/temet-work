//! Account failures inferred from completed turns. Recovery admits one named
//! issue and role, and no other daemon sharing the account starts a probe.

pub use temet_work_model::outage::{Health, Probe, of_outage};

#[cfg(test)]
#[path = "outage_tests.rs"]
mod tests;
