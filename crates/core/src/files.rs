//! The two configuration files, a project's `.temet-work/config.toml` and a
//! machine's `~/.config/temet-work/config.toml`, and [`KEYS`], the one table of
//! every key they hold with the comment that says what it does.

use std::collections::BTreeMap;

use crate::model::{Role, Step};
use crate::settings::Value;

/// One of the two files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum File {
    /// `.temet-work/config.toml` in the project's repository.
    Project,
    /// `~/.config/temet-work/config.toml` on the machine.
    Machine,
}

impl File {
    /// Where it is.
    pub fn path(self) -> &'static str {
        match self {
            Self::Project => ".temet-work/config.toml",
            Self::Machine => "~/.config/temet-work/config.toml",
        }
    }

    /// The file in words, with where it is.
    pub fn named(self) -> &'static str {
        match self {
            Self::Project => {
                "the project file, .temet-work/config.toml in the project's repository"
            }
            Self::Machine => "the machine file, ~/.config/temet-work/config.toml",
        }
    }
}

/// One key of one file.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    /// The file it is in.
    pub file: File,
    /// The table it is in, as the file writes its header without brackets
    /// (`checks`, `project.checkout`); empty for the top of the file.
    pub table: &'static str,
    /// Its name.
    pub name: &'static str,
    /// What it does, in one line: the comment beside it in every file
    /// temet-work writes and every example, and the help on its question.
    pub comment: &'static str,
    /// The setting it gives a value to (`docs/settings.md`), when it is one.
    pub setting: Option<&'static str>,
}

const fn key(file: File, table: &'static str, name: &'static str, comment: &'static str) -> Key {
    Key {
        file,
        table,
        name,
        comment,
        setting: None,
    }
}

const fn setting(
    file: File,
    table: &'static str,
    name: &'static str,
    setting: &'static str,
    comment: &'static str,
) -> Key {
    Key {
        file,
        table,
        name,
        comment,
        setting: Some(setting),
    }
}

use File::{Machine, Project};

/// The comment of a role's brief file in `[briefs]`.
const BRIEF: &str = "a file in the repository whose text is added to this role's brief";

