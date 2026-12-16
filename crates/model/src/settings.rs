//! Settings at every level, from global down to one task, built from
//! `SettingSet` and `SettingUnset` events, and the resolver that answers what a
//! setting is for an issue and role, and which level set it.

use crate::command::PERSON;
use crate::ids::{IssueId, ProjectId};
use crate::model::Role;

pub mod read;
pub use read::{SettingRow, Source};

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
    /// The experiment whose variant reaches the issue ([`crate::experiment`]):
    /// under the task, so a person's or a plan's value for the issue wins.
    Experiment,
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
            Self::Experiment => "experiment",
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
        if self.level == Level::Experiment {
            return self.by.clone().unwrap_or_else(|| "experiment".into());
        }
        match self.by.as_deref() {
            Some(by) if by != FILE => format!("{}, set by {by}", self.level.name()),
            _ => self.level.name().to_string(),
        }
    }
}

/// The project settings a schedule inherits without an issue role.
pub struct ScheduleDefaults {
    pub runner: String,
    pub runtime: String,
    pub permission: String,
    pub remind_after: u64,
    pub reminders: u64,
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
    /// runtime: the ones whose harness gives the program that resumes it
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
    pub fn listed(&self) -> String {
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
    /// A decimal at least 0 with at most three places, such as `1.0`, kept as
    /// written and read in thousandths ([`ratio_milli`]).
    Ratio,
}

/// A [`Kind::Ratio`] value in thousandths: `1.0` is 1000, `0.25` is 250. None
/// for text that is not a decimal at least 0 with at most three places.
pub fn ratio_milli(text: &str) -> Option<u64> {
    let (whole, frac) = text.trim().split_once('.').unwrap_or((text.trim(), ""));
    if whole.is_empty() || frac.len() > 3 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let whole: u64 = whole.parse().ok()?;
    let frac: u64 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<3}").parse().ok()?
    };
    whole.checked_mul(1000)?.checked_add(frac)
}

/// The step measures the analyst's main score may be (`eval_main_score`):
/// those the step scores give each step a value of ([`crate::trend::step_value`]).
pub const MAIN_SCORES: &[&str] = &[
    "rounds_after",
    "accepted_first",
    "ci_failures",
    "corrections",
    "corpus_tokens",
];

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
pub const ONLY_PROJECT: &[Level] = &[Level::Project];

/// The level of a setting about the whole store, which one daemon applies to
/// every project at once.
pub const ONLY_GLOBAL: &[Level] = &[Level::Global];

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

/// The most bytes a person may add to an issue role's brief.
pub const BRIEF_TEXT_BYTES: usize = 4096;

