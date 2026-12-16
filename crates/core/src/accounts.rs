//! Accounts kept in separate config folders, and which one an agent starts
//! under: the first account the `account` setting lists for its runtime and
//! machine.

pub use temet_work_command::accounts::check_accounts;

#[cfg(test)]
#[cfg(test)]
use crate::ids::MachineId;
#[cfg(test)]
use crate::world::World;
pub use temet_work_model::accounts::{ACCOUNT, Pick, account_runtime, names};

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
