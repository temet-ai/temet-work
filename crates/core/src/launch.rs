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

/// Whether the value of the environment variable `name` is a secret, which a
/// program's `Debug` form hides: [`SECRET_VAR`], and any variable whose name
/// holds `SECRET` or `TOKEN`, as the code host's and a cloud provider's
/// sign-ins do. A variable that only names where a token is kept is hidden
/// too, which hides nothing anyone needs.
pub fn is_secret(name: &str) -> bool {
    name == SECRET_VAR || name.contains("SECRET") || name.contains("TOKEN")
}

/// A program to start: its arguments, first the program itself, and the
/// environment variables it adds. Its `Debug` form hides the value of each
/// variable [`is_secret`] names.
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
                let v = if is_secret(k) { "<hidden>" } else { v };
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
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
    /// Where its runtime sends its model calls: the `provider` setting, else
    /// its group's agent's, else the runtime's first; none for a runtime that
    /// takes no provider, and in older launches.
    #[serde(default)]
    pub provider: Option<String>,
    /// The region its provider calls: the `aws_region` setting, else its
    /// group's agent's; none for the provider's own default.
    #[serde(default)]
    pub aws_region: Option<String>,
    /// The model its runtime runs background work on: the `background_model`
    /// setting, else its group's agent's; none for the runtime's own choice.
    #[serde(default)]
    pub background_model: Option<String>,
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
}