/// Every setting, in the order they are listed.
pub const SPECS: [Spec; 45] = [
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
                runtime's; the first of the agent's runtime and machine is taken, and the \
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
        key: "unpushed_wait",
        kind: Kind::Count(0),
        about: "minutes to give an author to commit and push before an automatic stop",
        agents: Agents::May,
        per_role: false,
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
        key: "worktree_cap",
        kind: Kind::Count(1),
        about: "issues holding this project's worktrees across all machines",
        agents: Agents::MayNot("it limits the worktrees in use across machines"),
        per_role: false,
        levels: ONLY_PROJECT,
    },
    Spec {
        key: crate::warm::WARM,
        kind: Kind::Flag,
        about: "whether each session stage keeps a warm session that has read the project, which \
                the stage's agents start as forks of, for a runtime that can fork a session",
        agents: Agents::MayNot("it starts sessions that work on no issue, and they cost money"),
        per_role: false,
        levels: ONLY_PROJECT,
    },
    Spec {
        key: crate::warm::WARM_LIFE,
        kind: Kind::Count(1),
        about: "minutes a warm session is used after it started",
        agents: Agents::MayNot("it decides how often a warm session is made again"),
        per_role: false,
        levels: ONLY_PROJECT,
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
        key: "sandbox",
        kind: Kind::Flag,
        about: "whether the runtime sandboxes the agent's shell commands",
        agents: Agents::MayNot("it decides where later agents can write and connect"),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "sandbox_hosts",
        kind: Kind::Text,
        about: "extra hosts sandboxed commands may reach, separated by spaces or commas",
        agents: Agents::MayNot("it decides which hosts later agents can reach"),
        per_role: true,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "context_budget",
        kind: Kind::Count(1),
        about: "estimated tokens available for a stage prompt, including the change and earlier steps",
        agents: Agents::MayNot("it sets how much context later sessions receive"),
        per_role: false,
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
        key: "review_requests",
        kind: Kind::Count(0),
        about: "model requests a reviewer may make in one round before a single request for its verdict",
        agents: Agents::MayNot(
            "it decides how many model requests a reviewer gets before the loop asks for its verdict",
        ),
        per_role: true,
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
        key: crate::replay::REPLAY_BUDGET,
        kind: Kind::Count(0),
        about: "cents a replay of the project's eval cases may spend on agents: the smaller of \
                it and the replay's --budget; at 0 a replay starts no agent",
        agents: Agents::MayNot("it decides what agents a replay starts may spend"),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "analyse_every",
        kind: Kind::Count(1),
        about: "how many days after an analysis starts the analyst of a group that does analyse \
                starts again on the worst score group (temet-work#391); a fall below a score \
                group's interval starts one sooner",
        agents: Agents::MayNot("it decides how often an analyst spends money proposing changes"),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "analyst_budget",
        kind: Kind::Count(0),
        about: "the most one analysis may cost, in cents, summed over its analyst agents; 0, \
                the default, starts no analyst",
        agents: Agents::MayNot("it decides what the analyst may spend"),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "eval_main_score",
        kind: Kind::OneOf(MAIN_SCORES),
        about: "the step measure the analyst's trend reads and its offerings are judged by",
        agents: Agents::MayNot("it decides what an offered change must improve"),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: "eval_cost_ratio",
        kind: Kind::Ratio,
        about: "the most an offered change may cost in a replay, as a multiple of the \
                control's cost (1.0 is no more than the control)",
        agents: Agents::MayNot("it decides how much dearer a change may be and still go on"),
        per_role: false,
        levels: EVERY_LEVEL,
    },
    Spec {
        key: crate::cases::CASE_TEST,
        kind: Kind::Text,
        about: "the command that runs an eval case's tests in the project's case worktree, \
                given TEMET_WORK_CASE_TESTS, the test paths one per line; with none, every \
                case is refused for implement",
        agents: Agents::MayNot("it is a command the daemon runs on the machine"),
        per_role: false,
        levels: ONLY_PROJECT,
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
        about: "a person's added instructions for one issue's role, or project instructions from [briefs]",
        agents: Agents::MayNot("it is text written into every later brief of that role"),
        per_role: true,
        levels: &[Level::Task, Level::Project],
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
        key: "summary_model",
        kind: Kind::Text,
        about: "model for issue summaries, optionally qualified as runtime:model",
        agents: Agents::MayNot("it chooses which runtime receives issue text"),
        per_role: false,
        levels: ONLY_GLOBAL,
    },
    Spec {
        key: "summaries_per_hour",
        kind: Kind::Count(0),
        about: "maximum summary attempts in a rolling hour, zero disables them",
        agents: Agents::MayNot("it limits spending on issue summaries"),
        per_role: false,
        levels: ONLY_GLOBAL,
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
    Spec {
        key: IMAGE_BRANCH,
        kind: Kind::Text,
        about: "the repository branch image writes upload to; temet-images when left out",
        agents: Agents::MayNot("it decides which repository branch image writes target"),
        per_role: false,
        levels: ONLY_PROJECT,
    },
];

/// The setting that says how many days the store keeps an agent's state
/// changes once its issue is done.
pub const KEEP_AGENT_CHANGES: &str = "keep_agent_changes";

/// The setting that says how many days the store keeps a finished write.
pub const KEEP_WRITES: &str = "keep_writes";

/// The setting that names the repository branch image writes target.
pub const IMAGE_BRANCH: &str = "image_branch";

/// The default repository branch for image writes when none is set.
pub const DEFAULT_IMAGE_BRANCH: &str = "temet-images";

/// The setting that caps how far an issue's author's effort is stepped up
/// ([`crate::World::chosen`]).
pub const EFFORT_CAP: &str = "effort_cap";

/// The setting that names where a project's notices go ([`crate::notice`]).
pub const NOTIFY: &str = "notify";

/// The setting that says at how many tokens of context an agent's runtime
/// compacts it.
pub const COMPACT_AT: &str = "compact_at";

/// The fewest and the most tokens [`COMPACT_AT`] takes: the range the default
/// runtime takes for its own compaction size.
const COMPACT_LEAST: u64 = 100_000;
const COMPACT_MOST: u64 = 1_000_000;

