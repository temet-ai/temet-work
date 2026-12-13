//! Accounts kept in separate config folders, and which one an agent starts
//! under: the first account the `account` setting lists for its runtime and
//! machine.

use crate::effect::Effect;
use crate::ids::MachineId;
use crate::model::{Account, Agent, AgentAccount, Role, Step};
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
    /// The first listed account of the agent's runtime and machine.
    Take(String),
}

impl World {
    /// The accounts the `account` setting lists for an agent of `role` that
    /// runs `runtime`, over `scope`'s chain, nearest level first. `None` when
    /// no level sets one.
    pub fn account_list(&self, scope: &Scope, role: Role, runtime: &str) -> Option<Vec<String>> {
        self.account_list_for(scope, Some(role), runtime)
    }

    pub(crate) fn account_list_for(
        &self,
        scope: &Scope,
        role: Option<Role>,
        runtime: &str,
    ) -> Option<Vec<String>> {
        let own = format!("{ACCOUNT}.{runtime}");
        self.chain(scope).into_iter().find_map(|(_, at)| {
            [own.as_str(), ACCOUNT].into_iter().find_map(|key| {
                role.and_then(|role| {
                    self.settings
                        .get(&(at.clone(), Some(role), key.to_string()))
                })
                .or_else(|| self.settings.get(&(at.clone(), None, key.to_string())))
                .map(|e| names(&e.value.to_string()))
            })
        })
    }

    /// The account an agent of `role` at `scope` that runs `runtime` on
    /// `machine` starts under: the first account [`World::account_list`] gives
    /// that the machine file declares for them.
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
        list.into_iter()
            .find(|n| {
                self.account_folders
                    .get(n)
                    .is_some_and(|a| a.runtime == runtime && &a.machine == machine)
            })
            .map_or(Pick::Own, Pick::Take)
    }

    /// The account an agent runs under: its runtime on its machine, under the
    /// account it was started under, if any. `None` for an agent with no
    /// recorded runtime, from an older log.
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
    /// carries it.
    pub(crate) fn picked_account(&self, pick: Pick) -> Option<AgentAccount> {
        match pick {
            Pick::Own => None,
            Pick::Take(n) => self.agent_account(&n),
        }
    }

    /// The account an effect would start an agent on ([`World::account_pick`]),
    /// and a lost agent's own for a resume of it. `None` for an effect that
    /// starts no agent, or a start whose runtime is not known.
    pub fn account_of_start(&self, effect: &Effect) -> Option<Account> {
        let (group, role, issue, folder) = match effect {
            Effect::StartAgent {
                group,
                role,
                issue,
                folder,
            } => (group.clone(), *role, Some(issue), folder.as_ref()),
            Effect::StartReview { issue, .. } if self.running(issue, Role::Reviewer).is_none() => {
                let i = self.issues.get(issue)?;
                (
                    self.stage_group(i, Step::Review)?,
                    Role::Reviewer,
                    Some(issue),
                    None,
                )
            }
            Effect::Investigate { group } => (group.clone(), Role::Investigator, None, None),
            Effect::Analyse { group } => (group.clone(), Role::Analyst, None, None),
            _ => return None,
        };
        let machine = self.start_machine(effect)?;
        let next = issue
            .filter(|_| role == Role::Reviewer)
            .and_then(|i| self.next_unstarted_seat(i, &[]));
        let stage = next.as_ref().map(|(s, _, _)| s.as_str());
        let execution = next.as_ref().map(|(_, n, _)| *n);
        let seat = next.as_ref().map(|(_, _, s)| s.as_str());
        let chosen = if next.is_some() {
            self.chosen_for(&group, role, issue, stage, seat)
        } else {
            self.chosen(&group, role, issue)
        };
        if let Some(resume) = issue
            .filter(|_| !matches!(role, Role::Investigator | Role::Analyst))
            .and_then(|i| {
                self.start_resume_for(i, role, &machine, folder, &chosen, stage, execution, seat)
                    .ok()
            })
        {
            return self
                .agents
                .get(&resume.from)
                .and_then(|a| self.account_of(a));
        }
        let runtime = chosen
            .runtime
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))?;
        let scope = self.agent_scope(&group, issue);
        let name = match self.account_pick(&scope, role, &runtime, &machine) {
            Pick::Own => None,
            Pick::Take(n) => Some(n),
        };
        Some(Account {
            runtime,
            machine,
            name,
        })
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
