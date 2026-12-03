//! Accounts kept in separate config folders (temet-work#215). The machine file
//! declares each account (`[[account]]`): a name, a runtime, a machine and the
//! folder the runtime keeps that sign-in in ([`crate::model::AccountFolder`]).
//! The `account` setting lists the accounts an agent may start under, in order,
//! at every level of the settings chain and for one runtime as
//! `account.<runtime>`. An agent starts under the first listed account of its
//! runtime on its machine whose usage limit has not been reached
//! ([`crate::limit`]); with every one of them limited it waits, and starts on
//! the first that opens. With no list, or none that fits, it starts with the
//! daemon's own sign-in, as before accounts.
//!
//! The core names no variable: the brief carries the account's name and folder
//! ([`crate::launch::Launch::account`]), and the part that makes programs puts
//! the folder in the variable its runtime reads.

use crate::ids::MachineId;
use crate::model::{Account, Agent, AgentAccount, Role};
use crate::settings::Scope;
use crate::world::World;

/// The setting that lists the accounts an agent may start under.
pub const ACCOUNT: &str = "account";

/// The runtime an `account.<runtime>` key lists the accounts of.
pub fn account_runtime(key: &str) -> Option<&str> {
    key.strip_prefix("account.").filter(|r| !r.is_empty())
}

/// The names in an `account` value: separated by commas, each trimmed, the
/// empty ones left out.
pub fn names(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(String::from)
        .collect()
}

/// Which account an agent about to start runs under ([`World::account_pick`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The daemon's own sign-in: no `account` value is set, or none of the
    /// accounts it lists is of the agent's runtime on the agent's machine.
    Own,
    /// The first listed account of the agent's runtime and machine whose
    /// limit has not been reached.
    Take(String),
    /// Every listed account of the agent's runtime and machine is limited,
    /// first to last: the agent waits for the first to open.
    AllLimited(Vec<String>),
}

impl World {
    /// The accounts the `account` setting lists for an agent of `role` that
    /// runs `runtime`, over `scope`'s chain: at each level, nearest first,
    /// `account.<runtime>` before `account`, and within each the role's own
    /// value before the one for every role. `None` when no level sets one.
    pub fn account_list(&self, scope: &Scope, role: Role, runtime: &str) -> Option<Vec<String>> {
        let own = format!("{ACCOUNT}.{runtime}");
        self.chain(scope).into_iter().find_map(|(_, at)| {
            [own.as_str(), ACCOUNT].into_iter().find_map(|key| {
                self.settings
                    .get(&(at.clone(), Some(role), key.to_string()))
                    .or_else(|| self.settings.get(&(at.clone(), None, key.to_string())))
                    .map(|e| names(&e.value.to_string()))
            })
        })
    }

    /// The account an agent of `role` at `scope` that runs `runtime` on
    /// `machine` starts under: of the accounts [`World::account_list`] gives,
    /// those the machine file declares for that runtime and machine, the first
    /// not limited ([`World::limits`]).
    pub fn account_pick(
        &self,
        scope: &Scope,
        role: Role,
        runtime: &str,
        machine: &MachineId,
    ) -> Pick {
        let Some(list) = self.account_list(scope, role, runtime) else {
            return Pick::Own;
        };
        let fits: Vec<String> = list
            .into_iter()
            .filter(|n| {
                self.account_folders
                    .get(n)
                    .is_some_and(|a| a.runtime == runtime && &a.machine == machine)
            })
            .collect();
        if fits.is_empty() {
            return Pick::Own;
        }
        let limited = |n: &String| {
            self.limits.contains_key(&Account {
                runtime: runtime.to_string(),
                machine: machine.clone(),
                name: Some(n.clone()),
            })
        };
        match fits.iter().find(|n| !limited(n)) {
            Some(n) => Pick::Take(n.clone()),
            None => Pick::AllLimited(fits),
        }
    }

    /// The account an agent counts its usage limits on: its runtime on its
    /// machine, under the account it was started under, if any. `None` for an
    /// agent with no recorded runtime, from an older log.
    pub fn account_of(&self, agent: &Agent) -> Option<Account> {
        Some(Account {
            runtime: agent.runtime.clone()?,
            machine: agent.machine.clone(),
            name: agent.account.as_ref().map(|a| a.name.clone()),
        })
    }

    /// The account an agent of `role` at `scope` starts under, as its brief
    /// carries it: the pick for the runtime `chosen` names, else the build's
    /// default, on `machine`.
    pub(crate) fn start_account(
        &self,
        scope: &Scope,
        role: Role,
        chosen: &crate::stages::Chosen,
        machine: &MachineId,
    ) -> Option<AgentAccount> {
        let runtime = chosen
            .runtime
            .clone()
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))?;
        self.picked_account(self.account_pick(scope, role, &runtime, machine))
    }

    /// The account and folder a brief carries for the declared account `name`.
    pub(crate) fn agent_account(&self, name: &str) -> Option<AgentAccount> {
        self.account_folders.get(name).map(|a| AgentAccount {
            name: name.to_string(),
            folder: a.folder.clone(),
        })
    }

    /// The account an agent that `pick` names starts under, as its brief
    /// carries it. Every listed account limited takes the first, which only a
    /// start the loop did not hold back meets.
    pub(crate) fn picked_account(&self, pick: Pick) -> Option<AgentAccount> {
        match pick {
            Pick::Own => None,
            Pick::Take(n) => self.agent_account(&n),
            Pick::AllLimited(all) => all.first().and_then(|n| self.agent_account(n)),
        }
    }

    /// Refuses an `account` value that names an account the machine file does
    /// not declare, or an `account.<runtime>` value that names an account of
    /// another runtime, or one for a runtime this build does not have.
    pub fn check_accounts(&self, key: &str, value: &str) -> Result<(), String> {
        if key != ACCOUNT && account_runtime(key).is_none() {
            return Ok(());
        }
        if let (Some(runtime), Some(c)) = (account_runtime(key), self.catalog.get("runtime"))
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
            let Some(a) = self.account_folders.get(name) else {
                let declared: Vec<&str> = self.account_folders.keys().map(String::as_str).collect();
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
}

#[cfg(test)]
#[path = "accounts_tests.rs"]
mod tests;
