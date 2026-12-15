//! Account-wide quota waits. One persisted recovery probe may start a turn
//! after the cooldown; other sessions and new launches stay paused.

use std::collections::BTreeMap;

use crate::admission::Wait;
use crate::ids::AgentId;
use crate::launch::Launch;
use crate::model::{Agent, AgentState};
use crate::outage::Probe;
use crate::{Event, World};

/// A named account, or the runtime's default sign-in shared across machines.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Key {
    pub runtime: String,
    pub name: Option<String>,
}

impl Key {
    /// An account identity independent of the machine running its session.
    pub fn new(runtime: &str, name: Option<&str>) -> Self {
        Self {
            runtime: runtime.into(),
            name: name.map(String::from),
        }
    }

    /// The quota shared by sessions with this runtime and configured account name.
    pub fn of(agent: &Agent) -> Option<Self> {
        Some(Self::new(
            agent.runtime.as_deref()?,
            agent.account.as_ref().map(|a| a.name.as_str()),
        ))
    }
}

impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} account {}",
            self.runtime,
            self.name.as_deref().unwrap_or("default")
        )
    }
}

/// How long a recovery turn its runner reports as working runs without showing a limit
/// before the account counts as open.
const RUNS_MS: u64 = 3 * 60_000;

/// How long after a recovery session ended without showing a limit the next may start.
const AGAIN_MS: u64 = 60_000;

/// A quota wait and its single admitted recovery turn. `retry_ms` is when the next attempt
/// may start or, once its turn is `sent`, when a turn still running lifts the wait: 0 until
/// its runner reports it working.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Quota {
    pub failures: u32,
    pub retry_ms: u64,
    pub line: String,
    pub probe: Option<Probe>,
    pub agent: Option<AgentId>,
    pub sent: bool,
}

impl World {
    pub(crate) fn record_quota(&mut self, at_ms: Option<u64>, event: &Event) {
        let (id, state) = match event {
            Event::AgentChanged { agent, state, .. } => (agent, Some(state)),
            Event::AgentNotStarted { agent, .. } => (agent, Some(&AgentState::Ended)),
            Event::Continued { agent, .. } => (agent, None),
            _ => return,
        };
        let Some(a) = self.agents.get(id).filter(|a| a.state != AgentState::Ended) else {
            return;
        };
        let Some(key) = Key::of(a) else { return };
        let now = at_ms.unwrap_or(0);
        if state.is_none() {
            if let Some(q) = self
                .quotas
                .get_mut(&key)
                .filter(|q| q.agent.as_ref() == Some(id))
            {
                q.sent = true;
                q.retry_ms = 0;
            }
            return;
        }
        match state.expect("state") {
            AgentState::Errored { line, limit: true } if !a.state.on_limit() => {
                let q = self.quotas.entry(key).or_insert_with(|| Quota {
                    failures: 0,
                    retry_ms: now,
                    line: String::new(),
                    probe: None,
                    agent: None,
                    sent: false,
                });
                if q.failures == 0 || q.agent.as_ref() == Some(id) {
                    q.failures = q.failures.saturating_add(1);
                    q.retry_ms = now.saturating_add(crate::limit::wait_ms(q.failures));
                    q.probe = None;
                    q.agent = None;
                    q.sent = false;
                }
                q.line.clone_from(line);
            }
            AgentState::Working { .. } => {
                if let Some(q) = self
                    .quotas
                    .get_mut(&key)
                    .filter(|q| q.agent.as_ref() == Some(id) && q.sent && q.retry_ms == 0)
                {
                    q.retry_ms = now.saturating_add(RUNS_MS);
                }
            }
            AgentState::Idle
                if matches!(a.state, AgentState::Working { .. })
                    && self
                        .quotas
                        .get(&key)
                        .is_some_and(|q| q.agent.as_ref() == Some(id) && q.sent) =>
            {
                self.quotas.remove(&key);
            }
            ended @ (AgentState::Ended | AgentState::Errored { limit: false, .. }) => {
                let wait = match ended {
                    AgentState::Ended => AGAIN_MS,
                    _ => crate::limit::wait_ms(1),
                };
                if let Some(q) = self
                    .quotas
                    .get_mut(&key)
                    .filter(|q| q.agent.as_ref() == Some(id))
                {
                    q.retry_ms = now.saturating_add(wait);
                    q.probe = None;
                    q.agent = None;
                    q.sent = false;
                }
            }
            _ => {}
        }
    }

    pub(crate) fn bind_quota_probe(&mut self, at_ms: u64, event: &Event) {
        let id = match event {
            Event::AgentStarted { agent, .. } | Event::AgentAccount { agent, .. } => agent,
            _ => return,
        };
        let Some(a) = self.agents.get(id) else { return };
        let Some(key) = Key::of(a) else { return };
        if matches!(event, Event::AgentAccount { .. })
            && let Some(q) = self.quotas.get_mut(&Key::new(&key.runtime, None))
            && q.agent.as_ref() == Some(id)
            && !matches!(q.probe, Some(Probe::Agent { .. }))
        {
            q.agent = None;
            q.sent = false;
            q.retry_ms = at_ms;
        }
        if let Some(q) = self.quotas.get_mut(&key)
            && q.agent.is_none()
            && q.probe.as_ref().is_some_and(|p| p.matches(a))
        {
            q.agent = Some(id.clone());
            q.sent = true;
            q.retry_ms = 0;
        }
    }