/// Every key of both files, in the order a file lists them.
pub const KEYS: &[Key] = &[
    key(
        Machine,
        "schedules",
        "enabled",
        "whether schedules in this file can run",
    ),
    key(
        Machine,
        "schedules",
        "zone",
        "the default time zone in this file, UTC when left out",
    ),
    key(
        Machine,
        "schedule",
        "project",
        "the id of the project for this personal schedule",
    ),
    key(
        Machine,
        "schedule",
        "name",
        "a name unique among this project's schedules",
    ),
    key(
        Machine,
        "schedule",
        "enabled",
        "whether this schedule can run",
    ),
    key(
        Machine,
        "schedule",
        "every",
        "how often to run, such as day or 30m",
    ),
    key(
        Machine,
        "schedule",
        "at",
        "a local time or a window that ends before the closing minute",
    ),
    key(
        Machine,
        "schedule",
        "cron",
        "five fields for minute, hour, day, month and weekday",
    ),
    key(
        Machine,
        "schedule",
        "after",
        "the schedule in this file whose completion starts this one",
    ),
    key(
        Machine,
        "schedule",
        "zone",
        "a time zone name such as Africa/Johannesburg",
    ),
    key(
        Machine,
        "schedule",
        "jitter",
        "the most time to add to a scheduled start",
    ),
    key(
        Machine,
        "schedule",
        "debounce",
        "how long to wait after the latest arrival",
    ),
    key(
        Machine,
        "schedule",
        "at_most",
        "a maximum number of starts per hour or day",
    ),
    key(
        Machine,
        "schedule",
        "overlap",
        "what to do while a run is active, one of queue, skip or allow",
    ),
    key(
        Machine,
        "schedule",
        "priority",
        "which waiting run goes first, from 1 to 9 with 9 highest",
    ),
    key(
        Machine,
        "schedule",
        "retries",
        "how many times to retry a failed run, from 0 to 10",
    ),
    key(
        Machine,
        "schedule",
        "on",
        "the change that starts this schedule",
    ),
    key(
        Machine,
        "schedule",
        "filters",
        "patterns for the change fields",
    ),
    key(Machine, "schedule", "run", "a command for this run"),
    key(Machine, "schedule", "skill", "a skill for a session"),
    key(Machine, "schedule", "brief", "instructions for a session"),
    key(Machine, "schedule", "issue", "a template for an issue"),
    key(
        Machine,
        "schedule",
        "workflow",
        "run or wait for a milestone",
    ),
    key(
        Machine,
        "schedule",
        "milestone",
        "the milestone number or pattern",
    ),
    key(Machine, "schedule", "labels", "labels for the work"),
    key(Machine, "schedule", "machines", "machines for the work"),
    key(Machine, "schedule", "machine", "the machine for the work"),
    key(Machine, "schedule", "checkout", "the checkout for the work"),
    key(
        Machine,
        "schedule",
        "report_on",
        "the issue or pull request that gets the report",
    ),
    key(
        Machine,
        "schedule",
        "report_to",
        "another name for report_on",
    ),
    key(
        Machine,
        "schedule",
        "keep",
        "how many ended runs keep their logs and reports",
    ),
    key(Machine, "schedule", "timeout", "how long the work may take"),
    key(Machine, "schedule", "program", "the program for a session"),
    key(Machine, "schedule", "agent", "the agent for a session"),
    key(Machine, "schedule", "model", "the model for a session"),
    key(Machine, "schedule", "effort", "the effort for a session"),
    key(
        Project,
        "project",
        "tracker",
        "the tracker that holds its issues, by its id in this build; the code host's own tracker when left out",
    ),
    key(
        Project,
        "project",
        "tracker_project",
        "the tracker's name for the project, such as a project key; the repository's name when left out",
    ),
    setting(
        Project,
        "checks",
        "ci",
        "ci",
        "true: the project's own CI decides whether a pull request may merge; false: it has none, and the reviewer runs the plan's checks",
    ),
    setting(
        Project,
        "checkout",
        "setup",
        "setup",
        "run in each checkout before an author starts there, such as uv sync; nothing when left out",
    ),
    setting(
        Project,
        "merge",
        "how",
        "merge",
        "how a pull request merges: squash, merge or rebase",
    ),
    setting(
        Project,
        "merge",
        "by",
        "merged_by",
        "who merges an approved pull request: daemon, or person, who merges it on the code host",
    ),
    setting(
        Project,
        "investigate",
        "focus",
        "investigate",
        "lines added to the investigator's brief, such as parts of the code another team owns",
    ),
    setting(
        Project,
        "mirror",
        "image_branch",
        "image_branch",
        "the repository branch image writes upload to; temet-images when left out",
    ),
    setting(Project, "briefs", "refiner", "brief", BRIEF),
    setting(Project, "briefs", "author", "brief", BRIEF),
    setting(Project, "briefs", "reviewer", "brief", BRIEF),
    setting(Project, "briefs", "arbiter", "brief", BRIEF),
    setting(Project, "briefs", "investigator", "brief", BRIEF),
    key(
        Project,
        "milestone",
        "name",
        "a milestone, as the tracker names it; the tables under it give its issues their own checks and merge",
    ),
    key(
        Machine,
        "",
        "daemon_host",
        "this machine as other machines reach it over SSH; needed when a checkout is on another machine",
    ),
    key(
        Machine,
        "",
        "listen",
        "an address and port the daemon also listens on for clients holding its token; only on a private network such as a tailnet: the traffic is not encrypted",
    ),
    key(
        Machine,
        "store",
        "database",
        "where the database's address is: env:NAME or file:PATH, the variable or the file only you may read that holds postgres://...; the daemon does not start without it",
    ),
    key(
        Machine,
        "",
        "web",
        "the address and port the read-only status page is served on, read at start; no page and no open port when left out",
    ),
    setting(
        Machine,
        "settings",
        "runner",
        "runner",
        "where an agent's terminal runs, by the runner's id in this build",
    ),
    setting(
        Machine,
        "settings",
        "permission",
        "permission",
        "what an agent's runtime lets it do without asking: auto, or another mode docs/settings.md lists for each runtime",
    ),
    setting(
        Machine,
        "settings",
        "machine",
        "machine",
        "the machine an agent runs on: any with a checkout for an author, and this one for the others, when left out",
    ),
    setting(
        Machine,
        "settings",
        "account",
        "account",
        "the [[account]]s an agent may start under, first to last",
    ),
    setting(
        Machine,
        "settings",
        "variant",
        "variant",
        "the [[variant]] an agent runs: pieces of its instructions added, replaced or withheld for that agent alone",
    ),
    setting(
        Machine,
        "settings",
        "remind_after",
        "remind_after",
        "minutes an agent its issue waits on may sit idle before it is reminded",
    ),
    setting(
        Machine,
        "settings",
        "reminders",
        "reminders",
        "reminders before an idle agent is stopped",
    ),
    setting(
        Machine,
        "settings",
        "unpushed_wait",
        "unpushed_wait",
        "minutes to give an author to commit and push before an automatic stop",
    ),
    setting(
        Machine,
        "settings",
        "starts",
        "starts",
        "agents of one role that may end on one issue before the loop gives up on it",
    ),
    setting(
        Machine,
        "settings",
        "worktree_cap",
        "worktree_cap",
        "issues holding worktrees of this project across all machines",
    ),
    setting(
        Machine,
        "settings",
        "warm",
        "warm",
        "whether each session stage keeps a warm session its agents start as forks of",
    ),
    setting(
        Machine,
        "settings",
        "warm_life",
        "warm_life",
        "minutes a warm session is used after it started",
    ),
    setting(
        Machine,
        "settings",
        "sync_every",
        "sync_every",
        "seconds between reads of a project's issues",
    ),
    setting(
        Machine,
        "settings",
        "ci_every",
        "ci_every",
        "seconds between reads of a pull request's CI",
    ),
    setting(
        Machine,
        "settings",
        "effort_cap",
        "effort_cap",
        "the highest effort an issue's author is stepped up to when the issue keeps going back to be fixed: high when left out",
    ),
    setting(
        Machine,
        "settings",
        "compact_at",
        "compact_at",
        "tokens of context at which an agent's runtime compacts it, from 100000 to 1000000, for a runtime that can be told; the runtime's own when left out",
    ),
    setting(
        Machine,
        "settings",
        "subagent_model",
        "subagent_model",
        "the model every subagent of an agent runs, for a runtime that can be told; the agent's own model when left out",
    ),
    setting(
        Machine,
        "settings",
        "sandbox",
        "sandbox",
        "whether the runtime sandboxes shell commands, off by default",
    ),
    setting(
        Machine,
        "settings",
        "sandbox_hosts",
        "sandbox_hosts",
        "extra hosts sandboxed commands may reach, separated by spaces or commas",
    ),
    setting(
        Machine,
        "settings",
        "context_budget",
        "context_budget",
        "estimated tokens available for a stage prompt, 28000 when left out",
    ),
    setting(
        Machine,
        "settings",
        "fresh_at",
        "fresh_at",
        "tokens of context at or over which an author is replaced by a fresh one when a review round blocks: 200000 when left out",
    ),
    setting(
        Machine,
        "settings",
        "review_requests",
        "review_requests",
        "model requests a reviewer may make in a round before it is asked once for a verdict",
    ),
    setting(
        Machine,
        "settings",
        "trial_issues",
        "trial_issues",
        "how many issues a rule on trial is tried on before it is kept or reverted: 5 when left out",
    ),
    setting(
        Machine,
        "settings",
        "replay_budget",
        "replay_budget",
        "cents a replay of the project's eval cases may spend on agents: 0 when left out, and at 0 a replay starts no agent",
    ),
    setting(
        Machine,
        "settings",
        "analyse_every",
        "analyse_every",
        "days between a group's weekly analyses, counted from the last start: 7 when left out",
    ),
    setting(
        Machine,
        "settings",
        "analyst_budget",
        "analyst_budget",
        "cents one analysis may cost, over all its analyst agents: 0, which starts no analyst, when left out",
    ),
    setting(
        Machine,
        "settings",
        "eval_main_score",
        "eval_main_score",
        "the step measure the analyst's trend reads and offerings are judged by: rounds_after when left out",
    ),
    setting(
        Machine,
        "settings",
        "eval_cost_ratio",
        "eval_cost_ratio",
        "the most an offered change may cost in a replay, as a multiple of the control's: 1.0 when left out",
    ),
    setting(
        Machine,
        "settings",
        "summary_model",
        "summary_model",
        "model or runtime:model for issue summaries, defaulting to the runtime's small model",
    ),
    setting(
        Machine,
        "settings",
        "summaries_per_hour",
        "summaries_per_hour",
        "maximum summary attempts per rolling hour across all projects, 20 by default and 0 to disable",
    ),
    setting(
        Machine,
        "settings",
        "keep_agent_changes",
        "keep_agent_changes",
        "days the store keeps an agent's state changes after its issue is done: 30 when left out",
    ),
    setting(
        Machine,
        "settings",
        "keep_writes",
        "keep_writes",
        "days the store keeps a finished write an outside client asked for: 30 when left out",
    ),
    key(
        Machine,
        "project",
        "id",
        "a short name, used in issue ids such as rota#12",
    ),
    key(
        Machine,
        "project",
        "repo",
        "the code host and its name for the repository, as host:owner/name",
    ),
    key(
        Machine,
        "project",
        "path",
        "the person's own checkout of the repository on this machine",
    ),
    key(
        Machine,
        "project",
        "folders_in",
        "a folder the daemon clones the repository into, as folders_in/ID, when it is not there yet; instead of path",
    ),
    key(
        Machine,
        "project",
        "authors",
        "how many authors work at once, each in a git worktree temet-work makes of path; \"main\" for one author in path itself",
    ),
    setting(
        Machine,
        "project",
        "webhook_channel",
        "webhook_channel",
        "the address the repository's webhook deliveries stream from; its issues and pull requests are read on a timer when left out",
    ),
    setting(
        Machine,
        "project",
        "notify",
        "notify",
        "where the project's notices go: env:NAME or file:PATH, the variable or file that holds the webhook's address; none are sent when left out",
    ),
    setting(
        Machine,
        "project",
        "case_test",
        "case_test",
        "the command that runs an eval case's tests, a program there at every commit such as an absolute path; every case is refused for implement when left out",
    ),
    key(
        Machine,
        "project",
        "settings",
        "this machine's settings for the project, as [settings] holds them",
    ),
    key(
        Machine,
        "project.checkout",
        "machine",
        "another machine the runner knows that has a checkout of the repository",
    ),
    key(
        Machine,
        "project.checkout",
        "path",
        "the checkout on that machine",
    ),
    key(
        Machine,
        "project.checkout",
        "folders_in",
        "a folder on that machine the daemon clones the repository into, as folders_in/ID, when it is not there yet; instead of path",
    ),
    key(
        Machine,
        "project.checkout",
        "authors",
        "how many authors work there at once, each in a worktree of that checkout; \"main\" for one in the checkout itself",
    ),
    key(
        Machine,
        "area",
        "id",
        "a short name, shared with the projects', for projects that work together",
    ),
    key(
        Machine,
        "area",
        "name",
        "its name as shown; the id when left out",
    ),
    key(Machine, "area", "projects", "the projects in it"),
    key(
        Machine,
        "area",
        "tracker",
        "the tracker of the area's own issues, when one tracker project serves all its projects",
    ),
    key(
        Machine,
        "area",
        "tracker_project",
        "the tracker's name for that project",
    ),
    key(
        Machine,
        "area",
        "settings",
        "this machine's settings for the area, as [settings] holds them",
    ),
    key(
        Machine,
        "milestone",
        "of",
        "the project or area whose tracker names the milestone",
    ),
    key(
        Machine,
        "milestone",
        "name",
        "the milestone, as its tracker names it",
    ),
    key(
        Machine,
        "milestone",
        "settings",
        "this machine's settings for that milestone's issues, as [settings] holds them",
    ),
    key(
        Machine,
        "account",
        "id",
        "a short name the account setting uses",
    ),
    key(
        Machine,
        "account",
        "runtime",
        "the runtime it is a sign-in of",
    ),
    key(
        Machine,
        "account",
        "machine",
        "local when left out, or the machine of a [[project.checkout]]",
    ),
    key(
        Machine,
        "account",
        "folder",
        "the runtime's config folder for this account, a whole path",
    ),
    key(
        Machine,
        "variant",
        "id",
        "a short name the variant setting uses",
    ),
    key(
        Machine,
        "variant.piece",
        "in",
        "where the piece applies: config (the config folder of the session), work (the work folder) or brief (a passage of the stage brief)",
    ),
    key(
        Machine,
        "variant.piece",
        "path",
        "a path relative to that folder, or, for the brief, a passage: choices, notes, review, heard, project:ID, rules or end",
    ),
    key(Machine, "variant.piece", "do", "add, replace or withhold"),
    key(
        Machine,
        "variant.piece",
        "text",
        "the text an add or replace puts in, inline; give this or from",
    ),
    key(
        Machine,
        "variant.piece",
        "from",
        "a whole path to a file on this machine whose text an add or replace puts in, read each time this file is read; give this or text",
    ),
    key(Machine, "agent", "id", "a short name the groups' roles use"),
    key(
        Machine,
        "agent",
        "runtime",
        "the runtime that runs it, by its id in this build; temet-work parts lists them",
    ),
    key(
        Machine,
        "agent",
        "model",
        "the model, as the runtime names it; a runtime that reaches other providers takes provider/model",
    ),
    key(
        Machine,
        "agent",
        "effort",
        "how hard it thinks, as the runtime names it; left out for a runtime that takes none (docs/settings.md lists each runtime's)",
    ),
    key(
        Machine,
        "agent",
        "escalate_to",
        "the [[agent]] an issue's author steps up to once this one, at its highest effort, sent the issue back again; the ladder ends here when left out",
    ),
    key(
        Machine,
        "machine",
        "id",
        "a machine: local for this one, or the machine of a [[project.checkout]]",
    ),
    key(
        Machine,
        "machine",
        "disk_free_min",
        "gigabytes that must stay free on the disk of its work folders; below it no new agent starts there; no limit when left out",
    ),
    key(Machine, "machine", "slots", "old spelling of sessions"),
    key(
        Machine,
        "machine",
        "sessions",
        "agent sessions at once across all projects",
    ),
    key(Machine, "machine", "commands", "project commands at once"),
    key(
        Machine,
        "machine",
        "accept",
        "projects accepted here, all when omitted",
    ),
    key(
        Machine,
        "machine.checkout",
        "project",
        "the project checked out here",
    ),
    key(Machine, "machine.checkout", "path", "the existing checkout"),
    key(
        Machine,
        "machine.checkout",
        "folders_in",
        "where to clone the project",
    ),
    key(
        Machine,
        "machine.checkout",
        "authors",
        "worktrees to provide, or main",
    ),
    key(
        Machine,
        "extension",
        "family",
        "runtime, runner or tracker: the setting whose value its id becomes, or the tracker a project or area names",
    ),
    key(
        Machine,
        "extension",
        "id",
        "a short name, a value of the runtime or runner setting or a tracker's id; not the id of one of this build's own runtimes, runners or trackers",
    ),
    key(
        Machine,
        "extension",
        "command",
        "the program and its arguments, started when the daemon starts and spoken to in JSON-RPC lines on its standard input and output",
    ),
    key(
        Machine,
        "extension",
        "secret",
        "for a tracker: env:NAME or file:PATH, the variable or the file only you may read that holds its token; sent with each call, never in its environment",
    ),
    key(
        Machine,
        "extension",
        "manifest",
        "its temet-ext.toml, which says what it is, what it runs and what it asks for; in place of command and secret",
    ),
    key(
        Machine,
        "extension",
        "acts",
        "its calls a read-only run may not make, beside those its manifest lists",
    ),
    key(
        Machine,
        "extension.grants",
        "net",
        "the hosts it says it reaches; with none, Linux 6.7 refuses it TCP; which host is not enforced",
    ),
    key(
        Machine,
        "extension.grants",
        "commands",
        "the programs it may start, each with its arguments; held to the programs under Landlock, and the arguments are not enforced",
    ),
    key(
        Machine,
        "extension.grants",
        "read",
        "what it may read, held to under Landlock",
    ),
    key(
        Machine,
        "extension.grants",
        "write",
        "what it may read and change, held to under Landlock",
    ),
    key(
        Machine,
        "extension.grants",
        "env",
        "the daemon's variables it gets, beside a fixed PATH and LANG",
    ),
    key(
        Machine,
        "extension.grants",
        "secrets",
        "where each secret it is sent is, env:NAME or file:PATH, by the name its manifest gives it; sent with each call, never in its environment",
    ),
    key(Machine, "group", "id", "a short name"),
    key(
        Machine,
        "group",
        "name",
        "its name as shown; the id when left out",
    ),
    key(
        Machine,
        "group",
        "projects",
        "the projects it takes issues from",
    ),
    key(
        Machine,
        "group",
        "areas",
        "the areas it takes issues from: each area's own and its projects'",
    ),
    key(
        Machine,
        "group",
        "milestones",
        "the milestones it works through, first to last; every issue when left out",
    ),
    key(
        Machine,
        "group",
        "does",
        "the stages it runs, from refine, author, review, arbitrate, investigate and analyse; it starts no other agent",
    ),
    key(
        Machine,
        "group",
        "refining_at_once",
        "how many issues it refines at once",
    ),
    key(
        Machine,
        "group",
        "queue_low",
        "below how many open issues it starts an investigator; 0 for never",
    ),
    key(
        Machine,
        "group",
        "investigate_every",
        "minutes from one investigation's end before the next may start",
    ),
    key(
        Machine,
        "group",
        "agent",
        "the [[agent]] each role it runs is started as",
    ),
    key(
        Machine,
        "group",
        "agents",
        "an [[agent]] for one role, which wins over agent: refiner, author, reviewer, arbiter, investigator, analyst",
    ),
];

