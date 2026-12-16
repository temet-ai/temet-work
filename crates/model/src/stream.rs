//! The stream each event belongs to: an issue, a project, or the global
//! stream for what is under neither. A store numbers each stream's events in
//! order, and a daemon writes a stream only while it holds the claim covering it.

use crate::ids::{IssueId, ProjectId};

/// What an event, or a claim, is about.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Stream {
    /// What is under no project: settings, rules, groups, folders, outside
    /// clients' writes, and whether the daemon is held.
    Global,
    /// A project's own events: its tracker, its own file, its milestones and
    /// its channel.
    Project(ProjectId),
    /// One issue's events, and those of the agents that work on it.
    Issue(IssueId),
    /// What only one daemon observes, by the daemon's name: the problems of its own
    /// machine and services. No other daemon takes it over.
    Origin(String),
}

impl Stream {
    /// The kind of stream in one word: `global`, `project`, `issue` or `origin`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project(_) => "project",
            Self::Issue(_) => "issue",
            Self::Origin(_) => "origin",
        }
    }

    /// Its key within its kind: empty for the global stream, the project's id,
    /// the issue as `project#key`, or the daemon's name.
    pub fn key(&self) -> String {
        match self {
            Self::Global => String::new(),
            Self::Project(p) => p.to_string(),
            Self::Issue(i) => i.to_string(),
            Self::Origin(daemon) => daemon.clone(),
        }
    }

    /// The stream with `kind` and `key`, as [`Stream::kind`] and
    /// [`Stream::key`] give them. An issue's key is split at its first `#`,
    /// since a project id holds none and an issue's tracker key may.
    pub fn parse(kind: &str, key: &str) -> Option<Self> {
        match kind {
            "global" if key.is_empty() => Some(Self::Global),
            "project" if !key.is_empty() => Some(Self::Project(ProjectId::new(key))),
            "issue" => {
                let (project, number) = key.split_once('#')?;
                (!project.is_empty() && !number.is_empty())
                    .then(|| Self::Issue(IssueId::new(project, number)))
            }
            "origin" => Some(Self::Origin(key.to_string())),
            _ => None,
        }
    }

    /// The stream whose claim covers this one besides its own: an issue's
    /// project. None for a project or the global stream.
    pub fn covered_by(&self) -> Option<Self> {
        match self {
            Self::Issue(i) => Some(Self::Project(i.project.clone())),
            _ => None,
        }
    }
}

impl std::fmt::Display for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Global => f.write_str("global"),
            Self::Project(p) => write!(f, "project {p}"),
            Self::Issue(i) => write!(f, "issue {i}"),
            Self::Origin(daemon) => write!(f, "origin {daemon}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_streams_kind_and_key_read_back() {
        for s in [
            Stream::Global,
            Stream::Project(ProjectId::new("ankh")),
            Stream::Issue(IssueId::new("ankh", "12")),
            Stream::Issue(IssueId::new("ankh", "nowhere#5")),
            Stream::Origin("omit".into()),
        ] {
            assert_eq!(Stream::parse(s.kind(), &s.key()), Some(s));
        }
        assert_eq!(Stream::parse("issue", "ankh"), None);
        assert_eq!(Stream::parse("global", "ankh"), None);
    }
}
