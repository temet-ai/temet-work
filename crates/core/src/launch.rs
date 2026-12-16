//! What runtimes and runners hand each other through the daemon: the program to
//! start, and the brief an agent starts with. Runtimes make a [`Program`] from a
//! [`Brief`]; runners start it. Neither names the other.

use std::path::{Path, PathBuf};

use crate::World;
use crate::ids::{IssueId, ProjectId};
use crate::model::{Folder, FolderKind, Role};
use crate::settings::{Scope, Value};

/// The environment variable that names the agent sending a command. Every
/// agent is started with it, so the commands it runs are recorded as its own.
pub const AGENT_VAR: &str = "TEMET_WORK_AGENT";

/// The environment variable that holds the secret an agent was started with.
/// A command that names an agent must carry that agent's secret
/// ([`crate::sender`]).
pub const SECRET_VAR: &str = "TEMET_WORK_AGENT_TOKEN";

/// The environment variable that gives the command line the person token
/// instead of its file ([`person_token_path`]). Every agent is started with it
/// set to empty, which tells the command line not to read the file.
pub const PERSON_VAR: &str = "TEMET_WORK_PERSON_TOKEN";

/// The environment variable that gives an agent on the daemon's machine the
/// absolute path of the daemon's own `temet-work`, for commands run through a
/// login shell that rebuilds `PATH`.
pub const BIN_VAR: &str = "TEMET_WORK_BIN";

/// The person-token file from the values of `XDG_CONFIG_HOME` and `HOME`, an
/// empty value counting as unset: `$XDG_CONFIG_HOME/temet-work/person-token`,
/// else `$HOME/.config/temet-work/person-token`.
pub fn person_token_path(
    xdg_config_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> PathBuf {
    let set = |v: Option<&std::ffi::OsStr>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
    set(xdg_config_home)
        .or_else(|| set(home).map(|h| h.join(".config")))
        .unwrap_or_default()
        .join("temet-work")
        .join("person-token")
}

/// A program to start: its arguments, first the program itself, and the
/// environment variables it adds. Its `Debug` form hides the value of
/// [`SECRET_VAR`].
#[derive(
    Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Program {
    /// The program and its arguments.
    pub argv: Vec<String>,
    /// Environment variables to add, in order.
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let env: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(k, v)| {
                let v = if k == SECRET_VAR { "<hidden>" } else { v };
                (k.as_str(), v)
            })
            .collect();
        f.debug_struct("Program")
            .field("argv", &self.argv)
            .field("env", &env)
            .finish()
    }
}

impl Program {
    /// Inserts runtime options immediately after the executable.
    pub fn insert_options(&mut self, args: Vec<String>) {
        let at = 1.min(self.argv.len());
        self.argv.splice(at..at, args);
    }
}

/// The checks and options for a fresh interactive start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitialInput {
    pub check: InputCheck,
    pub definition: Option<AgentFile>,
}

/// A repository role file and its runtime's discovery options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentFile {
    pub path: PathBuf,
    pub checkout: Option<PathBuf>,
    pub options: Vec<String>,
    pub add_dir: String,
}

#[derive(
    Clone, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct ScheduleBrief {
    pub task: String,
    pub folder: PathBuf,
    pub permission: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub agent: Option<String>,
    pub account: Option<crate::model::AgentAccount>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleProgram {
    pub readiness: Option<Program>,
    pub program: Program,
    pub trust: Option<Program>,
}

pub type Builders = std::collections::BTreeMap<
    String,
    std::sync::Arc<dyn Fn(&ScheduleBrief) -> Result<ScheduleProgram, String> + Send + Sync>,
>;

/// What a warm session is started with ([`crate::warm`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WarmBrief {
    pub task: String,
    /// The folder whose files it reads.
    pub folder: PathBuf,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account: Option<crate::model::AgentAccount>,
    /// The id its runtime gives its session.
    pub session: String,
}

pub type WarmBuilders = std::collections::BTreeMap<
    String,
    std::sync::Arc<dyn Fn(&WarmBrief) -> Result<ScheduleProgram, String> + Send + Sync>,
>;

/// What an agent is started with.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Brief {
    /// What the agent does.
    pub role: Role,
    /// The issue it works on; none for an investigator, which works for its group.
    pub issue: Option<IssueId>,
    /// Its task, in full: what to do, what done means, what to read first.
    pub task: String,
    /// The runtime it runs, by its id: the task's `runtime` setting, else its
    /// group's agent for its role; none for the build's default, as for a group
    /// from an older log that names no agents.
    #[serde(default)]
    pub runtime: Option<String>,
    /// The model to run, when a setting or its group's agent names one.
    pub model: Option<String>,
    /// How hard it thinks, as its runtime names it: the task's `effort`
    /// setting, else its group's agent's; none for the runtime's own default.
    #[serde(default)]
    pub effort: Option<String>,
    /// How the runtime asks about what the agent may do (`permission`).
    pub permission: String,
    /// The folder it works in.
    pub folder: Option<PathBuf>,
    /// The id its runtime is to give its session, for a runtime that takes one,
    /// so the session's own file is found again; the harness part sets it, and
    /// the agent's start logs it.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The tokens of context at which its runtime compacts it (`compact_at`);
    /// none for the runtime's own.
    #[serde(default)]
    pub compact_at: Option<u64>,
    /// The model its subagents run (`subagent_model`); none for its own model.
    #[serde(default)]
    pub subagent_model: Option<String>,
    /// The sandbox requested for this role's shell commands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<Sandbox>,
}