/// The key `name` of `table` in `file`.
pub fn find(file: File, table: &str, name: &str) -> Option<&'static Key> {
    KEYS.iter()
        .find(|k| k.file == file && k.table == table && k.name == name)
}

/// The comment of the key `name` of `table` in `file`; empty for a key the
/// table does not hold.
pub fn comment(file: File, table: &str, name: &str) -> &'static str {
    find(file, table, name).map_or("", |k| k.comment)
}

/// The key that gives `setting` its value, and so its file: none for a setting
/// no file holds (`runtime`, `model` and `effort`, which come from the machine
/// file's agents and from task-level values).
pub fn home(setting: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.setting == Some(setting))
}

/// Where `setting` is written, in words: `[checks] ci in the project file, ...`.
pub fn written(setting: &str) -> Option<String> {
    let k = home(setting)?;
    let at = if k.table.is_empty() {
        k.name.to_string()
    } else {
        format!("[{}] {}", k.table, k.name)
    };
    Some(format!("{at}, in {}", k.file.named()))
}

/// Why a key that names `setting` is refused in `file`, where it does not
/// belong; none when it belongs there or names no setting at all.
pub fn misplaced(setting: &str, file: File) -> Option<String> {
    let reason = match setting {
        "runtime" | "model" | "effort" => {
            return Some(format!(
                "{setting} is no setting of a file: an [[agent]] in {} names a runtime, a model \
                 and an effort, and a group's roles name an agent; a person or a plan sets one \
                 for one issue",
                File::Machine.named()
            ));
        }
        "deploy" | "verify" | "run_in" => {
            return Some(format!(
                "{setting} is gone: temet-work runs no command after a merge, and the project's \
                 own CI deploys"
            ));
        }
        "review_rounds" => {
            return Some(
                "review_rounds is gone: a review ends with the arbiter's ruling".to_string(),
            );
        }
        "tracker" | "tracker_project" => find(Project, "project", setting)?,
        _ => home(setting)?,
    };
    (reason.file != file).then(|| {
        format!(
            "{setting} belongs in {}, as {}",
            reason.file.named(),
            if reason.table.is_empty() {
                reason.name.to_string()
            } else {
                format!("[{}] {}", reason.table, reason.name)
            }
        )
    })
}

/// A setting a file gives, at the project or one of its milestones.
pub type Given = (Option<Role>, String, Value);

