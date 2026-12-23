//! What runtimes and runners hand each other through the daemon: the program to
//! start, and the brief an agent starts with. Runtimes make a [`Program`] from a
//! [`Brief`]; runners start it. Neither names the other.

use temet_work_model::launch::clone_host;
pub use temet_work_model::launch::{
    AGENT_VAR, AgentFile, BIN_VAR, Brief, Builders, Continues, Fresh, InitialInput, InputBox,
    InputCheck, Launch, PERSON_VAR, Program, Readiness, Resume, ResumeRun, SECRET_VAR, Sandbox,
    ScheduleBrief, ScheduleProgram, SignIn, WarmBrief, WarmBuilders, person_token_path,
};

use std::path::Path;

use crate::World;
use crate::ids::ProjectId;
use crate::model::Role;
use crate::settings::{Scope, Value};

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
