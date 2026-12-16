//! How an extension's program is started: its command, the variables and folder it gets,
//! and what it may reach.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::secret::Secret;

/// The variables of the daemon's that a program without a manifest is started with, when
/// the daemon has them; every other variable of the daemon's is left out.
pub const PASSED_ON: &[&str] = &["PATH", "HOME", "LANG", "TMPDIR", "XDG_RUNTIME_DIR"];

/// The variables every program with a manifest gets, the same on every machine. A granted
/// variable of the same name takes its place.
pub const BASELINE: &[(&str, &str)] = &[
    ("PATH", "/usr/local/bin:/usr/bin:/bin"),
    ("LANG", "C.UTF-8"),
];

/// A program to start, and what it is given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub(crate) command: Vec<String>,
    pub(crate) secrets: Vec<Secret>,
    /// What its manifest asks for and the machine file grants, for one with a manifest.
    pub(crate) granted: Option<Granted>,
}

/// The grants a program with a manifest runs under.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Granted {
    /// The manifest's folder, where it runs when a call is about no folder.
    pub home: PathBuf,
    /// The protocol its manifest says it speaks, which its `discover` must answer.
    pub protocol: String,
    /// The calls a read-only run may not make, as `FAMILY.METHOD`.
    pub acts: BTreeSet<String>,
    /// The daemon's variables it gets.
    pub env: BTreeSet<String>,
    /// What it may read.
    pub read: Vec<Place>,
    /// What it may read and change.
    pub write: Vec<Place>,
    /// The programs it may start, each a path or a name on its `PATH`, with the arguments
    /// it says it gives them.
    pub commands: Vec<Vec<String>>,
    /// The hosts it says it reaches.
    pub net: Vec<String>,
    /// Folders no grant may hold or be in, such as temet-work's own configuration.
    pub kept_out: Vec<PathBuf>,
}

/// A path a manifest names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// The folder the call is about, written `{folder}`.
    Folder,
    /// A path on this machine, with its links followed.
    At(PathBuf),
}

impl From<Vec<String>> for Launch {
    /// A program with no manifest.
    fn from(command: Vec<String>) -> Self {
        Self {
            command,
            ..Self::default()
        }
    }
}

impl Granted {
    /// The variables the program gets, from the daemon's own as `ours` gives them.
    pub fn variables(&self, ours: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = BASELINE
            .iter()
            .filter(|(name, _)| !self.env.contains(*name))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        out.extend(self.env.iter().filter_map(|n| Some((n.clone(), ours(n)?))));
        out
    }

    /// `places` as paths on this machine, with `{folder}` as `folder`, or why one may not be
    /// reached: it is gone or now leads elsewhere, it is too wide, or it holds or is in a
    /// folder that is kept out.
    pub fn reached(&self, places: &[Place], folder: Option<&Path>) -> Result<Vec<PathBuf>, String> {
        let mut out = Vec::new();
        for place in places {
            let (path, fixed) = match (place, folder) {
                (Place::At(path), _) => (path.as_path(), true),
                (Place::Folder, Some(folder)) => (folder, false),
                (Place::Folder, None) => continue,
            };
            let shown = path.display();
            let real = path
                .canonicalize()
                .map_err(|e| format!("the granted path {shown}: {}", e.kind()))?;
            if fixed && real != path {
                return Err(format!(
                    "the granted path {shown} now leads to {}",
                    real.display()
                ));
            }
            if too_wide(&real) {
                return Err(format!(
                    "the granted path {shown} is too wide: it holds your whole home folder"
                ));
            }
            let kept = self.kept_out.iter().find(|kept| {
                let kept = kept.canonicalize().unwrap_or_else(|_| kept.to_path_buf());
                kept.starts_with(&real) || real.starts_with(&kept)
            });
            if let Some(kept) = kept {
                return Err(format!(
                    "the granted path {shown} reaches {}, which no extension may",
                    kept.display()
                ));
            }
            out.push(real);
        }
        Ok(out)
    }
}

/// Whether `path` is the root, the home folder or a folder that holds it.
pub(crate) fn too_wide(path: &Path) -> bool {
    let home = std::env::home_dir().map(|h| h.canonicalize().unwrap_or(h));
    path.parent().is_none() || home.is_some_and(|h| h.starts_with(path))
}

impl Launch {
    /// The command that starts the program, in `folder` when the call is about one, with
    /// no pipes set.
    pub(crate) fn command(&self, folder: Option<&Path>) -> Result<Command, String> {
        let (program, args) = self.command.split_first().ok_or("its command is empty")?;
        let mut command = Command::new(program);
        command.args(args).env_clear();
        match &self.granted {
            Some(granted) => {
                granted.reached(&granted.read, folder)?;
                granted.reached(&granted.write, folder)?;
                command
                    .envs(granted.variables(|name| std::env::var(name).ok()))
                    .current_dir(folder.unwrap_or(&granted.home));
            }
            None => {
                command.envs(
                    PASSED_ON
                        .iter()
                        .filter_map(|k| Some((*k, std::env::var_os(k)?))),
                );
                if let Some(home) = std::env::var_os("HOME") {
                    command.current_dir(home);
                }
            }
        }
        Ok(command)
    }
}
