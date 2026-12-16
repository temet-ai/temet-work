//! The issue a schedule opens: what its tracker is asked next and what each answer leads to.
//! A schedule has one issue open at a time, and a create whose answer was lost is looked for
//! before another is sent.

use crate::Event;
use crate::schedule::{Change, Draft, ResultOfRun};
use crate::schedule_run::{Execution, Window};
use serde::{Deserialize, Serialize};

/// How long after a create was sent a tracker's list may still lack its issue.
pub const SETTLE_MS: u64 = 10 * 60_000;

/// What a schedule opened in one tracker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    /// The key of the last issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The create whose answer is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<Sent>,
}

/// A create that may have reached the tracker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    /// The id of the run that sent it, which its marker names.
    pub run: String,
    pub at_ms: u64,
}

/// The issue that decides whether another is opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Last {
    Key(String),
    /// The issue whose text has `marker` as a line, created at `since_ms` or later.
    Marked {
        marker: String,
        since_ms: u64,
    },
}

/// The next call to a run's tracker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Find the last issue's state, then, when none is open, the changes of the window.
    Look {
        last: Option<Last>,
        changes: Option<Window>,
    },
    Create(Draft),
}

/// What a look found of the last issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    Open(String),
    Closed(String),
    /// A whole list has no issue with the marker.
    Absent,
    /// There is no earlier issue.
    Nothing,
    Unknown(String),
}

/// What became of an [`Ask`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Looked {
        last: Option<Last>,
        seen: Seen,
        changes: Result<String, String>,
    },
    Created {
        key: String,
        /// The labels and milestone the tracker did not set.
        left_out: Vec<String>,
    },
    /// Nothing was created.
    Refused(String),
    /// An issue may have been created.
    Lost(String),
}

/// The events an answer leads to, and the next call.
pub type Step = (Vec<Event>, Option<Ask>);

pub fn settles(e: &Execution, tracker: &str, run: &str, key: Option<String>) -> Event {
    e.change(Change::IssueSettled {
        tracker: tracker.to_owned(),
        run: run.to_owned(),
        key,
    })
}

pub fn after(mut events: Vec<Event>, (more, ask): Step) -> Step {
    events.extend(more);
    (events, ask)
}

pub fn failed(e: &Execution, why: String, now: u64) -> Step {
    ended(e, ResultOfRun::Failed(why.into()), now)
}

pub fn ended(e: &Execution, result: ResultOfRun, now: u64) -> Step {
    let mut e = e.clone();
    e.cleaned = true;
    (e.finish(result, now), None)
}
