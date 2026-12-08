//! Writes an outside client sends to a tracker or code host under an id it chose: make an issue,
//! set its labels, put it in a milestone, merge a pull request. Recorded from `WriteAsked`, then
//! `WriteDone` or `WriteFailed`, so the same id makes nothing twice and a cut-off write carries on.

use serde::{Deserialize, Serialize};

/// The most characters a write's id may have.
pub const MOST_ID: usize = 100;

/// One write, as the client sends it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Write {
    /// Make an issue.
    Issue {
        /// Its title.
        title: String,
        /// Its description.
        #[serde(default)]
        body: String,
        /// The labels it gets, by name.
        #[serde(default)]
        labels: Vec<String>,
        /// The milestone it goes in, by number.
        #[serde(default)]
        milestone: Option<u64>,
    },
    /// Set an issue's labels to this whole set.
    Labels {
        /// The issue.
        issue: u64,
        /// Every label it is to have, by name.
        labels: Vec<String>,
    },
    /// Put an issue in a milestone, or, with none, take it out of its own.
    Move {
        /// The issue.
        issue: u64,
        /// The milestone, by number.
        milestone: Option<u64>,
    },
    /// Merge a pull request.
    Merge {
        /// The pull request.
        pull: u64,
        /// `squash`, `merge` or `rebase`; `squash` when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method: Option<String>,
        /// The head the client saw: a push after it merges nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha: Option<String>,
    },
}

impl Write {
    /// The kind, as the client names it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Issue { .. } => "issue",
            Self::Labels { .. } => "labels",
            Self::Move { .. } => "move",
            Self::Merge { .. } => "merge",
        }
    }

    /// Why the write cannot be sent as it is, if it cannot.
    pub fn refusal(&self) -> Option<String> {
        match self {
            Self::Issue { title, .. } if title.trim().is_empty() => {
                Some("an issue needs a title".into())
            }
            Self::Merge {
                method: Some(m), ..
            } if !["squash", "merge", "rebase"].contains(&m.as_str()) => {
                Some(format!("a merge is squash, merge or rebase, not {m:?}"))
            }
            _ => None,
        }
    }
}

/// What a write made, from the service's answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Written {
    /// The issue it made.
    Issue {
        /// Its number.
        issue: u64,
        /// Where it is on the web.
        url: String,
    },
    /// The labels the issue has now.
    Labels {
        /// The issue.
        issue: u64,
        /// Its labels, by name.
        labels: Vec<String>,
    },
    /// The milestone the issue is in now.
    Move {
        /// The issue.
        issue: u64,
        /// The milestone, by number; none when it is in none.
        milestone: Option<u64>,
    },
    /// The pull request merged.
    Merge {
        /// The pull request.
        pull: u64,
        /// The commit the merge made.
        sha: String,
    },
}

/// Where a write is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Progress {
    /// Not finished.
    Pending,
    /// Done.
    Done {
        /// What it made.
        #[serde(flatten)]
        done: Written,
    },
    /// Failed, and will not be tried again.
    Failed {
        /// The kind of write.
        kind: String,
        /// Why, in a line: the service's own message when it gave one.
        why: String,
        /// The service's HTTP status, when it answered.
        status: Option<u16>,
    },
}

/// One write the world knows of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteRecord {
    /// The repository, as the client named it (`OWNER/NAME`).
    pub repo: String,
    /// The write.
    pub write: Write,
    /// Where it is.
    pub progress: Progress,
    /// When it was asked for; 0 when the event had no time.
    pub asked_ms: u64,
    /// When it finished, done or failed.
    pub finished_ms: Option<u64>,
}

/// Why `id` cannot name a write, if it cannot: it has 1 to [`MOST_ID`] of
/// `A-Za-z0-9._-`.
pub fn id_refusal(id: &str) -> Option<String> {
    let fits = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    if id.is_empty() || id.chars().count() > MOST_ID || !id.chars().all(fits) {
        return Some(format!(
            "a write's id is 1 to {MOST_ID} of A-Za-z0-9._-, not {id:?}"
        ));
    }
    None
}