/// Access requested for sandboxed commands.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Sandbox {
    /// Folders the commands may write to.
    pub write: Vec<String>,
    /// Hosts the commands may reach.
    pub hosts: Vec<String>,
}

fn clone_host(address: &str) -> Option<&str> {
    let authority = match address.split_once("://") {
        Some(("file", _)) => return None,
        Some((_, rest)) => rest.split(['/', '?', '#']).next()?,
        None => address.split_once(':')?.0,
    };
    let server = authority.rsplit('@').next()?;
    let host = server.split(':').next()?;
    (!host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
    .then_some(host)
}

impl World {
    pub(crate) fn sandbox_at(
        &self,
        scope: &Scope,
        role: Role,
        folder: Option<&Path>,
        repos: &[ProjectId],
    ) -> Option<Sandbox> {
        if self.resolve(scope, Some(role), "sandbox")?.value != Value::Flag(true) {
            return None;
        }
        let mut hosts = Vec::new();
        let mut add = |host: &str| {
            if !host.is_empty() && !hosts.iter().any(|h: &String| h.eq_ignore_ascii_case(host)) {
                hosts.push(host.to_string());
            }
        };
        for host in repos
            .iter()
            .filter_map(|repo| clone_host(self.clone_addresses.get(repo)?))
        {
            add(host);
            add(&format!("*.{host}"));
        }
        if let Some(extra) = self.text_at(scope, Some(role), "sandbox_hosts") {
            for host in extra.split(|c: char| c == ',' || c.is_whitespace()) {
                add(host);
            }
        }
        let write = folder
            .into_iter()
            .map(|p| p.display().to_string())
            .collect();
        Some(Sandbox { write, hosts })
    }
}

impl Sandbox {
    pub(crate) fn allow_work(&mut self, folder: &Folder) {
        let path = folder.work_path();
        if !self.write.iter().any(|p| p == path) {
            self.write.push(path.to_string());
        }
        if let FolderKind::Worktree { checkout } = &folder.kind {
            self.write
                .push(Path::new(checkout).join(".git").display().to_string());
        }
    }
}

/// One line the program that checks an account's sign-in prints
/// (`temet-work signed-in RUNTIME`): whether the runtime says the account's
/// folder is signed in, and why not when it is not.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct SignIn {
    /// Installed plugin names for this account, when the runtime reports them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugins: Option<Vec<String>>,
    /// Whether it is signed in.
    pub signed_in: bool,
    /// Why not, in the runtime's words, when it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl SignIn {
    pub fn with_plugins(mut self, mut names: Vec<String>) -> Self {
        names.sort();
        names.dedup();
        self.plugins = Some(names);
        self
    }

    /// Signed in.
    pub fn yes() -> Self {
        Self {
            signed_in: true,
            plugins: None,
            why: None,
        }
    }

    /// Not signed in, and why.
    pub fn no(why: impl Into<String>) -> Self {
        Self {
            signed_in: false,
            plugins: None,
            why: Some(why.into()),
        }
    }
}

/// Why the loop chose a fresh session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fresh {
    FirstOfRole,
    NotStarted,
    Unassigned,
    BeforeMove,
    StoppedByPerson,
    StoppedIdle,
    Renewed,
    NotWaitedOn,
    MovedUnbriefed,
    NoSession,
    RuntimeChanged,
    ModelChanged,
    MachineChanged,
    FolderChanged,
    OtherVariant,
    LostSoonAfterResume,
    UnknownDuration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Readiness {
    pub program: Program,
    pub resuming: Option<Program>,
    pub cleanup: Option<Program>,
    pub session: Option<serde_json::Value>,
}

