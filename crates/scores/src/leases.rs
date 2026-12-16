//! A project's client leases: a lock an outside client takes on a project under
//! a `kind` and `key` of its own, so that one process at a time does what the
//! lease is for. Each new holder gets the next epoch and names it to renew.

pub use temet_work_command::leases::{give_lease, renew_lease, take_lease};
pub use temet_work_model::leases::{LeaseKey, Terms, Took};

#[cfg(test)]
#[path = "leases_tests.rs"]
mod tests;
