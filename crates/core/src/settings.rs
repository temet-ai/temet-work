//! Settings at every level, from global down to one task (`docs/settings.md`).
//!
//! Each level's values are built from `SettingSet` and `SettingUnset` events, and
//! one resolver answers "what is this setting for this issue and role, and which
//! level set it". Nothing here reads a file or a clock.

use crate::command::PERSON;
use crate::ids::{IssueId, ProjectId};
use crate::model::Role;
use crate::world::World;

/// The value of a setting.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum Value {
    /// A yes or no.
    Flag(bool),
    /// A count, or a time in the setting's own unit.
    Number(u64),
    /// A name or a command.
    Text(String),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Flag(b) => write!(f, "{b}"),
            Self::Number(n) => write!(f, "{n}"),
            Self::Text(t) => f.write_str(t),
        }
    }
}

/// What a setting applies to: one place in the chain.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Scope {
    /// Everything.
    Global,
    /// An area: its projects and its own issues.
    Area(ProjectId),
    /// One repository.
    Project(ProjectId),
    /// The issues of one milestone of a project or area (`of`).
    Milestone {
        /// The project or area whose tracker names the milestone.
        of: ProjectId,
        /// The milestone's name.
        name: String,
    },
    /// One issue.
    Task(IssueId),
}

impl Scope {
    /// The level of the chain this scope is a place at.
    pub fn level(&self) -> Level {
        match self {
            Self::Global => Level::Global,
            Self::Area(_) => Level::Area,
            Self::Project(_) => Level::Project,
            Self::Milestone { .. } => Level::Milestone,
            Self::Task(_) => Level::Task,
        }
    }
}

impl std::fmt::Display for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Global => f.write_str("global"),
            Self::Area(id) | Self::Project(id) => write!(f, "{id}"),
            Self::Milestone { of, name } => write!(f, "{of}:{name}"),
            Self::Task(issue) => write!(f, "{issue}"),
        }
    }
}

/// A place in the chain, from the nearest to the widest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// One issue.
    Task,
    /// A milestone.
    Milestone,
    /// A project.
    Project,
    /// An area.
    Area,
    /// Everything.
    Global,
    /// The value in the code, when no level sets one.
    BuiltIn,
    /// The agent a group names for the role: where an agent's runtime, model
    /// and effort come from when its issue sets none.
    Agent,
}

impl Level {
    /// The level in words.
    pub fn name(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Milestone => "milestone",
            Self::Project => "project",
            Self::Area => "area",
            Self::Global => "global",
            Self::BuiltIn => "built in",
            Self::Agent => "agent",
        }
    }
}

/// Who a setting's change is recorded as made by when it comes from the
/// configuration file.
pub const FILE: &str = "file";

/// A value kept at one scope, with who set it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    /// The value.
    pub value: Value,
    /// Who set it: `file`, `person`, or an agent's id.
    pub by: String,
}

/// Where a setting's key is kept: its scope, the role it is for (none for every
/// role), and its name.
pub type Key = (Scope, Option<Role>, String);

/// A setting as the chain answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// Its value.
    pub value: Value,
    /// The level that set it.
    pub level: Level,
    /// The scope that set it, when a level did.
    pub scope: Option<Scope>,
    /// Who set it, when a level did.
    pub by: Option<String>,
}

impl Resolved {
    /// The level in words, with who set it: `task, set by refiner-3`, `global`,
    /// `built in`. A value from the file does not name the file.
    pub fn source(&self) -> String {
        if self.level == Level::Agent {
            return format!("agent {}", self.by.as_deref().unwrap_or_default());
        }
        match self.by.as_deref() {
            Some(by) if by != FILE => format!("{}, set by {by}", self.level.name()),
            _ => self.level.name().to_string(),
        }
    }
}

/// What a part offers for one setting, so a value naming a
/// service this build does not have is refused. Parts report it; the host puts
/// it in the world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// The setting (`runtime`, `runner`).
    pub key: String,
    /// The ids of the services in this build.
    pub allowed: Vec<String>,
    /// The one used when no level sets the setting; none when the build has no
    /// default one.
    pub default: Option<String>,
    /// What each service takes, for a runtime: its models, efforts and
    /// permissions. A service with no entry takes any.
    pub takes: std::collections::BTreeMap<String, Takes>,
    /// The services whose agents can start under an account the machine file
    /// declares, kept in a config folder of their own (`[[account]]`): for a
    /// runtime, the ones that keep their sign-in in a folder a variable names.
    pub accounts: Vec<String>,
    /// The services that carry on an agent's session by its id, for a
    /// runtime: the ones whose harness gives the program that resumes it. A
    /// message to an ended agent of another runtime is refused
    /// ([`crate::World::call_of`]).
    pub resumes: Vec<String>,
}

/// What one runtime takes: the models, efforts and permissions an agent of it
/// may name. Its harness says so; the core reads it as data.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Takes {
    /// The models it takes, as patterns where `*` stands for any run of
    /// characters (`model-*`, `*/*`); empty for any.
    pub models: Vec<String>,
    /// The efforts it takes; empty when it takes none.
    pub efforts: Vec<String>,
    /// The permissions it takes, each a `permission` value.
    pub permissions: Vec<String>,
}

impl Takes {
    /// Refuses `model` when no pattern matches it.
    pub fn check_model(&self, runtime: &str, model: &str) -> Result<(), String> {
        if self.models.is_empty() || self.models.iter().any(|p| glob(p, model)) {
            return Ok(());
        }
        Err(format!(
            "{model} is not a model {runtime} takes; it takes {}",
            self.models.join(", ")
        ))
    }

    /// Refuses `effort` when the runtime takes none, or not that one.
    pub fn check_effort(&self, runtime: &str, effort: &str) -> Result<(), String> {
        if self.efforts.iter().any(|e| e == effort) {
            return Ok(());
        }
        if self.efforts.is_empty() {
            return Err(format!("{runtime} takes no effort"));
        }
        Err(format!(
            "{effort} is not an effort {runtime} takes; it takes {}",
            self.efforts.join(", ")
        ))
    }

    /// Refuses `permission` when the runtime does not take it.
    pub fn check_permission(&self, runtime: &str, permission: &str) -> Result<(), String> {
        if self.permissions.is_empty() || self.permissions.iter().any(|p| p == permission) {
            return Ok(());
        }
        Err(format!(
            "permission {permission} is not one {runtime} takes; it takes {}",
            self.permissions.join(", ")
        ))
    }
}

/// Whether `text` matches `pattern`, where `*` stands for any run of characters.
pub fn glob(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((head, rest)) => {
            let Some(tail) = text.strip_prefix(head) else {
                return false;
            };
            (0..=tail.len())
                .filter(|i| tail.is_char_boundary(*i))
                .any(|i| glob(rest, &tail[i..]))
        }
    }
}

impl Choice {
    /// The services this build has, in words.
    fn listed(&self) -> String {
        if self.allowed.is_empty() {
            "none".to_string()
        } else {
            self.allowed.join(", ")
        }
    }
}

/// What kind of value a setting takes.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// A word or a command.
    Text,
    /// One of these words.
    OneOf(&'static [&'static str]),
    /// A whole number, at least this.
    Count(u64),
    /// `true` or `false`.
    Flag,
}

/// Whether an agent may set and unset a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agents {
    /// A refiner may, for the issue it is refining, while it is refining.
    May,
    /// A refiner may in the same way, for the author only: its value is
    /// recorded for the author, and the other roles' are a person's to set.
    ForAuthor,
    /// Only a person does; why, in words that follow "because".
    MayNot(&'static str),
}

/// One setting the daemon knows.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    /// Its name.
    pub key: &'static str,
    /// What it takes.
    pub kind: Kind,
    /// What it means, in a line, with its unit.
    pub about: &'static str,
    /// Whether an agent may set it.
    pub agents: Agents,
    /// Whether it is read for the role of an agent, so that a role can have its
    /// own value. One that is not is the same for every role.
    pub per_role: bool,
    /// The levels it is read at, nearest first. A value at another level would
    /// have no effect.
    pub levels: &'static [Level],
}

/// Every level a value can be set at: those of a setting read for an issue.
const EVERY_LEVEL: &[Level] = &[
    Level::Task,
    Level::Milestone,
    Level::Project,
    Level::Area,
    Level::Global,
];

/// The levels of a setting read for a project or an area, whose chain starts
/// there.
const FROM_PROJECT: &[Level] = &[Level::Project, Level::Area, Level::Global];

/// The level of a setting that belongs to one repository and to no other.
const ONLY_PROJECT: &[Level] = &[Level::Project];

/// The level of a setting about the whole store, which one daemon applies to
/// every project at once.
const ONLY_GLOBAL: &[Level] = &[Level::Global];

/// The level of a setting that is set for one issue only: the runtime, model
/// and effort, which otherwise come from the group's agent for the role.
const ONLY_TASK: &[Level] = &[Level::Task];

/// The modes an agent can be started in, which `permission` takes one of.
const PERMISSIONS: &[&str] = &[
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "dontAsk",
    "bypassPermissions",
];