/// Why `repo` cannot name a repository, if it cannot: it is `OWNER/NAME`,
/// with a service's id and a colon before it or not (`SERVICE:OWNER/NAME`).
pub fn repo_refusal(repo: &str) -> Option<String> {
    let name = repo.split_once(':').map_or(repo, |(_, n)| n);
    let mut parts = name.split('/');
    let fits = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
    };
    if !(fits(parts.next()) && fits(parts.next()) && parts.next().is_none()) {
        return Some(format!("a repository is OWNER/NAME, not {repo:?}"));
    }
    None
}

/// Why `sha` cannot name a commit, if it cannot: it is 7 to 64 hex digits.
pub fn sha_refusal(sha: &str) -> Option<String> {
    let fits = (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit());
    (!fits).then(|| format!("a commit is 7 to 64 hex digits, not {sha:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_write_has_the_line_the_client_sends() {
        for (write, line) in [
            (
                Write::Issue {
                    title: "Nobby's ferret".into(),
                    body: "It bit the Patrician.".into(),
                    labels: vec!["area: watch".into()],
                    milestone: Some(3),
                },
                r#"{"kind":"issue","title":"Nobby's ferret","body":"It bit the Patrician.","labels":["area: watch"],"milestone":3}"#,
            ),
            (
                Write::Labels {
                    issue: 12,
                    labels: vec!["plan".into()],
                },
                r#"{"kind":"labels","issue":12,"labels":["plan"]}"#,
            ),
            (
                Write::Move {
                    issue: 12,
                    milestone: None,
                },
                r#"{"kind":"move","issue":12,"milestone":null}"#,
            ),
            (
                Write::Merge {
                    pull: 14,
                    method: None,
                    sha: Some("abc".into()),
                },
                r#"{"kind":"merge","pull":14,"sha":"abc"}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&write).expect("json"), line);
            assert_eq!(serde_json::from_str::<Write>(line).expect("a write"), write);
        }
    }

    #[test]
    fn an_issue_needs_only_a_title() {
        let w: Write =
            serde_json::from_str(r#"{"kind":"issue","title":"Vimes"}"#).expect("a write");
        assert_eq!(
            w,
            Write::Issue {
                title: "Vimes".into(),
                body: String::new(),
                labels: Vec::new(),
                milestone: None
            }
        );
        let blank: Write =
            serde_json::from_str(r#"{"kind":"issue","title":" "}"#).expect("a write");
        assert!(blank.refusal().is_some());
    }

    #[test]
    fn progress_puts_what_was_made_beside_its_state() {
        let done = Progress::Done {
            done: Written::Issue {
                issue: 161,
                url: "https://example.com/watch/issues/161".into(),
            },
        };
        let line = r#"{"state":"done","kind":"issue","issue":161,"url":"https://example.com/watch/issues/161"}"#;
        assert_eq!(serde_json::to_string(&done).expect("json"), line);
        assert_eq!(
            serde_json::from_str::<Progress>(line).expect("progress"),
            done
        );
        let failed = Progress::Failed {
            kind: "merge".into(),
            why: "Pull Request is not mergeable".into(),
            status: Some(405),
        };
        let line = r#"{"state":"failed","kind":"merge","why":"Pull Request is not mergeable","status":405}"#;
        assert_eq!(serde_json::to_string(&failed).expect("json"), line);
        assert_eq!(
            serde_json::from_str::<Progress>(line).expect("progress"),
            failed
        );
    }

    #[test]
    fn ids_and_repositories_are_checked() {
        assert_eq!(id_refusal("omit-1796201000000-4211"), None);
        assert!(id_refusal("").is_some());
        assert!(id_refusal("a b").is_some());
        assert!(id_refusal(&"a".repeat(101)).is_some());
        assert_eq!(repo_refusal("ankh-morpork/watch"), None);
        assert_eq!(repo_refusal("fake:ankh-morpork/watch"), None);
        assert!(repo_refusal("watch").is_some());
        assert!(repo_refusal("a/b/c").is_some());
        assert!(repo_refusal("a/").is_some());
        assert_eq!(sha_refusal("c0ffee1"), None);
        assert_eq!(sha_refusal(&"a".repeat(40)), None);
        assert!(sha_refusal("abc").is_some());
        assert!(sha_refusal("main..x").is_some());
        assert!(sha_refusal(&"a".repeat(65)).is_some());
    }
}