/// What a project file says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectFile {
    /// The tracker service that holds its issues; the code host's own when none.
    pub tracker: Option<String>,
    /// The tracker's name for the project; the repository's when none.
    pub tracker_project: Option<String>,
    /// The settings it gives the project, with the role each is for.
    pub settings: Vec<Given>,
    /// The settings it gives each milestone it names, by the milestone's name.
    pub milestones: BTreeMap<String, Vec<Given>>,
    /// The file whose text is added to each role's brief, by role.
    pub briefs: BTreeMap<Role, String>,
    /// A line for each key it gives that is no longer read.
    pub ignored: Vec<String>,
}

/// The sections of the project file a `[[milestone]]` holds too.
const MILESTONE_TABLES: &[&str] = &["checks", "merge"];

/// The table that held the review rounds before the arbiter ruled, which a
/// file may still give.
const RETIRED_REVIEW: &str = "review";

/// A line for each key of a `[review]` table at `at`, saying it is ignored;
/// a key it never held is refused.
fn ignored_review(value: &toml::Value, at: &str) -> Result<Vec<String>, String> {
    let t = as_table(value, &format!("[{at}]"))?;
    t.keys()
        .map(|k| match k.as_str() {
            "rounds" => Ok(format!(
                "[{at}] rounds is ignored: a review ends with the arbiter's ruling"
            )),
            other => Err(unknown(Project, RETIRED_REVIEW, other)),
        })
        .collect()
}

/// Reads a project file's text.
pub fn parse_project(text: &str) -> Result<ProjectFile, String> {
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| e.to_string().trim().replace('\n', " "))?;
    let mut out = ProjectFile::default();
    for (name, value) in &table {
        match name.as_str() {
            "project" => {
                let t = as_table(value, "[project]")?;
                for (k, v) in t {
                    match k.as_str() {
                        "tracker" => out.tracker = Some(word(v, "[project] tracker")?),
                        "tracker_project" => {
                            out.tracker_project = Some(word(v, "[project] tracker_project")?);
                        }
                        other => return Err(unknown(Project, "project", other)),
                    }
                }
            }
            "briefs" => {
                let t = as_table(value, "[briefs]")?;
                for (k, v) in t {
                    let role = Role::parse(k).map_err(|_| unknown(Project, "briefs", k))?;
                    let path = word(v, &format!("[briefs] {k}"))?;
                    out.briefs
                        .insert(role, path.trim_start_matches("./").to_string());
                }
            }
            "milestone" => {
                let toml::Value::Array(items) = value else {
                    return Err("milestone is a list of [[milestone]] tables".into());
                };
                for item in items {
                    let t = as_table(item, "[[milestone]]")?;
                    let name = t
                        .get("name")
                        .ok_or("a [[milestone]] has no name")
                        .and_then(|v| {
                            word(v, "[[milestone]] name")
                                .map_err(|_| "a [[milestone]]'s name is a word")
                        })?;
                    let mut given = Vec::new();
                    for (k, v) in t {
                        if k == "name" {
                            continue;
                        }
                        if k == RETIRED_REVIEW {
                            out.ignored
                                .extend(ignored_review(v, &format!("milestone.{k}"))?);
                            continue;
                        }
                        if !MILESTONE_TABLES.contains(&k.as_str()) {
                            return Err(format!(
                                "[[milestone]] {name}: {}",
                                if find(Project, k, "").is_some() || is_section(k) {
                                    format!(
                                        "[milestone.{k}] is not read for a milestone; a milestone \
                                         takes {}",
                                        MILESTONE_TABLES
                                            .iter()
                                            .map(|t| format!("[milestone.{t}]"))
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    )
                                } else {
                                    unknown(Project, "milestone", k)
                                }
                            ));
                        }
                        section(k, v, &mut given)
                            .map_err(|e| format!("[[milestone]] {name}: {e}"))?;
                    }
                    if out.milestones.insert(name.clone(), given).is_some() {
                        return Err(format!("milestone {name} is listed twice"));
                    }
                }
            }
            RETIRED_REVIEW => out.ignored.extend(ignored_review(value, RETIRED_REVIEW)?),
            other if is_section(other) => section(other, value, &mut out.settings)?,
            other => return Err(unknown(Project, "", other)),
        }
    }
    Ok(out)
}

/// Whether `name` is a table of the project file that holds settings.
fn is_section(name: &str) -> bool {
    KEYS.iter()
        .any(|k| k.file == Project && k.table == name && k.setting.is_some() && name != "briefs")
}

/// Reads the settings of the section `name` into `out`.
fn section(name: &str, value: &toml::Value, out: &mut Vec<Given>) -> Result<(), String> {
    let t = as_table(value, &format!("[{name}]"))?;
    for (k, v) in t {
        let Some(key) = find(Project, name, k) else {
            return Err(unknown(Project, name, k));
        };
        let Some(setting) = key.setting else {
            return Err(unknown(Project, name, k));
        };
        let value = match v {
            toml::Value::Boolean(b) => Value::Flag(*b),
            toml::Value::Integer(n) => {
                Value::Number(u64::try_from(*n).map_err(|_| format!("[{name}] {k} cannot be {n}"))?)
            }
            toml::Value::String(s) => Value::Text(s.clone()),
            other => return Err(format!("[{name}] {k} takes a single value, not {other}")),
        };
        crate::settings::check_value(setting, &value).map_err(|e| format!("[{name}] {k}: {e}"))?;
        out.push((None, setting.to_string(), value));
    }
    Ok(())
}

fn as_table<'a>(value: &'a toml::Value, what: &str) -> Result<&'a toml::Table, String> {
    value
        .as_table()
        .ok_or_else(|| format!("{what} is a table of keys"))
}

fn word(value: &toml::Value, what: &str) -> Result<String, String> {
    match value {
        toml::Value::String(s) if !s.trim().is_empty() => Ok(s.clone()),
        _ => Err(format!("{what} takes a word in quotes")),
    }
}

/// Why `name`, found in `table` of `file`, is refused: the file it belongs in
/// when it is a key of the other file or names a setting that lives there,
/// else the keys `table` takes.
pub fn unknown(file: File, table: &str, name: &str) -> String {
    let at = if table.is_empty() {
        name.to_string()
    } else {
        format!("[{table}] {name}")
    };
    if let Some(why) = crate::settings::spec(name)
        .ok()
        .and_then(|s| misplaced(s.key, file))
        .or_else(|| misplaced(name, file))
    {
        return format!("{at}: {why}");
    }
    let other = match file {
        Project => Machine,
        Machine => Project,
    };
    if let Some(k) = KEYS
        .iter()
        .find(|k| k.file == other && (k.name == name || k.table == name))
    {
        let there = if k.table.is_empty() || k.table == name {
            format!("[{name}]")
        } else {
            format!("[{}] {}", k.table, k.name)
        };
        return format!("{at}: this belongs in {}, as {there}", other.named());
    }
    let takes: Vec<&str> = KEYS
        .iter()
        .filter(|k| k.file == file && k.table == table)
        .map(|k| k.name)
        .collect();
    if takes.is_empty() {
        let tables: Vec<String> = KEYS
            .iter()
            .filter(|k| k.file == file)
            .map(|k| k.table)
            .filter(|t| !t.is_empty())
            .fold(Vec::new(), |mut v, t| {
                if !v.contains(&t) {
                    v.push(t);
                }
                v
            })
            .into_iter()
            .map(|t| format!("[{t}]"))
            .collect();
        format!(
            "{at} is not a key of {}; its tables are {}",
            file.named(),
            tables.join(", ")
        )
    } else {
        format!(
            "{at} is not a key of {}; [{table}] takes {}",
            file.named(),
            takes.join(", ")
        )
    }
}

/// What a project's checkout is worked with: in worktrees, so many at once,
/// or in the checkout itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Authors {
    /// This many authors at once, each in a worktree of the checkout.
    Worktrees(usize),
    /// One author, in the checkout itself.
    Main,
}

impl std::fmt::Display for Authors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Worktrees(n) => write!(f, "{n}"),
            Self::Main => f.write_str("\"main\""),
        }
    }
}

impl Authors {
    /// Reads `authors` as a file or a person writes it: a count, or `main`.
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().trim_matches('"') {
            "main" => Ok(Self::Main),
            n => n
                .parse::<usize>()
                .ok()
                .filter(|n| *n > 0)
                .map(Self::Worktrees)
                .ok_or_else(|| format!("authors is a count of at least 1, or \"main\", not {raw}")),
        }
    }
}

