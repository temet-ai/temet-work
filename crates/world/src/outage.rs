//! Account failures inferred from completed turns. Recovery admits one named
//! issue and role, and no other daemon sharing the account starts a probe.

use temet_work_model::outage::KEY;
pub use temet_work_model::outage::{Health, Probe, of_outage};

use std::collections::BTreeMap;

use crate::admission::Key;
#[cfg(test)]
use crate::ids::{AgentId, GroupId};
use crate::model::{Account, AgentState, Role};
use crate::{Effect, Event, World};

impl World {
    /// Whether an account is failing, including while its probe runs.
    pub fn account_failing(&self, account: &Account) -> bool {
        self.health
            .get(account)
            .is_some_and(|h| h.retry_ms.is_some())
    }

    /// Observe a completed turn before its agent's state changes. Repeated
    /// error readings are one turn, and starting work is not yet a success.
    pub(crate) fn record_outage(&mut self, at_ms: Option<u64>, event: &Event) {
        let (id, state) = match event {
            Event::AgentChanged { agent, state, .. } => (agent, state),
            Event::AgentNotStarted { agent, .. } => (agent, &AgentState::Ended),
            _ => return,
        };
        let Some(a) = self.agents.get(id).filter(|a| a.state != AgentState::Ended) else {
            return;
        };
        let Some(account) = self.account_of(a) else {
            return;
        };
        if *state == AgentState::Idle && a.state != AgentState::Idle {
            self.health.remove(&account);
            return;
        }
        let scope = self.agent_scope(&a.group, a.issue.as_ref());
        let wait = self
            .number_at(&scope, Some(a.role), "remind_after")
            .saturating_mul(60_000);
        let retry_ms = at_ms.unwrap_or(0).saturating_add(wait);
        if *state == AgentState::Ended {
            if let Some(h) = self.health.get_mut(&account)
                && h.agent.as_ref() == Some(id)
            {
                h.agent = None;
                h.probe = None;
                h.retry_ms = Some(retry_ms);
            }
            return;
        }
        let AgentState::Errored { line, limit } = state else {
            return;
        };
        if matches!(a.state, AgentState::Errored { .. }) {
            return;
        }
        if *limit && !self.account_failing(&account) {
            self.health.remove(&account);
            return;
        }
        let h = self.health.entry(account).or_default();
        h.failures = h.failures.saturating_add(1).min(3);
        if h.issues.len() < 2
            && let Some(issue) = &a.issue
        {
            h.issues.insert(issue.clone());
        }
        h.line.clone_from(line);
        if h.retry_ms.is_some() || (h.failures >= 3 && h.issues.len() >= 2) {
            h.retry_ms = Some(retry_ms);
            if h.agent.is_none() || h.agent.as_ref() == Some(id) {
                h.agent = None;
                h.probe = None;
            }
        }
    }

    /// Bind the admitted start once its agent and account are on record.
    pub(crate) fn record_probe_start(&mut self, event: &Event) {
        let id = match event {
            Event::AgentStarted { agent, .. } | Event::AgentAccount { agent, .. } => agent,
            _ => return,
        };
        let Some(a) = self.agents.get(id) else { return };
        let account = self.account_of(a);
        for (key, h) in &mut self.health {
            if account.as_ref() != Some(key) {
                if h.agent.as_ref() == Some(id) {
                    h.agent = None;
                }
            } else if h.agent.is_none() && h.probe.as_ref().is_some_and(|p| p.matches(a)) {
                h.agent = Some(id.clone());
            }
        }
    }

    pub fn waits_for_outage(&self, effect: &Effect) -> bool {
        let account = match effect {
            Effect::Run {
                launch, runtime, ..
            } => Some(Account {
                runtime: runtime.clone(),
                machine: launch.machine.clone(),
                name: launch.account.as_ref().map(|a| a.name.clone()),
            }),
            _ => self.account_of_start(effect),
        };
        let Some(account) = account else { return false };
        let Some(h) = self.health.get(&account).filter(|h| h.retry_ms.is_some()) else {
            return false;
        };
        h.agent.is_some() || h.probe.is_none() || h.probe != Probe::of(effect)
    }

    /// Whether `probe`'s start holds a session slot: it is under way, and no longer missing.
    pub(crate) fn probe_starting(&self, probe: &Probe) -> bool {
        let key = match probe {
            Probe::Agent { .. } => return false,
            Probe::Issue { issue, role } => Key::Issue {
                issue: issue.clone(),
                role: *role,
            },
            Probe::Investigation { group } => Key::Group {
                group: group.clone(),
                role: Role::Investigator,
            },
            Probe::Analysis { group } => Key::Group {
                group: group.clone(),
                role: Role::Analyst,
            },
        };
        self.held_slots()
            .any(|s| !s.command && s.owner == key.stream() && s.job == key.to_string())
    }

    /// The global stream admits one eligible start per failing account, and keeps it
    /// while it starts. It names the issue and role so its owner alone carries it out.
    pub fn outage_events(&self, now_ms: u64) -> Vec<Event> {
        let due: Vec<_> = self
            .health
            .iter()
            .filter(|(_, h)| h.retry_ms.is_some_and(|at| at <= now_ms) && h.agent.is_none())
            .collect();
        if due.is_empty() {
            return Vec::new();
        }
        let candidates = self.missing_without_outages().start;
        due.into_iter()
            .filter_map(|(account, h)| {
                let starting = h.probe.clone().filter(|p| self.probe_starting(p));
                let probe = starting.or_else(|| {
                    candidates
                        .iter()
                        .find(|e| self.account_of_start(e).as_ref() == Some(account))
                        .and_then(Probe::of)
                });
                (probe != h.probe).then(|| Event::AccountProbe {
                    account: account.clone(),
                    retry_ms: h.retry_ms.expect("failing"),
                    probe,
                })
            })
            .collect()
    }

    /// The next cooldown expiry; elapsed cooldowns wait for eligible work.
    pub fn outage_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.health
            .values()
            .filter(|h| h.agent.is_none() && h.probe.is_none())
            .filter_map(|h| h.retry_ms)
            .filter(|at| *at > now_ms)
            .min()
    }

    /// Each failing account and the latest failed turn's error line.
    pub fn outage_problems(&self) -> BTreeMap<String, String> {
        self.health
            .iter()
            .filter(|(_, h)| h.retry_ms.is_some())
            .map(|(a, h)| (format!("{KEY}{a}"), h.line.clone()))
            .collect()
    }
}

#[cfg(test)]
#[path = "outage_tests.rs"]
mod tests;
