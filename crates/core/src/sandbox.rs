//! What an agent's shell commands may write and reach when its runtime's own
//! sandbox is on (`sandbox`): the folders it works in and the hosts of the
//! repositories it works on. The runtime turns it into its own settings; the
//! core names no runtime and reads no file here.

use std::path::Path;

use crate::ids::{FolderId, ProjectId};
use crate::launch::Sandbox;
use crate::model::{FolderKind, Role};
use crate::settings::{SANDBOX, SANDBOX_HOSTS, SANDBOX_WRITE, Scope, Value};
use crate::world::World;

impl World {
    /// The sandbox an agent of `role` starts in over `scope`'s chain, or none
    /// when `sandbox` is off there. It may write `own`, its folder; each of
    /// `held`, the work folders it holds, with the git folder of a worktree's
    /// checkout, where git keeps the worktree's objects and refs; and the
    /// `sandbox_write` folders. It may reach the `sandbox_hosts` hosts, else
    /// the code host of each of `repos` and its subdomains.
    pub fn sandbox_for(
        &self,
        scope: &Scope,
        role: Role,
        own: Option<&Path>,
        held: &[FolderId],
        repos: &[ProjectId],
    ) -> Option<Sandbox> {
        let on = matches!(
            self.resolve(scope, Some(role), SANDBOX).map(|r| r.value),
            Some(Value::Flag(true))
        );
        if !on {
            return None;
        }
        let mut sandbox = Sandbox::default();
        let mut write = |path: String| {
            if !sandbox.write.contains(&path) {
                sandbox.write.push(path);
            }
        };
        if let Some(own) = own {
            write(own.display().to_string());
        }
        for f in held.iter().filter_map(|id| self.folders.get(id)) {
            write(f.path.clone());
            if let FolderKind::Worktree { checkout } = &f.kind {
                write(format!("{}/.git", checkout.trim_end_matches('/')));
            }
        }
        let listed = |key| {
            self.text_at(scope, Some(role), key)
                .map(|t| list(&t))
                .unwrap_or_default()
        };
        for path in listed(SANDBOX_WRITE) {
            write(path);
        }
        let hosts = listed(SANDBOX_HOSTS);
        sandbox.hosts = if hosts.is_empty() {
            let mut hosts: Vec<String> = Vec::new();
            for host in repos
                .iter()
                .filter_map(|p| self.clone_addresses.get(p))
                .filter_map(|a| host_of(a))
            {
                for h in [host.clone(), format!("*.{host}")] {
                    if !hosts.contains(&h) {
                        hosts.push(h);
                    }
                }
            }
            hosts
        } else {
            hosts
        };
        Some(sandbox)
    }
}

/// The host of a git clone address, lower-cased and without its port or user:
/// `https://H/o/n.git`, `https://user@H:port/o/n`, `ssh://git@H:port/o/n` and
/// `git@H:o/n`. None for a local path or `file://` address.
pub fn host_of(address: &str) -> Option<String> {
    let authority = match address.split_once("://") {
        Some((_, rest)) => rest.split('/').next().unwrap_or_default(),
        None => address.split_once(':')?.0,
    };
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h,
        _ => host,
    };
    (!host.is_empty() && !host.contains('/')).then(|| host.to_ascii_lowercase())
}

/// The entries of a list setting: separated by commas, trimmed, and none
/// empty.
pub fn list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod tests;