/// What `temet-work add` and `new` write into a project's file: what the
/// repository says, and what the person answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectAnswers {
    /// The tracker, when it is not the code host's own.
    pub tracker: Option<String>,
    /// Whether the project has CI.
    pub ci: bool,
    /// The setup command its checkouts need.
    pub setup: Option<String>,
}

/// The `.temet-work/config.toml` that `answers` give, each key with its comment.
pub fn write_project(answers: &ProjectAnswers) -> String {
    let mut out = String::from(
        "# How temet-work works on this project, true on any machine. Every key may be left out.\n",
    );
    let line = |out: &mut String, table: &str, name: &str, value: &str| {
        out.push_str(&format!(
            "{name} = {value}  # {}\n",
            comment(Project, table, name)
        ));
    };
    out.push_str("\n[project]\n");
    match &answers.tracker {
        Some(t) => line(&mut out, "project", "tracker", &quote(t)),
        None => out.push_str(&format!(
            "# tracker = \"<id>\"  # {}\n",
            comment(Project, "project", "tracker")
        )),
    }
    out.push_str("\n[checks]\n");
    line(
        &mut out,
        "checks",
        "ci",
        if answers.ci { "true" } else { "false" },
    );
    out.push_str("\n[checkout]\n");
    match &answers.setup {
        Some(s) => line(&mut out, "checkout", "setup", &quote(s)),
        None => out.push_str(&format!(
            "# setup = \"uv sync\"  # {}\n",
            comment(Project, "checkout", "setup")
        )),
    }
    out.push_str("\n[merge]\n");
    line(&mut out, "merge", "how", "\"squash\"");
    out
}

/// One checkout's line in a machine file's project entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineProject {
    /// Its id.
    pub id: String,
    /// `host:name`.
    pub repo: String,
    /// The person's checkout.
    pub path: String,
    /// How it is worked.
    pub authors: Authors,
}

/// The `[[project]]` entry `p` gives, each key with its comment.
pub fn write_machine_project(p: &MachineProject) -> String {
    let line = |name: &str, value: &str| {
        format!(
            "{name} = {value}  # {}\n",
            comment(Machine, "project", name)
        )
    };
    format!(
        "[[project]]\n{}{}{}{}",
        line("id", &quote(&p.id)),
        line("repo", &quote(&p.repo)),
        line("path", &quote(&p.path)),
        line("authors", &p.authors.to_string()),
    )
}

/// A new group's entry, for a project `temet-work add` puts in a group of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewGroup {
    /// Its id.
    pub id: String,
    /// The projects it takes issues from.
    pub projects: Vec<String>,
    /// Its stages.
    pub does: Vec<Step>,
    /// The agent its roles run as.
    pub agent: String,
}

/// The `[[group]]` entry `g` gives, each key with its comment.
pub fn write_group(g: &NewGroup) -> String {
    let line = |name: &str, value: &str| {
        format!("{name} = {value}  # {}\n", comment(Machine, "group", name))
    };
    let list = |items: &mut dyn Iterator<Item = String>| {
        format!(
            "[{}]",
            items.map(|i| quote(&i)).collect::<Vec<_>>().join(", ")
        )
    };
    format!(
        "[[group]]\n{}{}{}{}",
        line("id", &quote(&g.id)),
        line("projects", &list(&mut g.projects.iter().cloned())),
        line(
            "does",
            &list(&mut g.does.iter().map(|s| s.name().to_string()))
        ),
        line("agent", &quote(&g.agent)),
    )
}

/// A new `[[agent]]` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewAgent {
    /// Its id.
    pub id: String,
    /// Its runtime.
    pub runtime: String,
    /// Its model.
    pub model: String,
    /// Its effort, for a runtime that takes one.
    pub effort: Option<String>,
}

/// The `[[agent]]` entry `a` gives, each key with its comment.
pub fn write_agent(a: &NewAgent) -> String {
    let line = |name: &str, value: &str| {
        format!("{name} = {value}  # {}\n", comment(Machine, "agent", name))
    };
    let mut out = format!(
        "[[agent]]\n{}{}{}",
        line("id", &quote(&a.id)),
        line("runtime", &quote(&a.runtime)),
        line("model", &quote(&a.model)),
    );
    if let Some(e) = &a.effort {
        out.push_str(&line("effort", &quote(e)));
    }
    out
}

/// `text` as a TOML string.
pub fn quote(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

/// Each `key = value  # comment` line of a TOML file, with the table it is in
/// and its comment, empty when it has none. A line that is all comment is left
/// out.
pub fn commented_keys(text: &str) -> Vec<(String, String, String)> {
    let mut table = String::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(header) = line
            .strip_prefix("[[")
            .and_then(|l| l.split("]]").next())
            .or_else(|| line.strip_prefix('[').and_then(|l| l.split(']').next()))
        {
            table = header.trim().to_string();
            continue;
        }
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let Some((name, rest)) = line.split_once('=') else {
            continue;
        };
        let comment = split_comment(rest).map_or("", |(_, c)| c);
        out.push((
            table.clone(),
            name.trim().to_string(),
            comment.trim().to_string(),
        ));
    }
    out
}

/// A value and the comment after it, where the `#` is outside any string.
fn split_comment(rest: &str) -> Option<(&str, &str)> {
    let mut quoted = None;
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        match (quoted, c) {
            (Some('"'), '\\') if !escaped => {
                escaped = true;
                continue;
            }
            (Some(q), c) if c == q && !escaped => quoted = None,
            (None, '"' | '\'') => quoted = Some(c),
            (None, '#') => return Some((&rest[..i], &rest[i + 1..])),
            _ => {}
        }
        escaped = false;
    }
    None
}

/// The `[settings]`-style tables of a machine file: a project's, an area's and
/// a milestone's hold the same keys as `[settings]`.
pub fn settings_table(table: &str) -> &str {
    match table {
        "project.settings" | "area.settings" | "milestone.settings" => "settings",
        t if t.starts_with("settings.") => "settings",
        t if t.starts_with("project.settings.")
            || t.starts_with("area.settings.")
            || t.starts_with("milestone.settings.") =>
        {
            "settings"
        }
        t if t.starts_with("milestone.") => &t["milestone.".len()..],
        t => t,
    }
}

/// One question `temet-work add` and `new` ask, which the window's Add project
/// screens ask in the same order: its flag, the question, and the key of the
/// file the answer goes in, whose comment is its help.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Question {
    /// Its flag, without the dashes (`authors` for `--authors`).
    pub flag: &'static str,
    /// The question.
    pub ask: &'static str,
    /// The file its answer goes in.
    pub file: File,
    /// The table of the key its answer gives.
    pub table: &'static str,
    /// The key its answer gives.
    pub key: &'static str,
}

impl Question {
    /// Its help: the comment of the key its answer gives, from [`KEYS`].
    pub fn help(&self) -> &'static str {
        comment(self.file, self.table, self.key)
    }
}

/// What `temet-work add` asks, in order, when the repository does not say it.
/// `does` and `agent` are asked for a new group only, and `runtime`, `model`
/// and `effort` for a new agent only.
pub const QUESTIONS: &[Question] = &[
    Question {
        flag: "path",
        ask: "Where is its checkout on this machine?",
        file: Machine,
        table: "project",
        key: "path",
    },
    Question {
        flag: "authors",
        ask: "How many authors work at once, or \"main\" for one in the checkout itself?",
        file: Machine,
        table: "project",
        key: "authors",
    },
    Question {
        flag: "group",
        ask: "Which group takes its issues: an existing group's id, or a new one's?",
        file: Machine,
        table: "group",
        key: "id",
    },
    Question {
        flag: "does",
        ask: "What stages does the new group run?",
        file: Machine,
        table: "group",
        key: "does",
    },
    Question {
        flag: "agent",
        ask: "Which agent do its roles run as: an existing agent's id, or a new one's?",
        file: Machine,
        table: "group",
        key: "agent",
    },
    Question {
        flag: "runtime",
        ask: "Which runtime runs the new agent?",
        file: Machine,
        table: "agent",
        key: "runtime",
    },
    Question {
        flag: "model",
        ask: "Which model does it run?",
        file: Machine,
        table: "agent",
        key: "model",
    },
    Question {
        flag: "effort",
        ask: "How hard does it think?",
        file: Machine,
        table: "agent",
        key: "effort",
    },
];