/// Every setting, in the order they are listed.
pub const SPECS: [Spec; 32] = [
    Spec {
        key: "runtime",
        kind: Kind::Text,
        about: "the agent runtime an agent of one issue runs; its group's agent's when none is set",
        agents: Agents::MayNot(
            "a runtime may not follow permission, so the runtime decides what an agent \
             may do without asking",
        ),
        per_role: true,
        levels: ONLY_TASK,
    },
    Spec {
        key: "model",
        kind: Kind::Text,
        about: "the model an agent of one issue runs, written model.<runtime>; a plain model is \
                recorded for the runtime that agent runs when it is written; its group's \
                agent's model when none is set",
        agents: Agents::ForAuthor,
        per_role: true,
        levels: ONLY_TASK,
    },
    Spec {
        key: "effort",
        kind: Kind::Text,
        about: "how hard an agent of one issue thinks, as its runtime names it; its group's \
                agent's effort when none is set",
        agents: Agents::ForAuthor,
        per_role: true,
        levels: ONLY_TASK,
    },
    Spec {
        key: "runner",
        kind: Kind::Text,
        about: "where an agent's terminal runs",
        agents: Agents::MayNot(
            "it follows from the person's machines, not from the issue, and a value for \
             one issue replaces the one a person chose for a role",
        ),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "machine",
        kind: Kind::Text,
        about: "the machine an agent runs on, whose work folders an author may take; when none \
                is set, any machine for an author and the daemon's for any other agent",
        agents: Agents::May,
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: crate::accounts::ACCOUNT,
        kind: Kind::Text,
        about: "the accounts an agent may start under, first to last, as names the machine \
                file's [[account]] gives, separated by commas; account.<runtime> for one \
                runtime's; the first whose usage limit has not been reached is taken, and the \
                daemon's own sign-in when none is set",
        agents: Agents::MayNot("an account is a person's subscription"),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: crate::variants::VARIANT,
        kind: Kind::Text,
        about: "the corpus variant an agent runs, as the name a machine file's [[variant]] \
                gives: pieces of its instructions added, replaced or withheld for that agent \
                alone; none runs the corpus as it is",
        agents: Agents::MayNot("a variant changes what a session is told, which a person decides"),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "permission",
        kind: Kind::OneOf(PERMISSIONS),
        about: "how an agent's runtime asks about what it may do",
        agents: Agents::MayNot(
            "it decides what every later agent on the issue may do without asking",
        ),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "review_rounds",
        kind: Kind::Count(1),
        about: "review rounds before the arbiter rules",
        agents: Agents::MayNot(
            "it decides how many rounds of review an issue gets before the arbiter rules, \
             so fewer rounds weaken its review",
        ),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "ci",
        kind: Kind::Flag,
        about: "whether pull requests run CI; false leaves the plan's checks to the reviewer",
        agents: Agents::MayNot(
            "ci false takes the CI gate off the code the issue's own author writes, \
             in every repository the issue changes",
        ),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "merge",
        kind: Kind::OneOf(&["squash", "merge", "rebase"]),
        about: "how the code host merges a pull request",
        agents: Agents::May,
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "merged_by",
        kind: Kind::OneOf(&["daemon", "person"]),
        about: "who merges an approved pull request whose checks pass: the daemon, or a person on the code host",
        agents: Agents::MayNot(
            "person puts a human approver between an agent's change and the default \
             branch, and daemon takes that approver away, in every repository the issue changes",
        ),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "remind_after",
        kind: Kind::Count(1),
        about: "minutes an agent its issue waits on may sit idle before it is reminded",
        agents: Agents::May,
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "reminders",
        kind: Kind::Count(0),
        about: "reminders before an idle agent is stopped",
        agents: Agents::May,
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "starts",
        kind: Kind::Count(1),
        about: "agents of one role that end while one issue waits on them before the loop gives up; ends whose program was lost count separately, up to three times this, with their own problem line",
        agents: Agents::May,
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "sync_every",
        kind: Kind::Count(1),
        about: "seconds between syncs of a project with its tracker",
        agents: Agents::May,
        per_role: false,
        levels: FROM_PROJECT,
    },
    Spec {
        key: "ci_every",
        kind: Kind::Count(1),
        about: "seconds between reads of a pull request's CI",
        agents: Agents::May,
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "effort_cap",
        kind: Kind::Text,
        about: "the highest effort an issue's author is stepped up to when the issue keeps \
                going back to be fixed, as its runtime names it; past it the author steps up to \
                its agent's escalate_to; a runtime without it stops at its highest effort \
                below max",
        agents: Agents::MayNot(
            "it decides how hard, and so how dearly, every later author on the issue may be \
             made to think",
        ),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: COMPACT_AT,
        kind: Kind::Count(COMPACT_LEAST),
        about: "tokens of context at which an agent's runtime compacts it, from 100000 to \
                1000000, for a runtime that can be told; the runtime's own when none is set",
        agents: Agents::MayNot(
            "it decides how much context every later agent on the issue carries into each \
             request, and so what each request costs",
        ),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "subagent_model",
        kind: Kind::Text,
        about: "the model an agent's subagents run, every one of them, as its runtime names it, \
                for a runtime that can be told; the agent's own model when none is set",
        agents: Agents::MayNot(
            "it decides the model, and so the cost, of every subagent of every later agent \
             on the issue",
        ),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: SANDBOX,
        kind: Kind::Flag,
        about: "whether an agent's shell commands run in its runtime's own sandbox, which lets \
                them write only its work folders and the folders sandbox_write lists and reach \
                only the hosts sandbox_hosts lists, for a runtime that has one (Claude Code)",
        agents: Agents::MayNot(
            "it decides what every later agent on the issue may write and reach",
        ),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: SANDBOX_HOSTS,
        kind: Kind::Text,
        about: "the hosts a sandboxed agent's shell commands may reach, separated by commas, \
                each a name, *.name or an address with an optional :port; the code host of each \
                repository the agent works on when none is set, and always its model provider",
        agents: Agents::MayNot("it decides which hosts every later agent on the issue may reach"),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: SANDBOX_WRITE,
        kind: Kind::Text,
        about: "folders a sandboxed agent's shell commands may write besides its work folders, \
                separated by commas, each starting with / or ~/, such as ~/.cargo",
        agents: Agents::MayNot("it decides which folders every later agent on the issue may write"),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "fresh_at",
        kind: Kind::Count(1),
        about: "tokens of context at or over which an author, when a review round blocks, is \
                stopped and a fresh author takes the round with the issue, the plan, the pull \
                requests and the review's points in its brief",
        agents: Agents::MayNot(
            "it decides whether every later review round on the issue goes to the author \
             that holds all the earlier ones, and so what each fix costs",
        ),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "trial_issues",
        kind: Kind::Count(1),
        about: "how many issues a rule on trial ends the briefs of, merged, before it is kept or \
                reverted by how they compare with as many issues its group merged before the \
                trial; read for the rule's issue when the trial starts",
        agents: Agents::MayNot(
            "it decides how long a rule an agent did not choose is tried on later agents, and \
             what its outcome is measured against",
        ),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "investigate",
        kind: Kind::Text,
        about: "lines added to the investigator's brief under the project's name, such as \
                parts of the code another team owns",
        agents: Agents::MayNot("it is text written into every later investigator's brief"),
        per_role: false,
        levels: FROM_PROJECT,
    },
    Spec {
        key: "setup",
        kind: Kind::Text,
        about: "the command run in each checkout before an author starts there, such as uv sync",
        agents: Agents::MayNot("it is a command run in every checkout before its author starts"),
        per_role: false,
        levels: ONLY_PROJECT,
    },
    Spec {
        key: "brief",
        kind: Kind::Text,
        about: "the project's own text for one role's brief, read from the file its \
                [briefs] names, added under the project's name",
        agents: Agents::MayNot("it is text written into every later brief of that role"),
        per_role: true,
        levels: ONLY_PROJECT,
    },
    Spec {
        key: "webhook_channel",
        kind: Kind::Text,
        about: "the address of the channel the repository's webhook deliveries are read from; \
                while it is connected, a delivery wakes a read and no read runs on a timer",
        agents: Agents::MayNot(
            "it decides who carries the repository's events, and whether the project is \
             read on a timer",
        ),
        per_role: false,
        levels: ONLY_PROJECT,
    },
    Spec {
        key: "notify",
        kind: Kind::Text,
        about: "where the project's notices go: env:NAME or file:PATH, the environment \
                variable or file that holds the webhook's address, read at each post; one \
                notice for each stage change, decision recorded and problem line",
        agents: Agents::MayNot(
            "it decides where what happens to the project's issues is sent, outside the \
             daemon's machine",
        ),
        per_role: false,
        levels: ONLY_PROJECT,
    },
    Spec {
        key: KEEP_AGENT_CHANGES,
        kind: Kind::Count(1),
        about: "days the store keeps an agent's state changes after its issue is done; a \
                running agent's are kept whatever this says",
        agents: Agents::MayNot("it decides how long what temet-work stores is kept"),
        per_role: false,
        levels: ONLY_GLOBAL,
    },
    Spec {
        key: KEEP_WRITES,
        kind: Kind::Count(1),
        about: "days the store keeps a finished write an outside client asked for; the \
                event that finished it is kept",
        agents: Agents::MayNot("it decides how long what temet-work stores is kept"),
        per_role: false,
        levels: ONLY_GLOBAL,
    },
];

/// The setting that says how many days the store keeps an agent's state
/// changes once its issue is done.
pub const KEEP_AGENT_CHANGES: &str = "keep_agent_changes";

/// The setting that says how many days the store keeps a finished write.
pub const KEEP_WRITES: &str = "keep_writes";

/// The setting that caps how far an issue's author's effort is stepped up
/// ([`crate::World::chosen`]).
pub const EFFORT_CAP: &str = "effort_cap";

/// The setting that names where a project's notices go ([`crate::notice`]).
pub const NOTIFY: &str = "notify";

/// The setting that says at how many tokens of context an agent's runtime
/// compacts it.
pub const COMPACT_AT: &str = "compact_at";

/// The setting that runs an agent's shell commands in its runtime's sandbox
/// ([`crate::sandbox`]).
pub const SANDBOX: &str = "sandbox";

/// The setting that lists the hosts a sandboxed agent may reach.
pub const SANDBOX_HOSTS: &str = "sandbox_hosts";

/// The setting that lists the folders a sandboxed agent may write besides its
/// work folders.
pub const SANDBOX_WRITE: &str = "sandbox_write";

/// Refuses a `sandbox_hosts` entry that is not a host name, `*.name` or an
/// address, with an optional `:port`.
fn check_hosts(value: &str) -> Result<(), String> {
    for host in crate::sandbox::list(value) {
        let name = host.strip_prefix("*.").unwrap_or(&host);
        let (name, port) = match name.rsplit_once(':') {
            Some((n, p)) if !n.contains(':') => (n, Some(p)),
            _ => (name, None),
        };
        let good_name = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == ':');
        let good_port = port.is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
        if !good_name || !good_port {
            return Err(format!(
                "{SANDBOX_HOSTS} takes host names, *.name or addresses with an optional :port, \
                 separated by commas, with no scheme or path, not {host}"
            ));
        }
    }
    Ok(())
}

/// Refuses a `sandbox_write` entry that does not start with `/` or `~/`.
fn check_folders(value: &str) -> Result<(), String> {
    match crate::sandbox::list(value)
        .into_iter()
        .find(|f| !f.starts_with('/') && !f.starts_with("~/"))
    {
        Some(f) => Err(format!(
            "{SANDBOX_WRITE} takes folders that start with / or ~/, separated by commas, not {f}"
        )),
        None => Ok(()),
    }
}

/// The fewest and the most tokens [`COMPACT_AT`] takes: the range the default
/// runtime takes for its own compaction size.
const COMPACT_LEAST: u64 = 100_000;
const COMPACT_MOST: u64 = 1_000_000;

/// Refuses a `notify` value that is not `env:NAME` or `file:PATH`. The message
/// never repeats the value, since a literal address carries its key.
fn check_reference(value: &str) -> Result<(), String> {
    let named = |rest: Option<&str>| rest.is_some_and(|r| !r.trim().is_empty());
    if named(value.strip_prefix("env:")) || named(value.strip_prefix("file:")) {
        return Ok(());
    }
    Err(format!(
        "{NOTIFY} takes env:NAME or file:PATH, the environment variable or the file that holds \
         the webhook's address, never the address itself: an address carries its key, and a \
         setting is logged and shown"
    ))
}

/// Every setting the daemon knows.
pub fn specs() -> impl Iterator<Item = &'static Spec> {
    SPECS.iter()
}

/// The settings older logs and config files may hold that are no longer read:
/// the commands temet-work once ran after a merge, from when it deployed.
pub const RETIRED: [&str; 3] = ["deploy", "verify", "run_in"];

/// Whether `key` is one of the [`RETIRED`] settings.
pub fn retired(key: &str) -> bool {
    RETIRED.contains(&key)
}

/// The runtime a `model.<runtime>` key names the model of.
fn model_runtime(key: &str) -> Option<&str> {
    key.strip_prefix("model.").filter(|r| !r.is_empty())
}

/// The setting called `key`; a `model.<runtime>` key is `model` for one
/// runtime, and an `account.<runtime>` key `account`.
pub fn spec(key: &str) -> Result<&'static Spec, String> {
    let name = if model_runtime(key).is_some() {
        "model"
    } else if crate::accounts::account_runtime(key).is_some() {
        crate::accounts::ACCOUNT
    } else {
        key
    };
    specs().find(|s| s.key == name).ok_or_else(|| {
        let keys: Vec<&str> = specs().map(|s| s.key).collect();
        format!("no setting {key}; the settings are: {}", keys.join(", "))
    })
}

/// Whether `key` is read per role.
fn per_role(key: &str) -> bool {
    spec(key).is_ok_and(|s| s.per_role)
}

/// Refuses a role for `key` when it is not read per role, since such a value
/// would have no effect. `named` is what the caller gave the role with.
pub fn check_role(key: &str, named: &str) -> Result<(), String> {
    if spec(key)?.per_role {
        return Ok(());
    }
    let keys: Vec<&str> = specs().filter(|s| s.per_role).map(|s| s.key).collect();
    Err(format!(
        "{key} is the same for every role, so it takes no {named}; the settings that \
         take a role are: {}",
        keys.join(", ")
    ))
}

/// Refuses `key` at a level that never reads it, since such a value would have
/// no effect.
pub fn check_level(key: &str, level: Level) -> Result<(), String> {
    let spec = spec(key)?;
    if spec.levels.contains(&level) {
        return Ok(());
    }
    let levels: Vec<&str> = spec.levels.iter().map(|l| l.name()).collect();
    Err(format!(
        "{key} is not read at the {} level, so a value there would have no effect; the \
         levels that read it are: {}",
        level.name(),
        levels.join(", ")
    ))
}

