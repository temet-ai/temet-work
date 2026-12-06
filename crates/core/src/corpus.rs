//! The corpus a step or an agent ran under: the instruction files its runtime
//! loads, from the config folder and from the work folder at the base commit
//! (temet-work#385). A manifest lists each file by path, SHA-256 and size; the
//! text of each file is kept once, by its hash, in `texts` under the issue's
//! project ([`crate::records::text_key`]).
//!
//! What counts as an instruction file is the runtime's: its harness gives a
//! [`Spec`], a list of [`Rule`]s for each half. One [`Rule::matches`] decides
//! for the code host's listing of a commit, and the script that lists the
//! config folder builds a `find` from the same rules; a test keeps the two
//! equal.
//!
//! No text of a file is in an event or a log: an event holds paths, hashes and
//! sizes, and the texts travel in [`crate::Effect::KeepTexts`], which the host
//! puts in the store and which prints keys only.

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, IssueId, ProjectId};
use crate::world::World;

/// What a manifest is of: a step of an issue, or an agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// A step of an issue's workflow.
    Step {
        /// The issue.
        issue: IssueId,
        /// The step's number.
        step: u32,
    },
    /// A loop agent that works on an issue.
    Agent {
        /// The agent.
        agent: AgentId,
    },
}

impl Subject {
    /// The subject in a few words.
    pub fn name(&self) -> String {
        match self {
            Self::Step { issue, step } => format!("step {step} of {issue}"),
            Self::Agent { agent } => format!("agent {agent}"),
        }
    }
}

/// Which half of a manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The runtime's config folder on the machine.
    Config,
    /// The work folder, read at the base commit.
    Work,
}

impl Side {
    /// The word for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Work => "work",
        }
    }
}

/// One instruction file in a manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorpusFile {
    /// Its path from the half's root, with `/`.
    pub path: String,
    /// The SHA-256 of its bytes, in hex.
    pub sha256: String,
    /// Its size in bytes.
    pub size: u64,
    /// Whether its text is kept, under [`crate::records::key_of`] of its hash:
    /// false for a file that is not UTF-8 or takes more than
    /// [`crate::records::TEXT_BYTES`].
    pub kept: bool,
}

impl CorpusFile {
    /// The key its text is kept under.
    pub fn key(&self) -> String {
        crate::records::key_of(&self.sha256)
    }

    /// An estimate of its size in tokens: its bytes divided by four, rounded up.
    pub fn tokens(&self) -> u64 {
        self.size.div_ceil(4)
    }
}

/// One half of a manifest, as a read gave it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Half {
    /// Where it was read, in words: the folder, or the repository at its commit.
    pub from: String,
    /// The files, in path order.
    pub files: Vec<CorpusFile>,
    /// Why the read failed, when it did: the half then lists nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A manifest: what each half read, none for a half not read yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Corpus {
    /// The config folder's half.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<Half>,
    /// The work folder's half.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<Half>,
}

impl Corpus {
    /// The half of `side`.
    pub fn half(&self, side: Side) -> Option<&Half> {
        match side {
            Side::Config => self.config.as_ref(),
            Side::Work => self.work.as_ref(),
        }
    }

    /// Sets the half of `side`.
    pub fn set(&mut self, side: Side, half: Half) {
        match side {
            Side::Config => self.config = Some(half),
            Side::Work => self.work = Some(half),
        }
    }

    /// Every file of both halves.
    pub fn files(&self) -> impl Iterator<Item = &CorpusFile> {
        [&self.config, &self.work]
            .into_iter()
            .flatten()
            .flat_map(|h| h.files.iter())
    }

    /// The estimate of the manifest's size in tokens: each file's bytes divided
    /// by four, rounded up, summed.
    pub fn tokens(&self) -> u64 {
        self.files().map(CorpusFile::tokens).sum()
    }
}

