//! What the loop tells people outside it. [`Notice`] is said once and not kept: an issue
//! that changed stage, a decision an agent recorded. [`Record`] is a condition that waits on
//! a person, kept in its owner's stream under one id from when it began until it clears.

use serde::{Deserialize, Serialize};

use crate::admission::Key;
use crate::ids::{IssueId, ProjectId};
use crate::model::Stage;
use crate::stream::Stream;
use crate::view::WaitKind;

/// The most characters of text a record carries, the cut mark included.
pub const TEXT: usize = 300;

/// One thing to tell people that is not kept.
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
}

impl Notice {
    /// The issue it is about.
    pub fn issue(&self) -> &IssueId {
        match self {
            Self::Stage { issue, .. } | Self::Decision { issue, .. } => issue,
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
        }
    }
}

/// What kind of condition a record tells of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// An agent's terminal did not start.
    StartFailed,
    /// A stage waits for a person.
    StageHeld,
    /// A project's stage file does not read.
    FlowFile,
    /// A line of the Problems list.
    Problem,
    /// A scheduled run failed.
    ScheduleFailed,
    /// A scheduled run was missed.
    ScheduleMissed,
    /// A kind a newer daemon sent.
    #[serde(other)]
    Unknown,
}

impl Kind {
    /// The kind in words.
    pub fn words(self) -> &'static str {
        match self {
            Self::StartFailed => "start failed",
            Self::StageHeld => "stage held",
            Self::FlowFile => "flow file",
            Self::Problem => "problem",
            Self::ScheduleFailed => "schedule failed",
            Self::ScheduleMissed => "schedule missed",
            Self::Unknown => "notice",
        }
    }
}

/// How a scheduled run went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RunOutcome {
    /// It ran and failed.
    Failed,
    /// It did not run when it was due.
    Missed,
}

/// The condition a record is about, the same for every observation of it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Source {
    /// The start of one role's agent, whatever attempt it is at.
    Start(Key),
    /// An issue's wait for a person.
    Held {
        /// The issue.
        issue: IssueId,
        /// What it waits on.
        wait: WaitKind,
        /// The wait's words, for a wait that names a stage.
        at: String,
    },
    /// A pull request only a person merges.
    Merge {
        /// The issue.
        issue: IssueId,
        /// The pull request's repository.
        repo: ProjectId,
        /// Its number.
        number: String,
    },
    /// A project's stage file.
    Flow(ProjectId),
    /// One outcome of one scheduled run.
    Run {
        /// The project.
        project: ProjectId,
        /// The run's number in its project.
        run: u64,
        /// How it went wrong.
        outcome: RunOutcome,
    },
    /// A line of the Problems list, by its key.
    Problem {
        /// Whose problem it is.
        owner: Stream,
        /// The key, without a commit it names.
        key: String,
    },
}

impl Source {
    /// Both ways the scheduled run `run` of `project` can go wrong.
    pub fn of_run(project: &ProjectId, run: u64) -> [Self; 2] {
        [RunOutcome::Missed, RunOutcome::Failed].map(|outcome| Self::Run {
            project: project.clone(),
            run,
            outcome,
        })
    }

    /// The stream whose claimant keeps the record.
    pub fn owner(&self) -> Stream {
        match self {
            Self::Start(key) => key.stream(),
            Self::Held { issue, .. } | Self::Merge { issue, .. } => Stream::Issue(issue.clone()),
            Self::Flow(project) | Self::Run { project, .. } => Stream::Project(project.clone()),
            Self::Problem { owner, .. } => owner.clone(),
        }
    }

    /// The kind of record it makes.
    pub fn kind(&self) -> Kind {
        match self {
            Self::Start(_) => Kind::StartFailed,
            Self::Held { .. } | Self::Merge { .. } => Kind::StageHeld,
            Self::Flow(_) => Kind::FlowFile,
            Self::Run { outcome, .. } => match outcome {
                RunOutcome::Failed => Kind::ScheduleFailed,
                RunOutcome::Missed => Kind::ScheduleMissed,
            },
            Self::Problem { .. } => Kind::Problem,
        }
    }

