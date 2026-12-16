//! What a scheduled session may read and change with its run's credential.

use super::Work;
use crate::repository_change::Detail;
use crate::schedule_run::Execution;

/// The words a schedule's `allow` list takes, each one kind of change.
const WORDS: [&str; 4] = ["labels", "milestone", "file", "tidy"];

/// Why `allow` cannot be read, if it cannot.
pub(super) fn refusal(value: &toml::Value) -> Option<String> {
    let known = value.as_array().is_some_and(|list| {
        !list.is_empty()
            && list
                .iter()
                .all(|v| v.as_str().is_some_and(|s| WORDS.contains(&s)))
    });
    (!known).then(|| format!("allow needs a list of {}", WORDS.join(", ")))
}

impl Work {
    /// Whether the schedule's own entry allows this kind of change.
    pub fn allows(&self, word: &str) -> bool {
        self.list("allow").iter().any(|w| w == word)
    }
}

impl Execution {
    /// Whether `issue` is the one whose opening started this run.
    pub fn opened(&self, issue: u64) -> bool {
        self.run.input.payload.as_ref().is_some_and(|p| {
            matches!(&p.event.detail, Detail::Opened(t) | Detail::Reopened(t)
                if t.number == issue.to_string())
        })
    }
}