    fn pending_quota_probe(&self, q: &Quota) -> Option<String> {
        if !q.sent {
            return None;
        }
        let id = q.agent.as_ref()?;
        let machine = self
            .agents
            .get(id)
            .map_or("unknown host", |a| a.machine.0.as_str());
        Some(format!("probe outcome unknown for {id} on {machine}"))
    }

    /// New launches wait unless the global stream selected this recovery start.
    pub fn quota_launch_wait(&self, launch: &Launch, key: &Key) -> Option<Wait> {
        self.quota_wait(key, |probe| probe.matches_launch(launch))
    }

    pub(crate) fn quota_wait(&self, key: &Key, starts: impl Fn(&Probe) -> bool) -> Option<Wait> {
        let q = self.quotas.get(key)?;
        if let Some(pending) = self.pending_quota_probe(q) {
            return Some(Wait {
                reason: format!("{key}: {pending}"),
                until_ms: None,
            });
        }
        let admitted = q.agent.is_none() && q.probe.as_ref().is_some_and(starts);
        (!admitted).then(|| Wait {
            reason: format!(
                "{key}: quota exhausted; one recovery attempt after {} ms: {}",
                q.retry_ms, q.line
            ),
            until_ms: Some(q.retry_ms),
        })
    }

    /// The admitted existing session's recovery time, or its ordinary per-session wait.
    pub fn quota_continue_ms(&self, agent: &Agent) -> Option<u64> {
        let Some(key) = Key::of(agent) else {
            return agent.continue_ms();
        };
        match self.quotas.get(&key) {
            Some(q) if q.agent.as_ref() == Some(&agent.id) && !q.sent => Some(q.retry_ms),
            Some(_) => None,
            None => agent.continue_ms(),
        }
    }

    /// Whether this session has the account's outstanding recovery turn.
    pub fn quota_recovering(&self, agent: &AgentId) -> bool {
        self.quotas
            .values()
            .any(|q| q.sent && q.agent.as_ref() == Some(agent))
    }

    /// Whether an ordinary message or reminder may start a turn on this account.
    pub fn quota_paused(&self, agent: &Agent) -> bool {
        Key::of(agent).is_some_and(|key| self.quotas.contains_key(&key))
    }

    /// The global stream chooses an existing limited session, or one eligible new start,
    /// and lifts the wait of an account whose recovery turn is still running.
    pub fn quota_events(&self, now_ms: u64) -> Vec<Event> {
        if self.held || !self.decides(&crate::Stream::Global) {
            return Vec::new();
        }
        let candidates = self.missing_without_outages().start;
        self.quotas
            .iter()
            .filter_map(|(key, q)| {
                if q.retry_ms > now_ms {
                    return None;
                }
                if q.sent {
                    return self.quota_turn_runs(q).then(|| Event::QuotaProbe {
                        account: key.clone(),
                        retry_ms: q.retry_ms,
                        probe: None,
                    });
                }
                let existing = self
                    .agents
                    .values()
                    .find(|a| {
                        Key::of(a).as_ref() == Some(key)
                            && matches!(a.state, AgentState::Errored { .. })
                            && self.person_stopped(&a.id).is_none()
                            && a.discussion.is_none()
                            && (a.by_person || self.waiting_on(a))
                    })
                    .map(|a| Probe::Agent {
                        agent: a.id.clone(),
                    });
                let probe = existing.or_else(|| {
                    candidates
                        .iter()
                        .find(|e| {
                            self.account_of_start(e)
                                .is_some_and(|a| Key::new(&a.runtime, a.name.as_deref()) == *key)
                        })
                        .and_then(Probe::of)
                });
                (probe != q.probe).then(|| Event::QuotaProbe {
                    account: key.clone(),
                    retry_ms: q.retry_ms,
                    probe,
                })
            })
            .collect()
    }

    /// Whether the account's recovery turn took its prompt and is still in that turn.
    fn quota_turn_runs(&self, q: &Quota) -> bool {
        q.agent
            .as_ref()
            .and_then(|id| self.agents.get(id))
            .is_some_and(|a| {
                q.retry_ms > 0
                    && matches!(a.state, AgentState::Working { .. })
                    && !self.launch_pending(&a.id)
            })
    }

    /// The next account cooldown; an elapsed one waits for eligible work.
    pub fn quota_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.quotas
            .values()
            .filter(|q| q.retry_ms > now_ms)
            .map(|q| q.retry_ms)
            .min()
    }

    /// Account quota waits and the only admitted recovery session, if any. A wait that
    /// is over and has no work to try it with is no problem.
    pub fn quota_problems(&self, now_ms: u64) -> BTreeMap<String, String> {
        self.quotas
            .iter()
            .filter(|(_, q)| q.retry_ms > now_ms || q.probe.is_some() || q.agent.is_some())
            .map(|(key, q)| {
                let problem = self.pending_quota_probe(q).unwrap_or_else(|| {
                    format!(
                        "{}; retry after {} ms; recovery agent: {}",
                        q.line,
                        q.retry_ms,
                        q.agent.as_ref().map_or("none", |a| a.0.as_str())
                    )
                });
                (format!("quota {key}"), problem)
            })
            .collect()
    }
}
