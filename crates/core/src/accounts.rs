//! Accounts kept in separate config folders, and which one an agent starts
//! under: the first account the `account` setting lists for its runtime and
//! machine.

#[cfg(test)]
use crate::ids::MachineId;
use crate::world::World;
pub use temet_work_model::accounts::{ACCOUNT, Pick, account_runtime, names};

/// Refuses an `account` value that names an account the machine file does
/// not declare, or an `account.<runtime>` value that names an account of
/// another runtime, or one for a runtime this build does not have.
pub fn check_accounts(world: &World, key: &str, value: &str) -> Result<(), String> {
    if key != ACCOUNT && account_runtime(key).is_none() {
        return Ok(());
    }
    if let (Some(runtime), Some(c)) = (account_runtime(key), world.catalog.get("runtime"))
        && !c.allowed.iter().any(|a| a == runtime)
    {
        return Err(format!(
            "{key} is for runtime \"{runtime}\", which is not in this build; this build \
                 has: {}",
            c.allowed.join(", ")
        ));
    }
    let list = names(value);
    if list.is_empty() {
        return Err(format!("{key} takes one or more account names"));
    }
    for name in &list {
        let Some(a) = world.account_folders.get(name) else {
            let declared: Vec<&str> = world.account_folders.keys().map(String::as_str).collect();
            return Err(format!(
                "{key} names account {name}, which the machine file does not declare; it \
                     declares: {}",
                if declared.is_empty() {
                    "none".to_string()
                } else {
                    declared.join(", ")
                }
            ));
        };
        if let Some(runtime) = account_runtime(key)
            && a.runtime != runtime
        {
            return Err(format!(
                "{key} names account {name}, which is an account of {}, not {runtime}",
                a.runtime
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
