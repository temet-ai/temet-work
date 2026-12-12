//! Account failures inferred from completed turns. Recovery admits one named
//! issue and role, and no other daemon sharing the account starts a probe.

use std::collections::{BTreeMap, BTreeSet};

use crate::ids::{AgentId, GroupId, IssueId};
use crate::model::{Account, Agent, AgentState, Role};
use crate::{Effect, Event, World};

const KEY: &str = "failing account ";

/// The one start admitted to test an account after its cooldown.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Probe {
    /// One existing session awaiting a quota recovery turn.
    Agent { agent: AgentId },
    /// A group's analyst.
    Analysis { group: GroupId },
    /// An issue's next agent of this role.
    Issue { issue: IssueId, role: Role },
    /// A group's investigator.
    Investigation { group: GroupId },
}

impl Probe {
    pub(crate) fn of(effect: &Effect) -> Option<Self> {
        match effect {
            Effect::Run { launch, .. } => match &launch.brief.issue {
                Some(issue) => Some(Self::Issue {
                    issue: issue.clone(),
                    role: launch.brief.role,
                }),
                None if launch.brief.role == Role::Analyst => Some(Self::Analysis {
                    group: launch.group.clone(),
                }),
                None => Some(Self::Investigation {
                    group: launch.group.clone(),
                }),
            },
            Effect::StartAgent { issue, role, .. } => Some(Self::Issue {
                issue: issue.clone(),
                role: *role,
            }),
            Effect::StartReview { issue, .. } => Some(Self::Issue {
                issue: issue.clone(),
                role: Role::Reviewer,
            }),
            Effect::Analyse { group } => Some(Self::Analysis {
                group: group.clone(),
            }),
            Effect::Investigate { group } => Some(Self::Investigation {
                group: group.clone(),
            }),
            _ => None,
        }
    }

    pub(crate) fn matches_launch(&self, launch: &crate::launch::Launch) -> bool {
        match self {
            Self::Agent { .. } => false,
            Self::Issue { issue, role } => {
                launch.brief.issue.as_ref() == Some(issue) && launch.brief.role == *role
            }
            Self::Investigation { group } => {
                launch.group == *group && launch.brief.role == Role::Investigator
            }
            Self::Analysis { group } => {
                launch.group == *group && launch.brief.role == Role::Analyst
            }
        }
    }

    pub(crate) fn matches(&self, agent: &Agent) -> bool {
        match self {
            Self::Agent { agent: id } => agent.id == *id,
            Self::Analysis { group } => agent.group == *group && agent.role == Role::Analyst,
            Self::Issue { issue, role } => {
                agent.issue.as_ref() == Some(issue) && agent.role == *role
            }
            Self::Investigation { group } => {
                agent.group == *group && agent.role == Role::Investigator
            }
        }
    }
}

/// Consecutive failed turns and, once failing, the account's recovery attempt.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Health {
    /// Failed turns not on a usage limit, capped at the threshold of three.
    pub failures: u8,
    /// Up to two distinct issues in the streak; investigators add none.
    pub issues: BTreeSet<IssueId>,
    /// The latest failed turn's error line.
    pub line: String,
    /// The next recovery time; present exactly while the account is failing.
    pub retry_ms: Option<u64>,
    /// The start admitted by the global stream after the cooldown.
    pub probe: Option<Probe>,
    /// That probe's agent, once its start is recorded.
    pub agent: Option<AgentId>,
}

/// Whether a Problems key describes an account outage.
pub fn of_outage(key: &str) -> bool {
    key.starts_with(KEY)
}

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

    pub(crate) fn waits_for_outage(&self, effect: &Effect) -> bool {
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

    /// The global stream admits one eligible start per failing account. It
    /// names the issue and role so its owner alone carries out the attempt.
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
                let probe = candidates
                    .iter()
                    .find(|e| self.account_of_start(e).as_ref() == Some(account))
                    .and_then(Probe::of);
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