/// Whether a value of `key` at `level` is read. A key that is no setting is not
/// held to any level.
fn read_at(key: &str, level: Level) -> bool {
    spec(key).map_or(true, |s| s.levels.contains(&level))
}

/// The value in the code for `key`, used when no level sets one. The runtime and
/// the runner have none here: the build's own default is in its [`Choice`].
pub fn builtin(key: &str) -> Option<Value> {
    Some(match key {
        "permission" => Value::Text("auto".into()),
        "review_rounds" => Value::Number(3),
        "ci" => Value::Flag(true),
        "merge" => Value::Text("squash".into()),
        "merged_by" => Value::Text("daemon".into()),
        "remind_after" => Value::Number(10),
        "reminders" => Value::Number(2),
        "starts" => Value::Number(3),
        "sync_every" => Value::Number(60),
        "ci_every" => Value::Number(30),
        "effort_cap" => Value::Text("high".into()),
        "fresh_at" => Value::Number(200_000),
        SANDBOX => Value::Flag(false),
        "trial_issues" => Value::Number(5),
        KEEP_AGENT_CHANGES => Value::Number(30),
        KEEP_WRITES => Value::Number(30),
        _ => return None,
    })
}

/// Checks that `value` is the kind `key` takes.
pub fn check_value(key: &str, value: &Value) -> Result<(), String> {
    let spec = spec(key)?;
    let wrong = |wanted: &str| Err(format!("{key} takes {wanted}, not {value}"));
    match (spec.kind, value) {
        (Kind::Flag, Value::Flag(_)) => Ok(()),
        (Kind::Flag, _) => wrong("true or false"),
        (Kind::Count(_), Value::Number(n)) if key == COMPACT_AT && *n > COMPACT_MOST => wrong(
            &format!("a whole number from {COMPACT_LEAST} to {COMPACT_MOST}"),
        ),
        (Kind::Count(min), Value::Number(n)) if *n >= min => Ok(()),
        (Kind::Count(min), _) if key == COMPACT_AT => {
            wrong(&format!("a whole number from {min} to {COMPACT_MOST}"))
        }
        (Kind::Count(min), _) => wrong(&format!("a whole number, at least {min}")),
        (Kind::OneOf(words), Value::Text(t)) if words.contains(&t.as_str()) => Ok(()),
        (Kind::OneOf(words), _) => wrong(&format!("one of {}", words.join(", "))),
        (Kind::Text, Value::Text(t)) if key == NOTIFY && !t.trim().is_empty() => check_reference(t),
        (Kind::Text, Value::Text(t)) if key == SANDBOX_HOSTS && !t.trim().is_empty() => {
            check_hosts(t)
        }
        (Kind::Text, Value::Text(t)) if key == SANDBOX_WRITE && !t.trim().is_empty() => {
            check_folders(t)
        }
        (Kind::Text, Value::Text(t)) if !t.trim().is_empty() => Ok(()),
        (Kind::Text, _) => wrong("a word or a command"),
    }
}

/// Whether `by`, as a change records it, is an agent.
pub(crate) fn is_agent(by: &str) -> bool {
    by != FILE && by != PERSON
}

/// Whether an agent may set `key` for the author only.
fn for_author(key: &str) -> bool {
    spec(key).is_ok_and(|s| s.agents == Agents::ForAuthor)
}

/// The role a change of `key` by `by` is recorded for, when it names `role`: an
/// agent's change of a key it may set for the author only is the author's.
pub(crate) fn recorded_role(role: Option<Role>, key: &str, by: &str) -> Option<Role> {
    if is_agent(by) && for_author(key) {
        Some(Role::Author)
    } else {
        role
    }
}

/// The role the loop keeps a logged change under, or `None` when it leaves the
/// change out. Older logs hold a role's value of a setting that is not read per
/// role, which never had an effect and is left out. Logs from before agents were
/// refused hold changes an agent made for one issue that it may no longer make:
/// of a setting only a person sets, left out, and of a setting that is now the
/// author's only, for every role (read as the author's) or for another role (left
/// out).
pub(crate) fn kept_role(
    scope: &Scope,
    role: Option<Role>,
    key: &str,
    by: &str,
) -> Option<Option<Role>> {
    if role.is_some() && spec(key).is_ok_and(|s| !s.per_role) {
        return None;
    }
    if !matches!(scope, Scope::Task(_)) || !is_agent(by) {
        return Some(role);
    }
    match spec(key).map(|s| s.agents) {
        Ok(Agents::MayNot(_)) => None,
        Ok(Agents::ForAuthor) if !matches!(role, None | Some(Role::Author)) => None,
        _ => Some(recorded_role(role, key, by)),
    }
}

/// Reads what was typed as the value of `key`.
pub fn parse_value(key: &str, raw: &str) -> Result<Value, String> {
    let value = match spec(key)?.kind {
        Kind::Flag => match raw {
            "true" => Value::Flag(true),
            "false" => Value::Flag(false),
            _ => return check_value(key, &Value::Text(raw.into())).map(|()| Value::Flag(false)),
        },
        Kind::Count(_) => raw
            .parse::<u64>()
            .map(Value::Number)
            .unwrap_or_else(|_| Value::Text(raw.into())),
        Kind::OneOf(_) | Kind::Text => Value::Text(raw.into()),
    };
    check_value(key, &value)?;
    Ok(value)
}

impl World {
    /// Where `project`'s notices go, as its `notify` setting names it
    /// (`env:NAME` or `file:PATH`); none when it sends none.
    pub fn notify_reference(&self, project: &crate::ids::ProjectId) -> Option<String> {
        self.text_at(&Scope::Project(project.clone()), None, "notify")
    }

    /// Whether any project sends notices.
    pub fn notifies(&self) -> bool {
        self.projects
            .keys()
            .any(|p| self.notify_reference(p).is_some())
    }

    /// Refuses a value that names a service this build does not have, or a
    /// model for a runtime it does not have, and says which ones it has.
    pub fn check_choice(&self, key: &str, value: &Value) -> Result<(), String> {
        self.check_model_runtime(key)?;
        self.check_accounts(key, &value.to_string())?;
        self.check_variants(key, &value.to_string())?;
        if key == EFFORT_CAP {
            return self.check_effort_anywhere(key, value);
        }
        let Some(choice) = self.catalog.get(key) else {
            return Ok(());
        };
        match value {
            Value::Text(t) if choice.allowed.iter().any(|a| a == t) => Ok(()),
            _ => Err(format!(
                "{key} \"{value}\" is not in this build; this build has: {}",
                choice.listed()
            )),
        }
    }

    /// Refuses an effort no runtime of this build takes, when some take one: a
    /// cap no runtime names would never be reached.
    fn check_effort_anywhere(&self, key: &str, value: &Value) -> Result<(), String> {
        let Some(c) = self.catalog.get("runtime") else {
            return Ok(());
        };
        let efforts: std::collections::BTreeSet<&str> = c
            .takes
            .values()
            .flat_map(|t| t.efforts.iter().map(String::as_str))
            .collect();
        let v = value.to_string();
        if efforts.is_empty() || efforts.contains(v.as_str()) {
            return Ok(());
        }
        Err(format!(
            "{key} \"{v}\" is no effort a runtime of this build takes; they take: {}",
            efforts.into_iter().collect::<Vec<_>>().join(", ")
        ))
    }

    /// Refuses a `model.<runtime>` key whose runtime this build does not have.
    pub(crate) fn check_model_runtime(&self, key: &str) -> Result<(), String> {
        match (model_runtime(key), self.catalog.get("runtime")) {
            (Some(runtime), Some(c)) if !c.allowed.iter().any(|a| a == runtime) => Err(format!(
                "{key} is for runtime \"{runtime}\", which is not in this build; \
                 this build has: {}",
                c.listed()
            )),
            _ => Ok(()),
        }
    }

    /// What a build that cannot start says: a part with no default service and
    /// no global value for its setting. Empty when it can start.
    pub fn unready(&self) -> Vec<String> {
        self.catalog
            .values()
            .filter(|c| c.default.is_none())
            .filter(|c| {
                !self
                    .settings
                    .contains_key(&(Scope::Global, None, c.key.clone()))
            })
            // A runtime is needed only for a role no group's agent names.
            .filter(|c| {
                c.key != "runtime"
                    || self
                        .groups
                        .values()
                        .any(|g| g.does.iter().any(|s| !g.agents.contains_key(&s.role())))
            })
            .map(|c| {
                if c.allowed.is_empty() {
                    format!("this build has no {}", c.key)
                } else {
                    let how = if c.key == "runtime" {
                        "name one in each group's agents, in the machine file's [[agent]]s"
                            .to_string()
                    } else {
                        format!(
                            "set one, in [settings] of the machine file or with temet-work set \
                             global {} VALUE",
                            c.key
                        )
                    };
                    format!(
                        "this build has no default {key}: {how}; this build has: {}",
                        c.allowed.join(", "),
                        key = c.key
                    )
                }
            })
            .collect()
    }

    /// The scopes a setting is looked up in for `scope`, nearest first. A task
    /// reads its milestone, the repository it is worked in, that repository's area
    /// (or its own, for an area's issue) and global.
    pub fn chain(&self, scope: &Scope) -> Vec<(Level, Scope)> {
        let mut out = Vec::new();
        let area_of = |project: &ProjectId| {
            self.areas
                .values()
                .find(|a| a.projects.contains(project))
                .map(|a| a.id.clone())
        };
        match scope {
            Scope::Task(id) => {
                out.push((Level::Task, scope.clone()));
                let issue = self.issues.get(id);
                if let Some(m) = issue.and_then(|i| i.milestone.as_ref()) {
                    out.push((
                        Level::Milestone,
                        Scope::Milestone {
                            of: id.project.clone(),
                            name: m.0.clone(),
                        },
                    ));
                }
                let repo = issue
                    .and_then(|i| self.repo_of(i))
                    .map(|p| p.id.clone())
                    .or_else(|| {
                        self.projects
                            .contains_key(&id.project)
                            .then(|| id.project.clone())
                    });
                if let Some(repo) = &repo {
                    out.push((Level::Project, Scope::Project(repo.clone())));
                }
                let area = if self.areas.contains_key(&id.project) {
                    Some(id.project.clone())
                } else {
                    repo.as_ref().and_then(area_of)
                };
                if let Some(a) = area {
                    out.push((Level::Area, Scope::Area(a)));
                }
            }
            Scope::Milestone { of, .. } => {
                out.push((Level::Milestone, scope.clone()));
                if self.areas.contains_key(of) {
                    out.push((Level::Area, Scope::Area(of.clone())));
                } else {
                    out.push((Level::Project, Scope::Project(of.clone())));
                    if let Some(a) = area_of(of) {
                        out.push((Level::Area, Scope::Area(a)));
                    }
                }
            }
            Scope::Project(p) => {
                out.push((Level::Project, scope.clone()));
                if let Some(a) = area_of(p) {
                    out.push((Level::Area, Scope::Area(a)));
                }
            }
            Scope::Area(_) => out.push((Level::Area, scope.clone())),
            Scope::Global => {}
        }
        out.push((Level::Global, Scope::Global));
        out
    }

