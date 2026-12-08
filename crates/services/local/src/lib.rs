//! A code host and tracker kept in a folder: `$TEMET_WORK_LOCAL/NAME` holds a project's
//! `issues.json`, `pulls.json` and `repo.git`. Every write is refused, and appended as one
//! JSON line to `NAME/writes.jsonl`.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[cfg(feature = "tracker")]
pub mod tracker;

#[cfg(feature = "codehost")]
pub mod codehost;

#[cfg(any(
    all(test, feature = "tracker", feature = "codehost"),
    feature = "fixture"
))]
pub mod fixture;

/// The variable that names the folder the projects are kept in.
pub const VAR: &str = "TEMET_WORK_LOCAL";

/// The service's id, as a project's `repo = "local:NAME"` names it.
pub const ID: &str = "local";

/// What a refused write answers.
pub const REFUSED: &str = "a local project takes no writes";

/// One issue as `issues.json` keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// Its key.
    pub key: String,
    /// Its title.
    pub title: String,
    /// Its text.
    #[serde(default)]
    pub text: String,
    /// Its milestone's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// Whether it is closed.
    #[serde(default)]
    pub closed: bool,
}

/// One pull request as `pulls.json` keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRecord {
    /// Its number.
    pub number: String,
    /// The branch it merges from.
    pub branch: String,
    /// The commit at its head.
    #[serde(default)]
    pub head: String,
    /// Whether it has merged.
    #[serde(default)]
    pub merged: bool,
}

/// One refused write, as `writes.jsonl` keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    /// The write: `comment`, `close`, `reopen`, `retitle`, `create` or `merge`.
    pub write: String,
    /// The project.
    pub project: String,
    /// The issue's key or the pull request's number; empty for a create.
    pub on: String,
}

/// The projects kept under one folder.
#[derive(Clone, Debug)]
pub struct Folder {
    root: Option<PathBuf>,
}

impl Folder {
    /// The folder `root`.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
        }
    }

    /// The folder [`VAR`] names; one that finds no project when it is unset.
    pub fn from_env() -> Self {
        Self {
            root: std::env::var_os(VAR).map(PathBuf::from),
        }
    }

    /// The folder of `project`, when it is there.
    pub fn project(&self, project: &str) -> Option<PathBuf> {
        let ok = !project.is_empty()
            && project
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            && !project.starts_with('.');
        let dir = self.root.as_ref()?.join(project);
        (ok && dir.is_dir()).then_some(dir)
    }

    /// The issues of `project`, or why they cannot be read.
    pub fn issues(&self, project: &str) -> Result<Vec<Issue>, Missing> {
        read_list(
            &self
                .project(project)
                .ok_or(Missing::Project)?
                .join("issues.json"),
        )
    }

    /// The pull requests of `project`, or why they cannot be read.
    pub fn pulls(&self, project: &str) -> Result<Vec<PullRecord>, Missing> {
        read_list(
            &self
                .project(project)
                .ok_or(Missing::Project)?
                .join("pulls.json"),
        )
    }

    /// Appends a refused write to `project`'s `writes.jsonl`, when the project is there.
    pub fn refuse(&self, write: &str, project: &str, on: &str) {
        let Some(dir) = self.project(project) else {
            return;
        };
        let line = Refused {
            write: write.into(),
            project: project.into(),
            on: on.into(),
        };
        let Ok(json) = serde_json::to_string(&line) else {
            return;
        };
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("writes.jsonl"))
        {
            let _ = writeln!(f, "{json}");
        }
    }

    /// The writes refused on `project`, oldest first.
    pub fn refused(&self, project: &str) -> Vec<Refused> {
        let Some(dir) = self.project(project) else {
            return Vec::new();
        };
        std::fs::read_to_string(dir.join("writes.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
}

/// Why a project's file could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// There is no such project.
    Project,
    /// Its file could not be read or parsed.
    File(String),
}

fn read_list<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Vec<T>, Missing> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|e| Missing::File(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(Missing::File(format!("{}: {e}", path.display()))),
    }
}

/// The web address of `project`.
pub fn address(project: &str) -> String {
    format!("https://local.invalid/{project}")
}
