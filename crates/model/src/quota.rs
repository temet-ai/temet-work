//! Account-wide quota waits. One persisted recovery probe may start a turn
//! after the cooldown; other sessions and new launches stay paused.

use crate::ids::AgentId;
use crate::model::Agent;
use crate::outage::Probe;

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

/// How long a recovery turn runs without showing a limit before its runner reads the
/// terminal again and reports [`Event::QuotaTurnRan`].
pub const RUNS_MS: u64 = 3 * 60_000;

/// How long after a recovery session ended without showing a limit the next may start.
pub const AGAIN_MS: u64 = 60_000;

/// A quota wait and its single admitted recovery turn.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Quota {
    pub failures: u32,
    pub retry_ms: u64,
    pub line: String,
    pub probe: Option<Probe>,
    pub agent: Option<AgentId>,
    pub sent: bool,
    /// Whether only a usage limit lengthens the wait after the selected attempt. Any
    /// failure lengthens it after an attempt an older log selected.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limit_only: bool,
}