    /// The setting `key` over `scope`'s chain for `role` (none: the values for
    /// every role only), and which level set it. Within a level the role's own
    /// value comes before the value for every role; across levels the nearer one
    /// comes first. The build's own value is the last resort. `model` answers
    /// for the runtime that runs there ([`World::keys_read`]). A key that is not
    /// read per role is answered as for no role, and a level that does not read
    /// the key is passed over: an older log may hold a value there.
    pub fn resolve(&self, scope: &Scope, role: Option<Role>, key: &str) -> Option<Resolved> {
        let role = role.filter(|_| per_role(key));
        let keys = self.keys_read(scope, role, key);
        let chain = self.chain(scope).into_iter();
        for (level, at) in chain.filter(|(level, _)| read_at(key, *level)) {
            let get = |role: Option<Role>| {
                keys.iter()
                    .find_map(|k| self.settings.get(&(at.clone(), role, k.clone())))
            };
            let entry = role.and_then(|r| get(Some(r))).or_else(|| get(None));
            if let Some(e) = entry {
                return Some(Resolved {
                    value: e.value.clone(),
                    level,
                    scope: Some(at),
                    by: Some(e.by.clone()),
                });
            }
        }
        let value = match self.catalog.get(key) {
            Some(c) => c.default.clone().map(Value::Text),
            None => builtin(key),
        }
        .or_else(|| builtin(key))?;
        Some(Resolved {
            value,
            level: Level::BuiltIn,
            scope: None,
            by: None,
        })
    }

    /// The key that answers `key` over `scope` for `role`. A model belongs to a
    /// runtime: for `model` that is `model.<runtime>` of the runtime that runs
    /// there, so a model written for one runtime never reaches another. A plain
    /// `model` is bound when it is written ([`World::model_key`]), so only a
    /// world that knows no runtime at all, and so binds none, reads one.
    fn keys_read(&self, scope: &Scope, role: Option<Role>, key: &str) -> Vec<String> {
        if key != "model" {
            return vec![key.to_string()];
        }
        // At one issue, the runtime its agent of that role runs, which its
        // group's agent names when the task sets none (decision 125).
        if let Scope::Task(issue) = scope {
            return match self.task_runtime(issue, role) {
                Some(runtime) => vec![format!("model.{runtime}")],
                None => vec![key.to_string()],
            };
        }
        match self.resolve(scope, role, "runtime") {
            Some(runtime) => vec![format!("model.{}", runtime.value)],
            None => vec![key.to_string()],
        }
    }

    /// The runtime a plain `model` outside one issue is for: the global
    /// `runtime` for every role, else the build's default. No agent reads a
    /// global runtime now (decision 125), but an older log's plain model is
    /// bound to the one that was global where the log set it, as it replays,
    /// so a model written for one runtime never reaches another's agents.
    pub fn global_runtime(&self) -> Option<Value> {
        self.settings
            .get(&(Scope::Global, None, "runtime".to_string()))
            .map(|e| e.value.clone())
            .or_else(|| {
                self.resolve(&Scope::Global, None, "runtime")
                    .map(|r| r.value)
            })
    }

    /// The key a plain `model` is bound to now: `model.<the global runtime>`.
    /// Every other key, and a plain `model` in a world that knows no runtime,
    /// is its own. A logged change is bound this way when it is applied, so an
    /// older log's plain model is the runtime's that was global at that point.
    pub fn bound_key(&self, key: &str) -> String {
        match self.global_runtime() {
            Some(runtime) if key == "model" => format!("model.{runtime}"),
            _ => key.to_string(),
        }
    }

    /// The key a change of `key` at `scope` for `role` is recorded under, as it
    /// is written: a plain `model` is bound to the global runtime
    /// ([`World::bound_key`]), so the log says which runtime it is for and a
    /// later change of the global runtime does not move it. Refused, naming
    /// `model.<runtime>`, where the runtime in effect for that scope and role is
    /// not the global one: refiners and the docs read a plain model as the
    /// global runtime's, and binding it to that one would leave it unread.
    pub fn model_key(
        &self,
        scope: &Scope,
        role: Option<Role>,
        key: &str,
    ) -> Result<String, String> {
        // One issue's model is its agent's runtime's (decision 125): a plain
        // one is recorded for the runtime that agent runs, and one that runtime
        // does not take is refused.
        if let Scope::Task(issue) = scope
            && (key == "model" || model_runtime(key).is_some())
        {
            return self.task_model_key(issue, role, key);
        }
        let bound = self.bound_key(key);
        if bound == key {
            return Ok(bound);
        }
        let global = self.global_runtime().map(|r| r.to_string());
        let here = self
            .resolve(scope, role, "runtime")
            .map(|r| r.value.to_string());
        match (here, global) {
            (Some(here), Some(global)) if here != global => {
                let who =
                    role.map_or_else(|| "every role".to_string(), |r| format!("the {}", r.name()));
                let at = match scope {
                    Scope::Global => "globally".to_string(),
                    other => format!("at {other}"),
                };
                Err(format!(
                    "a plain model is the global runtime's ({global}), and {who} runs \
                     {here} {at}: name the runtime, as model.{here}"
                ))
            }
            _ => Ok(bound),
        }
    }

    /// The runtime an agent of `role` on `issue` runs: the issue's own, else
    /// the agent the group that does its stage names, else the build's
    /// default. For every role, the author's.
    pub fn task_runtime(&self, issue: &IssueId, role: Option<Role>) -> Option<String> {
        let role = role.unwrap_or(Role::Author);
        let i = self.issues.get(issue);
        let group = i.and_then(|i| self.stage_group(i, crate::model::Step::of(role)));
        let chosen = group.map(|g| self.chosen(&g, role, Some(issue)));
        chosen
            .and_then(|c| c.runtime)
            .or_else(|| {
                let at = Scope::Task(issue.clone());
                self.settings
                    .get(&(at.clone(), Some(role), "runtime".into()))
                    .or_else(|| self.settings.get(&(at, None, "runtime".into())))
                    .map(|e| e.value.to_string())
            })
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))
    }

    /// The key one issue's model for `role` is recorded under, checked against
    /// what that agent's runtime takes.
    fn task_model_key(
        &self,
        issue: &IssueId,
        role: Option<Role>,
        key: &str,
    ) -> Result<String, String> {
        let runs = self.task_runtime(issue, role);
        let runtime = match (model_runtime(key), &runs) {
            (Some(named), Some(runs)) if named != runs => {
                let who = role.map_or("author", Role::name);
                return Err(format!(
                    "{key} is for {named}, and the {who} of {issue} runs {runs}: name the \
                     model as model.{runs}, or a plain model"
                ));
            }
            (Some(named), _) => named.to_string(),
            (None, Some(runs)) => runs.clone(),
            (None, None) => return Ok(key.to_string()),
        };
        Ok(format!("model.{runtime}"))
    }

    /// Refuses `value` for one issue's `key` when the runtime the agent of
    /// `role` runs does not take it: a model or an effort.
    pub fn check_task_value(
        &self,
        issue: &IssueId,
        role: Option<Role>,
        key: &str,
        value: &Value,
    ) -> Result<(), String> {
        let Some(runtime) = model_runtime(key)
            .map(String::from)
            .or_else(|| self.task_runtime(issue, role))
        else {
            return Ok(());
        };
        let Some(takes) = self
            .catalog
            .get("runtime")
            .and_then(|c| c.takes.get(&runtime))
        else {
            return Ok(());
        };
        let who = role.map_or("author", Role::name);
        let why = match key {
            "effort" => takes.check_effort(&runtime, &value.to_string()),
            k if k == "model" || model_runtime(k).is_some() => {
                takes.check_model(&runtime, &value.to_string())
            }
            _ => Ok(()),
        };
        why.map_err(|e| format!("the {who} of {issue} runs {runtime}: {e}"))
    }

    /// The runtime in effect at `scope` for `role` (none: for every role), with
    /// who set it, when it is neither `bound`, the runtime a plain `model` there
    /// was bound to, nor the global runtime. A model bound to the runtime in
    /// effect reaches its agents. One bound before a change of the global
    /// runtime carries the old runtime's name, so naming the new runtime's key
    /// would point at the wrong fix.
    pub fn runtime_unlike_model(
        &self,
        scope: &Scope,
        role: Option<Role>,
        bound: &str,
    ) -> Option<Resolved> {
        let here = self.resolve(scope, role, "runtime")?;
        let runs = here.value.to_string();
        let global = self.global_runtime().map(|g| g.to_string());
        (runs != bound && global.as_deref() != Some(runs.as_str())).then_some(here)
    }

    /// The setting for an issue and role.
    pub fn setting(&self, issue: &IssueId, role: Option<Role>, key: &str) -> Option<Resolved> {
        self.resolve(&Scope::Task(issue.clone()), role, key)
    }

    /// The setting as text, when it has a value.
    pub fn setting_text(&self, issue: &IssueId, role: Option<Role>, key: &str) -> Option<String> {
        self.setting(issue, role, key).map(|r| r.value.to_string())
    }

    /// The setting as a whole number; the built-in one when a level holds a value of
    /// another kind.
    pub fn setting_number(&self, issue: &IssueId, role: Option<Role>, key: &str) -> u64 {
        self.number_at(&Scope::Task(issue.clone()), role, key)
    }

    /// The setting as a whole number, when a level or the built-in values give
    /// it one.
    pub fn setting_count(&self, issue: &IssueId, role: Option<Role>, key: &str) -> Option<u64> {
        self.count_at(&Scope::Task(issue.clone()), role, key)
    }

    /// The setting over `scope`'s chain as a whole number, when a level or the
    /// built-in values give it one.
    pub fn count_at(&self, scope: &Scope, role: Option<Role>, key: &str) -> Option<u64> {
        match self.resolve(scope, role, key).map(|r| r.value) {
            Some(Value::Number(n)) => Some(n),
            _ => None,
        }
    }

    /// The setting over `scope`'s chain as text, when it has a value.
    pub fn text_at(&self, scope: &Scope, role: Option<Role>, key: &str) -> Option<String> {
        self.resolve(scope, role, key).map(|r| r.value.to_string())
    }

    /// The setting over `scope`'s chain as a whole number; the built-in one when a
    /// level holds a value of another kind.
    pub fn number_at(&self, scope: &Scope, role: Option<Role>, key: &str) -> u64 {
        match self.resolve(scope, role, key).map(|r| r.value) {
            Some(Value::Number(n)) => n,
            _ => match builtin(key) {
                Some(Value::Number(n)) => n,
                _ => 0,
            },
        }
    }

    /// The setting as a yes or no; the built-in one when a level holds a value of
    /// another kind.
    pub fn setting_flag(&self, issue: &IssueId, role: Option<Role>, key: &str) -> bool {
        match self.setting(issue, role, key).map(|r| r.value) {
            Some(Value::Flag(b)) => b,
            _ => matches!(builtin(key), Some(Value::Flag(true))),
        }
    }

    /// A yes-or-no setting for one of the repositories an issue changes: the
    /// task's and the milestone's values come first, then that repository's.
    pub fn repo_flag(&self, issue: &IssueId, repo: &ProjectId, key: &str) -> bool {
        let own = self
            .chain(&Scope::Task(issue.clone()))
            .into_iter()
            .filter(|(level, _)| matches!(level, Level::Task | Level::Milestone))
            .find_map(|(_, at)| self.settings.get(&(at, None, key.to_string())))
            .map(|e| e.value.clone());
        let value = own.or_else(|| {
            self.resolve(&Scope::Project(repo.clone()), None, key)
                .map(|r| r.value)
        });
        match value {
            Some(Value::Flag(b)) => b,
            _ => matches!(builtin(key), Some(Value::Flag(true))),
        }
    }

    /// The setting for a project or an area as a source of issues, such as how
    /// often it is synced.
    pub fn source_number(&self, source: &ProjectId, key: &str) -> u64 {
        let scope = if self.areas.contains_key(source) {
            Scope::Area(source.clone())
        } else {
            Scope::Project(source.clone())
        };
        match self.resolve(&scope, None, key).map(|r| r.value) {
            Some(Value::Number(n)) => n,
            _ => match builtin(key) {
                Some(Value::Number(n)) => n,
                _ => 0,
            },
        }
    }

    /// Every setting in effect over `scope` for `role`, in the order of [`specs`].
    /// A runtime, model or effort is in effect only where one issue sets it:
    /// otherwise the agent its group names for the role says what runs
    /// ([`World::chosen`]), which `temet-work issue` lists, and the build's
    /// default runtime only for a group that names none.
    pub fn in_effect(&self, scope: &Scope, role: Option<Role>) -> Vec<(&'static str, Resolved)> {
        specs()
            // A setting about the whole store is in effect over the global
            // level alone: no issue or project reads it.
            .filter(|s| s.levels != ONLY_GLOBAL || matches!(scope, Scope::Global))
            .filter_map(|s| match s.key {
                "runtime" | "model" | "effort" => {
                    self.agents_value(scope, role, s.key).map(|r| (s.key, r))
                }
                key => self.resolve(scope, role, key).map(|r| (key, r)),
            })
            .collect()
    }

    /// The runtime, model or effort an agent of `role` (the author's for every
    /// role) on the issue `scope` names runs ([`World::chosen`]): a value the
    /// issue sets, else its group's agent's, else, for a runtime, the build's
    /// default. None for a scope wider than one issue, where each group's agents
    /// say what runs.
    fn agents_value(&self, scope: &Scope, role: Option<Role>, key: &str) -> Option<Resolved> {
        let Scope::Task(issue) = scope else {
            return None;
        };
        let role = role.unwrap_or(Role::Author);
        let group = self
            .issues
            .get(issue)
            .and_then(|i| self.stage_group(i, crate::model::Step::of(role)));
        // With no group, the issue's own values and the build's default.
        let none = crate::ids::GroupId::new("");
        let chosen = self.chosen(group.as_ref().unwrap_or(&none), role, Some(issue));
        let value = match key {
            "runtime" => chosen.runtime.clone(),
            "model" => chosen.model.clone(),
            _ => chosen.effort.clone(),
        };
        let at = Scope::Task(issue.clone());
        let set_here = |k: &str| {
            self.settings
                .get(&(at.clone(), Some(role), k.to_string()))
                .or_else(|| self.settings.get(&(at.clone(), None, k.to_string())))
        };
        let runs = chosen
            .runtime
            .clone()
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()));
        let task_key = match (key, &runs) {
            ("model", Some(runtime)) => format!("model.{runtime}"),
            (k, _) => k.to_string(),
        };
        if let Some(e) =
            set_here(&task_key).filter(|e| value.as_deref() == Some(&e.value.to_string()))
        {
            return Some(Resolved {
                value: e.value.clone(),
                level: Level::Task,
                scope: Some(at),
                by: Some(e.by.clone()),
            });
        }
        // A step up the escalation ladder set it, for the author.
        let escalated = self
            .issues
            .get(issue)
            .and_then(|i| i.escalations.last())
            .filter(|_| role == Role::Author);
        if let (Some(e), Some(v)) = (escalated, &value) {
            let from_step = match key {
                "runtime" => e.agent.as_ref().map(|a| &a.runtime),
                "model" => e.agent.as_ref().map(|a| &a.model),
                _ => e.effort.as_ref(),
            };
            if from_step == Some(v) {
                return Some(Resolved {
                    value: Value::Text(v.clone()),
                    level: Level::Task,
                    scope: Some(at),
                    by: Some(format!("escalation at round {} ({})", e.round, e.reason)),
                });
            }
        }
        match (value, &chosen.agent, group) {
            (Some(v), Some(agent), Some(group)) => Some(Resolved {
                value: Value::Text(v),
                level: Level::Agent,
                scope: None,
                by: Some(format!("{} of group {group}", agent.id)),
            }),
            (None, _, _) if key == "runtime" => self.resolve(scope, Some(role), key),
            _ => None,
        }
    }

    /// Whether the author's value of `key` at `scope` is an agent's, for a key an
    /// agent may set for the author only. A person's change for every role at that
    /// scope overturns it: within a level the author's value would win otherwise.
    pub(crate) fn agents_author_value(&self, scope: &Scope, key: &str) -> bool {
        matches!(scope, Scope::Task(_))
            && for_author(key)
            && self
                .settings
                .get(&(scope.clone(), Some(Role::Author), key.to_string()))
                .is_some_and(|e| is_agent(&e.by))
    }

    /// Drops an agent's value for the author when a change by a person or the
    /// file, for every role, overturns it.
    pub(crate) fn overturn_agents_value(
        &mut self,
        scope: &Scope,
        role: Option<Role>,
        key: &str,
        by: &str,
    ) {
        if role.is_none() && !is_agent(by) && self.agents_author_value(scope, key) {
            self.settings
                .remove(&(scope.clone(), Some(Role::Author), key.to_string()));
        }
    }

    /// Takes away the plain `model` an older log set at `scope` for `role`,
    /// under the `model.<runtime>` it was bound to, which may be another
    /// runtime's than the global one now, and says which key that was. A plain
    /// change by a person or the file for every role also takes away an agent's
    /// plain model for the author there, as when both were the one key `model`.
    pub(crate) fn drop_plain_model(
        &mut self,
        scope: &Scope,
        role: Option<Role>,
        by: &str,
    ) -> Option<String> {
        let author = (scope.clone(), Some(Role::Author));
        let agents = self
            .plain_models
            .get(&author)
            .filter(|key| role.is_none() && !is_agent(by) && self.agents_author_value(scope, key))
            .cloned();
        if let Some(key) = agents {
            self.plain_models.remove(&author);
            self.settings
                .remove(&(scope.clone(), Some(Role::Author), key));
        }
        let key = self.plain_models.remove(&(scope.clone(), role))?;
        self.settings.remove(&(scope.clone(), role, key.clone()));
        Some(key)
    }

    /// Records a value as `by`, as `SettingSet` does.
    pub(crate) fn put(
        &mut self,
        scope: &Scope,
        role: Option<Role>,
        key: &str,
        value: &Value,
        by: &str,
    ) {
        self.settings.insert(
            (scope.clone(), role, key.to_string()),
            Entry {
                value: value.clone(),
                by: by.to_string(),
            },
        );
    }
}