/// What a repository says about itself, as `temet-work add` reads it: what it
/// asks no question about.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RepoSays {
    /// The code host and its name for the repository (`clacks:ankh-morpork/rota`).
    pub repo: String,
    /// The id its issue ids would use when no answer names one: the last part
    /// of its name.
    pub id: String,
    /// The tracker of its issues: its code host's own.
    pub tracker: String,
    /// Whether it has CI: a workflow file the code host runs, as its
    /// service's part reads it.
    pub ci: bool,
    /// The setup its lock file names, none for a lock file whose tool fetches
    /// as it builds (`Cargo.lock`) or no lock file.
    pub setup: Option<String>,
    /// The lock file the setup comes from.
    pub lock_file: Option<String>,
    /// Whether its default branch has `.temet-work/config.toml` already.
    pub has_file: bool,
    /// Its checkout on this machine, when it was given as a folder or one is
    /// known.
    pub path: Option<String>,
    /// The groups the machine file lists, which a person may name instead of a
    /// new one; filled in by the daemon's `read_repo`.
    #[serde(default)]
    pub groups: Vec<String>,
    /// The agents the machine file lists: a group's agent that is one of these
    /// needs no runtime, model or effort; filled in by the daemon's `read_repo`.
    #[serde(default)]
    pub agents: Vec<String>,
    /// The runtimes of this build that take no effort: a new agent on one is
    /// asked none, and one on any other runtime needs one; filled in by the
    /// daemon's `read_repo`.
    #[serde(default)]
    pub no_effort: Vec<String>,
}

/// The answers to [`QUESTIONS`], each also a flag of `temet-work add`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AddAnswers {
    /// The folder or repository to add (`/home/vimes/src/rota`,
    /// `clacks:ankh-morpork/rota`).
    pub source: String,
    /// `--path`.
    #[serde(default)]
    pub path: Option<String>,
    /// `--id`.
    #[serde(default)]
    pub id: Option<String>,
    /// `--authors`: a count, or `main`.
    #[serde(default)]
    pub authors: Option<String>,
    /// `--group`.
    #[serde(default)]
    pub group: Option<String>,
    /// `--does`, for a new group.
    #[serde(default)]
    pub does: Vec<Step>,
    /// `--agent`, for a new group.
    #[serde(default)]
    pub agent: Option<String>,
    /// `--runtime`, for a new agent.
    #[serde(default)]
    pub runtime: Option<String>,
    /// `--model`, for a new agent.
    #[serde(default)]
    pub model: Option<String>,
    /// `--effort`, for a new agent.
    #[serde(default)]
    pub effort: Option<String>,
    /// `--no-group`: the project joins no group, so the daemon reads it and
    /// keeps its notes but starts no agent on it. Takes none of `--group`,
    /// `--does`, `--agent`, `--runtime`, `--model` and `--effort`.
    #[serde(default)]
    pub no_group: bool,
}

/// Who a value from a project's own file is recorded as set by.
pub const PROJECT_FILE: &str = "project file";

/// What the world holds of a project's own file.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProjectFileState {
    /// The commit it was last read at.
    pub commit: String,
    /// The commit of the file whose values are in effect; none before one was
    /// read that parsed.
    pub applied: Option<String>,
    /// Why the file at `commit` was not applied; its last good values stay.
    pub error: Option<String>,
    /// The tracker it names, with the tracker's name for the project.
    pub tracker: Option<(String, Option<String>)>,
    /// The commit on the default branch up to which landed commits were
    /// reported ([`crate::Event::Landed`]); none before the first report.
    /// Only that event moves it, so a report that failed is listed again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_from: Option<String>,
    /// Why the stage file at `commit` could not be read, though it is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_unread: Option<String>,
}

impl crate::world::World {
    /// Applies a read of `project`'s own file at `commit`: its values replace
    /// those of the last file read, unless a person or an agent has set one
    /// since. A file that is not valid leaves the last good values in place.
    pub(crate) fn read_project_file(
        &mut self,
        project: &crate::ids::ProjectId,
        commit: &str,
        text: Option<&str>,
        briefs: &BTreeMap<String, String>,
    ) {
        use crate::settings::Scope;
        if !self.projects.contains_key(project) {
            return;
        }
        let parsed = text.map_or_else(|| Ok(ProjectFile::default()), parse_project);
        let parsed = parsed.and_then(|f| {
            match f
                .briefs
                .iter()
                .find(|(_, path)| !briefs.contains_key(*path))
            {
                Some((role, path)) => Err(format!(
                    "[briefs] {} names {path}, which is not in the repository at that commit",
                    role.name()
                )),
                None => Ok(f),
            }
        });
        let state = self.project_files.entry(project.clone()).or_default();
        state.commit = commit.to_string();
        state.flow_unread = None;
        let file = match parsed {
            Ok(file) => file,
            Err(e) => {
                state.error = Some(e);
                return;
            }
        };
        state.error = None;
        state.applied = Some(commit.to_string());
        if file.ignored.is_empty() {
            self.ignored_keys.remove(project);
        } else {
            self.ignored_keys
                .insert(project.clone(), (commit.to_string(), file.ignored.clone()));
        }
        let state = self.project_files.entry(project.clone()).or_default();
        state.tracker = file
            .tracker
            .clone()
            .map(|t| (t, file.tracker_project.clone()));
        let at = Scope::Project(project.clone());
        let mut wanted: BTreeMap<crate::settings::Key, Value> = BTreeMap::new();
        for (role, key, value) in &file.settings {
            wanted.insert((at.clone(), *role, key.clone()), value.clone());
        }
        for (role, path) in &file.briefs {
            if let Some(text) = briefs.get(path).filter(|t| !t.trim().is_empty()) {
                wanted.insert(
                    (at.clone(), Some(*role), "brief".to_string()),
                    Value::Text(text.trim_end().to_string()),
                );
            }
        }
        for (key, text) in crate::flow::stage_settings(briefs) {
            wanted.insert((at.clone(), None, key), Value::Text(text));
        }
        for (name, given) in &file.milestones {
            let scope = Scope::Milestone {
                of: project.clone(),
                name: name.clone(),
            };
            for (role, key, value) in given {
                wanted.insert((scope.clone(), *role, key.clone()), value.clone());
            }
        }
        let ours = |scope: &Scope| match scope {
            Scope::Project(p) | Scope::Milestone { of: p, .. } => p == project,
            _ => false,
        };
        self.settings.retain(|key, entry| {
            let remove = entry.by == PROJECT_FILE && ours(&key.0) && !wanted.contains_key(key);
            if remove {
                *self.setting_revisions.entry(key.clone()).or_default() += 1;
            }
            !remove
        });
        for ((scope, role, key), value) in wanted {
            let id = (scope.clone(), role, key.clone());
            if self
                .settings
                .get(&id)
                .is_none_or(|entry| entry.by == PROJECT_FILE && entry.value != value)
            {
                self.put(&scope, role, &key, &value, PROJECT_FILE);
            }
        }
        self.index_merge_command(project);
        self.follow_project_tracker(project);
    }

    /// Gives `project` the tracker its own file names, or the one the machine
    /// file lists it with when its file names none.
    pub(crate) fn follow_project_tracker(&mut self, project: &crate::ids::ProjectId) {
        let named = self
            .project_files
            .get(project)
            .and_then(|s| s.tracker.clone());
        if let Some(p) = self.projects.get_mut(project) {
            match named {
                Some((tracker, name)) => {
                    p.tracker = tracker;
                    p.name = name.unwrap_or_else(|| p.repo.clone());
                }
                None => (p.tracker, p.name) = p.listed.clone(),
            }
        }
    }

    /// A line for each project whose own file at the head of its default
    /// branch was not applied, by the key it is listed under: the project, the
    /// commit and why.
    pub fn project_file_problems(&self) -> Vec<(String, String)> {
        let errors = self.project_files.iter().filter_map(|(p, s)| {
            let why = s.error.as_ref()?;
            let kept = match &s.applied {
                Some(c) => format!("the values of {} stay", short(c)),
                None => "every key keeps its default".to_string(),
            };
            Some((
                format!("{p}'s {} at {}", File::Project.path(), short(&s.commit)),
                format!("{why}; {kept}"),
            ))
        });
        let ignored = self.ignored_keys.iter().map(|(p, (commit, lines))| {
            (
                format!(
                    "{p}'s {} at {}, a key no longer read",
                    File::Project.path(),
                    short(commit)
                ),
                format!("{}; remove it from the file", lines.join("; ")),
            )
        });
        let flows = self.project_files.iter().filter_map(|(p, s)| {
            Some((
                format!("{p}'s {} at {}", crate::flow::FILE, short(&s.commit)),
                self.flow_problem(p)?,
            ))
        });
        errors
            .chain(ignored)
            .chain(flows)
            .chain(self.schedule_problems())
            .collect()
    }