/// The SHA-256 of `bytes`, in lower-case hex.
pub fn hash_of(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The files of `files` whose text is to be kept and whose key has no mark
/// under `project` in `world`: what a read sends. Applying the manifest event
/// marks them, so a second read of the same file sends none.
pub fn unkept<'a>(
    world: &World,
    project: &ProjectId,
    files: &'a [CorpusFile],
) -> Vec<&'a CorpusFile> {
    let mut seen = std::collections::BTreeSet::new();
    files
        .iter()
        .filter(|f| f.kept && world.text_mark(project, &f.key()).is_none())
        .filter(|f| seen.insert(f.sha256.as_str()))
        .collect()
}

/// One kind of file a runtime loads, in one half.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// The folder it is in, from the half's root with `/`; empty for the root.
    pub dir: String,
    /// The file's name: exact, or `*` and a suffix (`*.md`).
    pub name: String,
    /// Whether the file may be in a folder below `dir`.
    pub deep: bool,
}

impl Rule {
    /// A file `name` directly in `dir`.
    pub fn at(dir: &str, name: &str) -> Self {
        Self {
            dir: dir.into(),
            name: name.into(),
            deep: false,
        }
    }

    /// A file `name` in `dir` or below it.
    pub fn below(dir: &str, name: &str) -> Self {
        Self {
            dir: dir.into(),
            name: name.into(),
            deep: true,
        }
    }

    /// Whether the rule takes the file at `path`, from the half's root.
    pub fn matches(&self, path: &str) -> bool {
        let (parent, file) = path.rsplit_once('/').unwrap_or(("", path));
        let placed = if self.deep {
            self.dir.is_empty()
                || parent == self.dir
                || parent
                    .strip_prefix(self.dir.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        } else {
            parent == self.dir
        };
        placed && self.named(file)
    }

    /// Whether `file`, a name, is the one the rule names, as `find -name` reads it.
    pub fn named(&self, file: &str) -> bool {
        match self.name.strip_prefix('*') {
            Some(suffix) => file.ends_with(suffix),
            None => file == self.name,
        }
    }
}

/// Whether any of `rules` takes the file at `path`.
pub fn matches(rules: &[Rule], path: &str) -> bool {
    rules.iter().any(|r| r.matches(path))
}

/// Where a config half is read from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dir {
    /// The folder the start program names, as a path on the machine.
    Path(String),
    /// The runtime's own default, a folder under the machine's home.
    Home(String),
}

impl std::fmt::Display for Dir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path(p) => f.write_str(p),
            Self::Home(p) => write!(f, "~/{p}"),
        }
    }
}

/// What a runtime loads, as its harness says
/// ([`crate::Effect::ReadCorpus`]); the default loads nothing the daemon
/// knows of, so no manifest is read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    /// The config folder, as the start program names it, else the default.
    pub dir: Option<Dir>,
    /// What the config folder holds that the runtime loads.
    pub config: Vec<Rule>,
    /// What the work folder holds that the runtime loads.
    pub work: Vec<Rule>,
}

/// What a manifest read is told: the start's own facts. A step's read has no
/// folder and so no memory files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// What the manifest is of.
    pub subject: Subject,
    /// The issue's project, whose texts hold the files.
    pub project: ProjectId,
    /// The runtime that loads the files.
    pub runtime: String,
    /// The machine whose config folder is read.
    pub machine: crate::ids::MachineId,
    /// The environment of the start program, without the agent's secret: it
    /// names the config folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`).
    pub env: Vec<(String, String)>,
    /// The work folder's path on the machine, for an agent that holds one.
    pub folder: Option<String>,
    /// The commit the work folder's half is read at.
    pub base: Option<String>,
}

/// The texts a part read, to be kept under a project by their keys. It prints
/// the keys and sizes, never a text.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Texts(pub Vec<(String, String)>);

impl std::fmt::Debug for Texts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut list = f.debug_list();
        for (key, text) in &self.0 {
            list.entry(&format_args!("{key} ({} bytes)", text.len()));
        }
        list.finish()
    }
}

#[cfg(test)]
#[path = "corpus_tests.rs"]
mod tests;