/// The role an agent works as at each stage of an issue, for showing the
/// settings that apply to it; none once the issue is past its agents.
pub fn role_at(stage: crate::model::Stage) -> Option<Role> {
    use crate::model::Stage;
    match stage {
        Stage::New | Stage::Refining => Some(Role::Refiner),
        Stage::Ready | Stage::Working | Stage::Fixing { .. } => Some(Role::Author),
        Stage::InReview { .. } => Some(Role::Reviewer),
        Stage::Arbitration { .. } => Some(Role::Arbiter),
        Stage::Merging | Stage::Done => None,
    }
}

#[cfg(test)]
mod level {
    use super::*;
    use crate::event::Event;
    use crate::ids::MilestoneId;

    pub(super) fn set(scope: Scope, role: Option<Role>, key: &str, value: &str, by: &str) -> Event {
        Event::SettingSet {
            scope,
            role,
            key: key.into(),
            value: Value::Text(value.into()),
            by: by.into(),
        }
    }

    pub(super) fn world(events: &[Event]) -> World {
        let (mut w, _) = World::replay(events);
        w.catalog.clear();
        w
    }

    /// radar#44 in milestone "Sign-in" of radar, which is in the area guild.
    pub(super) fn base() -> Vec<Event> {
        vec![
            Event::ProjectAdded {
                project: ProjectId::new("radar"),
                tracker: "t".into(),
                name: "city/radar".into(),
                code_host: None,
                repo: None,
            },
            Event::AreaDefined {
                area: ProjectId::new("guild"),
                name: "Guild".into(),
                projects: vec![ProjectId::new("radar")],
                tracker: String::new(),
                tracker_name: String::new(),
            },
            Event::IssueSynced {
                issue: IssueId::new("radar", "44"),
                title: "t".into(),
                milestone: Some(MilestoneId::new("Sign-in")),
                depends_on: vec![],
                order: 1,
                closed: false,
            },
        ]
    }

    /// The permission an agent of `role` on radar#44 runs with: a setting read
    /// per role at every level.
    fn at(w: &World, role: Option<Role>) -> Option<Resolved> {
        w.setting(&IssueId::new("radar", "44"), role, "permission")
    }

    #[test]
    fn nothing_set_falls_to_the_built_in_value_or_none() {
        let w = world(&base());
        assert_eq!(
            w.setting(&IssueId::new("radar", "44"), None, "model"),
            None,
            "the model has no built-in value"
        );
        let r = w
            .setting(&IssueId::new("radar", "44"), None, "review_rounds")
            .expect("built in");
        assert_eq!(
            (r.value.clone(), r.level),
            (Value::Number(3), Level::BuiltIn)
        );
        assert_eq!(r.source(), "built in");
    }

    #[test]
    fn machine_takes_a_name_and_refuses_an_empty_one() {
        for empty in ["", "  "] {
            let refused = parse_value("machine", empty);
            assert!(
                refused
                    .as_ref()
                    .is_err_and(|e| e.starts_with("machine takes")),
                "{refused:?}"
            );
            assert!(check_value("machine", &Value::Text(empty.into())).is_err());
        }
        assert!(check_value("machine", &Value::Number(2)).is_err());
        // Any name: a folder on it may be listed later.
        assert_eq!(
            parse_value("machine", "mac2"),
            Ok(Value::Text("mac2".into()))
        );
        assert_eq!(builtin("machine"), None);
    }

    #[test]
    fn each_level_answers_when_it_alone_sets_the_value() {
        let cases = [
            (Scope::Global, Level::Global),
            (Scope::Area(ProjectId::new("guild")), Level::Area),
            (Scope::Project(ProjectId::new("radar")), Level::Project),
            (
                Scope::Milestone {
                    of: ProjectId::new("radar"),
                    name: "Sign-in".into(),
                },
                Level::Milestone,
            ),
            (Scope::Task(IssueId::new("radar", "44")), Level::Task),
        ];
        for (scope, level) in cases {
            let mut events = base();
            events.push(set(scope, None, "permission", "plan", "person"));
            let r = at(&world(&events), None).expect("set");
            assert_eq!(r.level, level);
            assert_eq!(r.value, Value::Text("plan".into()));
            assert_eq!(r.by.as_deref(), Some("person"));
        }
    }

    #[test]
    fn the_nearer_level_wins() {
        let mut events = base();
        for (scope, v) in [
            (Scope::Global, "default"),
            (Scope::Area(ProjectId::new("guild")), "acceptEdits"),
            (Scope::Project(ProjectId::new("radar")), "plan"),
            (
                Scope::Milestone {
                    of: ProjectId::new("radar"),
                    name: "Sign-in".into(),
                },
                "dontAsk",
            ),
            (
                Scope::Task(IssueId::new("radar", "44")),
                "bypassPermissions",
            ),
        ] {
            events.push(set(scope, None, "permission", v, "person"));
            assert_eq!(
                at(&world(&events), None).expect("set").value,
                Value::Text(v.into()),
                "{v} is nearer than what came before"
            );
        }
    }

    #[test]
    fn within_a_level_the_role_comes_before_every_role() {
        let mut events = base();
        events.push(set(Scope::Global, None, "permission", "plan", "p"));
        events.push(set(
            Scope::Global,
            Some(Role::Reviewer),
            "permission",
            "dontAsk",
            "p",
        ));
        let w = world(&events);
        let text = |role| at(&w, role).map(|r| r.value.to_string());
        assert_eq!(text(Some(Role::Reviewer)).as_deref(), Some("dontAsk"));
        assert_eq!(text(Some(Role::Author)).as_deref(), Some("plan"));
        assert_eq!(text(None).as_deref(), Some("plan"));
    }

    #[test]
    fn a_project_value_for_everyone_beats_an_area_value_for_reviewers() {
        let mut events = base();
        events.push(set(
            Scope::Area(ProjectId::new("guild")),
            Some(Role::Reviewer),
            "permission",
            "dontAsk",
            "p",
        ));
        events.push(set(
            Scope::Project(ProjectId::new("radar")),
            None,
            "permission",
            "plan",
            "p",
        ));
        let w = world(&events);
        let r = at(&w, Some(Role::Reviewer)).expect("set");
        assert_eq!(
            (r.value, r.level),
            (Value::Text("plan".into()), Level::Project)
        );
        // The project names its reviewers too, and then they run with the other.
        events.push(set(
            Scope::Project(ProjectId::new("radar")),
            Some(Role::Reviewer),
            "permission",
            "dontAsk",
            "p",
        ));
        let r = at(&world(&events), Some(Role::Reviewer)).expect("set");
        assert_eq!(r.value, Value::Text("dontAsk".into()));
    }

