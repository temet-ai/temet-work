//! What runtimes and runners hand each other through the daemon: the program to
//! start, and the brief an agent starts with. Runtimes make a [`Program`] from a
//! [`Brief`]; runners start it. Neither names the other.

use std::path::PathBuf;

use crate::ids::IssueId;
use crate::model::Role;

/// The environment variable that names the agent sending a command. Every
/// agent is started with it, so the commands it runs are recorded as its own.
pub const AGENT_VAR: &str = "TEMET_WORK_AGENT";

/// The environment variable that holds the secret an agent was started with.
/// A command that names an agent must carry that agent's secret
/// ([`crate::sender`]).
pub const SECRET_VAR: &str = "TEMET_WORK_AGENT_TOKEN";

/// The environment variable that gives the command line the person token
/// instead of its file ([`person_token_path`]). A command that changes
/// something and names no agent needs that token ([`crate::sender`]). Every
/// agent is started with it set to empty, which tells the command line it runs
/// in an agent's shell and must not read the file.
pub const PERSON_VAR: &str = "TEMET_WORK_PERSON_TOKEN";

/// The environment variable that gives an agent on the daemon's machine the
/// absolute path of the daemon's own `temet-work`. A command the runtime runs
/// through the person's login shell, such as a status line, which rebuilds
/// `PATH`, still runs the daemon's build through it.
pub const BIN_VAR: &str = "TEMET_WORK_BIN";

/// The person-token file, from the values of `XDG_CONFIG_HOME` and `HOME`, each
/// `None` when unset; an empty value counts as unset:
/// `$XDG_CONFIG_HOME/temet-work/person-token`, else
/// `$HOME/.config/temet-work/person-token`. Reading the environment and the
/// file is left to the caller.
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
    /// The runtime's own sandbox its shell commands run in (`sandbox`); none
    /// when the setting is off, or for a runtime the setting does not reach.
    /// Since harness 1.2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<Sandbox>,
}

/// What a sandboxed agent's shell commands may write and reach
/// ([`crate::sandbox`]).
#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Sandbox {
    /// The folders they may write: the agent's work folders, the git folder
    /// of each worktree's checkout, and the `sandbox_write` folders. A `~/`
    /// entry is read on the agent's machine, so these are text, not paths.
    pub write: Vec<String>,
    /// The hosts they may reach: `sandbox_hosts`, else the code host of each
    /// repository the agent works on. The runtime adds its model provider's.
    pub hosts: Vec<String>,
}

/// One line the program that checks an account's sign-in prints
/// (`temet-work signed-in RUNTIME`): whether the runtime says the account's
/// folder is signed in, and why not when it is not.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct SignIn {
    /// Whether it is signed in.
    pub signed_in: bool,
    /// Why not, in the runtime's words, when it is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl SignIn {
    /// Signed in.
    pub fn yes() -> Self {
        Self {
            signed_in: true,
            why: None,
        }
    }

    /// Not signed in, and why.
    pub fn no(why: impl Into<String>) -> Self {
        Self {
            signed_in: false,
            why: Some(why.into()),
        }
    }
}

/// An agent about to start: who it is, where it runs, and its brief. The loop
/// makes one from its decision to start an agent ([`crate::World::launch`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Launch {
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
    /// The earlier session this agent carries on, for interrupted work, a
    /// later round or a message ([`crate::World::resume_for`]). The full brief
    /// allows a fresh start if a work resume fails. A message-only resume
    /// requires that session and never starts fresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Resume>,
    /// The account it starts under, with the folder its runtime keeps that
    /// sign-in in ([`crate::accounts`]); none for the daemon's own sign-in. The
    /// part that makes programs puts the folder in the runtime's own
    /// variable, in place of the daemon's value.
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
    /// What the resumed session is told first: that its program was lost and
    /// to carry on ([`crate::brief::resume_message`]), what its stage needs it
    /// to hear (the fixes or the next round), or the messages it was resumed
    /// to hear.
    pub message: String,
    /// The numbers of the messages on its issue (`temet-work tell`) that
    /// `message` carries, for a session resumed only to hear them. Such a
    /// resume never falls back to a fresh start: an agent started fresh would
    /// know nothing the message asks about. Empty for any other resume.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<u32>,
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

/// A runtime's check of a screen's text: a pure function, which reads nothing
/// but the text it is given. The part that makes programs gives one for each
/// runtime that has one, and the part that runs terminals calls it before and
/// after it types into an agent ([`crate::World::input_checks`]).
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
