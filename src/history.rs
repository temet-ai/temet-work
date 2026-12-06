//! The answers to history reads the store gave (`notes` of a done issue or a
//! search, `timeline` and `decisions`), kept so a repeat sends no statement.
//! The cache holds at most [`CAP_BYTES`] of answers and lets the least recently
//! read go first. An issue's answers are dropped once a commit holds an event
//! on its stream, a search's once a commit holds a note, and every answer once
//! a prune lets something go. Followed commits invalidate the same issue and
//! search answers as local commits, including a read still in flight.

use std::collections::BTreeMap;

use temet_work_core::ids::IssueId;
use temet_work_core::{Batch, Command, Event, Stream};

/// The most bytes of answers the cache holds.
pub const CAP_BYTES: usize = 4 * 1024 * 1024;

/// What an answer is about, which says what drops it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum About {
    /// One issue's notes, timeline or decisions.
    Issue(IssueId),
    /// A search of every issue's notes.
    Search,
}

impl About {
    /// What `command`'s answer is about; none for a command that is not a
    /// history read.
    pub fn of(command: &Command) -> Option<Self> {
        match command {
            Command::Notes {
                issue: Some(issue), ..
            }
            | Command::Timeline { issue, .. }
            | Command::Decisions { issue, .. } => Some(Self::Issue(issue.clone())),
            Command::Notes { issue: None, .. } => Some(Self::Search),
            _ => None,
        }
    }
}

struct Entry {
    about: About,
    text: String,
    /// The count of reads when it was last read.
    read: u64,
}

/// What a commit of some batches may change in the answers: the issues their
/// events are on, and whether one of them is a note.
#[derive(Debug, Default)]
pub struct Changed {
    issues: std::collections::BTreeSet<IssueId>,
    noted: bool,
}

impl Changed {
    /// What a followed page changes, using its recorded streams even when an
    /// event concerns an agent that this daemon has not loaded.
    #[cfg(feature = "store")]
    pub fn followed(page: &store::contract::Page) -> Self {
        let mut changed = Self::default();
        for row in &page.events {
            if let Stream::Issue(issue) = &row.stream {
                changed.issues.insert(issue.clone());
            }
            changed.noted |= matches!(row.event, Event::NoteWritten { .. });
        }
        changed
    }

    /// What `batches` change.
    pub fn of(batches: &[Batch]) -> Self {
        let mut changed = Self::default();
        for b in batches {
            for (n, (_, e)) in b.events.iter().enumerate() {
                if let Stream::Issue(i) = b.stream_of(n) {
                    changed.issues.insert(i);
                }
                changed.noted |= matches!(e, Event::NoteWritten { .. });
            }
        }
        changed
    }
}

/// The answers, by the command that asked for them.
pub struct Cache {
    cap: usize,
    used: usize,
    reads: u64,
    /// How many times answers were dropped: an answer read from the store
    /// while a drop happened may be older than the drop, and is not kept.
    drops: u64,
    entries: BTreeMap<String, Entry>,
}

impl Default for Cache {
    fn default() -> Self {
        Self::new(CAP_BYTES)
    }
}

/// The key a command's answer is kept under: the whole command, its filters
/// and the page it starts after included.
pub fn key(command: &Command) -> String {
    serde_json::to_string(command).unwrap_or_default()
}

impl Cache {
    /// An empty cache that holds at most `cap` bytes of answers.
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            used: 0,
            reads: 0,
            drops: 0,
            entries: BTreeMap::new(),
        }
    }

    /// The answer kept under `key`, counted as read now.
    pub fn get(&mut self, key: &str) -> Option<String> {
        self.reads += 1;
        let reads = self.reads;
        self.entries.get_mut(key).map(|e| {
            e.read = reads;
            e.text.clone()
        })
    }

    /// The count of drops so far, to give [`Cache::put`] for an answer read
    /// from the store after it.
    pub fn drops(&self) -> u64 {
        self.drops
    }

    /// Keeps `text` under `key`, unless answers were dropped since `drops`
    /// was read, or it is larger than the whole cache. The least recently read
    /// answers go until it fits.
    pub fn put(&mut self, key: String, about: About, text: String, drops: u64) {
        if drops != self.drops || text.len() > self.cap {
            return;
        }
        self.remove(&key);
        self.reads += 1;
        self.used += text.len();
        self.entries.insert(
            key,
            Entry {
                about,
                text,
                read: self.reads,
            },
        );
        while self.used > self.cap {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.read)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.remove(&oldest);
        }
    }

    /// Drops what a commit of batches `changed` may have changed, once it is
    /// kept: the answers about each issue one of their events is on, and
    /// every search when one of them is a note.
    pub fn committed(&mut self, changed: &Changed) {
        if changed.issues.is_empty() && !changed.noted {
            return;
        }
        self.drops += 1;
        let gone: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, e)| match &e.about {
                About::Issue(i) => changed.issues.contains(i),
                About::Search => changed.noted,
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            self.remove(&k);
        }
    }

    /// Drops every answer, after a prune let something go.
    pub fn clear(&mut self) {
        self.drops += 1;
        self.entries.clear();
        self.used = 0;
    }

    /// How many bytes of answers it holds.
    pub fn used(&self) -> usize {
        self.used
    }

    fn remove(&mut self, key: &str) {
        if let Some(e) = self.entries.remove(key) {
            self.used -= e.text.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes_of(key: &str) -> Command {
        Command::Notes {
            issue: Some(IssueId::new("ankh", key)),
            kind: None,
            stage: None,
            search: None,
            project: None,
            after: None,
        }
    }

    #[test]
    fn the_least_recently_read_answer_goes_first_once_the_bytes_are_over_the_cap() {
        let mut cache = Cache::new(10);
        let drops = cache.drops();
        for (k, text) in [("1", "aaaa"), ("2", "bbbb")] {
            let c = notes_of(k);
            cache.put(key(&c), About::of(&c).expect("a read"), text.into(), drops);
        }
        // Reading 1 makes 2 the least recently read.
        assert_eq!(cache.get(&key(&notes_of("1"))).as_deref(), Some("aaaa"));
        let c = notes_of("3");
        cache.put(
            key(&c),
            About::of(&c).expect("a read"),
            "cccc".into(),
            drops,
        );
        assert_eq!(cache.get(&key(&notes_of("2"))), None);
        assert!(cache.get(&key(&notes_of("1"))).is_some());
        assert!(cache.get(&key(&notes_of("3"))).is_some());
        assert_eq!(cache.used(), 8);
        // An answer larger than the whole cache is not kept.
        cache.put("big".into(), About::Search, "x".repeat(11), drops);
        assert_eq!(cache.get("big"), None);
    }

    #[test]
    fn an_answer_read_while_answers_were_dropped_is_not_kept() {
        let mut cache = Cache::default();
        let before = cache.drops();
        cache.clear();
        let c = notes_of("1");
        cache.put(
            key(&c),
            About::Issue(IssueId::new("ankh", "1")),
            "old".into(),
            before,
        );
        assert_eq!(cache.get(&key(&c)), None);
    }
}