    #[test]
    fn notify_takes_a_variable_or_a_file_and_never_repeats_an_address() {
        for ok in ["env:HOOK", "file:/home/vimes/.config/hook"] {
            assert_eq!(
                parse_value("notify", ok),
                Ok(Value::Text(ok.into())),
                "{ok}"
            );
        }
        for refused in ["https://hooks.example.com/x", "env:", "file: ", "HOOK"] {
            let why = parse_value("notify", refused).expect_err(refused);
            assert!(why.contains("env:NAME or file:PATH"), "{why}");
            if refused.len() > 6 {
                assert!(!why.contains(refused), "it repeats the value: {why}");
            }
        }
        let spec = spec("notify").expect("a setting");
        assert_eq!(spec.levels, &[Level::Project]);
        assert!(matches!(spec.agents, Agents::MayNot(_)));
    }

    #[test]
    fn sandbox_lists_take_hosts_and_folders_and_nothing_else() {
        for ok in [
            "github.com",
            "github.com, *.github.com",
            "example.com:8443,10.0.0.1",
        ] {
            assert_eq!(
                parse_value(SANDBOX_HOSTS, ok),
                Ok(Value::Text(ok.into())),
                "{ok}"
            );
        }
        for refused in [
            "https://example.com",
            "example.com/watch",
            "ankh morpork",
            "x:y",
        ] {
            let why = parse_value(SANDBOX_HOSTS, refused).expect_err(refused);
            assert!(why.contains("host names"), "{why}");
        }
        for ok in ["~/.cargo", "/home/vimes/.cache, ~/.rustup"] {
            assert_eq!(parse_value(SANDBOX_WRITE, ok), Ok(Value::Text(ok.into())));
        }
        let why = parse_value(SANDBOX_WRITE, "~/.cargo, target").expect_err("relative");
        assert!(why.contains("not target"), "{why}");
        assert_eq!(builtin(SANDBOX), Some(Value::Flag(false)));
    }

    #[test]
    fn only_a_person_sets_ci_investigate_permission_review_rounds_runner_runtime_setup_and_briefs()
    {
        let mut keys: Vec<&str> = specs()
            .filter(|s| matches!(s.agents, Agents::MayNot(_)))
            .map(|s| s.key)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "account",
                "brief",
                "ci",
                "compact_at",
                "effort_cap",
                "fresh_at",
                "investigate",
                "keep_agent_changes",
                "keep_writes",
                "merged_by",
                "notify",
                "permission",
                "review_rounds",
                "runner",
                "runtime",
                "sandbox",
                "sandbox_hosts",
                "sandbox_write",
                "setup",
                "subagent_model",
                "trial_issues",
                "variant",
                "webhook_channel",
            ]
        );
    }

    #[test]
    fn merged_by_takes_daemon_or_person_and_is_the_daemon_when_unset() {
        assert_eq!(
            parse_value("merged_by", "person"),
            Ok(Value::Text("person".into()))
        );
        assert_eq!(
            parse_value("merged_by", "daemon"),
            Ok(Value::Text("daemon".into()))
        );
        assert_eq!(builtin("merged_by"), Some(Value::Text("daemon".into())));
    }

    #[test]
    fn each_setting_says_whether_it_is_read_per_role() {
        let per = [
            "runtime",
            "model",
            "effort",
            "runner",
            "machine",
            "account",
            "variant",
            "permission",
            "remind_after",
            "reminders",
            "starts",
            "compact_at",
            "subagent_model",
            "sandbox",
            "sandbox_hosts",
            "sandbox_write",
            "brief",
        ];
        let every = [
            "review_rounds",
            "ci",
            "merge",
            "merged_by",
            "sync_every",
            "ci_every",
            "effort_cap",
            "fresh_at",
            "trial_issues",
            "investigate",
            "setup",
            "webhook_channel",
            "notify",
            "keep_agent_changes",
            "keep_writes",
        ];
        for (keys, per_role) in [(&per[..], true), (&every[..], false)] {
            for key in keys {
                assert_eq!(spec(key).map(|s| s.per_role), Ok(per_role), "{key}");
            }
        }
        assert_eq!(per.len() + every.len(), SPECS.len(), "a key is in neither");
    }

    #[test]
    fn permission_takes_one_of_the_modes() {
        let modes = [
            "default",
            "acceptEdits",
            "plan",
            "auto",
            "dontAsk",
            "bypassPermissions",
        ];
        for mode in modes {
            assert_eq!(
                parse_value("permission", mode),
                Ok(Value::Text(mode.into()))
            );
        }
        let set = crate::command::Command::Set {
            target: Target::parse("global"),
            role: None,
            key: "permission".into(),
            value: "yolo".into(),
        };
        assert_eq!(
            world(&base()).events(None, &set),
            Err(format!(
                "permission takes one of {}, not yolo",
                modes.join(", ")
            ))
        );
        assert_eq!(builtin("permission"), Some(Value::Text("auto".into())));
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_refused_with_the_reason() {
        assert!(parse_value("review_rounds", "many").is_err_and(|e| e.contains("whole number")));
        assert!(parse_value("review_rounds", "0").is_err());
        assert!(parse_value("ci", "maybe").is_err_and(|e| e.contains("true or false")));
        assert!(parse_value("merge", "fast-forward").is_err_and(|e| e.contains("squash")));
        assert_eq!(parse_value("ci", "false"), Ok(Value::Flag(false)));
        assert!(parse_value("merged_by", "someone").is_err_and(|e| e.contains("daemon, person")));
        assert!(parse_value("colour", "red").is_err_and(|e| e.contains("no setting colour")));
    }
}

#[cfg(test)]
mod milestone {
    use super::level::{base, set, world};
    use super::*;
    use crate::event::Event;
    use crate::ids::MilestoneId;

    #[test]
    fn an_issue_is_matched_to_its_milestone_by_the_trackers_field() {
        let milestone = |name: &str| Scope::Milestone {
            of: ProjectId::new("radar"),
            name: name.into(),
        };
        let mut events = base();
        events.push(set(
            milestone("Sign-in"),
            None,
            "machine",
            "morpork",
            "file",
        ));
        events.push(set(milestone("Other"), None, "machine", "klatch", "file"));
        let w = world(&events);
        let machine = |key: &str| w.setting(&IssueId::new("radar", key), None, "machine");
        assert_eq!(
            machine("44").map(|r| r.value.to_string()).as_deref(),
            Some("morpork")
        );
        // An issue with no milestone, or another one, is not touched by it.
        let mut events = events.clone();
        events.push(Event::IssueSynced {
            issue: IssueId::new("radar", "45"),
            title: "t".into(),
            milestone: None,
            depends_on: vec![],
            order: 2,
            closed: false,
        });
        events.push(Event::IssueSynced {
            issue: IssueId::new("radar", "46"),
            title: "t".into(),
            milestone: Some(MilestoneId::new("Other")),
            depends_on: vec![],
            order: 3,
            closed: false,
        });
        let w = world(&events);
        let machine = |key: &str| w.setting(&IssueId::new("radar", key), None, "machine");
        assert_eq!(machine("45"), None);
        assert_eq!(
            machine("46").map(|r| r.value.to_string()).as_deref(),
            Some("klatch")
        );
    }

    #[test]
    fn a_milestone_is_named_with_its_project_or_area() {
        let w = world(&base());
        let target = |s: &str| w.scope_of(&crate::settings::Target::parse(s));
        assert_eq!(
            target("radar:Sign-in rework"),
            Ok(Scope::Milestone {
                of: ProjectId::new("radar"),
                name: "Sign-in rework".into()
            })
        );
        assert_eq!(
            target("guild:Heist"),
            Ok(Scope::Milestone {
                of: ProjectId::new("guild"),
                name: "Heist".into()
            })
        );
        assert!(target("nowhere:Heist").is_err_and(|e| e.contains("nowhere")));
    }

    #[test]
    fn a_milestone_of_an_area_reaches_the_issues_the_area_tracks() {
        let mut events = base();
        events.push(Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Guild".into(),
            projects: vec![ProjectId::new("radar")],
            tracker: "t".into(),
            tracker_name: "GLD".into(),
        });
        events.push(Event::IssueSynced {
            issue: IssueId::new("guild", "GLD-1"),
            title: "t".into(),
            milestone: Some(MilestoneId::new("Heist")),
            depends_on: vec![],
            order: 1,
            closed: false,
        });
        events.push(set(
            Scope::Milestone {
                of: ProjectId::new("guild"),
                name: "Heist".into(),
            },
            None,
            "machine",
            "morpork",
            "file",
        ));
        let w = world(&events);
        let r = w
            .setting(&IssueId::new("guild", "GLD-1"), None, "machine")
            .expect("set");
        assert_eq!(r.level, Level::Milestone);
    }
}

#[cfg(test)]
mod area {
    use super::level::{base, set, world};
    use super::*;
    use crate::event::Event;

    #[test]
    fn an_issue_of_an_area_reads_the_project_level_of_the_repository_it_is_worked_in() {
        let mut events = base();
        events.push(Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Guild".into(),
            projects: vec![ProjectId::new("radar"), ProjectId::new("ledger")],
            tracker: "t".into(),
            tracker_name: "GLD".into(),
        });
        events.push(Event::ProjectAdded {
            project: ProjectId::new("ledger"),
            tracker: String::new(),
            name: "city/ledger".into(),
            code_host: Some("h".into()),
            repo: None,
        });
        events.push(Event::IssueSynced {
            issue: IssueId::new("guild", "GLD-1"),
            title: "t".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            closed: false,
        });
        events.push(set(
            Scope::Project(ProjectId::new("radar")),
            None,
            "machine",
            "radar's",
            "file",
        ));
        events.push(set(
            Scope::Project(ProjectId::new("ledger")),
            None,
            "machine",
            "ledger's",
            "file",
        ));
        events.push(set(
            Scope::Area(ProjectId::new("guild")),
            None,
            "machine",
            "guild's",
            "file",
        ));
        let w = world(&events);
        let machine = |w: &World| {
            w.setting(&IssueId::new("guild", "GLD-1"), None, "machine")
                .map(|r| (r.value.to_string(), r.level))
        };
        // No plan: the area's first repository.
        assert_eq!(machine(&w), Some(("radar's".into(), Level::Project)));
        // The plan names the repository the change is worked in.
        let mut w = world(&events);
        w.issues
            .get_mut(&IssueId::new("guild", "GLD-1"))
            .expect("synced")
            .plan = Some(crate::model::Plan {
            repos: vec![ProjectId::new("ledger")],
            ..Default::default()
        });
        assert_eq!(machine(&w), Some(("ledger's".into(), Level::Project)));
    }

    #[test]
    fn a_project_in_an_area_falls_through_to_the_area_then_global() {
        let mut events = base();
        events.push(set(Scope::Global, None, "machine", "global", "file"));
        let w = world(&events);
        let at = |w: &World| {
            w.setting(&IssueId::new("radar", "44"), None, "machine")
                .map(|r| r.level)
        };
        assert_eq!(at(&w), Some(Level::Global));
        events.push(set(
            Scope::Area(ProjectId::new("guild")),
            None,
            "machine",
            "guild",
            "file",
        ));
        assert_eq!(at(&world(&events)), Some(Level::Area));
    }
}

#[cfg(test)]
mod replay {
    use super::level::{base, set, world};
    use super::*;
    use crate::event::Event;