/// Refuses a branch name that is not valid ref syntax.
pub fn check_branch(name: &str) -> Result<(), String> {
    let invalid = || {
        Err(format!(
            "{IMAGE_BRANCH} takes a valid branch name, not {name:?}"
        ))
    };
    if name.is_empty()
        || name == "@"
        || name == "HEAD"
        || name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.contains("//")
        || name.contains("..")
        || name.contains("@{")
        || name.bytes().any(|b| {
            b <= 0x20 || b == 0x7f || matches!(b, b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
        })
    {
        return invalid();
    }
    for segment in name.split('/') {
        if segment.is_empty()
            || segment.starts_with('.')
            || segment.ends_with('.')
            || segment.ends_with(".lock")
        {
            return invalid();
        }
    }
    Ok(())
}

/// Refuses a `notify` value that is not `env:NAME` or `file:PATH`. The message
/// never repeats the value.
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
/// the commands temet-work once ran after a merge, from when it deployed, and
/// the review rounds before the arbiter ruled.
pub const RETIRED: [&str; 4] = ["deploy", "verify", "run_in", "review_rounds"];

/// Whether `key` is one of the [`RETIRED`] settings.
pub fn retired(key: &str) -> bool {
    RETIRED.contains(&key)
}

/// The runtime a `model.<runtime>` key names the model of.
pub fn model_runtime(key: &str) -> Option<&str> {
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
pub fn per_role(key: &str) -> bool {
    spec(key).is_ok_and(|s| s.per_role)
}

/// Refuses a role for `key` when it is not read per role. `named` is what the
/// caller gave the role with.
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

/// Refuses `key` at a level that never reads it.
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

/// A value an experiment's variant gives over `scope`, as the chain answers it.
pub fn experiment_resolved(scope: &Scope, value: String, id: crate::ids::ExperimentId) -> Resolved {
    Resolved {
        value: Value::Text(value),
        level: Level::Experiment,
        scope: Some(scope.clone()),
        by: Some(format!("experiment {}", id.0)),
    }
}

/// Whether a value of `key` at `level` is read. A key that is no setting is not
/// held to any level.
pub fn read_at(key: &str, level: Level) -> bool {
    spec(key).map_or(true, |s| s.levels.contains(&level))
}

/// The value in the code for `key`, used when no level sets one. The runtime and
/// the runner have none here: the build's own default is in its [`Choice`].
pub fn builtin(key: &str) -> Option<Value> {
    Some(match key {
        "permission" => Value::Text("auto".into()),
        "sandbox" => Value::Flag(false),
        "ci" => Value::Flag(true),
        "merge" => Value::Text("squash".into()),
        "merged_by" => Value::Text("daemon".into()),
        "remind_after" => Value::Number(10),
        "reminders" => Value::Number(2),
        "unpushed_wait" => Value::Number(30),
        crate::warm::WARM => Value::Flag(false),
        crate::warm::WARM_LIFE => Value::Number(crate::warm::LIFE_MINUTES),
        "starts" => Value::Number(3),
        "sync_every" => Value::Number(60),
        "ci_every" => Value::Number(30),
        "effort_cap" => Value::Text("high".into()),
        "context_budget" => Value::Number(28_000),
        "fresh_at" => Value::Number(200_000),
        "trial_issues" => Value::Number(5),
        crate::replay::REPLAY_BUDGET => Value::Number(0),
        "summaries_per_hour" => Value::Number(20),
        KEEP_AGENT_CHANGES => Value::Number(30),
        KEEP_WRITES => Value::Number(30),
        IMAGE_BRANCH => Value::Text(DEFAULT_IMAGE_BRANCH.into()),
        _ => return None,
    })
}

/// Checks that `value` is the kind `key` takes.
pub fn check_value(key: &str, value: &Value) -> Result<(), String> {
    let spec = spec(key)?;
    if key == "brief"
        && let Value::Text(text) = value
        && text.len() > BRIEF_TEXT_BYTES
    {
        return Err(format!(
            "brief takes at most {BRIEF_TEXT_BYTES} bytes; this has {}",
            text.len()
        ));
    }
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
        (Kind::Text, Value::Text(t)) if key == IMAGE_BRANCH => check_branch(t),
        (Kind::Text, Value::Text(t)) if !t.trim().is_empty() => Ok(()),
        (Kind::Text, _) => wrong("a word or a command"),
        (Kind::Ratio, Value::Text(t)) if ratio_milli(t).is_some() => Ok(()),
        (Kind::Ratio, _) => wrong("a decimal at least 0 with at most three places, such as 1.0"),
    }
}

/// Whether `by`, as a change records it, is an agent.
pub fn is_agent(by: &str) -> bool {
    by != FILE && by != PERSON
}

/// Whether an agent may set `key` for the author only.
pub fn for_author(key: &str) -> bool {
    spec(key).is_ok_and(|s| s.agents == Agents::ForAuthor)
}

/// The role a change of `key` by `by` is recorded for, when it names `role`: an
/// agent's change of a key it may set for the author only is the author's.
pub fn recorded_role(role: Option<Role>, key: &str, by: &str) -> Option<Role> {
    if is_agent(by) && for_author(key) {
        Some(Role::Author)
    } else {
        role
    }
}

/// The role the loop keeps a logged change under, or `None` when it leaves the
/// change out: a role's value of a setting not read per role, or an agent's
/// change it may not make.
pub fn kept_role(scope: &Scope, role: Option<Role>, key: &str, by: &str) -> Option<Option<Role>> {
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
        Kind::OneOf(_) | Kind::Text | Kind::Ratio => Value::Text(raw.into()),
    };
    check_value(key, &value)?;
    Ok(value)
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

    #[test]
    fn notify_ci_and_merged_by_take_their_values_and_only_a_person_sets_what_an_agent_may_not() {
        {
            for key in ["summary_model", "summaries_per_hour"] {
                assert_eq!(spec(key).unwrap().levels, ONLY_GLOBAL, "{key}");
                assert!(check_role(key, "author").is_err(), "{key}");
            }
            assert_eq!(builtin("summaries_per_hour"), Some(Value::Number(20)));
            assert_eq!(parse_value("summaries_per_hour", "0"), Ok(Value::Number(0)));
            assert!(parse_value("summaries_per_hour", "-1").is_err());
            assert!(parse_value("summary_model", "").is_err());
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
            assert!(parse_value("worktree_cap", "0").is_err());
            assert_eq!(parse_value("worktree_cap", "2"), Ok(Value::Number(2)));
            assert_eq!(spec("worktree_cap").unwrap().levels, &[Level::Project]);
            assert_eq!(builtin("worktree_cap"), None);
            assert_eq!(builtin("warm"), Some(Value::Flag(false)));
            assert_eq!(builtin("warm_life"), Some(Value::Number(60)));
            assert!(parse_value("warm", "yes").is_err() && parse_value("warm_life", "0").is_err());
            let spec = spec("notify").expect("a setting");
            assert_eq!(spec.levels, &[Level::Project]);
            assert!(matches!(spec.agents, Agents::MayNot(_)));
        }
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
                    "analyse_every",
                    "analyst_budget",
                    "brief",
                    "case_test",
                    "ci",
                    "compact_at",
                    "context_budget",
                    "effort_cap",
                    "eval_cost_ratio",
                    "eval_main_score",
                    "fresh_at",
                    "image_branch",
                    "investigate",
                    "keep_agent_changes",
                    "keep_writes",
                    "merged_by",
                    "notify",
                    "permission",
                    "replay_budget",
                    "review_requests",
                    "runner",
                    "runtime",
                    "sandbox",
                    "sandbox_hosts",
                    "setup",
                    "subagent_model",
                    "summaries_per_hour",
                    "summary_model",
                    "trial_issues",
                    "variant",
                    "warm",
                    "warm_life",
                    "webhook_channel",
                    "worktree_cap",
                ]
            );
        }
        {
            assert_eq!(
                parse_value("merged_by", "person"),
                Ok(Value::Text("person".into()))
            );
            assert_eq!(
                parse_value("merged_by", "daemon"),
                Ok(Value::Text("daemon".into()))
            );
            assert_eq!(builtin("merged_by"), Some(Value::Text("daemon".into())));
            for ok in ["temet-images", "assets/images", "team/v1.0_img-2"] {
                assert_eq!(
                    parse_value("image_branch", ok),
                    Ok(Value::Text(ok.into())),
                    "{ok}"
                );
            }
            for refused in [
                "",
                " ",
                "/images",
                "images/",
                "a//b",
                "a..b",
                "a/.hidden",
                "a/b.lock",
                "a b",
                "a:b",
                "@{1}",
                "@",
                "HEAD",
                "-dash",
                "a~1",
                "a^1",
                "a?b",
                "a*b",
                "a[b",
                "a\\b",
            ] {
                assert!(parse_value("image_branch", refused).is_err(), "{refused}");
            }
            let spec = spec("image_branch").expect("a setting");
            assert_eq!(spec.levels, &[Level::Project]);
            assert!(matches!(spec.agents, Agents::MayNot(_)));
            assert_eq!(
                builtin("image_branch"),
                Some(Value::Text("temet-images".into()))
            );
        }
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
