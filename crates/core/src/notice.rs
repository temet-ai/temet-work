//! What the loop tells people outside it as it goes: an issue that changed
//! stage, a decision an agent recorded, a problem line that appeared. The host
//! works each one out as it applies events and lists problems, and offers it
//! to the parts as [`crate::Effect::Notify`]; a part that delivers notices
//! sends it to wherever the project's `notify` setting names. Notices are not
//! events: none is logged, so replaying the log at start gives none.

use crate::ids::{IssueId, ProjectId};
use crate::model::Stage;

/// The most characters of a problem's line a notice carries.
pub const PROBLEM_LINE: usize = 300;

/// One thing to tell people.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// An issue left one stage and entered another.
    Stage {
        /// The issue.
        issue: IssueId,
        /// Its title.
        title: String,
        /// The stage it left.
        from: Stage,
        /// The stage it entered.
        to: Stage,
    },
    /// An agent recorded a decision with `choose`: a person may want to
    /// overturn it before the issue merges.
    Decision {
        /// The issue it is about.
        issue: IssueId,
        /// The issue's title.
        title: String,
        /// The question, in a line.
        question: String,
        /// The option taken.
        took: String,
    },
    /// The issue waits on a person to merge one of its pull requests (its
    /// `merged_by` is `person`): it entered merging, or the one before merged.
    ToMerge {
        /// The issue.
        issue: IssueId,
        /// Its title.
        title: String,
        /// The repository of the pull request.
        repo: ProjectId,
        /// The pull request's number.
        number: String,
    },
    /// A problem line appeared: its key is new since the last batch, or came
    /// back after it was cleared.
    Problem {
        /// Its key.
        key: String,
        /// Its line, cut to [`PROBLEM_LINE`] characters.
        line: String,
    },
}

impl Notice {
    /// A problem's notice, its line cut to [`PROBLEM_LINE`] characters.
    pub fn problem(key: &str, line: &str) -> Self {
        let line = match line.char_indices().nth(PROBLEM_LINE) {
            Some((at, _)) => format!("{}…", &line[..at]),
            None => line.to_string(),
        };
        Self::Problem {
            key: key.to_string(),
            line,
        }
    }

    /// The issue it is about, if any.
    pub fn issue(&self) -> Option<&IssueId> {
        match self {
            Self::Stage { issue, .. }
            | Self::Decision { issue, .. }
            | Self::ToMerge { issue, .. } => Some(issue),
            Self::Problem { .. } => None,
        }
    }

    /// What it says, in a line, without the issue's title.
    pub fn summary(&self) -> String {
        match self {
            Self::Stage {
                issue, from, to, ..
            } => format!(
                "{issue}: {} to {}",
                crate::text::stage(*from),
                crate::text::stage(*to)
            ),
            Self::Decision { issue, .. } => format!("{issue}: a decision"),
            Self::ToMerge {
                issue,
                repo,
                number,
                ..
            } => format!("{issue}: pull request {number} of {repo} to merge"),
            Self::Problem { key, .. } => format!("the problem {key}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problems_line_is_cut_to_three_hundred_characters() {
        let long = "é".repeat(PROBLEM_LINE + 20);
        let Notice::Problem { line, .. } = Notice::problem("k", &long) else {
            panic!("a problem");
        };
        assert_eq!(line.chars().count(), PROBLEM_LINE + 1, "with the ellipsis");
        let Notice::Problem { line, .. } = Notice::problem("k", "short") else {
            panic!("a problem");
        };
        assert_eq!(line, "short");
    }
}