    #[test]
    fn a_later_event_overrides_an_earlier_one_at_the_same_level_role_and_key() {
        let mut events = base();
        events.push(set(Scope::Global, None, "model", "sonnet", "file"));
        events.push(set(Scope::Global, None, "model", "haiku", "person"));
        events.push(set(
            Scope::Global,
            Some(Role::Author),
            "model",
            "opus",
            "person",
        ));
        let w = world(&events);
        let g = w.settings[&(Scope::Global, None, "model".to_string())].clone();
        assert_eq!(
            (g.value, g.by.as_str()),
            (Value::Text("haiku".into()), "person")
        );
        assert_eq!(
            w.settings.len(),
            2,
            "the role's own value is a key of its own"
        );
    }

    #[test]
    fn an_older_log_with_an_agent_set_permission_ignores_it() {
        let radar = || Scope::Project(ProjectId::new("radar"));
        let task = || Scope::Task(IssueId::new("radar", "44"));
        let by_refiner = |key: &str, value: Value| Event::SettingSet {
            scope: task(),
            role: None,
            key: key.into(),
            value,
            by: "refiner-3".into(),
        };
        let text = |value: &str| Value::Text(value.into());
        let mut events = base();
        events.push(set(radar(), None, "permission", "plan", "person"));
        events.push(set(radar(), None, "runtime", "alpha", "person"));
        events.push(Event::SettingSet {
            scope: task(),
            role: None,
            key: "review_rounds".into(),
            value: Value::Number(4),
            by: "person".into(),
        });
        events.extend([
            by_refiner("permission", text("bypassPermissions")),
            by_refiner("ci", Value::Flag(false)),
            by_refiner("runtime", text("beta")),
            by_refiner("runner", text("elsewhere")),
            by_refiner("review_rounds", Value::Number(1)),
            by_refiner("model", text("opus")),
        ]);
        events.push(set(
            task(),
            Some(Role::Author),
            "permission",
            "bypassPermissions",
            "refiner-3",
        ));
        // A refiner's runtime was once recorded for the author.
        events.push(set(
            task(),
            Some(Role::Author),
            "runtime",
            "beta",
            "refiner-3",
        ));
        // Nor does an agent's unset take away what a person set.
        events.push(Event::SettingUnset {
            scope: task(),
            role: None,
            key: "review_rounds".into(),
            by: "refiner-3".into(),
        });
        // The build's default is the runtime a plain model is for, so the daemon
        // puts the build's choices in before it replays the log.
        let (w, _) = World {
            catalog: [(
                "runtime".to_string(),
                Choice {
                    key: "runtime".into(),
                    allowed: vec!["alpha".into(), "beta".into()],
                    default: Some("alpha".into()),
                    takes: Default::default(),
                    accounts: Vec::new(),
                    resumes: Vec::new(),
                },
            )]
            .into(),
            ..World::default()
        }
        .replay_onto(&events);
        let at = |key| {
            w.setting(&IssueId::new("radar", "44"), Some(Role::Author), key)
                .map(|r| (r.value.to_string(), r.source()))
        };
        let is = |value: &str, source: &str| Some((value.to_string(), source.to_string()));
        assert_eq!(at("permission"), is("plan", "project, set by person"));
        assert_eq!(at("ci"), is("true", "built in"));
        // The runtime is read for one issue only now (decision 125): the
        // project's, which a person set before groups named agents, stays
        // unread, and the build's own default is used.
        assert_eq!(at("runtime"), is("alpha", "built in"));
        assert!(
            w.settings
                .contains_key(&(radar(), None, "runtime".to_string()))
        );
        assert_eq!(at("runner"), None);
        assert_eq!(at("review_rounds"), is("4", "task, set by person"));
        assert_eq!(at("model"), is("opus", "task, set by refiner-3"));
        // `temet-work settings` and `status` read these, so neither lists the rest.
        let agents: Vec<&str> = w
            .settings
            .iter()
            .filter(|(_, e)| e.by == "refiner-3")
            .map(|((_, _, key), _)| key.as_str())
            .collect();
        assert_eq!(agents, ["model.alpha"]);
    }

    #[test]
    fn an_older_log_with_a_refiners_model_for_every_role_reads_it_as_the_authors() {
        let task = || Scope::Task(IssueId::new("radar", "44"));
        let project = || Scope::Project(ProjectId::new("radar"));
        let mut events = base();
        events.push(set(
            project(),
            Some(Role::Reviewer),
            "model",
            "opus",
            "person",
        ));
        events.push(set(task(), None, "model", "sonnet", "refiner-14"));
        for role in [
            Role::Reviewer,
            Role::Arbiter,
            Role::Refiner,
            Role::Investigator,
        ] {
            events.push(set(task(), Some(role), "model", "haiku", "refiner-14"));
        }
        let read = |w: &World, role| {
            w.setting(&IssueId::new("radar", "44"), Some(role), "model")
                .map(|r| (r.value.to_string(), r.source()))
        };
        let is = |value: &str, source: &str| Some((value.to_string(), source.to_string()));
        let w = world(&events);
        assert_eq!(
            read(&w, Role::Author),
            is("sonnet", "task, set by refiner-14")
        );
        // A model is read for one issue only now (decision 125): the project's
        // for reviewers, which a person set before groups named agents, is not.
        assert_eq!(read(&w, Role::Reviewer), None);
        for role in [Role::Arbiter, Role::Refiner, Role::Investigator] {
            assert_eq!(read(&w, role), None, "{role:?}");
        }
        assert_eq!(
            w.settings.keys().filter(|(at, ..)| *at == task()).count(),
            1,
            "one value, for the author"
        );
        // An agent's unset for every role takes the author's value away.
        let mut unset = events.clone();
        unset.push(Event::SettingUnset {
            scope: task(),
            role: None,
            key: "model".into(),
            by: "refiner-14".into(),
        });
        assert_eq!(read(&world(&unset), Role::Author), None);
        // A person's later value for every role overturns it for every role.
        events.push(set(task(), None, "model", "fable", "person"));
        let w = world(&events);
        for role in [Role::Author, Role::Reviewer, Role::Arbiter] {
            assert_eq!(
                read(&w, role),
                is("fable", "task, set by person"),
                "{role:?}"
            );
        }
    }

    /// `events` replayed onto a build with the runtimes alpha, its default, and
    /// beta, as the daemon replays its log.
    fn on_two_runtimes(events: &[Event]) -> World {
        World {
            catalog: [(
                "runtime".to_string(),
                Choice {
                    key: "runtime".into(),
                    allowed: vec!["alpha".into(), "beta".into()],
                    default: Some("alpha".into()),
                    takes: Default::default(),
                    accounts: Vec::new(),
                    resumes: Vec::new(),
                },
            )]
            .into(),
            ..World::default()
        }
        .replay_onto(events)
        .0
    }

    /// Every model value kept, as its scope, role, key and value.
    fn models(w: &World) -> Vec<(Scope, Option<Role>, &str, String)> {
        w.settings
            .iter()
            .filter(|((_, _, key), _)| key.starts_with("model"))
            .map(|((scope, role, key), e)| {
                (scope.clone(), *role, key.as_str(), e.value.to_string())
            })
            .collect()
    }

    fn unset(scope: Scope, role: Option<Role>, key: &str, by: &str) -> Event {
        Event::SettingUnset {
            scope,
            role,
            key: key.into(),
            by: by.into(),
        }
    }

