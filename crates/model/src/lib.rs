//! The values temet-work works with: the objects, events, effects and commands, the settings,
//! and the files a project keeps. It does no I/O, names no tool or service, and holds no UI type.

pub mod accounts;
pub mod activity;
pub mod admission;
pub mod after_merge;
pub mod assign;
pub mod brief;
pub mod capacity;
pub mod cases;
pub mod claims;
pub mod closed;
pub mod command;
pub mod corpus;
pub mod disk;
pub mod effect;
pub mod escalate;
pub mod event;
pub mod experiment;
pub mod files;
pub mod finding;
pub mod fit;
pub mod flow;
pub mod follow;
pub mod handover;
pub mod here;
pub mod history;
pub mod host;
pub mod ids;
pub mod investigation;
pub mod issue_title;
pub mod launch;
pub mod leases;
pub mod lifecycle;
pub mod limit;
pub mod links;
pub mod list;
pub mod listing;
mod loop_steps;
pub mod machine;
pub mod main_red;
pub mod merge_check;
pub mod milestone_run;
pub mod model;
pub mod moves;
pub mod naming;
pub mod notes;
pub mod notice;
pub mod objects;
pub mod offering;
pub mod outage;
pub mod outcome;
pub mod pane;
pub mod placement;
pub mod plans;
pub mod project_reads;
pub mod prompt;
pub mod question;
pub mod quota;
pub mod reading;
pub mod records;
pub mod redact;
pub mod refine;
pub mod replay;
pub mod repository_change;
pub mod resume;
pub mod review_requests;
pub mod runs;
pub mod schedule;
pub mod schedule_issue;
pub mod schedule_milestone;
pub mod schedule_report;
pub mod schedule_run;
pub mod scores;
pub mod search;
pub mod selection;
pub mod sender;
pub mod settings;
pub mod socket;
pub mod stage_check;
pub mod stage_run;
pub mod stages;
pub mod stagetext;
pub mod steps;
pub mod stream;
pub mod summary;
pub mod tell;
pub mod tests_changed;
pub mod text;
pub mod tidy;
pub mod transcript;
pub mod trend;
pub mod trial;
pub mod unheld;
pub mod used;
pub mod variants;
pub mod version;
pub mod view;
pub mod warm;
pub mod wire;
pub mod work;
pub mod work_health;
pub mod workflow;
pub mod world;
pub mod write;

pub use claims::Claims;
pub use command::{At, Command};
pub use effect::Effect;
pub use event::{Event, Verdict};
pub use host::{Batch, Outcome};
pub use objects::{AfterLoad, Changes, Loaded, Object, ObjectKey};
pub use sender::Digest;
pub use stream::Stream;
pub use work::{Due, Note, Wake, Work};

/// An issue's own text, as a part last read it from where the issue comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueText {
    pub meta: Option<pane::IssueMeta>,
    /// Where the text came from and when it was read, in words that follow
    /// "Text of".
    pub from: String,
    /// The text; empty when the issue has none there.
    pub text: String,
}

/// How a part answers a command that reads code or CI (`Part::read`).
pub enum Answer {
    /// The text, made now.
    Now(String),
    /// Blocking work that makes the text, or the reason it could not, which the
    /// daemon runs on a thread of its pool. It holds no part, only what the
    /// read needs.
    Later(Box<dyn FnOnce() -> Result<String, String> + Send>),
    /// The same as a future, which the daemon runs on its runtime, where
    /// waiting on the network holds no thread.
    Future(std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send>>),
}

impl Answer {
    /// The text, making it now for [`Answer::Later`] and [`Answer::Future`].
    pub fn wait(self) -> Result<String, String> {
        match self {
            Self::Now(text) => Ok(text),
            Self::Later(work) => work(),
            Self::Future(future) => work::block_on(future),
        }
    }
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Now(text) => f.debug_tuple("Now").field(text).finish(),
            Self::Later(_) => f.write_str("Later(..)"),
            Self::Future(_) => f.write_str("Future(..)"),
        }
    }
}

/// One kept answer of a part's service (`Part::kept`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    /// What it is, naming its part and service, as `tracker fake`.
    pub kind: String,
    /// Which answer, within its kind: a request's address.
    pub key: String,
    /// The answer as JSON text, with its ETag; none when the part dropped it.
    pub body: Option<String>,
}

pub mod role_choice;
pub mod route;

/// What the tests of this crate and of the core share.
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