/// An agent about to start: who it is, where it runs, and its brief. The loop
/// makes one from its decision to start an agent ([`crate::World::launch`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Launch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussion: Option<u64>,
    #[serde(skip)]
    pub cut: Option<Box<(crate::transcript::Source, String)>>,
    #[serde(skip)]
    pub config_home: Option<std::path::PathBuf>,
    /// How to deliver the fresh brief separately from the program.
    #[serde(skip)]
    pub initial: Option<InitialInput>,
    #[serde(skip)]
    pub check: Option<Box<Readiness>>,
    /// Its id.
    pub agent: crate::ids::AgentId,
    /// Its group.
    pub group: crate::ids::GroupId,
    /// The machine it runs on.
    pub machine: crate::ids::MachineId,
    /// The work folder it holds, for an author.
    pub folder: Option<crate::ids::FolderId>,
    /// What it is told.
    pub brief: Brief,
    /// Where each passage of the brief's task lies in it ([`crate::brief::written`]);
    /// none for a brief written with no passages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<crate::variants::Span>,
    #[serde(skip)]
    pub prompts: crate::prompt::Modes,
    /// The earlier session this agent carries on, for interrupted work, a
    /// later round or a message ([`crate::World::resume_of`]). A message-only
    /// resume requires that session and never starts fresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Resume>,
    /// Why the agent starts fresh when the loop chose no session to resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh: Option<Fresh>,
    /// The warm session this fresh agent starts as a fork of ([`crate::warm`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<crate::warm::Fork>,
    /// The account it starts under, with the folder its runtime keeps that
    /// sign-in in ([`crate::accounts`]); none for the daemon's own sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::model::AgentAccount>,
    /// The corpus variant it runs ([`crate::variants`]); none runs the corpus
    /// as it is. The brief already holds its passages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<crate::variants::Variant>,
    /// The folder the part that makes programs builds the variant's config
    /// folder in, on the agent's machine: one per agent, set when the variant
    /// has config or work pieces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_folder: Option<std::path::PathBuf>,
    /// The flow stage this launch belongs to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The execution generation of that stage, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<u32>,
    /// The configured reviewer seat name within a review stage, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
}

/// The session a new agent is to carry on: that of an agent of the same role
/// on the same issue, for interrupted work, a later round or a message.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Resume {
    /// The earlier agent whose session is resumed.
    pub from: crate::ids::AgentId,
    /// The id its runtime knows its session by.
    pub session_id: String,
    /// What the resumed session is told first: to carry on after its program was lost
    /// ([`crate::brief::resume_message`]), what its stage needs it to hear (the fixes or
    /// the next round), or the messages it was resumed to hear.
    pub message: String,
    /// The numbers of the messages on its issue (`temet-work tell`) that `message`
    /// carries, for a session resumed only to hear them; such a resume never falls back
    /// to a fresh start. Empty for any other resume.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<u32>,
    /// Whether a person requested this resume; a failed check starts nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_person: bool,
}

/// How the part that runs terminals starts an agent whose launch names a
/// session to resume ([`Launch::resume`]), as the part that makes programs
/// worked it out.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ResumeRun {
    /// Run `check` on the agent's machine first; when it succeeds, start
    /// `program`, which resumes `session_id`, instead of the fresh program.
    Try {
        /// The agent whose session it resumes.
        from: crate::ids::AgentId,
        /// The session's id.
        session_id: String,
        /// The program that succeeds only when the session's file is where the
        /// resume will look for it.
        check: Program,
        /// The program that resumes the session.
        program: Program,
    },
    /// Run `check` on the agent's machine first; when it succeeds, start `program`, a fork
    /// of the warm session `warm`, in place of the fresh program, with the same first prompt.
    Fork {
        warm: String,
        check: Program,
        program: Program,
    },
    /// The session cannot be resumed, for the reason given: the fresh program
    /// starts.
    Skipped {
        /// The agent whose session it would have resumed.
        from: crate::ids::AgentId,
        /// Why not.
        why: String,
    },
}

/// What an agent's terminal shows where its input box is, as its runtime's
/// check reads the screen's text ([`InputCheck`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputBox {
    /// A turn is in progress.
    Working,
    /// The box is empty, or holds only the runtime's placeholder: text typed
    /// now goes in on its own.
    Empty,
    /// The box holds text that has not been sent, which may be a person's.
    Draft {
        /// What the box holds after the prompt mark.
        text: String,
        /// Whether the box shows the runtime's badge for pasted text.
        pasted: bool,
    },
    /// A dialog is open in place of the box: text typed now would answer it.
    /// The text is the reason a person is shown, such as `an update dialog is
    /// open`.
    Dialog(String),
    /// The screen matches nothing the check knows, as after a change in the
    /// runtime's screens.
    Unrecognised,
}

/// A runtime's check of a screen's text, a pure function of the text it is
/// given. The part that runs terminals calls it before and after it types into
/// an agent ([`crate::World::input_checks`]).
#[derive(Clone, Copy)]
pub struct InputCheck(pub fn(&str) -> InputBox);

impl InputCheck {
    /// What `screen` shows where the input box is.
    pub fn read(&self, screen: &str) -> InputBox {
        (self.0)(screen)
    }
}

impl std::fmt::Debug for InputCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InputCheck(..)")
    }
}

impl PartialEq for InputCheck {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.0, other.0)
    }
}

impl Eq for InputCheck {}

#[cfg(test)]
mod tests {
    use super::person_token_path;
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn the_person_token_is_in_xdg_config_home_else_in_home_and_an_empty_one_is_unset() {
        let xdg = Some(OsStr::new("/srv/vimes/config"));
        let home = Some(OsStr::new("/home/vimes"));
        assert_eq!(
            person_token_path(xdg, home),
            PathBuf::from("/srv/vimes/config/temet-work/person-token")
        );
        for unset in [None, Some(OsStr::new(""))] {
            assert_eq!(
                person_token_path(unset, home),
                PathBuf::from("/home/vimes/.config/temet-work/person-token")
            );
        }
    }
}
