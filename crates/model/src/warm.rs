//! Warm sessions: one for each session stage of a project with `warm` on. It has
//! read the project, and the stage's agents start as forks of it.

use std::path::PathBuf;

use crate::Event;
use crate::ids::{MachineId, ProjectId};
use crate::launch::WarmBrief;
use crate::model::{Account, AgentAccount};
use crate::placement::Checkout;
use serde::{Deserialize, Serialize};

/// The setting that keeps a warm session for each session stage.
pub const WARM: &str = "warm";
/// The setting for how long a warm session is used, in minutes.
pub const WARM_LIFE: &str = "warm_life";
/// The built-in value of [`WARM_LIFE`].
pub const LIFE_MINUTES: u64 = 60;
/// How long a warm session may take to read its project.
pub const READ_WITHIN_MS: u64 = 15 * 60_000;

/// What a warm session is told.
pub const TASK: &str = "\
Read this project and stop. Agents that work on its issues start as forks of this session, so \
read what each of them needs to know about the project.

Read README.md, then AGENTS.md or the instruction file the project keeps in its place, then \
.temet/flow.toml, where they exist, and the documents they name as the ones to read first. Read \
files in this folder only. Write no summary, and end your turn when you have read them.

A fork gets a prompt of its own, which replaces these instructions. It works only in the folder \
that prompt names, where the same files are at the same paths. It reads a file again before it \
relies on it, as the file may have changed.";

pub const CHANGED: &str =
    "the project or the stage's machine, runtime, account or model changed after it started";

/// A project's session stage.
pub type Key = (ProjectId, String);

/// What a warm session is started as.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spec {
    pub project: ProjectId,
    pub stage: String,
    pub machine: MachineId,
    pub runtime: String,
    /// None for the daemon's own sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AgentAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The digest of the project's repository, checkout and stage file.
    pub source: String,
}

impl Spec {
    pub fn key(&self) -> Key {
        (self.project.clone(), self.stage.clone())
    }

    /// Whether an agent started as `other` may fork this session.
    pub fn serves(&self, other: &Self) -> bool {
        self.key() == other.key()
            && self.source == other.source
            && self.machine == other.machine
            && self.runtime == other.runtime
            && self.account == other.account
            && self.model == other.model
    }

    /// The account it runs under.
    pub fn account(&self) -> Account {
        Account {
            runtime: self.runtime.clone(),
            machine: self.machine.clone(),
            name: self.account.as_ref().map(|a| a.name.clone()),
        }
    }
}

/// The first 256 characters of a runner's words, on one line and without credentials.
pub fn reason(text: &str) -> String {
    let line = crate::redact::text(text).replace(char::is_control, " ");
    line.chars().take(256).collect()
}

/// How far a warm session is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Its folder is being prepared and its terminal started.
    Starting,
    /// It reads the project.
    Reading,
    /// Its terminal is being stopped, after it read the project or for `failed`.
    Stopping {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<String>,
    },
    /// It read the project and its terminal is gone.
    Ready,
    /// It cannot be used.
    Failed { why: String, at_ms: u64 },
}

/// One warm session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub spec: Spec,
    /// The id its runtime knows it by.
    pub id: String,
    /// The runner its terminal is on.
    pub runner: String,
    /// The folder it reads the project in.
    pub folder: PathBuf,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    pub phase: Phase,
}

impl Session {
    /// Whether it still has a terminal or is getting one.
    pub fn live(&self) -> bool {
        matches!(
            self.phase,
            Phase::Starting | Phase::Reading | Phase::Stopping { .. }
        )
    }

    /// This session, unusable from `now_ms` for `why`, kept as [`reason`] gives it.
    pub fn failed(&self, why: &str, now_ms: u64) -> Self {
        let why = reason(why);
        Self {
            terminal: None,
            phase: Phase::Failed { why, at_ms: now_ms },
            ..self.clone()
        }
    }

    /// This session while its terminal is stopped, with why it failed as [`reason`] gives it.
    pub fn stopping(&self, failed: Option<&str>) -> Self {
        Self {
            phase: Phase::Stopping {
                failed: failed.map(reason),
            },
            ..self.clone()
        }
    }

    pub fn event(self) -> Event {
        Event::WarmChanged {
            session: Box::new(self),
        }
    }
}

/// What the world keeps for one stage's warm session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warm {
    /// Goes up with each change.
    pub revision: u64,
    /// Whether a person asked for a new one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked: bool,
    /// The last one started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
}

/// Whether a stage's agents can start as forks now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// It is being started or reads the project.
    Warming,
    /// Agents of the stage start as forks of it.
    Ready,
    /// Agents of the stage start fresh.
    Cold,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            Self::Warming => "warming",
            Self::Ready => "ready",
            Self::Cold => "cold",
        }
    }
}

/// A stage's warm session as the view gives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub stage: String,
    pub state: State,
    /// When it goes or went cold, in milliseconds since 1970; none before the first one
    /// and for one that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_at_ms: Option<u64>,
    /// Why it is cold, other than by its age.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The version a `warm` command sends.
    pub version: u64,
}

/// That an agent could not start as a fork of a warm session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkFailure {
    /// The warm session's id.
    pub warm: String,
    /// Why not, as [`reason`] gives it.
    pub why: String,
    pub at_ms: u64,
}

/// The session a fresh agent starts as a fork of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fork {
    /// The warm session's id.
    pub session: String,
    /// The folder the warm session ran in.
    pub folder: PathBuf,
}

/// What the part that runs terminals needs to start a warm session.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub runner: String,
    pub folder: PathBuf,
    pub checkout: Checkout,
    /// Whether another session reads in the folder now, so it is used as it stands.
    pub in_use: bool,
    pub brief: WarmBrief,
}