    /// What is wrong with `project`'s stage file as last read, in any commit.
    pub(crate) fn flow_problem(&self, project: &crate::ids::ProjectId) -> Option<String> {
        let state = self.project_files.get(project)?;
        let until = "it runs on the default stages until the file reads";
        if let Some(why) = &state.flow_unread {
            return Some(format!("{why}; {until}"));
        }
        let text = self.settings.get(&(
            crate::settings::Scope::Project(project.clone()),
            None,
            crate::flow::FLOW_SETTING.to_string(),
        ))?;
        let Value::Text(text) = &text.value else {
            return None;
        };
        let flow = match crate::flow::parse(text) {
            Err(why) => return Some(format!("{why}; {until}")),
            Ok(flow) => flow,
        };
        let mut problems: Vec<String> = self
            .groups
            .values()
            .filter(|g| {
                g.projects.contains(project)
                    || g.areas.contains(project)
                    || g.areas
                        .iter()
                        .filter_map(|a| self.areas.get(a))
                        .any(|a| a.projects.contains(project))
            })
            .flat_map(|g| flow.problems(g, self.catalog.get("runtime")))
            .collect();
        problems.extend(flow.check_problems());
        let mut seen = std::collections::BTreeSet::new();
        problems.retain(|p| seen.insert(p.clone()));
        problems.extend(flow.unread.iter().map(|(stage, key)| {
            format!("stage {stage} has an unknown key {key}. Correct its name or remove it")
        }));
        (!problems.is_empty()).then(|| problems.join("; "))
    }
}