    #[test]
    fn an_older_logs_plain_model_replays_as_the_model_of_the_runtime_global_at_that_point() {
        let radar = || Scope::Project(ProjectId::new("radar"));
        let task = || Scope::Task(IssueId::new("radar", "44"));
        let mut events = base();
        // No global runtime yet, so the build's default: alpha.
        events.push(Event::GroupCreated {
            group: crate::ids::GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("radar")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: Some("sonnet".into()),
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        let guild = || Scope::Area(ProjectId::new("guild"));
        events.push(set(guild(), None, "model", "haiku", "person"));
        events.push(unset(guild(), None, "model", "person"));
        // Before #93 this was the only way to give reviewers on beta a model.
        events.push(set(
            Scope::Global,
            Some(Role::Reviewer),
            "runtime",
            "beta",
            "person",
        ));
        events.push(set(
            Scope::Global,
            Some(Role::Reviewer),
            "model",
            "gpt-x",
            "person",
        ));
        events.push(set(task(), None, "model", "opus", "refiner-3"));
        events.push(set(Scope::Global, None, "runtime", "beta", "person"));
        // From here a plain model is beta's.
        events.push(set(
            radar(),
            Some(Role::Arbiter),
            "model",
            "gpt-y",
            "person",
        ));
        // The person takes gpt-x away: it was bound to alpha when it was set.
        events.push(unset(
            Scope::Global,
            Some(Role::Reviewer),
            "model",
            "person",
        ));
        let w = on_two_runtimes(&events);
        let read = |role| {
            w.setting(&IssueId::new("radar", "44"), Some(role), "model")
                .map(|r| r.value.to_string())
        };
        // No agent reads the global runtime now (decision 125), so with no
        // group's agent the author runs the build's default, alpha, whose model
        // opus was; only a task's model is read, so neither sonnet nor gpt-y is.
        assert_eq!(read(Role::Author).as_deref(), Some("opus"));
        assert_eq!(read(Role::Reviewer), None, "gpt-x was taken away");
        assert_eq!(read(Role::Arbiter), None, "gpt-y is the project's");
        assert_eq!(
            models(&w),
            [
                (radar(), None, "model.alpha", "sonnet".into()),
                (radar(), Some(Role::Arbiter), "model.beta", "gpt-y".into()),
                (task(), Some(Role::Author), "model.alpha", "opus".into()),
            ]
        );
        let status = crate::text::text(&w, &Default::default());
        assert!(
            !status.contains("  global, reviewer: model.alpha = gpt-x, set by person\n"),
            "{status}"
        );
    }

    #[test]
    fn an_older_logs_plain_unset_removes_the_model_its_set_was_bound_to() {
        let radar = || Scope::Project(ProjectId::new("radar"));
        let mut events = base();
        events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
        events.push(set(
            Scope::Global,
            Some(Role::Reviewer),
            "model",
            "gpt-x",
            "person",
        ));
        events.push(set(Scope::Global, None, "runtime", "beta", "person"));
        events.push(unset(
            Scope::Global,
            Some(Role::Reviewer),
            "model",
            "person",
        ));
        let w = on_two_runtimes(&events);
        assert_eq!(models(&w), []);
        let status = crate::text::text(&w, &Default::default());
        assert!(
            !status.contains("global, reviewer: model.alpha = gpt-x"),
            "{status}"
        );
        // Reviewers put back on alpha do not get it again.
        events.push(set(
            Scope::Global,
            Some(Role::Reviewer),
            "runtime",
            "alpha",
            "person",
        ));
        let w = on_two_runtimes(&events);
        assert_eq!(
            w.setting(&IssueId::new("radar", "44"), Some(Role::Reviewer), "model"),
            None
        );
        // Where the log set no plain model, the unset is the global runtime's now.
        events.push(set(
            radar(),
            Some(Role::Reviewer),
            "model.beta",
            "gpt-z",
            "person",
        ));
        events.push(unset(radar(), Some(Role::Reviewer), "model", "person"));
        assert_eq!(models(&on_two_runtimes(&events)), []);
    }

    #[test]
    fn an_older_logs_plain_set_after_a_runtime_change_replaces_the_earlier_model() {
        let mut events = base();
        events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
        events.push(set(
            Scope::Global,
            Some(Role::Reviewer),
            "model",
            "gpt-x",
            "person",
        ));
        events.push(set(Scope::Global, None, "runtime", "beta", "person"));
        events.push(set(
            Scope::Global,
            Some(Role::Reviewer),
            "model",
            "gpt-y",
            "person",
        ));
        assert_eq!(
            models(&on_two_runtimes(&events)),
            [(
                Scope::Global,
                Some(Role::Reviewer),
                "model.beta",
                "gpt-y".into()
            )]
        );
    }

    #[test]
    fn an_older_logs_plain_unset_removes_a_groups_old_model() {
        let radar = || Scope::Project(ProjectId::new("radar"));
        let guild = || Scope::Area(ProjectId::new("guild"));
        let mut events = base();
        // No global runtime yet, so the build's default: alpha.
        events.push(Event::GroupCreated {
            group: crate::ids::GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("radar")],
            areas: vec![ProjectId::new("guild")],
            milestones: Vec::new(),
            refining_at_once: 1,
            model: Some("sonnet".into()),
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        events.push(set(Scope::Global, None, "runtime", "beta", "person"));
        events.push(unset(radar(), None, "model", "person"));
        assert_eq!(
            models(&on_two_runtimes(&events)),
            [(guild(), None, "model.alpha", "sonnet".into())]
        );
        events.push(unset(guild(), None, "model", "person"));
        assert_eq!(models(&on_two_runtimes(&events)), []);
    }

    #[test]
    fn an_older_logs_plain_unset_leaves_another_runtimes_model() {
        let reviewers = || Some(Role::Reviewer);
        let radar = || Scope::Project(ProjectId::new("radar"));
        let mut events = base();
        events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
        events.push(set(radar(), reviewers(), "model", "gpt-x", "person"));
        events.push(set(radar(), reviewers(), "model.beta", "gpt-y", "person"));
        events.push(set(Scope::Global, None, "runtime", "beta", "person"));
        events.push(unset(radar(), reviewers(), "model", "person"));
        assert_eq!(
            models(&on_two_runtimes(&events)),
            [(radar(), reviewers(), "model.beta", "gpt-y".into())]
        );
        // A model.alpha written by name over the plain one there is that model.
        let mut events = base();
        events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
        events.push(set(radar(), reviewers(), "model", "gpt-x", "person"));
        events.push(set(radar(), reviewers(), "model.alpha", "gpt-w", "person"));
        events.push(set(Scope::Global, None, "runtime", "beta", "person"));
        events.push(unset(radar(), reviewers(), "model", "person"));
        assert_eq!(models(&on_two_runtimes(&events)), []);
    }

    #[test]
    fn an_older_logs_plain_unset_by_a_person_takes_the_refiners_earlier_model_away() {
        let task = || Scope::Task(IssueId::new("radar", "44"));
        let mut events = base();
        events.push(set(Scope::Global, None, "runtime", "alpha", "person"));
        events.push(set(task(), None, "model", "opus", "refiner-3"));
        assert_eq!(
            models(&on_two_runtimes(&events)),
            [(task(), Some(Role::Author), "model.alpha", "opus".into())],
            "the refiner's model is the author's"
        );
        events.push(set(Scope::Global, None, "runtime", "beta", "person"));
        let mut unset_it = events.clone();
        unset_it.push(unset(task(), None, "model", "person"));
        assert_eq!(models(&on_two_runtimes(&unset_it)), []);
        // A person's plain model for every role takes it away too.
        events.push(set(task(), None, "model", "gpt-y", "person"));
        assert_eq!(
            models(&on_two_runtimes(&events)),
            [(task(), None, "model.beta", "gpt-y".into())]
        );
    }

    #[test]
    fn an_unset_removes_the_value_and_replaying_the_log_gives_the_same_settings() {
        let mut events = base();
        events.push(set(Scope::Global, None, "model", "sonnet", "file"));
        events.push(set(
            Scope::Task(IssueId::new("radar", "44")),
            None,
            "model",
            "opus",
            "refiner-3",
        ));
        events.push(Event::SettingUnset {
            scope: Scope::Global,
            role: None,
            key: "model".into(),
            by: "person".into(),
        });
        let once = world(&events);
        assert_eq!(once.settings.len(), 1);
        // Through the log's own format, event by event.
        let lines: Vec<String> = events
            .iter()
            .map(|e| serde_json::to_string(e).expect("serialises"))
            .collect();
        let again: Vec<Event> = lines
            .iter()
            .map(|l| serde_json::from_str(l).expect("reads back"))
            .collect();
        assert_eq!(world(&again).settings, once.settings);
        let r = once
            .setting(&IssueId::new("radar", "44"), Some(Role::Author), "model")
            .expect("task value");
        assert_eq!(r.source(), "task, set by refiner-3");
    }
}

#[cfg(test)]
mod unknown_adapter {
    use super::level::{base, world};
    use super::*;
    use crate::command::Command;
    use crate::ids::{AgentId, MachineId};
    use crate::model::{Check, Plan};

    fn with_catalog() -> World {
        let mut w = world(&base());
        w.catalog.insert(
            "runtime".into(),
            Choice {
                key: "runtime".into(),
                allowed: vec!["alpha".into(), "beta".into()],
                default: Some("alpha".into()),
                takes: Default::default(),
                accounts: Vec::new(),
                resumes: Vec::new(),
            },
        );
        w
    }

    #[test]
    fn a_command_naming_an_adapter_the_build_lacks_is_refused_with_the_ones_it_has() {
        let w = with_catalog();
        // A runtime is set for one issue only (decision 125).
        let set = |value: &str| Command::Set {
            target: Target::parse("radar#44"),
            role: None,
            key: "runtime".into(),
            value: value.into(),
        };
        let why = w.check(None, &set("nonesuch")).expect_err("refused");
        assert!(
            why.contains("nonesuch") && why.contains("alpha, beta"),
            "{why}"
        );
        assert!(w.check(None, &set("beta")).is_ok());
    }

    #[test]
    fn a_model_for_a_runtime_the_build_lacks_is_refused_with_the_ones_it_has() {
        use crate::event::Event;
        let mut w = with_catalog();
        // A model is set for one issue only (decision 125).
        let set = |key: &str| Command::Set {
            target: Target::parse("radar#44"),
            role: None,
            key: key.into(),
            value: "x".into(),
        };
        let unset = |key: &str| Command::Unset {
            target: Target::parse("radar#44"),
            role: None,
            key: key.into(),
        };
        let lacking = |why: String| {
            assert!(
                why.contains("model.nonesuch") && why.contains("alpha, beta"),
                "{why}"
            );
        };
        lacking(w.check(None, &set("model.nonesuch")).expect_err("refused"));
        lacking(
            w.check(None, &unset("model.nonesuch"))
                .expect_err("refused"),
        );
        // A value left from a build that had the runtime can still be taken away.
        w.put(
            &Scope::Task(IssueId::new("radar", "44")),
            None,
            "model.nonesuch",
            &Value::Text("x".into()),
            "person",
        );
        assert!(w.check(None, &unset("model.nonesuch")).is_ok());
        assert!(w.check(None, &set("model.nonesuch")).is_err());
        // With no group's agent the author runs the build's default, alpha.
        for event in w.events(None, &set("model.alpha")).expect("accepted") {
            w.apply(&event);
        }
        assert!(w.check(None, &unset("model.alpha")).is_ok());
        for empty in ["model.", "models.beta", "merge.beta"] {
            let why = w.check(None, &set(empty)).expect_err("no such setting");
            assert!(why.starts_with(&format!("no setting {empty}")), "{why}");
        }
        // A refiner's plan is held to the same runtimes. The group's author is
        // on beta, so a model for beta is the author's.
        w.apply(&Event::GroupCreated {
            group: crate::ids::GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("radar")],
            areas: Vec::new(),
            milestones: vec![crate::ids::MilestoneId::new("Sign-in")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: [(
                Role::Author,
                crate::model::AgentSpec {
                    id: "clerk".into(),
                    runtime: "beta".into(),
                    model: "gpt-x".into(),
                    effort: None,
                    escalate_to: None,
                },
            )]
            .into(),
        });
        let refiner = AgentId::new("refiner-1");
        w.apply(&Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: refiner.clone(),
            group: crate::ids::GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(IssueId::new("radar", "44")),
            folder: None,
            machine: MachineId::new("local"),
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        });
        let plan = |key: &str| Command::Plan {
            issue: IssueId::new("radar", "44"),
            plan: Plan {
                checks: vec![Check {
                    done_when: "it works".into(),
                    proven_by: "a test".into(),
                    state: None,
                }],
                repos: Vec::new(),
                settings: [(key.to_string(), Value::Text("x".into()))].into(),
                bug_test: None,
            },
        };
        lacking(
            w.check(Some(&refiner), &plan("model.nonesuch"))
                .expect_err("refused"),
        );
        let events = w
            .events(Some(&refiner), &plan("model.beta"))
            .expect("accepted");
        assert!(
            matches!(
                &events[0],
                Event::SettingSet { key, role: Some(Role::Author), .. } if key == "model.beta"
            ),
            "{events:?}"
        );
    }

    #[test]
    fn a_build_without_a_default_and_no_global_value_cannot_start() {
        let mut w = with_catalog();
        assert!(w.unready().is_empty());
        w.catalog.get_mut("runtime").expect("there").default = None;
        // Only a group whose roles name no agent needs the build's default.
        assert!(w.unready().is_empty(), "no group starts an agent");
        w.apply(&crate::Event::GroupCreated {
            group: crate::ids::GroupId::new("watch"),
            name: "watch".into(),
            projects: Vec::new(),
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: Some(vec![crate::model::Step::Refine]),
            agents: Default::default(),
        });
        let why = w.unready().join("; ");
        assert!(
            why.contains("name one in each group's agents") && why.contains("alpha, beta"),
            "{why}"
        );
        w.put(
            &Scope::Global,
            None,
            "runtime",
            &Value::Text("beta".into()),
            "file",
        );
        assert!(w.unready().is_empty());
    }

    #[test]
    fn the_builds_default_is_what_nothing_set_resolves_to() {
        let w = with_catalog();
        let r = w
            .setting(&IssueId::new("radar", "44"), Some(Role::Author), "runtime")
            .expect("default");
        assert_eq!(
            (r.value.to_string().as_str(), r.level),
            ("alpha", Level::BuiltIn)
        );
    }
}

/// What a person names to set or read a setting at.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Target {
    /// Everything.
    Global,
    /// A project or an area, by id.
    Id(String),
    /// A milestone: `project:Milestone name`, or `area:Milestone name`.
    Milestone {
        /// The project or area.
        of: String,
        /// The milestone's name.
        name: String,
    },
    /// An issue: `project#key`.
    Issue(IssueId),
}

impl Target {
    /// Reads `global`, an id, `id:Milestone name` or `project#key`.
    pub fn parse(s: &str) -> Self {
        if s == "global" {
            return Self::Global;
        }
        if let Some((of, name)) = s.split_once(':') {
            return Self::Milestone {
                of: of.to_string(),
                name: name.to_string(),
            };
        }
        match IssueId::parse(s) {
            Some(issue) => Self::Issue(issue),
            None => Self::Id(s.to_string()),
        }
    }
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Global => f.write_str("global"),
            Self::Id(id) => f.write_str(id),
            Self::Milestone { of, name } => write!(f, "{of}:{name}"),
            Self::Issue(issue) => write!(f, "{issue}"),
        }
    }
}

impl World {
    /// The scope a target names, or why it names none.
    pub fn scope_of(&self, target: &Target) -> Result<Scope, String> {
        let place = |id: &str| {
            let id = ProjectId::new(id);
            if self.projects.contains_key(&id) {
                Ok(Scope::Project(id))
            } else if self.areas.contains_key(&id) {
                Ok(Scope::Area(id))
            } else {
                Err(format!("there is no project or area {id}"))
            }
        };
        match target {
            Target::Global => Ok(Scope::Global),
            Target::Id(id) => place(id),
            Target::Milestone { of, name } => {
                if name.trim().is_empty() {
                    return Err(format!("{of}: needs a milestone name after the colon"));
                }
                match place(of)? {
                    Scope::Project(of) | Scope::Area(of) => Ok(Scope::Milestone {
                        of,
                        name: name.clone(),
                    }),
                    _ => unreachable!("place returns a project or an area"),
                }
            }
            Target::Issue(issue) => {
                if self.issues.contains_key(issue) {
                    Ok(Scope::Task(issue.clone()))
                } else {
                    Err(format!("there is no issue {issue}"))
                }
            }
        }
    }
}