    /// Whether `new` says what `old` does. The numbers in a problem's line may differ: a
    /// count of failures or the time of the next attempt is no change to tell.
    pub fn says(&self, old: &str, new: &str) -> bool {
        let words = |s: &str| -> String { s.chars().filter(|c| !c.is_ascii_digit()).collect() };
        old == new || (matches!(self, Self::Problem { .. }) && words(old) == words(new))
    }
}

/// One condition told to every front end, from when it began until it clears.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// Its id, never given to another occurrence.
    pub id: String,
    /// What kind of condition it is.
    pub kind: Kind,
    /// The project it is about, if it is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// The issue it is about, if it is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<IssueId>,
    /// What to show: one line of at most [`TEXT`] characters.
    pub text: String,
    /// Its revision, larger after each change.
    pub version: u64,
    /// When it began, in milliseconds since 1970.
    pub began_ms: u64,
    /// When it ended; none while it lasts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
}

/// A record whose condition lasts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Live {
    /// The condition.
    pub source: Source,
    /// The record.
    pub notice: Record,
    /// Whether a person dismissed it: it is hidden until the condition clears.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dismissed: bool,
}

/// What one stream's claimant keeps of notices. The count stays when no record does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owned {
    /// How many records have begun in the stream.
    pub begun: u64,
    /// The records whose condition lasts, dismissed ones included, by when they began.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub live: Vec<Live>,
}

/// One step of a record's life.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    /// The condition appeared.
    Began {
        /// How many records have begun in the stream, this one included.
        begun: u64,
        /// The condition.
        source: Source,
        /// The record.
        notice: Record,
    },
    /// The condition lasts and its text changed.
    Reworded {
        /// The record's id.
        id: String,
        /// The new text.
        text: String,
        /// The version it now has.
        version: u64,
    },
    /// A person hid it until the condition clears.
    Dismissed {
        /// The record's id.
        id: String,
        /// The version it now has.
        version: u64,
    },
    /// The condition cleared.
    Ended {
        /// The record's id.
        id: String,
        /// When, in milliseconds since 1970.
        at_ms: u64,
    },
}

/// `text` as a record carries it: one line, without credentials, of at most [`TEXT`]
/// characters.
pub fn bounded(text: &str) -> String {
    let line = crate::redact::text(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match line.char_indices().nth(TEXT) {
        Some(_) => line.chars().take(TEXT - 1).chain(['…']).collect(),
        None => line,
    }
}

/// A condition as it was just looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observed {
    pub source: Source,
    /// What to say of it; none when it has cleared.
    pub text: Option<String>,
}

impl Observed {
    pub fn seen(source: Source, text: String) -> Self {
        Self {
            source,
            text: Some(text),
        }
    }

    pub fn cleared(source: Source) -> Self {
        Self { source, text: None }
    }
}

/// The id of the `n`th record of `owner`.
pub fn id(owner: &Stream, n: u64) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(format!("{} {}", owner.kind(), owner.key()));
    let name: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("{name}-{n}")
}

/// Whether the problem under `key` is told by a notice of its own kind, or says only that a
/// start is still under way or that a schedule waits.
pub fn told_otherwise(key: &str) -> bool {
    key.starts_with("launch ")
        || key.contains(&format!("'s {} at ", crate::flow::FILE))
        || key.ends_with(crate::schedule::LAST_RUN)
        || key.ends_with(crate::schedule::WAITING)
}

/// Why a command about the record `id` is refused when none lasts.
pub fn no_notice(id: &str) -> String {
    format!("there is no notice {id}: it ended or was dismissed")
}

/// What `temet-work notices` prints of `records`: a line each with the id, version, kind
/// and text, or a JSON array.
pub fn listing<'a>(records: impl Iterator<Item = &'a Record>, json: bool) -> String {
    if json {
        let records: Vec<&Record> = records.collect();
        return serde_json::to_string(&records).unwrap_or_default();
    }
    let lines: String = records
        .map(|r| format!("{} v{} {}: {}\n", r.id, r.version, r.kind.words(), r.text))
        .collect();
    if lines.is_empty() {
        "no notices\n".into()
    } else {
        lines
    }
}