/// `why` without the lines of the file a TOML error quotes.
pub(crate) fn without_excerpt(why: &str) -> String {
    why.lines()
        .filter(|line| {
            !line
                .trim_start()
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .trim_start()
                .starts_with('|')
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A problem's key, without the commit that a project file's line names.
pub(crate) fn without_commit(key: &str) -> String {
    let Some((head, rest)) = key.split_once(" at ").filter(|_| of_a_project_file(key)) else {
        return key.to_string();
    };
    let tail = rest.split_once(',').map_or("", |(_, tail)| tail);
    if tail.is_empty() {
        head.to_string()
    } else {
        format!("{head},{tail}")
    }
}

/// Whether `key` is the key of a line [`crate::world::World::project_file_problems`]
/// gives, so the host can drop the lines of files that have since been applied.
pub fn of_a_project_file(key: &str) -> bool {
    key.starts_with("schedules of ")
        || [File::Project.path(), crate::flow::FILE]
            .iter()
            .any(|path| key.contains(&format!("'s {path} at ")))
}

/// A commit's first 12 characters, as a line names it.
fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::ids::{IssueId, MilestoneId, ProjectId};
    use crate::settings::{Level, Scope};
    use crate::world::World;

    /// rota, as the machine file lists it with the tracker fake, with rota#12 in
    /// milestone Next and rota#13 in none.
    fn rota_listed() -> World {
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("rota"),
            tracker: "fake".into(),
            name: "ankh-morpork/rota".into(),
            code_host: None,
            repo: None,
        });
        for (key, milestone) in [("12", Some("Next")), ("13", None)] {
            w.apply(&Event::IssueSynced {
                labels: None,
                issue: IssueId::new("rota", key),
                title: format!("Light lamp {key}"),
                milestone: milestone.map(MilestoneId::new),
                depends_on: vec![],
                order: key.parse().unwrap_or_default(),
                from_outside: false,
                closed: false,
            });
        }
        w
    }

    /// A read of rota's own file at `commit`: `text`, none when the commit has
    /// no file, and the brief files there.
    fn read(commit: &str, text: Option<&str>, briefs: &[(&str, &str)]) -> Event {
        Event::ProjectFileRead {
            project: ProjectId::new("rota"),
            commit: commit.into(),
            text: text.map(Into::into),
            briefs: briefs
                .iter()
                .map(|(path, text)| (path.to_string(), text.to_string()))
                .collect(),
        }
    }

    /// rota#`key`'s value of `key` with the level that set it and who.
    fn value(w: &World, issue: &str, key: &str) -> Option<(String, Level, Option<String>)> {
        w.setting(&IssueId::new("rota", issue), None, key)
            .map(|r| (r.value.to_string(), r.level, r.by))
    }

    const REVIEWER_RULES: &str = "Block on a lamp left unlit.\n";

    #[test]
    fn a_project_files_values_apply_a_broken_file_keeps_the_last_good_ones_and_none_gives_defaults()
    {
        let mut w = rota_listed();
        let file = |level| Some(PROJECT_FILE.to_string()).map(|by| (level, Some(by)));
        let briefs = [(".temet-work/briefs/reviewer.md", REVIEWER_RULES)];
        assert_eq!(w.apply(&read("c0ffee11111111", Some(ROTA), &briefs)), []);
        let at = |w: &World, issue: &str, key: &str| {
            value(w, issue, key).map(|(v, level, by)| (v, Some((level, by))))
        };
        for (issue, key, want, level) in [
            ("12", "ci", "false", Level::Project),
            ("12", "setup", "uv sync", Level::Project),
            ("12", "merge", "rebase", Level::Project),
            ("13", "merged_by", "person", Level::Project),
            ("12", "merged_by", "daemon", Level::Milestone),
        ] {
            assert_eq!(
                at(&w, issue, key),
                Some((want.to_string(), file(level))),
                "rota#{issue} {key}"
            );
        }
        assert_eq!(
            w.settings[&(
                Scope::Project(ProjectId::new("rota")),
                Some(Role::Reviewer),
                "brief".to_string()
            )]
                .value,
            Value::Text(REVIEWER_RULES.trim_end().to_string())
        );
        assert!(
            w.brief_notes(&[ProjectId::new("rota")], Role::Reviewer)
                .is_empty(),
            "a stage's role takes its text from the stage file"
        );
        let rota = &w.projects[&ProjectId::new("rota")];
        assert_eq!(
            (rota.tracker.as_str(), rota.name.as_str()),
            ("clacks", "ankh-morpork/rota")
        );
        assert!(w.project_file_problems().is_empty());
        w.put(
            &Scope::Project(ProjectId::new("rota")),
            None,
            "merge",
            &Value::Text("squash".into()),
            "person",
        );
        let applied = w.clone();
        w.apply(&read("bad2222222222222", Some("[checks\nci = true\n"), &[]));
        assert_eq!(w.settings, applied.settings);
        let problems = w.project_file_problems();
        let [(key, line)] = problems.as_slice() else {
            panic!("{problems:?}");
        };
        assert_eq!(key, "rota's .temet-work/config.toml at bad222222222");
        assert!(
            line.ends_with("; the values of c0ffee111111 stay") && line.len() > 40,
            "{line}"
        );
        for (text, why) in [
            ("[checks]\nlamps = 3\n", "lamps"),
            (
                "[briefs]\nauthor = \".temet-work/briefs/author.md\"\n",
                "[briefs] author names .temet-work/briefs/author.md, which is not in the \
                 repository at that commit",
            ),
        ] {
            w.apply(&read("bad3333333333333", Some(text), &[]));
            assert_eq!(w.settings, applied.settings, "{text}");
            let problems = w.project_file_problems();
            assert!(
                problems.len() == 1 && problems[0].1.contains(why),
                "{text}: {problems:?}"
            );
        }
        w.apply(&read("d00d4444444444", Some("[checks]\nci = false\n"), &[]));
        assert!(w.project_file_problems().is_empty());
        assert_eq!(
            at(&w, "12", "ci"),
            Some(("false".into(), file(Level::Project)))
        );
        assert_eq!(
            at(&w, "13", "merged_by"),
            Some(("daemon".into(), Some((Level::BuiltIn, None))))
        );
        assert_eq!(value(&w, "12", "setup"), None);
        assert_eq!(
            value(&w, "12", "merge"),
            Some(("squash".into(), Level::Project, Some("person".into())))
        );
        assert!(
            w.brief_notes(&[ProjectId::new("rota")], Role::Reviewer)
                .is_empty()
        );
        w.apply(&read("e1f5555555555555", None, &[]));
        assert_eq!(
            at(&w, "12", "ci"),
            Some(("true".into(), Some((Level::BuiltIn, None))))
        );
        assert_eq!(w.projects[&ProjectId::new("rota")].tracker, "fake");
        assert!(w.project_file_problems().is_empty());
        let state = &w.project_files[&ProjectId::new("rota")];
        assert_eq!(state.applied.as_deref(), Some("e1f5555555555555"));
    }

    #[test]
    fn a_broken_first_file_leaves_every_key_its_default_and_a_file_of_an_unknown_project_is_history()
     {
        let mut w = rota_listed();
        w.apply(&read(
            "bad2222222222222",
            Some("[merge]\nhow = \"fast\"\n"),
            &[],
        ));
        let problems = w.project_file_problems();
        let [(_, line)] = problems.as_slice() else {
            panic!("{problems:?}");
        };
        assert!(line.contains("one of squash, merge, rebase"), "{line}");
        assert!(line.ends_with("; every key keeps its default"), "{line}");
        assert_eq!(
            value(&w, "12", "merge"),
            Some(("squash".into(), Level::BuiltIn, None))
        );
        let before = w.clone();
        let mut other = read("c0ffee11111111", Some(ROTA), &[]);
        if let Event::ProjectFileRead { project, .. } = &mut other {
            *project = ProjectId::new("klatch");
        }
        w.apply(&other);
        assert_eq!(
            (&w.settings, &w.project_files, &w.projects),
            (&before.settings, &before.project_files, &before.projects)
        );
    }

    #[test]
    fn every_key_has_one_home_and_a_comment_its_add_writes_carry_and_a_missing_one_fails_a_comparison()
     {
        let mut seen = std::collections::BTreeSet::new();
        for k in KEYS {
            assert!(!k.comment.trim().is_empty(), "{}.{}", k.table, k.name);
            assert!(!k.comment.contains('\n'), "{}.{}", k.table, k.name);
            assert!(
                seen.insert((k.file, k.table, k.name)),
                "{}.{}",
                k.table,
                k.name
            );
        }

        for spec in crate::settings::specs() {
            let homes = KEYS
                .iter()
                .filter(|k| k.setting == Some(spec.key))
                .map(|k| k.file)
                .collect::<std::collections::BTreeSet<_>>();
            match spec.key {
                "runtime" | "model" | "effort" => assert!(homes.is_empty(), "{}", spec.key),
                key => assert_eq!(homes.len(), 1, "{key} has one file"),
            }
        }

        let text = write_project(&ProjectAnswers {
            tracker: None,
            ci: true,
            setup: Some("uv sync".into()),
        });
        parse_project(&text).expect("it reads back");
        let keys = commented_keys(&text);
        assert!(keys.len() >= 3, "{keys:?}");
        for (table, name, said) in keys {
            assert_eq!(said, comment(Project, &table, &name), "{table}.{name}");
        }
        let entry = write_machine_project(&MachineProject {
            id: "rota".into(),
            repo: "clacks:ankh-morpork/rota".into(),
            path: "/home/vimes/src/rota".into(),
            authors: Authors::Main,
        });
        for (table, name, said) in commented_keys(&entry) {
            assert_eq!(said, comment(Machine, &table, &name), "{table}.{name}");
        }

        let keys =
            commented_keys("[checks]\nci = true\n\n[merge]\nhow = \"squash\"  # wrong words\n");
        assert_eq!(
            keys,
            [
                ("checks".to_string(), "ci".to_string(), String::new()),
                ("merge".into(), "how".into(), "wrong words".into()),
            ]
        );
        for (table, name, said) in keys {
            assert_ne!(said, comment(Project, &table, &name), "{table}.{name}");
        }
    }

    const ROTA: &str = r#"
[project]
tracker = "clacks"

[checks]
ci = false

[checkout]
setup = "uv sync"

[merge]
how = "rebase"
by = "person"

[mirror]
image_branch = "assets/images"

[briefs]
reviewer = ".temet-work/briefs/reviewer.md"

[[milestone]]
name = "Next"

[milestone.merge]
by = "daemon"
"#;

    #[test]
    fn a_project_file_that_still_gives_review_rounds_loads_and_its_person_still_merges() {
        let mut w = rota_listed();
        let text = "[review]\nrounds = 2\n\n[merge]\nby = \"person\"\n";
        w.apply(&read("c0ffee11111111", Some(text), &[]));
        assert!(w.person_merges(&IssueId::new("rota", "13")));
        assert_eq!(
            w.project_file_problems(),
            [(
                "rota's .temet-work/config.toml at c0ffee111111, a key no longer read".to_string(),
                "[review] rounds is ignored: a review ends with the arbiter's ruling; remove it \
                 from the file"
                    .to_string()
            )]
        );
        assert!(crate::files::of_a_project_file(
            &w.project_file_problems()[0].0
        ));
    }

    #[test]
    fn a_project_file_reads_with_authors_a_count_or_main_and_a_machine_files_key_refused() {
        let f = parse_project(ROTA).expect("parse");
        assert_eq!(f.tracker.as_deref(), Some("clacks"));
        assert!(
            f.settings
                .contains(&(None, "ci".into(), Value::Flag(false)))
        );
        assert!(
            f.settings
                .contains(&(None, "setup".into(), Value::Text("uv sync".into())))
        );
        assert!(
            f.settings
                .contains(&(None, "merge".into(), Value::Text("rebase".into())))
        );
        assert!(
            f.settings
                .contains(&(None, "merged_by".into(), Value::Text("person".into())))
        );
        assert!(f.settings.contains(&(
            None,
            "image_branch".into(),
            Value::Text("assets/images".into())
        )));
        assert_eq!(
            f.briefs.get(&Role::Reviewer).map(String::as_str),
            Some(".temet-work/briefs/reviewer.md")
        );
        assert_eq!(
            f.milestones["Next"],
            vec![(None, "merged_by".into(), Value::Text("daemon".into()))]
        );
        let old = parse_project("[review]\nrounds = 2\n\n[[milestone]]\nname = \"Next\"\n\n[milestone.review]\nrounds = 1\n")
            .expect("parse");
        assert_eq!(
            old.ignored,
            [
                "[milestone.review] rounds is ignored: a review ends with the arbiter's ruling",
                "[review] rounds is ignored: a review ends with the arbiter's ruling"
            ]
        );
        assert!(old.settings.is_empty() && old.milestones["Next"].is_empty());
        assert_eq!(parse_project("").expect("empty"), ProjectFile::default());

        for (text, named) in [
            ("[checks]\nremind_after = 5\n", "machine file"),
            ("[project]\nauthors = 3\n", "machine file"),
            ("[agent]\nid = \"deep\"\n", "machine file"),
            ("[checks]\nmodel = \"opus\"\n", "[[agent]]"),
            ("[merge]\ndeploy = \"make deploy\"\n", "own CI deploys"),
            (
                "[project]\ncolour = 1\n",
                "[project] takes tracker, tracker_project",
            ),
            (
                "[[milestone]]\nname = \"Next\"\n[milestone.checkout]\nsetup = \"x\"\n",
                "not read for a milestone",
            ),
            (
                "[[milestone]]\nname = \"Next\"\n[milestone.mirror]\nimage_branch = \"assets/images\"\n",
                "not read for a milestone",
            ),
            (
                "[mirror]\nimage_branch = \"bad..branch\"\n",
                "valid branch name",
            ),
            ("[merge]\nhow = \"fast\"\n", "one of squash, merge, rebase"),
            ("[merge]\nby = \"someone\"\n", "one of daemon, person"),
            ("[checks\n", "TOML"),
        ] {
            let why = parse_project(text).expect_err(text);
            assert!(
                why.contains(named) || (named == "TOML" && !why.is_empty()),
                "{text}: {why}"
            );
        }

        assert_eq!(Authors::parse("3"), Ok(Authors::Worktrees(3)));
        assert_eq!(Authors::parse("main"), Ok(Authors::Main));
        assert!(Authors::parse("0").is_err());
        assert!(Authors::parse("many").is_err());
    }
}
