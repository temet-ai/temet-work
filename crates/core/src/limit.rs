//! Usage limits on accounts. The world records an account's limit from an
//! agent's limit error, starts no agent on the account until a minute after the
//! reset, and logs the end of the limit ([`crate::Event::LimitReset`]).

use crate::accounts::Pick;
use crate::effect::Effect;
use crate::event::Event;
use crate::model::{Account, AgentState, Limit, Role, Step};
use crate::world::World;

/// How long after a limit's reset, in milliseconds, agents start on its account
/// again and the errored agent is sent `continue`.
pub const RESET_GRACE_MS: u64 = 60_000;

impl World {
    /// Records the limit `event` names for its agent's account, unless the agent was
    /// continued after that reset or a recorded limit opens later. The account opens
    /// [`RESET_GRACE_MS`] after the later of the reset and `at_ms`, when the error was logged.
    pub(crate) fn record_limit(&mut self, at_ms: Option<u64>, event: &Event) {
        if let Event::UsageRead { account, window } = event {
            self.record_full(at_ms, account, window);
            return;
        }
        let Event::AgentChanged { agent, state, .. } = event else {
            return;
        };
        let AgentState::Errored {
            resets_ms: Some(reset),
            ..
        } = state
        else {
            return;
        };
        let Some(a) = self.agents.get(agent) else {
            return;
        };
        if a.state == AgentState::Ended || state.limit_reset(a.continued).is_none() {
            return;
        }
        let Some(account) = self.account_of(a) else {
            return;
        };
        let opens_ms = at_ms
            .map_or(*reset, |at| at.max(*reset))
            .saturating_add(RESET_GRACE_MS);
        if self
            .limits
            .get(&account)
            .is_some_and(|l| l.opens_ms >= opens_ms)
        {
            return;
        }
        self.limits.insert(
            account,
            Limit {
                resets_ms: *reset,
                opens_ms,
            },
        );
    }

    /// The account an effect would start an agent on ([`World::account_pick`]): the first
    /// listed one when every one is limited, and a lost agent's own for a resume of it.
    /// `None` for an effect that starts no agent, or a start whose runtime is not known.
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
            Effect::ReviewCorpus { gate } => (
                self.reviewer_place(*gate)?.0,
                Role::CorpusReviewer,
                None,
                None,
            ),
            _ => return None,
        };
        let machine = self.start_machine(effect)?;
        let chosen = self.chosen(&group, role, issue);
        if let Some(resume) = issue
            .filter(|_| {
                !matches!(
                    role,
                    Role::Investigator | Role::Analyst | Role::CorpusReviewer
                )
            })
            .and_then(|i| self.start_resume(i, role, &machine, folder, &chosen))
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
            Pick::AllLimited(all) => all.into_iter().next(),
        };
        Some(Account {
            runtime,
            machine,
            name,
        })
    }

    /// Whether `effect` would start an agent on an account whose usage limit
    /// has not reset ([`World::limits`]).
    pub(crate) fn waits_for_limit(&self, effect: &Effect) -> bool {
        !self.limits.is_empty()
            && self
                .account_of_start(effect)
                .is_some_and(|a| self.limits.contains_key(&a))
    }

    /// What the clock makes due at `now_ms`: the end of each limit whose
    /// account opens by then.
    pub fn limit_events(&self, now_ms: u64) -> Vec<Event> {
        self.limits
            .iter()
            .filter(|(_, l)| l.opens_ms <= now_ms)
            .map(|(account, l)| Event::LimitReset {
                account: account.clone(),
                opens_ms: l.opens_ms,
            })
            .collect()
    }

    /// When the next account opens after `now_ms`; `None` when no account
    /// waits on the time.
    pub fn limit_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.limits
            .values()
            .map(|l| l.opens_ms)
            .filter(|at| *at > now_ms)
            .min()
    }
}

#[cfg(test)]
#[path = "limit_tests.rs"]
mod tests;
