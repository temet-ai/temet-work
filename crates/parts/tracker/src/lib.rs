//! Trackers: where issues and milestones come from, and where comments and
//! closes go back to. This crate holds the [`Tracker`] contract, its [`wire`]
//! types and the schema made from them, and a [`FakeTracker`].

pub mod channel;
mod finding;
mod publish;
mod report;
mod schedule;
mod shared_fake;
pub mod wire;
pub use publish::{Document, LineEdit};
pub use shared_fake::{Lists, SharedTracker};
pub use temet_work_world::schedule_report;
pub use temet_work_world::schedule_report::{Comment, FakeThreads, Item, Recent};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use temet_work_world::ids::{IssueId, MilestoneId, ProjectId};
use temet_work_world::model::{Addresses, Channel as ChannelState, Issue, Stage};
use temet_work_world::settings::Scope;
use temet_work_world::{Due, Effect, Event, IssueText, Note, Outcome, Part, Stream, Work, World};

pub use temet_work_world::pane::{IssueMeta, Label};
pub use temet_work_world::repository_change as feed;
pub use temet_work_world::schedule::{Draft, DraftMilestone};
use temet_work_world::schedule_milestone::OpenIssues;

/// Label names and creation time reported by a tracker that returns a list of names.
pub fn listing_meta(
    labels: Option<&serde_json::Value>,
    created: Option<&serde_json::Value>,
) -> Option<IssueMeta> {
    let opened_ms = created
        .and_then(serde_json::Value::as_str)
        .and_then(|s| s.parse::<jiff::Timestamp>().ok())
        .and_then(|t| u64::try_from(t.as_millisecond()).ok());
    let names = labels.and_then(serde_json::Value::as_array);
    if names.is_none() && opened_ms.is_none() {
        return None;
    }
    Some(IssueMeta {
        opened_ms,
        labels: names
            .into_iter()
            .flatten()
            .filter_map(|l| l.as_str())
            .map(|name| Label {
                name: name.into(),
                colour: String::new(),
            })
            .collect(),
        ..Default::default()
    })
}

pub use channel::{Channel, FakeChannel, Heard, Wake};
pub use temet_work_world::cases::TextFrom;

impl TrackedIssue {
    pub fn observation(&self) -> feed::Listed {
        feed::Listed {
            ticket: feed::Ticket {
                number: self.key.clone(),
                milestone: self.milestone.clone(),
            },
            labels: self
                .meta
                .as_ref()
                .map(|m| m.labels.iter().map(|l| l.name.clone()).collect()),
            created_ms: self.meta.as_ref().and_then(|m| m.opened_ms),
        }
    }
}

/// An issue as a tracker reports it.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct TrackedIssue {
    /// Metadata supplied by the tracker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<temet_work_world::pane::IssueMeta>,
    /// The tracker's key for it (`516`, `ENG-41`).
    pub key: String,
    /// Its title.
    pub title: String,
    /// Its text.
    pub body: String,
    /// Its milestone's title, if any.
    pub milestone: Option<String>,
    /// Keys of the issues it depends on: those its tracker links it as blocked by and,
    /// for a tracker that reads them, those its text names on a line starting "Depends
    /// on". A key of another project is `owner/repo#N`.
    pub depends_on: Vec<String>,
    /// The tracker's order, oldest first.
    pub order: u64,
    /// Whether the tracker marks the issue's author as an outsider.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_outside: bool,
    /// Whether it is closed.
    pub closed: bool,
}

/// A milestone as a tracker reports it.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct TrackedMilestone {
    /// Its title.
    pub title: String,
    /// How many issues in it are open.
    pub open: u64,
    /// Its due date as `YYYY-MM-DD` ([`is_date`]); none when the tracker gives
    /// none.
    pub due: Option<String>,
    /// The tracker's number for it, unique among the milestones the project's issues may take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
}

/// Whether `s` is a date as `YYYY-MM-DD`, the form due dates are kept in.
pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Why a tracker call failed.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum TrackerError {
    NotOffered(String),
    /// No such project or issue.
    NotFound(String),
    /// Signed out, or not allowed.
    Denied(String),
    /// Anything else, as the tracker reported it.
    Other(String),
}

/// What a tracker that reads no single issue answers when asked for one.
fn no_single_read(id: &str) -> TrackerError {
    TrackerError::Other(format!("the {id} tracker reads no single issue"))
}

/// What a tracker that gives a new issue no labels answers when asked for one with some.
pub fn no_new_labels(id: &str) -> TrackerError {
    TrackerError::NotOffered(format!("labels on a new issue in the {id} tracker"))
}

/// What a tracker that keeps no blocked-by links answers when asked to make one.
fn no_links(id: &str) -> TrackerError {
    TrackerError::Other(format!(
        "the {id} tracker cannot link an issue as blocked by another"
    ))
}

impl fmt::Display for TrackerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOffered(what) => write!(f, "{what} not offered"),
            Self::NotFound(what) => write!(f, "not found: {what}"),
            Self::Denied(what) => write!(f, "not allowed: {what}"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for TrackerError {}

/// What a call to a tracker comes back as: a future of its answer. The part
/// runs it on the daemon's runtime, or, for a service whose calls block
/// ([`Tracker::blocks`]), on a thread of the daemon's pool.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = Result<T, TrackerError>> + Send + 'a>>;

/// One tracker, added by a service. `project` is the tracker's own name
/// for the project (`owner/repo`, a Jira key). Its calls take `&self`, so the
/// part makes as many at once as it has work for.
pub trait Tracker: Send + Sync {
    fn plan_issue<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, Document> {
        Box::pin(async move {
            self.issue(project, key)
                .await?
                .map(Document::from)
                .ok_or_else(|| TrackerError::NotFound(key.into()))
        })
    }
    fn add_labels<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        labels: &'a [String],
    ) -> Call<'a, ()> {
        let _ = (project, key, labels);
        Box::pin(async { Err(TrackerError::NotOffered("add_labels".into())) })
    }
    fn unblock<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        let _ = (project, key, on);
        Box::pin(async { Err(TrackerError::NotOffered("unblock".into())) })
    }
    fn plan_block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, bool> {
        let _ = (project, key, on);
        Box::pin(async { Err(TrackerError::NotOffered("plan_block".into())) })
    }
    fn edit_lines<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        document: &'a Document,
        edit: &'a LineEdit,
    ) -> Call<'a, ()> {
        let _ = (project, key, document, edit);
        Box::pin(async { Err(TrackerError::NotOffered("edit_lines".into())) })
    }

    /// When the current rate limit lifts.
    fn held_until_ms(&self) -> Option<u64> {
        None
    }

    /// A short, stable id: the name of the service that adds it (`github`).
    fn id(&self) -> &'static str;

    fn changes(&self) -> feed::Offers {
        feed::Offers::default()
    }

    /// The project's open issues.
    fn issues<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedIssue>>;

    /// The project's open milestones, each with its due date when it has one.
    fn milestones<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedMilestone>>;

    /// The web address of the project's issues, made from its name and the
    /// service's own settings, such as the host it reaches; none when the
    /// service cannot say. It asks the tracker nothing.
    fn address(&self, project: &str) -> Option<String>;

    /// Where one of the project's issues is on the web, as a template in which
    /// `{}` stands for its key; none when the service cannot say. It asks the
    /// tracker nothing.
    fn issue_address(&self, project: &str) -> Option<String> {
        let _ = project;
        None
    }

    /// Whether the issue is closed. An error, `NotFound` among them, when the
    /// tracker cannot say.
    fn closed<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, bool>;

    /// One issue as the tracker has it, open or closed; none when the
    /// project has no issue `key`. A tracker that reads no single issue says
    /// so as an error.
    fn issue<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, Option<TrackedIssue>> {
        let _ = (project, key);
        Box::pin(async move { Err(no_single_read(self.id())) })
    }

    /// Issue `key`'s text as it stood at `at_ms` (0 when not known): [`TextFrom::Merge`]
    /// from the edit history, else [`TextFrom::Now`]; this default reads the text now
    /// through [`Tracker::issue`]. An error, `NotFound` among them, when it cannot be read.
    fn issue_text_at<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        at_ms: u64,
    ) -> Call<'a, (String, TextFrom)> {
        let _ = at_ms;
        Box::pin(async move {
            match self.issue(project, key).await? {
                Some(read) => Ok((read.body, TextFrom::Now)),
                None => Err(TrackerError::NotFound(format!("issue {key} of {project}"))),
            }
        })
    }

    /// Adds a comment to an issue.
    fn comment<'a>(&'a self, project: &'a str, key: &'a str, text: &'a str) -> Call<'a, ()>;

    /// Adds a comment to an issue and gives the id the service has for it. One that cannot say
    /// answers that it is not offered.
    fn post_comment<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        text: &'a str,
    ) -> Call<'a, String> {
        let _ = (project, key, text);
        Box::pin(std::future::ready(Err(TrackerError::NotOffered(
            "post_comment".into(),
        ))))
    }

    /// The comments on an issue that this account wrote and that have `marker` as a line of
    /// their own, or with `id` that one comment, if it is there. It reads at most four pages
    /// of a hundred, and fails when an issue has more.
    fn find_comments<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<Comment>> {
        let _ = (project, key, marker, id);
        Box::pin(std::future::ready(Err(TrackerError::NotOffered(
            "find_comments".into(),
        ))))
    }

    /// Replaces the text of the comment `id` of an issue. `NotFound` when the comment is not
    /// there.
    fn edit_comment<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        id: &'a str,
        text: &'a str,
    ) -> Call<'a, ()> {
        let _ = (project, key, id, text);
        Box::pin(std::future::ready(Err(TrackerError::NotOffered(
            "edit_comment".into(),
        ))))
    }

    /// The issues made at or after `since_ms`, open and closed, newest first, in at most
    /// four pages of a hundred.
    fn recent<'a>(&'a self, project: &'a str, since_ms: u64) -> Call<'a, Recent> {
        let _ = (project, since_ms);
        Box::pin(std::future::ready(Err(TrackerError::NotOffered(
            "recent".into(),
        ))))
    }

    /// Closes an issue; one already closed counts as closed. When a close is
    /// refused, the tracker part asks [`Tracker::closed`] and counts a closed
    /// issue as done.
    fn close<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()>;

    /// Reopens a closed issue, so the tracker lists it as open again. One
    /// already open counts as reopened.
    fn reopen<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()>;

    /// Gives an issue a new title, for a person's refine. An error, `NotFound`
    /// among them, when the tracker has no such issue or refuses the title.
    fn retitle<'a>(&'a self, project: &'a str, key: &'a str, title: &'a str) -> Call<'a, ()>;

    /// Links issue `key` as blocked by `on` (a key of the project, or `owner/repo#N`), after
    /// which `key` lists `on` in its [`TrackedIssue::depends_on`]. A link it already has counts
    /// as made; a tracker that keeps no such links says so as an error.
    fn block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        let _ = (project, key, on);
        Box::pin(async move { Err(no_links(self.id())) })
    }

    /// Whether it links issues with [`Tracker::block`]. One that does not
    /// reads what an issue waits for from a "Depends on" line in its text, so
    /// a filed issue's dependencies go there. It asks the tracker nothing.
    fn links(&self) -> bool {
        false
    }

    /// Files a new open issue in the project, in `milestone` when one is named,
    /// and returns it as the tracker will list it.
    fn create<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
    ) -> Call<'a, TrackedIssue>;

    /// Whether a new issue can be given labels.
    fn sets_labels(&self) -> bool {
        false
    }

    /// Creates an issue with the requested labels where supported.
    fn create_labelled<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
        _labels: &'a [String],
    ) -> Call<'a, TrackedIssue> {
        self.create(project, title, body, milestone)
    }

    /// Files a new open issue with its labels and milestone in one call, and returns it with
    /// the labels and milestone it got. What the tracker cannot set is refused before the call.
    fn open<'a>(&'a self, project: &'a str, draft: &'a Draft) -> Call<'a, TrackedIssue> {
        Box::pin(async move {
            if !draft.labels.is_empty() && !self.sets_labels() {
                return Err(no_new_labels(self.id()));
            }
            let milestone = draft.milestone.as_ref().map(|m| m.title.as_str());
            let (title, body) = (&draft.title, &draft.body);
            self.create_labelled(project, title, body, milestone, &draft.labels)
                .await
        })
    }

    /// Where the service hears, without asking, that a project's issues or
    /// milestones changed ([`channel`]); none for a service that has no such
    /// channel. The part asks for it once, when the service is added.
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        None
    }

    /// Whether its calls block the thread that polls them, as a service that
    /// runs a program per call does ([`Blocked`]): the part then runs them on a
    /// thread of the daemon's pool, not on its runtime.
    fn blocks(&self) -> bool {
        false
    }

    /// The answers it keeps with their ETags that it kept or dropped since
    /// the last call, by address: a kept one as text, a dropped one as none,
    /// for the daemon to store and seed back ([`Tracker::seed`]).
    fn kept(&self) -> Vec<(String, Option<String>)> {
        Vec::new()
    }

    /// Keeps the answers [`Tracker::kept`] gave, so its next reads of them
    /// are conditional.
    fn seed(&self, kept: &[(String, String)]) {
        let _ = kept;
    }
}

/// A tracker whose calls block, as one that runs a program for each and
/// waits on it. The part holds it in a [`Blocked`], which makes one call at a
/// time, on a thread of the daemon's pool. Each call is [`Tracker`]'s.
pub trait BlockingTracker: Send {
    fn plan_issue(&mut self, project: &str, key: &str) -> Result<Document, TrackerError> {
        self.issue(project, key)?
            .map(Document::from)
            .ok_or_else(|| TrackerError::NotFound(key.into()))
    }
    fn add_labels(
        &mut self,
        project: &str,
        key: &str,
        labels: &[String],
    ) -> Result<(), TrackerError> {
        let _ = (project, key, labels);
        Err(TrackerError::NotOffered("add_labels".into()))
    }
    fn unblock(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        let _ = (project, key, on);
        Err(TrackerError::NotOffered("unblock".into()))
    }
    fn plan_block(&mut self, project: &str, key: &str, on: &str) -> Result<bool, TrackerError> {
        let _ = (project, key, on);
        Err(TrackerError::NotOffered("plan_block".into()))
    }
    fn edit_lines(
        &mut self,
        project: &str,
        key: &str,
        document: &Document,
        edit: &LineEdit,
    ) -> Result<(), TrackerError> {
        let _ = (project, key, document, edit);
        Err(TrackerError::NotOffered("edit_lines".into()))
    }

    /// A short, stable id: the name of the service that adds it (`github`).
    fn id(&self) -> &'static str;

    fn changes(&self) -> feed::Offers {
        feed::Offers::default()
    }

    /// The project's open issues.
    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError>;

    /// The project's open milestones, each with its due date when it has one.
    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError>;

    /// The web address of the project's issues, made from its name and the
    /// service's own settings, such as the host it reaches; none when the
    /// service cannot say. It asks the tracker nothing.
    fn address(&self, project: &str) -> Option<String>;

    /// Where one of the project's issues is on the web, as a template in which
    /// `{}` stands for its key; none when the service cannot say. It asks the
    /// tracker nothing.
    fn issue_address(&self, project: &str) -> Option<String> {
        let _ = project;
        None
    }

    /// Whether the issue is closed. An error, `NotFound` among them, when the
    /// tracker cannot say.
    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError>;

    /// One issue as the tracker has it, open or closed; none when the
    /// project has no issue `key`. A tracker that reads no single issue says
    /// so as an error.
    fn issue(&mut self, project: &str, key: &str) -> Result<Option<TrackedIssue>, TrackerError> {
        let _ = (project, key);
        Err(no_single_read(self.id()))
    }

    /// Adds a comment to an issue.
    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError>;
    /// As [`Tracker::post_comment`].
    fn post_comment(
        &mut self,
        project: &str,
        key: &str,
        text: &str,
    ) -> Result<String, TrackerError> {
        let _ = (project, key, text);
        Err(TrackerError::NotOffered("post_comment".into()))
    }
    /// As [`Tracker::find_comments`].
    fn find_comments(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, TrackerError> {
        let _ = (project, key, marker, id);
        Err(TrackerError::NotOffered("find_comments".into()))
    }
    /// As [`Tracker::edit_comment`].
    fn edit_comment(
        &mut self,
        project: &str,
        key: &str,
        id: &str,
        text: &str,
    ) -> Result<(), TrackerError> {
        let _ = (project, key, id, text);
        Err(TrackerError::NotOffered("edit_comment".into()))
    }
    /// As [`Tracker::recent`].
    fn recent(&mut self, project: &str, since_ms: u64) -> Result<Recent, TrackerError> {
        let _ = (project, since_ms);
        Err(TrackerError::NotOffered("recent".into()))
    }

    /// As [`Tracker::kept`].
    fn kept(&mut self) -> Vec<(String, Option<String>)> {
        Vec::new()
    }

    /// As [`Tracker::seed`].
    fn seed(&mut self, kept: &[(String, String)]) {
        let _ = kept;
    }

    /// Closes an issue; one already closed counts as closed. When a close is
    /// refused, the tracker part asks [`BlockingTracker::closed`] and counts a
    /// closed issue as done.
    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError>;

    /// Reopens a closed issue, so the tracker lists it as open again. One
    /// already open counts as reopened.
    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError>;

    /// Gives an issue a new title, for a person's refine. An error, `NotFound`
    /// among them, when the tracker has no such issue or refuses the title.
    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError>;

    /// As [`Tracker::block`].
    fn block(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        let _ = (project, key, on);
        Err(no_links(self.id()))
    }

    fn sets_labels(&self) -> bool {
        false
    }

    fn create_labelled(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
        _labels: &[String],
    ) -> Result<TrackedIssue, TrackerError> {
        self.create(project, title, body, milestone)
    }

    /// As [`Tracker::open`].
    fn open(&mut self, project: &str, draft: &Draft) -> Result<TrackedIssue, TrackerError> {
        if !draft.labels.is_empty() && !self.sets_labels() {
            return Err(no_new_labels(self.id()));
        }
        let milestone = draft.milestone.as_ref().map(|m| m.title.as_str());
        let (title, body) = (&draft.title, &draft.body);
        self.create_labelled(project, title, body, milestone, &draft.labels)
    }

    /// As [`Tracker::links`].
    fn links(&self) -> bool {
        false
    }

    /// Files a new open issue in the project, in `milestone` when one is named,
    /// and returns it as the tracker will list it.
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError>;

    /// Where the service hears, without asking, that a project's issues or
    /// milestones changed ([`channel`]); none for a service that has no such
    /// channel. The part asks for it once, when the service is added.
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        None
    }
}

impl<T: BlockingTracker + ?Sized> BlockingTracker for Box<T> {
    fn post_comment(
        &mut self,
        project: &str,
        key: &str,
        text: &str,
    ) -> Result<String, TrackerError> {
        (**self).post_comment(project, key, text)
    }
    fn find_comments(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, TrackerError> {
        (**self).find_comments(project, key, marker, id)
    }
    fn edit_comment(
        &mut self,
        project: &str,
        key: &str,
        id: &str,
        text: &str,
    ) -> Result<(), TrackerError> {
        (**self).edit_comment(project, key, id, text)
    }
    fn recent(&mut self, project: &str, since_ms: u64) -> Result<Recent, TrackerError> {
        (**self).recent(project, since_ms)
    }
    fn id(&self) -> &'static str {
        (**self).id()
    }
    fn changes(&self) -> feed::Offers {
        (**self).changes()
    }
    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        (**self).issues(project)
    }
    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        (**self).milestones(project)
    }
    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        (**self).closed(project, key)
    }
    fn issue(&mut self, project: &str, key: &str) -> Result<Option<TrackedIssue>, TrackerError> {
        (**self).issue(project, key)
    }
    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
        (**self).comment(project, key, text)
    }
    fn kept(&mut self) -> Vec<(String, Option<String>)> {
        (**self).kept()
    }
    fn seed(&mut self, kept: &[(String, String)]) {
        (**self).seed(kept);
    }
    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        (**self).close(project, key)
    }
    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        (**self).reopen(project, key)
    }
    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
        (**self).retitle(project, key, title)
    }
    fn block(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        (**self).block(project, key, on)
    }
    fn plan_issue(&mut self, project: &str, key: &str) -> Result<Document, TrackerError> {
        (**self).plan_issue(project, key)
    }
    fn add_labels(
        &mut self,
        project: &str,
        key: &str,
        labels: &[String],
    ) -> Result<(), TrackerError> {
        (**self).add_labels(project, key, labels)
    }
    fn unblock(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        (**self).unblock(project, key, on)
    }
    fn plan_block(&mut self, project: &str, key: &str, on: &str) -> Result<bool, TrackerError> {
        (**self).plan_block(project, key, on)
    }
    fn edit_lines(
        &mut self,
        project: &str,
        key: &str,
        document: &Document,
        edit: &LineEdit,
    ) -> Result<(), TrackerError> {
        (**self).edit_lines(project, key, document, edit)
    }
    fn links(&self) -> bool {
        (**self).links()
    }
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        (**self).create(project, title, body, milestone)
    }
    fn sets_labels(&self) -> bool {
        (**self).sets_labels()
    }
    fn open(&mut self, project: &str, draft: &Draft) -> Result<TrackedIssue, TrackerError> {
        (**self).open(project, draft)
    }
    fn create_labelled(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
        labels: &[String],
    ) -> Result<TrackedIssue, TrackerError> {
        (**self).create_labelled(project, title, body, milestone, labels)
    }
    fn address(&self, project: &str) -> Option<String> {
        (**self).address(project)
    }
    fn issue_address(&self, project: &str) -> Option<String> {
        (**self).issue_address(project)
    }
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        (**self).channel()
    }
}

impl<T: BlockingTracker + ?Sized> BlockingTracker for &mut T {
    fn post_comment(
        &mut self,
        project: &str,
        key: &str,
        text: &str,
    ) -> Result<String, TrackerError> {
        (**self).post_comment(project, key, text)
    }
    fn find_comments(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, TrackerError> {
        (**self).find_comments(project, key, marker, id)
    }
    fn edit_comment(
        &mut self,
        project: &str,
        key: &str,
        id: &str,
        text: &str,
    ) -> Result<(), TrackerError> {
        (**self).edit_comment(project, key, id, text)
    }
    fn recent(&mut self, project: &str, since_ms: u64) -> Result<Recent, TrackerError> {
        (**self).recent(project, since_ms)
    }
    fn id(&self) -> &'static str {
        (**self).id()
    }
    fn changes(&self) -> feed::Offers {
        (**self).changes()
    }
    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        (**self).issues(project)
    }
    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        (**self).milestones(project)
    }
    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        (**self).closed(project, key)
    }
    fn issue(&mut self, project: &str, key: &str) -> Result<Option<TrackedIssue>, TrackerError> {
        (**self).issue(project, key)
    }
    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
        (**self).comment(project, key, text)
    }
    fn kept(&mut self) -> Vec<(String, Option<String>)> {
        (**self).kept()
    }
    fn seed(&mut self, kept: &[(String, String)]) {
        (**self).seed(kept);
    }
    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        (**self).close(project, key)
    }
    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        (**self).reopen(project, key)
    }
    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
        (**self).retitle(project, key, title)
    }
    fn block(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        (**self).block(project, key, on)
    }
    fn plan_issue(&mut self, project: &str, key: &str) -> Result<Document, TrackerError> {
        (**self).plan_issue(project, key)
    }
    fn add_labels(
        &mut self,
        project: &str,
        key: &str,
        labels: &[String],
    ) -> Result<(), TrackerError> {
        (**self).add_labels(project, key, labels)
    }
    fn unblock(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        (**self).unblock(project, key, on)
    }
    fn plan_block(&mut self, project: &str, key: &str, on: &str) -> Result<bool, TrackerError> {
        (**self).plan_block(project, key, on)
    }
    fn edit_lines(
        &mut self,
        project: &str,
        key: &str,
        document: &Document,
        edit: &LineEdit,
    ) -> Result<(), TrackerError> {
        (**self).edit_lines(project, key, document, edit)
    }
    fn links(&self) -> bool {
        (**self).links()
    }
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        (**self).create(project, title, body, milestone)
    }
    fn sets_labels(&self) -> bool {
        (**self).sets_labels()
    }
    fn open(&mut self, project: &str, draft: &Draft) -> Result<TrackedIssue, TrackerError> {
        (**self).open(project, draft)
    }
    fn create_labelled(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
        labels: &[String],
    ) -> Result<TrackedIssue, TrackerError> {
        (**self).create_labelled(project, title, body, milestone, labels)
    }
    fn address(&self, project: &str) -> Option<String> {
        (**self).address(project)
    }
    fn issue_address(&self, project: &str) -> Option<String> {
        (**self).issue_address(project)
    }
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        (**self).channel()
    }
}

/// A [`BlockingTracker`] as a [`Tracker`]: one call at a time, each made when
/// its future is first polled, which the part does on a thread of the daemon's
/// pool ([`Tracker::blocks`]).
pub struct Blocked<T> {
    changes: feed::Offers,
    tracker: Mutex<T>,
    id: &'static str,
    links: bool,
    sets_labels: bool,
    channel: Option<Arc<dyn Channel>>,
}

impl<T: BlockingTracker> Blocked<T> {
    /// `tracker`, made one call at a time.
    pub fn new(tracker: T) -> Self {
        Self {
            id: tracker.id(),
            changes: tracker.changes(),
            links: tracker.links(),
            sets_labels: tracker.sets_labels(),
            channel: tracker.channel(),
            tracker: Mutex::new(tracker),
        }
    }

    fn now<R>(&self, f: impl FnOnce(&mut T) -> Result<R, TrackerError>) -> Result<R, TrackerError> {
        f(&mut self.tracker.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl<T: BlockingTracker> Tracker for Blocked<T> {
    fn changes(&self) -> feed::Offers {
        self.changes
    }
    fn id(&self) -> &'static str {
        self.id
    }

    fn issues<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedIssue>> {
        Box::pin(async move { self.now(|t| t.issues(project)) })
    }

    fn milestones<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedMilestone>> {
        Box::pin(async move { self.now(|t| t.milestones(project)) })
    }

    /// None while a call holds the tracker, so the daemon's loop never waits
    /// on one: the part asks again later.
    fn address(&self, project: &str) -> Option<String> {
        self.tracker.try_lock().ok()?.address(project)
    }

    /// None while a call holds the tracker, as [`Tracker::address`].
    fn issue_address(&self, project: &str) -> Option<String> {
        self.tracker.try_lock().ok()?.issue_address(project)
    }

    fn closed<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, bool> {
        Box::pin(async move { self.now(|t| t.closed(project, key)) })
    }

    fn issue<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, Option<TrackedIssue>> {
        Box::pin(async move { self.now(|t| t.issue(project, key)) })
    }

    fn comment<'a>(&'a self, project: &'a str, key: &'a str, text: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.comment(project, key, text)) })
    }

    fn post_comment<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        text: &'a str,
    ) -> Call<'a, String> {
        Box::pin(async move { self.now(|t| t.post_comment(project, key, text)) })
    }

    fn find_comments<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<Comment>> {
        Box::pin(async move { self.now(|t| t.find_comments(project, key, marker, id)) })
    }

    fn edit_comment<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        id: &'a str,
        text: &'a str,
    ) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.edit_comment(project, key, id, text)) })
    }

    fn recent<'a>(&'a self, project: &'a str, since_ms: u64) -> Call<'a, Recent> {
        Box::pin(async move { self.now(|t| t.recent(project, since_ms)) })
    }

    fn close<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.close(project, key)) })
    }

    fn reopen<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.reopen(project, key)) })
    }

    fn retitle<'a>(&'a self, project: &'a str, key: &'a str, title: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.retitle(project, key, title)) })
    }

    fn block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.block(project, key, on)) })
    }

    fn plan_issue<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, Document> {
        Box::pin(async move { self.now(|t| t.plan_issue(project, key)) })
    }
    fn add_labels<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        labels: &'a [String],
    ) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.add_labels(project, key, labels)) })
    }
    fn unblock<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.unblock(project, key, on)) })
    }
    fn plan_block<'a>(&'a self, project: &'a str, key: &'a str, on: &'a str) -> Call<'a, bool> {
        Box::pin(async move { self.now(|t| t.plan_block(project, key, on)) })
    }
    fn edit_lines<'a>(
        &'a self,
        project: &'a str,
        key: &'a str,
        document: &'a Document,
        edit: &'a LineEdit,
    ) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.edit_lines(project, key, document, edit)) })
    }
    fn links(&self) -> bool {
        self.links
    }

    fn create<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
    ) -> Call<'a, TrackedIssue> {
        Box::pin(async move { self.now(|t| t.create(project, title, body, milestone)) })
    }

    fn sets_labels(&self) -> bool {
        self.sets_labels
    }

    fn create_labelled<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
        labels: &'a [String],
    ) -> Call<'a, TrackedIssue> {
        Box::pin(
            async move { self.now(|t| t.create_labelled(project, title, body, milestone, labels)) },
        )
    }

    fn open<'a>(&'a self, project: &'a str, draft: &'a Draft) -> Call<'a, TrackedIssue> {
        Box::pin(async move { self.now(|t| t.open(project, draft)) })
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.channel.clone()
    }

    fn blocks(&self) -> bool {
        true
    }

    /// None while a call holds the tracker; what it kept meanwhile is given
    /// at the next call.
    fn kept(&self) -> Vec<(String, Option<String>)> {
        self.tracker
            .try_lock()
            .map(|mut t| t.kept())
            .unwrap_or_default()
    }

    fn seed(&self, kept: &[(String, String)]) {
        self.now(|t| {
            t.seed(kept);
            Ok(())
        })
        .ok();
    }
}

/// The keys an issue's text says it depends on: on each line that starts with
/// "Depends on" (any case, then any colon or bold marks), every `#123`,
/// `KEY-123`, `other#12` or `owner/repo#12` before the line's reason, if any.
pub fn depends_on(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim_start_matches(|c: char| c.is_whitespace() || c == '-' || c == '*');
        if !trimmed.to_lowercase().starts_with("depends on") {
            continue;
        }
        let keys = trimmed["depends on".len()..]
            .trim_start_matches(|c: char| c == ':' || c == '*' || c.is_whitespace());
        let keys = keys.find(['(', ':']).map_or(keys, |at| &keys[..at]);
        for word in keys.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
            let word = word.trim_end_matches('.');
            if names_elsewhere(word) {
                out.push(word.to_string());
                continue;
            }
            for word in word.split('.') {
                let key = word.trim_start_matches('#');
                let is_number = !key.is_empty() && key.chars().all(|c| c.is_ascii_digit());
                let is_jira = key.split_once('-').is_some_and(|(p, n)| {
                    !p.is_empty()
                        && p.chars().all(|c| c.is_ascii_uppercase())
                        && !n.is_empty()
                        && n.chars().all(|c| c.is_ascii_digit())
                });
                if (word.starts_with('#') && is_number) || is_jira {
                    out.push(key.to_string());
                } else if names_elsewhere(word) {
                    out.push(word.to_string());
                }
            }
        }
    }
    out
}

/// Whether `word` is `other#12` or `owner/repo#12`.
fn names_elsewhere(word: &str) -> bool {
    word.split_once('#').is_some_and(|(p, n)| {
        !p.is_empty()
            && !p.ends_with('.')
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
            && !n.is_empty()
            && n.chars().all(|c| c.is_ascii_digit())
    })
}

/// A tracker in memory, for tests.
pub struct FakeTracker {
    pub mutations: Vec<String>,
    pub single_reads: usize,
    /// Its id.
    pub id: &'static str,
    /// Issues by project.
    pub issues: Vec<(String, TrackedIssue)>,
    /// Milestones by project.
    pub milestones: Vec<(String, TrackedMilestone)>,
    /// Comments added, as (project, key, text).
    pub comments: Vec<(String, String, String)>,
    /// Close calls, as (project, key).
    pub closes: Vec<(String, String)>,
    /// Open issues its list of a project leaves out, as (project, key), as
    /// GitHub's leaves out an open pull request; asked about, each is open.
    pub unlisted: Vec<(String, String)>,
    /// Titles its list still gives issues after a retitle, as (project, key,
    /// title), as Jira's search does for a while after a write.
    pub stale_titles: Vec<(String, String, String)>,
    /// The channel it hears changes on, when a test gives it one.
    pub channel: Option<Arc<FakeChannel>>,
    /// While set, a close is refused with this reason and changes nothing, as
    /// GitHub refuses one with a 422.
    pub refuse_close: Option<String>,
    /// While set, a comment comes back with this error. One that says [`TrackerError::Other`]
    /// is added all the same, as when its answer is lost.
    pub refuse_comment: Option<TrackerError>,
    /// The ETag it gave each project's list, as a service keeps it, and the
    /// projects whose ETag changed since [`BlockingTracker::kept`] last asked.
    pub etags: BTreeMap<String, String>,
    /// The projects whose ETag it has not yet given.
    pub changed: Vec<String>,
    /// How many lists it was asked for with an ETag it had kept, as a
    /// conditional request.
    pub conditional: Arc<std::sync::atomic::AtomicUsize>,
    /// Whether it links issues, as GitHub does; when not, as GitLab, it reads
    /// what an issue waits for from its text only, and refuses a link.
    pub links: bool,
    pub plan_issue_gate: Option<(Arc<std::sync::Barrier>, Arc<std::sync::Barrier>)>,
    /// The comments it keeps by id, which a test shares.
    pub threads: Arc<Mutex<FakeThreads>>,
    /// A line a person adds just before the next line edit, which then reads the
    /// text afresh, as an extension does.
    pub line_before_edit: Option<String>,
    /// Each call to [`Tracker::open`] that reached it, as GitHub's log of creates.
    pub drafts: Vec<Draft>,
    /// Whether a new issue takes labels.
    pub labels_new: bool,
    /// Whether a new issue loses its labels and milestone, as GitHub's does for a caller who
    /// may not set them.
    pub drops_metadata: bool,
    /// Why the answer of the next create is lost, after the issue is made.
    pub lose_answer: Option<String>,
}

impl Default for FakeTracker {
    fn default() -> Self {
        Self::named("fake")
    }
}

impl FakeTracker {
    /// A fake tracker with the given id.
    pub fn named(id: &'static str) -> Self {
        Self {
            id,
            mutations: Vec::new(),
            single_reads: 0,
            issues: Vec::new(),
            milestones: Vec::new(),
            comments: Vec::new(),
            closes: Vec::new(),
            unlisted: Vec::new(),
            stale_titles: Vec::new(),
            channel: None,
            refuse_close: None,
            refuse_comment: None,
            etags: BTreeMap::new(),
            changed: Vec::new(),
            conditional: Arc::default(),
            links: true,
            plan_issue_gate: None,
            threads: Arc::default(),
            line_before_edit: None,
            drafts: Vec::new(),
            labels_new: false,
            drops_metadata: false,
            lose_answer: None,
        }
    }
}

impl FakeTracker {
    fn find_issue(&mut self, project: &str, key: &str) -> Result<&mut TrackedIssue, TrackerError> {
        self.issues
            .iter_mut()
            .find(|(p, i)| p == project && i.key == key)
            .map(|(_, i)| i)
            .ok_or_else(|| TrackerError::NotFound(key.into()))
    }
}

impl FakeTracker {
    fn conversation(&self) -> std::sync::MutexGuard<'_, FakeThreads> {
        self.threads.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl BlockingTracker for FakeTracker {
    fn post_comment(
        &mut self,
        project: &str,
        key: &str,
        text: &str,
    ) -> Result<String, TrackerError> {
        self.find_issue(project, key)?;
        Ok(self.conversation().create(project, key, text)?)
    }
    fn find_comments(
        &mut self,
        project: &str,
        key: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, TrackerError> {
        self.find_issue(project, key)?;
        Ok(self.conversation().find(project, key, marker, id))
    }
    fn edit_comment(
        &mut self,
        project: &str,
        key: &str,
        id: &str,
        text: &str,
    ) -> Result<(), TrackerError> {
        Ok(self.conversation().edit(project, key, id, text)?)
    }
    fn recent(&mut self, project: &str, since_ms: u64) -> Result<Recent, TrackerError> {
        let _ = (project, since_ms);
        let mut threads = self.conversation();
        threads.calls.push("recent");
        Ok(threads.recent.clone())
    }
    fn plan_issue(&mut self, project: &str, key: &str) -> Result<Document, TrackerError> {
        if let Some((started, release)) = self.plan_issue_gate.take() {
            started.wait();
            release.wait();
        }
        <Self as BlockingTracker>::issue(self, project, key)?
            .map(Document::from)
            .ok_or_else(|| TrackerError::NotFound(key.into()))
    }

    fn add_labels(
        &mut self,
        project: &str,
        key: &str,
        labels: &[String],
    ) -> Result<(), TrackerError> {
        self.mutations.push(format!("labels {key}"));
        let current = &mut self
            .find_issue(project, key)?
            .meta
            .get_or_insert_with(Default::default)
            .labels;
        for name in labels {
            if !current.iter().any(|l| &l.name == name) {
                current.push(Label {
                    name: name.clone(),
                    colour: String::new(),
                });
            }
        }
        Ok(())
    }
    fn edit_lines(
        &mut self,
        project: &str,
        key: &str,
        document: &Document,
        edit: &LineEdit,
    ) -> Result<(), TrackerError> {
        let links = self.links;
        let person = self.line_before_edit.take();
        let issue = self.find_issue(project, key)?;
        if let Some(line) = person {
            issue.body = format!("{}\n{line}", issue.body);
        } else if issue.body != document.issue.body {
            return Err(TrackerError::Other("description changed".into()));
        }
        issue.body = edit.apply(&issue.body)?;
        if !links {
            issue.depends_on = depends_on(&issue.body);
        }
        self.mutations.push(format!("edit {key}"));
        Ok(())
    }
    fn plan_block(&mut self, project: &str, key: &str, on: &str) -> Result<bool, TrackerError> {
        if self
            .find_issue(project, key)?
            .depends_on
            .iter()
            .any(|k| k == on)
        {
            return Ok(false);
        }
        self.block(project, key, on)?;
        self.mutations.push(format!("block {key} {on}"));
        Ok(true)
    }
    fn unblock(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        if !self.links {
            return Err(TrackerError::NotOffered("unblock".into()));
        }
        self.find_issue(project, key)?
            .depends_on
            .retain(|k| k != on);
        self.mutations.push(format!("unblock {key} {on}"));
        Ok(())
    }
    fn changes(&self) -> feed::Offers {
        feed::Offers {
            reads: feed::ISSUES,
            channel: feed::ISSUES,
        }
    }
    fn id(&self) -> &'static str {
        self.id
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.channel.clone().map(|c| c as Arc<dyn Channel>)
    }

    fn kept(&mut self) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut self.changed)
            .into_iter()
            .map(|p| {
                let etag = self.etags.get(&p).cloned();
                (p, etag)
            })
            .collect()
    }

    fn seed(&mut self, kept: &[(String, String)]) {
        self.etags.extend(kept.iter().cloned());
    }

    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        let known = self.issues.iter().any(|(p, _)| p == project)
            || self.milestones.iter().any(|(p, _)| p == project);
        if !known {
            return Err(TrackerError::NotFound(project.to_string()));
        }
        if self.etags.contains_key(project) {
            self.conditional
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        } else {
            self.etags.insert(project.to_string(), "\"1\"".to_string());
            self.changed.push(project.to_string());
        }
        Ok(self
            .issues
            .iter()
            .filter(|(p, i)| p == project && !i.closed)
            .filter(|(p, i)| !self.unlisted.contains(&(p.clone(), i.key.clone())))
            .map(|(p, i)| {
                let stale = self
                    .stale_titles
                    .iter()
                    .find(|(sp, key, _)| sp == p && key == &i.key);
                TrackedIssue {
                    title: stale.map_or_else(|| i.title.clone(), |(_, _, t)| t.clone()),
                    ..i.clone()
                }
            })
            .collect())
    }

    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        Ok(self
            .milestones
            .iter()
            .filter(|(p, _)| p == project)
            .map(|(_, m)| m.clone())
            .collect())
    }

    fn address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}.example.com/{project}/issues", self.id))
    }

    fn issue_address(&self, project: &str) -> Option<String> {
        Some(format!(
            "https://{}.example.com/{project}/issues/{{}}",
            self.id
        ))
    }

    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        self.issues
            .iter()
            .find(|(p, i)| p == project && i.key == key)
            .map(|(_, i)| i.closed)
            .ok_or_else(|| TrackerError::NotFound(format!("{project}#{key}")))
    }

    fn issue(&mut self, project: &str, key: &str) -> Result<Option<TrackedIssue>, TrackerError> {
        self.single_reads += 1;
        if !self.issues.iter().any(|(p, _)| p == project) {
            return Err(TrackerError::NotFound(project.to_string()));
        }
        Ok(self
            .issues
            .iter()
            .find(|(p, i)| p == project && i.key == key)
            .map(|(_, i)| i.clone()))
    }

    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
        if !self
            .issues
            .iter()
            .any(|(p, i)| p == project && i.key == key)
        {
            return Err(TrackerError::NotFound(format!("{project}#{key}")));
        }
        if let Some(e) = &self.refuse_comment
            && !matches!(e, TrackerError::Other(_))
        {
            return Err(e.clone());
        }
        self.comments
            .push((project.into(), key.into(), text.into()));
        self.refuse_comment.clone().map_or(Ok(()), Err)
    }

    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        self.closes.push((project.into(), key.into()));
        if let Some(why) = &self.refuse_close {
            return Err(TrackerError::Other(why.clone()));
        }
        let issue = self
            .issues
            .iter_mut()
            .find(|(p, i)| p == project && i.key == key)
            .ok_or_else(|| TrackerError::NotFound(format!("{project}#{key}")))?;
        issue.1.closed = true;
        Ok(())
    }

    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        let issue = self
            .issues
            .iter_mut()
            .find(|(p, i)| p == project && i.key == key)
            .ok_or_else(|| TrackerError::NotFound(format!("{project}#{key}")))?;
        issue.1.closed = false;
        Ok(())
    }

    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
        let issue = self
            .issues
            .iter_mut()
            .find(|(p, i)| p == project && i.key == key)
            .ok_or_else(|| TrackerError::NotFound(format!("{project}#{key}")))?;
        issue.1.title = title.to_string();
        Ok(())
    }

    fn links(&self) -> bool {
        self.links
    }

    /// Lists `on` in the issue's dependencies, once, as GitHub's blocked-by
    /// list does; an issue of the project that it does not have is refused.
    fn block(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
        if !self.links {
            return Err(no_links(self.id));
        }
        if !on.contains('#') && !self.issues.iter().any(|(p, i)| p == project && i.key == on) {
            return Err(TrackerError::NotFound(format!("{project}#{on}")));
        }
        let issue = self
            .issues
            .iter_mut()
            .find(|(p, i)| p == project && i.key == key)
            .ok_or_else(|| TrackerError::NotFound(format!("{project}#{key}")))?;
        if !issue.1.depends_on.iter().any(|d| d == on) {
            issue.1.depends_on.push(on.to_string());
        }
        Ok(())
    }

    fn sets_labels(&self) -> bool {
        self.labels_new
    }

    fn open(&mut self, project: &str, draft: &Draft) -> Result<TrackedIssue, TrackerError> {
        if !draft.labels.is_empty() && !self.labels_new {
            return Err(no_new_labels(self.id));
        }
        self.drafts.push(draft.clone());
        let milestone = draft.milestone.as_ref().map(|m| m.title.as_str());
        let key = BlockingTracker::create(self, project, &draft.title, &draft.body, milestone)?.key;
        let drops = self.drops_metadata;
        let issue = self.find_issue(project, &key)?;
        if drops {
            issue.milestone = None;
        }
        let names = draft.labels.iter().filter(|_| !drops);
        issue.meta = Some(IssueMeta {
            labels: names
                .map(|name| Label {
                    name: name.clone(),
                    colour: String::new(),
                })
                .collect(),
            ..Default::default()
        });
        let made = issue.clone();
        self.conversation().recent.items.push(Item {
            key,
            created_ms: None,
            body: draft.body.clone(),
        });
        match self.lose_answer.take() {
            Some(why) => Err(TrackerError::Other(why)),
            None => Ok(made),
        }
    }

    /// Numbers the new issue after the highest of the project's, as GitHub does.
    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        let known = self.issues.iter().any(|(p, _)| p == project)
            || self.milestones.iter().any(|(p, _)| p == project);
        if !known {
            return Err(TrackerError::NotFound(project.to_string()));
        }
        if let Some(m) = milestone
            && !self
                .milestones
                .iter()
                .any(|(p, x)| p == project && x.title == m)
        {
            return Err(TrackerError::NotFound(format!(
                "milestone {m} in {project}"
            )));
        }
        let number = self
            .issues
            .iter()
            .filter(|(p, _)| p == project)
            .map(|(_, i)| i.order)
            .max()
            .unwrap_or(0)
            + 1;
        let issue = TrackedIssue {
            meta: None,
            key: number.to_string(),
            title: title.to_string(),
            body: body.to_string(),
            milestone: milestone.map(String::from),
            depends_on: depends_on(body),
            order: number,
            from_outside: false,
            closed: false,
        };
        self.issues.push((project.to_string(), issue.clone()));
        Ok(issue)
    }
}

/// The tracker part: the trackers in this build, in the order they were added. It syncs each
/// project every `sync_every` (a minute by default), reports changed issues and open milestones,
/// closes merged issues, and gives the address of each project's and area's issues.
#[derive(Default)]
pub struct Trackers {
    reports: temet_work_world::schedule_report::Deliveries,
    publishing: BTreeMap<IssueId, Arc<AtomicBool>>,
    plan_errors: BTreeMap<IssueId, String>,
    adapters: Vec<Adapter>,
    /// The sources whose sync is running, so a second does not start.
    syncing: BTreeSet<ProjectId>,
    /// The issues filed while their source's sync ran, by source: that sync's
    /// list was read before they existed, so it does not close them.
    filed_during: BTreeMap<ProjectId, BTreeSet<IssueId>>,
    /// Overrides the `sync_every` setting, for tests.
    every_ms: Option<u64>,
    synced_at: BTreeMap<ProjectId, u64>,
    errors: BTreeMap<ProjectId, String>,
    failed_since: BTreeMap<ProjectId, u64>,
    read_ok_ms: BTreeMap<ProjectId, u64>,
    asks: Option<BTreeMap<ProjectId, u64>>,
    retries: BTreeMap<ProjectId, (u32, u64)>,
    /// For each source that has synced, the text of each open issue by key, as
    /// its last sync that worked listed it, and of each issue whose close is
    /// held ([`held`]) as the last sync that listed it did.
    texts: BTreeMap<ProjectId, Listing>,
    /// The titles a person's refine wrote, by issue, kept until a sync lists
    /// them or [`KEEP_WRITTEN_MS`] have passed ([`Trackers::keep_written`]).
    written: BTreeMap<IssueId, Written>,
    /// The projects whose channel is followed, each with what it is followed
    /// on: the tracker service, the tracker's name for it and the address.
    followed: BTreeMap<ProjectId, Followed>,
    /// The projects whose channel is connected now, as their service says.
    connected: BTreeSet<ProjectId>,
    /// The connects of each followed channel the part has taken in.
    connects: BTreeMap<ProjectId, u64>,
    /// The projects whose channel connected again and that are owed one sync
    /// for what came while it was down, with when it was owed: at most one
    /// each `sync_every`.
    owed: BTreeMap<ProjectId, u64>,
    /// When each project's last sync for a connect started.
    caught_up: BTreeMap<ProjectId, u64>,
    /// The projects a delivery or a connect says to sync, until the sync starts.
    pending: BTreeSet<ProjectId>,
    /// Why the last delivery on a project's channel was refused, until one is
    /// taken in.
    refused: BTreeMap<ProjectId, String>,
    /// The wake each service's channel is given.
    wake: Wake,
    /// The links temet-work made ([`World::links_made`]) that a sync's list has
    /// since included, so a later list without them is a change in the
    /// tracker, not a list read before the link ([`Trackers::keep_linked`]).
    listed_links: BTreeSet<(IssueId, IssueId)>,
    /// The issues whose close failed and whose tracker did not show them
    /// closed, until a close succeeds. Each next sync asks for them again.
    failed_closes: BTreeSet<IssueId>,
    /// The issues whose close is running, or has succeeded and the world does
    /// not yet hold as done.
    closing: BTreeSet<IssueId>,
    reopening: BTreeSet<IssueId>,
    /// The titles the part has put an issue's key in, each written once.
    keyed: BTreeSet<(IssueId, String)>,
    commented_closes: BTreeSet<IssueId>,
    /// The issues whose finding is being posted, or whose close after it runs.
    closing_findings: BTreeMap<IssueId, temet_work_world::finding::Closing>,
    /// The cases whose issue text is being read, by project and key.
    reading_cases: BTreeSet<(ProjectId, String)>,
    /// The issues schedules are opening.
    opening: schedule::Opening,
    /// The open issues by milestone, from each source's last whole read.
    open_issues: BTreeMap<ProjectId, OpenIssues>,
}

/// What a project's channel is followed on: the tracker service, the
/// tracker's name for the project, and the channel's address.
type Followed = (String, String, String);

/// A tracker service, shared with the work that calls it. Its calls take
/// `&self`, so any number run at once.
type Held = Arc<dyn Tracker>;

/// A tracker service in the part, with the addresses it gave.
struct Adapter {
    id: &'static str,
    tracker: Held,
    /// The address of each name's issues, as the service gave it.
    addresses: Mutex<BTreeMap<String, String>>,
    /// The template of each name's issue addresses, as the service gave it.
    issue_addresses: Mutex<BTreeMap<String, String>>,
    /// Where the service hears that a project changed, if it can.
    channel: Option<Arc<dyn Channel>>,
}

impl Adapter {
    fn new(tracker: Held) -> Self {
        Self {
            id: tracker.id(),
            channel: tracker.channel(),
            tracker,
            addresses: Mutex::default(),
            issue_addresses: Mutex::default(),
        }
    }

    /// The template of `name`'s issue addresses, asked of the service until it
    /// gives one, and kept, as [`Adapter::address`].
    fn issue_address(&self, name: &str) -> Option<String> {
        let mut kept = self
            .issue_addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = kept.get(name) {
            return Some(a.clone());
        }
        let given = self.tracker.issue_address(name)?;
        kept.insert(name.to_string(), given.clone());
        Some(given)
    }

    /// The address of `name`'s issues. It is asked of the service until it
    /// gives one, and kept: it changes only with the configuration.
    fn address(&self, name: &str) -> Option<String> {
        let mut kept = self
            .addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = kept.get(name) {
            return Some(a.clone());
        }
        let given = self.tracker.address(name)?;
        kept.insert(name.to_string(), given.clone());
        Some(given)
    }
}

/// Work that runs `f`, bringing back `lost` with the reason when it panics:
/// on the daemon's runtime, or, when `blocks`, on a thread of its pool, as a
/// call to a [`Blocked`] tracker needs.
fn work<T: std::any::Any + Send>(
    blocks: bool,
    f: impl Future<Output = T> + Send + 'static,
    lost: impl FnOnce(String) -> T + Send + 'static,
) -> Work {
    if blocks {
        Work::blocking_or(move || temet_work_world::work::block_on(f), lost)
    } else {
        Work::future_or(f, lost)
    }
}

/// What a sync read from a source's tracker.
struct Read {
    stamp: Option<feed::Stamp>,
    source: ProjectId,
    name: String,
    open: Result<Vec<TrackedIssue>, TrackerError>,
    milestones: Result<Vec<TrackedMilestone>, TrackerError>,
}

/// What a sync wrote and checked after its read, with what it read.
struct Checked {
    source: ProjectId,
    name: String,
    open: Vec<TrackedIssue>,
    milestones: Result<Vec<TrackedMilestone>, TrackerError>,
    /// The closes to ask for again: an issue the loop closed that is still
    /// open, or whose close failed. With them, the titles to put a key in.
    closes: Vec<Effect>,
    /// Each dependency not listed, as written, and whether it is closed, or why
    /// that cannot be known.
    dependencies: Vec<(IssueId, String, Result<bool, String>)>,
}

/// The sync whose writes and checks were lost, as when their work panicked.
struct SyncLost {
    source: ProjectId,
    name: String,
}

/// What the work that writes and checks after a sync's read brings back.
type Checks = Result<Checked, (SyncLost, String)>;

/// A dependency check to make: where to ask, or why it cannot be asked.
type Route = Result<(Held, &'static str, String), String>;

/// What a call an effect asked for did.
enum Called {
    Filed {
        source: ProjectId,
        name: String,
        group: temet_work_world::ids::GroupId,
        agent: temet_work_world::ids::AgentId,
        part_of: Option<IssueId>,
        unlabelled: Vec<String>,
        created: Result<TrackedIssue, TrackerError>,
        /// The issues it was linked as blocked by, each with the tracker's key.
        linked: Vec<(IssueId, String)>,
        /// Each link the tracker did not make, as the issue and why.
        unlinked: Vec<(IssueId, String)>,
    },
    Linked {
        issue: IssueId,
        on: IssueId,
        tracker_id: &'static str,
        name: String,
        result: Result<(), TrackerError>,
    },
    Reopened {
        issue: IssueId,
        result: Result<(), TrackerError>,
    },
    Closed {
        issue: IssueId,
        commented: bool,
        result: Result<(), TrackerError>,
    },
    IssueRead {
        issue: IssueId,
        result: Result<Option<TrackedIssue>, TrackerError>,
    },
    Retitled {
        issue: IssueId,
        title: String,
        tracker_id: &'static str,
        name: String,
        result: Result<(), TrackerError>,
    },
    CaseText {
        project: ProjectId,
        key: String,
        read: Result<(String, TextFrom), String>,
    },
}

/// How long the part keeps a title a person's refine wrote against a sync
/// that still lists the old one.
pub const KEEP_WRITTEN_MS: u64 = 10 * 60 * 1000;

/// A title a person's refine wrote to an issue's tracker.
struct Written {
    title: String,
    /// When it was written: the first time the part is asked what is due
    /// after the write, since a carried-out effect has no time. None until then.
    at_ms: Option<u64>,
}

/// A sync replaces its listing in one step. In-flight reads keep the earlier snapshot.
type Listing = Arc<BTreeMap<String, Kept>>;

/// An issue's title and text from the same sync.
#[derive(Clone)]
struct Kept {
    title: String,
    meta: Option<temet_work_world::pane::IssueMeta>,
    text: String,
    /// Whether the last sync that worked listed the issue; if not, an earlier one did.
    listed_last: bool,
}

/// Whether a close of `i` in its tracker is not passed to the loop: a close
/// while the issue is finishing ([`Issue::finishing`]), which the loop closes
/// itself. Any other close is a person's, and finishes the issue.
pub fn held(i: &Issue) -> bool {
    i.stage != Stage::Done && i.finishing()
}

/// The events that bring the loop's view of `project` up to `open`, the issues
/// its tracker lists as open now.
pub fn changes(world: &World, project: &ProjectId, open: &[TrackedIssue]) -> Vec<Event> {
    let mut out = Vec::new();
    let open_keys: BTreeSet<&str> = open.iter().map(|t| t.key.as_str()).collect();
    let mut open: Vec<&TrackedIssue> = open.iter().collect();
    open.sort_by_key(|t| t.order);
    for t in open {
        let synced = synced(world, project, t);
        let Event::IssueSynced {
            issue,
            labels,
            milestone,
            depends_on,
            ..
        } = &synced
        else {
            continue;
        };
        let same = world.issues.get(issue).is_some_and(|i| {
            i.title == t.title
                && (labels.is_none() || &i.labels == labels)
                && &i.milestone == milestone
                && (i.depends_on == *depends_on
                    || (!i.publication.confirming.is_empty() || !i.publication.removed.is_empty())
                        && i.depends_on
                            .iter()
                            .filter(|on| {
                                !i.publication.confirming.contains(
                                    &temet_work_world::plans::Entry::Blocker((*on).clone()),
                                ) || depends_on.contains(on)
                            })
                            .eq(depends_on.iter().filter(|on| {
                                !i.publication.removed.contains(
                                    &temet_work_world::plans::Entry::Blocker((*on).clone()),
                                )
                            })))
                && i.order == t.order
                && i.from_outside == t.from_outside
                && (i.stage != Stage::Done || i.closed_by_loop)
        });
        let observed = world.observe_body(issue, &t.body);
        if !same {
            out.push(synced);
        }
        out.extend(observed);
    }
    for i in world.issues.values() {
        if &i.id.project == project
            && i.stage != Stage::Done
            && !held(i)
            && !open_keys.contains(i.id.key.as_str())
        {
            out.push(Event::IssueSynced {
                labels: None,
                issue: i.id.clone(),
                title: i.title.clone(),
                milestone: i.milestone.clone(),
                depends_on: i.depends_on.clone(),
                order: i.order,
                from_outside: i.from_outside,
                closed: true,
            });
        }
    }
    out
}

/// The events that bring the loop's milestones of `project` up to `listed`, the
/// open ones its tracker lists now: one for each milestone newly listed or whose
/// due date changed, and one for each the loop has as open that is no longer listed.
pub fn milestone_changes(
    world: &World,
    project: &ProjectId,
    listed: &[TrackedMilestone],
) -> Vec<Event> {
    let known = world.milestones.get(project);
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for m in listed {
        let id = MilestoneId::new(m.title.as_str());
        if !seen.insert(id.clone()) {
            continue;
        }
        if known
            .and_then(|k| k.get(&id))
            .is_none_or(|k| (&k.due, k.number) != (&m.due, m.number))
        {
            out.push(Event::MilestoneSynced {
                project: project.clone(),
                milestone: id,
                due: m.due.clone(),
                number: m.number,
                open: true,
            });
        }
    }
    for id in known.into_iter().flat_map(|k| k.keys()) {
        if !seen.contains(id) {
            out.push(Event::MilestoneSynced {
                project: project.clone(),
                milestone: id.clone(),
                due: None,
                number: None,
                open: false,
            });
        }
    }
    out
}

/// The open issue `t` of `project` as the loop takes it in.
pub fn synced(world: &World, project: &ProjectId, t: &TrackedIssue) -> Event {
    let depends_on: Vec<IssueId> = t
        .depends_on
        .iter()
        .map(|k| dependency(world, project, k))
        .collect();
    Event::IssueSynced {
        labels: t
            .meta
            .as_ref()
            .map(|m| temet_work_world::history::names(m.labels.iter().map(|l| l.name.clone()))),
        issue: IssueId::new(project.0.clone(), t.key.as_str()),
        title: t.title.clone(),
        milestone: t.milestone.clone().map(MilestoneId::new),
        depends_on,
        order: t.order,
        from_outside: t.from_outside,
        closed: false,
    }
}

/// The issue a dependency written `key` in an issue of `project` names:
/// `other#12` is in the project or area `other`, and any other key is in
/// `project`. A name nothing matches stays in the key, so the issue waits.
fn dependency(world: &World, project: &ProjectId, key: &str) -> IssueId {
    key.split_once('#')
        .and_then(|(source, n)| resolve(world, source).map(|s| IssueId::new(s.0, n)))
        .unwrap_or_else(|| IssueId::new(project.0.clone(), key))
}

/// How the tracker of `source` names `on`, an issue it is to link one of its own
/// as blocked by: its key for one of its own, else the tracker's name for the
/// issue's project or area before `#` and its key (`owner/repo#12`).
fn tracker_key(world: &World, source: &ProjectId, on: &IssueId) -> String {
    if &on.project == source {
        return on.key.clone();
    }
    let name = sources(world)
        .into_iter()
        .find(|(id, _, _)| id == &on.project)
        .map(|(_, _, name)| name)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| on.project.0.clone());
    format!("{name}#{}", on.key)
}

/// The line that says, in an issue's text, what it waits for, for a tracker
/// that reads it there ([`depends_on`]): each issue by its tracker key, `#12`
/// for a number of the same project.
fn depends_on_line(links: &[(IssueId, String)]) -> String {
    let keys: Vec<String> = links
        .iter()
        .map(|(_, key)| {
            if key.chars().all(|c| c.is_ascii_digit()) {
                format!("#{key}")
            } else {
                key.clone()
            }
        })
        .collect();
    format!("Depends on {}", keys.join(", "))
}

/// The project or area a dependency names: by its id, or by its tracker's or code
/// host's name for it.
fn resolve(world: &World, name: &str) -> Option<ProjectId> {
    world
        .projects
        .values()
        .find(|p| p.id.0 == name || p.name == name || p.repo == name)
        .map(|p| p.id.clone())
        .or_else(|| {
            world
                .areas
                .values()
                .find(|a| a.id.0 == name || (!a.tracker_name.is_empty() && a.tracker_name == name))
                .map(|a| a.id.clone())
        })
}

/// Where issues come from: each project and area with a tracker of its own, as
/// (id, tracker service, tracker's name for it), including projects the
/// configuration no longer lists, which are not synced ([`to_sync`]).
fn sources(world: &World) -> Vec<(ProjectId, String, String)> {
    let projects = world
        .projects
        .values()
        .filter(|p| !p.tracker.is_empty())
        .map(|p| (p.id.clone(), p.tracker.clone(), p.name.clone()));
    let areas = world
        .areas
        .values()
        .filter(|a| !a.tracker.is_empty())
        .map(|a| (a.id.clone(), a.tracker.clone(), a.tracker_name.clone()));
    projects.chain(areas).collect()
}

/// The sources that are synced: each of [`sources`] but a project the
/// configuration no longer lists ([`Event::ProjectRemoved`]).
fn to_sync(world: &World) -> Vec<(ProjectId, String, String)> {
    sources(world)
        .into_iter()
        .filter(|(id, _, _)| !world.projects.get(id).is_some_and(|p| p.leaving))
        .filter(|(id, _, _)| world.decides(&claimed_by(world, id)))
        .collect()
}

/// The claim whose holder reads a source's tracker: a project's own, and the
/// global one for an area, whose tracker serves several projects. Only that
/// holder asks the tracker.
fn claimed_by(world: &World, source: &ProjectId) -> Stream {
    if world.areas.contains_key(source) {
        Stream::Global
    } else {
        Stream::Project(source.clone())
    }
}

/// The issues that `open`, the open issues of `project`, depend on and that are
/// neither among them nor known to the loop, each with how a line writes it. Each
/// may have been closed before syncing began; only its tracker can say.
pub fn unknown_dependencies(
    world: &World,
    project: &ProjectId,
    open: &[TrackedIssue],
) -> BTreeMap<IssueId, String> {
    let open_keys: BTreeSet<&str> = open.iter().map(|t| t.key.as_str()).collect();
    open.iter()
        .flat_map(|t| &t.depends_on)
        .map(|written| (dependency(world, project, written), written.clone()))
        .filter(|(id, _)| {
            !(&id.project == project && open_keys.contains(id.key.as_str()))
                && !world.issues.contains_key(id)
        })
        .collect()
}

impl Trackers {
    fn sync_failed(&mut self, world: &World, source: ProjectId, why: String, now_ms: u64) {
        let count = self
            .retries
            .get(&source)
            .map_or(1, |(n, _)| n.saturating_add(1));
        let base = self
            .every_ms
            .unwrap_or_else(|| {
                world
                    .source_number(&source, "sync_every")
                    .saturating_mul(1000)
            })
            .max(1);
        let delay = base
            .saturating_mul(1u64 << count.saturating_sub(1).min(31))
            .min(base.max(30 * 60_000));
        self.retries
            .insert(source.clone(), (count, now_ms.saturating_add(delay)));
        self.failed_since.entry(source.clone()).or_insert(now_ms);
        self.errors.insert(source, why);
    }

    /// Where to ask whether `issue` is closed, the tracker of its project or
    /// area, or why that cannot be known, to follow "an issue depends on KEY".
    fn route(&self, sources: &[(ProjectId, String, String)], issue: &IssueId) -> Route {
        if let Some((name, _)) = issue.key.split_once('#') {
            return Err(format!(
                ", and no configured project or area is named {name}"
            ));
        }
        let source = &issue.project;
        let Some((_, tracker_id, name)) = sources.iter().find(|(id, _, _)| id == source) else {
            return Err(format!(", and {source} has no tracker configured"));
        };
        let Some(adapter) = self.adapter(tracker_id) else {
            return Err(format!(
                ", and no tracker \"{tracker_id}\" in this build reads {source}"
            ));
        };
        Ok((Arc::clone(&adapter.tracker), adapter.id, name.clone()))
    }

    /// The tracker `source` is written to, with its id and its name for the source. `gone`
    /// takes a project the configuration no longer lists too.
    fn writes_to(
        &self,
        world: &World,
        source: &ProjectId,
        gone: bool,
    ) -> Result<(Held, &'static str, String), String> {
        let left = || {
            world
                .gone
                .get(source)
                .filter(|p| gone && !p.tracker.is_empty())
                .map(|p| (p.id.clone(), p.tracker.clone(), p.name.clone()))
        };
        let (_, tracker_id, name) = sources(world)
            .into_iter()
            .find(|(id, _, _)| id == source)
            .or_else(left)
            .ok_or_else(|| format!("{source} has no tracker configured"))?;
        let adapter = self
            .adapter(&tracker_id)
            .ok_or_else(|| format!("no tracker \"{tracker_id}\" in this build"))?;
        Ok((Arc::clone(&adapter.tracker), adapter.id, name))
    }

    /// The service whose id is `id`.
    fn adapter(&self, id: &str) -> Option<&Adapter> {
        self.adapters.iter().find(|a| a.id == id)
    }

    /// `open`, the issues the tracker of `source` lists now, with the title a
    /// person's refine wrote in place of the listed one, while the write is
    /// under [`KEEP_WRITTEN_MS`] old and no listing has given the written title.
    fn keep_written(
        &mut self,
        source: &ProjectId,
        mut open: Vec<TrackedIssue>,
        now_ms: u64,
    ) -> Vec<TrackedIssue> {
        for t in &mut open {
            let id = IssueId::new(source.0.clone(), t.key.as_str());
            let Some(w) = self.written.get(&id) else {
                continue;
            };
            let young = w
                .at_ms
                .is_none_or(|at| now_ms.saturating_sub(at) < KEEP_WRITTEN_MS);
            if t.title != w.title && young {
                t.title.clone_from(&w.title);
            } else {
                self.written.remove(&id);
            }
        }
        open
    }

    /// The retitles that put each open issue's key in its title, where the project lists
    /// title types and the issue is not an outsider's.
    fn key_titles(
        &mut self,
        world: &World,
        source: &ProjectId,
        open: &[TrackedIssue],
    ) -> Vec<Effect> {
        let format = world.issue_format(source);
        open.iter()
            .filter(|t| !t.from_outside && !t.closed)
            .filter_map(|t| {
                let title = format.keyed_title(&t.title, &t.key)?;
                let issue = IssueId::new(source.0.clone(), t.key.as_str());
                let retitle = Effect::Retitle {
                    issue: issue.clone(),
                    title: title.clone(),
                };
                (world.acts_on(&retitle) && self.keyed.insert((issue, title))).then_some(retitle)
            })
            .collect()
    }

    /// `open`, the issues the tracker of `source` lists now, with each link
    /// temet-work made to one of them ([`World::links_made`]) that the list
    /// lacks, while the link is under [`KEEP_WRITTEN_MS`] old and unlisted.
    fn keep_linked(
        &mut self,
        world: &World,
        source: &ProjectId,
        mut open: Vec<TrackedIssue>,
        now_ms: u64,
    ) -> Vec<TrackedIssue> {
        let young = |at: u64| now_ms.saturating_sub(at) < KEEP_WRITTEN_MS;
        self.listed_links.retain(|link| {
            &link.0.project != source || world.links_made.get(link).is_some_and(|at| young(*at))
        });
        for t in &mut open {
            let id = IssueId::new(source.0.clone(), t.key.as_str());
            let made = world
                .links_made
                .iter()
                .filter(|((issue, _), _)| *issue == id);
            for ((issue, on), at) in made {
                let key = tracker_key(world, source, on);
                let link = (issue.clone(), on.clone());
                let listed = t.depends_on.contains(&key)
                    || t.depends_on
                        .iter()
                        .any(|k| dependency(world, source, k) == *on);
                if listed {
                    self.listed_links.insert(link);
                } else if young(*at) && !self.listed_links.contains(&link) {
                    t.depends_on.push(key);
                }
            }
        }
        open
    }

    /// Adds a tracker whose calls block, as one that runs a program per call:
    /// the part makes one call to it at a time, on a thread of the daemon's
    /// pool ([`Blocked`]).
    pub fn add(&mut self, tracker: Box<dyn BlockingTracker>) {
        self.add_async(Arc::new(Blocked::new(tracker)));
    }

    /// Adds a tracker whose calls are futures, run on the daemon's runtime, as
    /// many at once as there is work for.
    pub fn add_async(&mut self, tracker: Arc<dyn Tracker>) {
        let adapter = Adapter::new(tracker);
        if let Some(channel) = &adapter.channel {
            channel.wake_with(self.wake.clone());
        }
        self.adapters.push(adapter);
    }

    /// Follows the channel each project's `webhook_channel` setting names, marks a
    /// project to sync on a delivery or a connect, at most once each `sync_every`,
    /// and returns new states of the channels this part reports.
    fn hear(&mut self, world: &World, now_ms: u64) -> Vec<Event> {
        let channel_url = |id: &ProjectId| {
            world
                .text_at(&Scope::Project(id.clone()), None, "webhook_channel")
                .unwrap_or_default()
        };
        let mut now: BTreeMap<ProjectId, Followed> = BTreeMap::new();
        for p in world
            .projects
            .values()
            .filter(|p| !p.tracker.is_empty() && !p.leaving)
        {
            let url = channel_url(&p.id);
            let has_channel = self
                .adapter(&p.tracker)
                .is_some_and(|a| a.channel.is_some());
            if !url.is_empty() && has_channel {
                now.insert(p.id.clone(), (p.tracker.clone(), p.name.clone(), url));
            }
        }
        for (id, followed) in &self.followed {
            if now.get(id) != Some(followed) {
                let (tracker, name, _) = followed;
                if let Some(channel) = self.adapter(tracker).and_then(|a| a.channel.as_ref()) {
                    channel.follow(name, "");
                }
                self.connects.remove(id);
                self.connected.remove(id);
                self.refused.remove(id);
                self.owed.remove(id);
            }
        }
        let mut events = Vec::new();
        let mut drained = BTreeMap::<_, Heard>::new();
        for (id, (tracker, name, url)) in &now {
            let Some(channel) = self.adapter(tracker).and_then(|a| a.channel.clone()) else {
                continue;
            };
            channel.follow(name, url);
            let heard = drained
                .entry((tracker, name))
                .or_insert_with(|| channel.take(name))
                .clone();
            if !heard.changes.is_empty()
                && let Some(mut observations) = world.sample(id, feed::Part::Issues, None)
            {
                for change in &heard.changes {
                    observations.issue_notice(change);
                }
                events.extend(observations.finish());
            }
            let seen = self.connects.entry(id.clone()).or_default();
            let reconnected = heard.connects > *seen;
            *seen = heard.connects;
            if heard.changed {
                self.pending.insert(id.clone());
            }
            if heard.connected {
                self.connected.insert(id.clone());
                if reconnected {
                    self.owed.entry(id.clone()).or_insert(now_ms);
                }
            } else {
                self.connected.remove(id);
                self.owed.remove(id);
            }
            if let Some(at) = self.owed.get(id) {
                let every = self
                    .every_ms
                    .unwrap_or_else(|| world.source_number(id, "sync_every") * 1000);
                let may = self.caught_up.get(id).map_or(0, |last| last + every);
                if now_ms >= (*at).max(may) {
                    self.owed.remove(id);
                    self.caught_up.insert(id.clone(), now_ms);
                    self.pending.insert(id.clone());
                }
            }
            match heard.refused {
                Some(why) => self.refused.insert(id.clone(), why),
                None => self.refused.remove(id),
            };
        }
        self.followed = now;
        self.pending.retain(|id| world.projects.contains_key(id));
        for p in world.projects.values() {
            let id = &p.id;
            let reports = self
                .adapter(&p.tracker)
                .and_then(|a| a.channel.as_ref())
                .is_some_and(|c| c.reports(&p.name));
            if !reports {
                continue;
            }
            let state = if self.followed.contains_key(id) {
                if self.connected.contains(id) {
                    ChannelState::Connected
                } else {
                    ChannelState::Lost
                }
            } else if world.channels.contains_key(id) && channel_url(id).is_empty() {
                ChannelState::Off
            } else {
                continue;
            };
            let held = world.channels.get(id).copied().unwrap_or(ChannelState::Off);
            if held != state {
                events.push(Event::ChannelChanged {
                    project: id.clone(),
                    channel: state,
                });
            }
        }
        events
    }

    /// The ids of the trackers in this build.
    pub fn ids(&self) -> Vec<&'static str> {
        self.adapters.iter().map(|a| a.id).collect()
    }

    /// Syncs every `ms` whatever the `sync_every` setting says.
    pub fn every(mut self, ms: u64) -> Self {
        self.every_ms = Some(ms);
        self
    }

    fn listing(
        &self,
        world: &World,
        source: &ProjectId,
    ) -> Result<(&Listing, String, String), String> {
        let Some((_, tracker_id, name)) =
            sources(world).into_iter().find(|(id, _, _)| id == source)
        else {
            return Err(format!("{source} has no tracker configured"));
        };
        if self.adapter(&tracker_id).is_none() {
            return Err(format!(
                "no tracker \"{tracker_id}\" in this build reads {source}"
            ));
        }
        let Some(texts) = self.texts.get(source) else {
            let failed = self
                .errors
                .get(source)
                .map_or_else(String::new, |e| format!(": {e}"));
            return Err(format!(
                "{source} has not synced since the daemon started{failed}"
            ));
        };
        Ok((texts, tracker_id, name))
    }

    /// The text of `issue` from the last sync of its project or area, or why
    /// there is none.
    fn read(&self, world: &World, issue: &IssueId) -> Result<IssueText, String> {
        let (texts, tracker_id, name) = self.listing(world, &issue.project)?;
        let key = &issue.key;
        let Some(kept) = texts.get(key) else {
            return Err(format!(
                "the last sync of {name} that worked did not list issue {key}; a sync lists open \
                 issues only"
            ));
        };
        let at = if kept.listed_last {
            "worked"
        } else {
            "listed it"
        };
        Ok(IssueText {
            meta: kept.meta.clone(),
            from: format!(
                "issue {key} of {name}, as the {tracker_id} tracker returned it at the last sync \
                 that {at}"
            ),
            text: kept.text.clone(),
        })
    }
}

impl Part for Trackers {
    fn id(&self) -> &'static str {
        "tracker"
    }

    fn schedule_history(&mut self, read: temet_work_world::schedule_run::Read) {
        self.opening.history = Some(read);
    }

    fn open_issues(&self, project: &ProjectId) -> Option<&OpenIssues> {
        self.open_issues.get(project)
    }

    fn claims_changed(&mut self, world: &World) {
        self.reports.claims_changed(world);
        self.publishing.retain(|id, active| {
            let held = world.decides(&Stream::Issue(id.clone()));
            if !held {
                active.store(false, std::sync::atomic::Ordering::Release);
            }
            held
        });
        self.closing_findings
            .retain(|id, _| world.decides(&Stream::Issue(id.clone())));
    }

    /// A post the store has as sent still runs; a close may have been dropped, and is asked again.
    fn reloaded(&mut self, _was: &World, now: &World) {
        self.opening.reload();
        self.closing_findings.retain(|id, sent| {
            sent.comment == temet_work_world::finding::Comment::Sent
                && now
                    .issues
                    .get(id)
                    .is_some_and(|i| i.selection.closing.as_ref() == Some(sent))
        });
    }

    /// Each service's answers kept with their ETags, under `tracker ID`.
    fn kept(&mut self) -> Vec<temet_work_world::Fact> {
        let mut out = Vec::new();
        for a in &self.adapters {
            let kind = format!("tracker {}", a.id);
            out.extend(
                a.tracker
                    .kept()
                    .into_iter()
                    .map(|(key, body)| temet_work_world::Fact {
                        kind: kind.clone(),
                        key,
                        body,
                    }),
            );
        }
        out
    }

    fn seed(&mut self, facts: &[temet_work_world::Fact]) {
        for a in &self.adapters {
            let kind = format!("tracker {}", a.id);
            let kept: Vec<(String, String)> = facts
                .iter()
                .filter(|f| f.kind == kind)
                .filter_map(|f| Some((f.key.clone(), f.body.clone()?)))
                .collect();
            if !kept.is_empty() {
                a.tracker.seed(&kept);
            }
        }
    }

    fn tracker_reads(
        &self,
        world: &World,
    ) -> BTreeMap<ProjectId, temet_work_world::view::TrackerState> {
        use temet_work_world::view::{ReadFailure, TrackerState};
        world
            .projects
            .values()
            .filter(|p| !p.tracker.is_empty() && !p.leaving)
            .map(|p| {
                let id = &p.id;
                let failed = self.errors.get(id).map(|why| ReadFailure {
                    why: why.clone(),
                    since_ms: self.failed_since[id],
                });
                (
                    id.clone(),
                    TrackerState {
                        read_ms: self.read_ok_ms.get(id).copied(),
                        failed,
                        held_until_ms: self
                            .adapter(&p.tracker)
                            .and_then(|a| a.tracker.held_until_ms()),
                        reading: self.syncing.contains(id),
                    },
                )
            })
            .collect()
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        for w in self.written.values_mut() {
            w.at_ms.get_or_insert(now_ms);
        }
        self.written.retain(|_, w| {
            w.at_ms
                .is_none_or(|at| now_ms.saturating_sub(at) < KEEP_WRITTEN_MS)
        });
        let mut events = self.hear(world, now_ms);
        let (opened, opening) = self.open_due(world, now_ms);
        events.extend(opened);
        let asks = self.asks.get_or_insert_with(|| world.tracker_asks.clone());
        for (id, &count) in &world.tracker_asks {
            let seen = asks.entry(id.clone()).or_default();
            if count > *seen && !self.syncing.contains(id) {
                self.pending.insert(id.clone());
            }
            *seen = count;
        }
        asks.retain(|id, _| world.tracker_asks.contains_key(id));
        let mut work = opening;
        let mut next_ms: Option<u64> = None;
        self.plan_errors.retain(|id, _| {
            (world.plans.dirty.contains(id) || world.plans.verifying.contains(id))
                && world.decides(&Stream::Issue(id.clone()))
        });
        for id in world.plans.dirty.union(&world.plans.verifying) {
            let (job, next) = self.publish(world, id, now_ms);
            work.extend(job);
            if let Some(at) = next {
                next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
            }
        }
        if let Some(at) = self.findings_due(world, now_ms) {
            next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
        }
        for (source, tracker_id, name) in to_sync(world) {
            if self.syncing.contains(&source) {
                continue;
            }
            let wanted = world
                .reads_wanted
                .get(&source)
                .is_some_and(|at| self.synced_at.get(&source).is_none_or(|last| last < at));
            let woken = wanted || self.pending.contains(&source);
            let quiet = self.connected.contains(&source) && !self.errors.contains_key(&source);
            let every = self
                .every_ms
                .unwrap_or_else(|| world.source_number(&source, "sync_every") * 1000);
            if !woken {
                if quiet {
                    continue;
                }
                let at = self.retries.get(&source).map(|(_, at)| *at).or_else(|| {
                    self.synced_at
                        .get(&source)
                        .map(|at| at.saturating_add(every))
                });
                if at.is_some_and(|at| now_ms < at) {
                    next_ms = next_ms.min(at).or(at);
                    continue;
                }
            }
            self.pending.remove(&source);
            self.synced_at.insert(source.clone(), now_ms);
            let Some(tracker) = self.adapter(&tracker_id).map(|a| Arc::clone(&a.tracker)) else {
                self.sync_failed(
                    world,
                    source.clone(),
                    format!("{source}: no tracker \"{tracker_id}\" in this build"),
                    now_ms,
                );
                let next = self.retries[&source].1;
                next_ms = Some(next_ms.map_or(next, |n| n.min(next)));
                continue;
            };
            self.syncing.insert(source.clone());
            let stamp = (!tracker.changes().reads.is_empty())
                .then(|| world.observation(&source, feed::Part::Issues))
                .flatten();
            let lost = (source.clone(), name.clone());
            let blocks = tracker.blocks();
            work.push(self::work(
                blocks,
                async move {
                    let open = tracker.issues(&name).await;
                    let milestones = match &open {
                        Ok(_) => tracker.milestones(&name).await,
                        Err(_) => Ok(Vec::new()),
                    };
                    Read {
                        stamp,
                        source,
                        name,
                        open,
                        milestones,
                    }
                },
                move |why| Read {
                    stamp: None,
                    source: lost.0,
                    name: lost.1,
                    open: Err(TrackerError::Other(why)),
                    milestones: Ok(Vec::new()),
                },
            ));
        }
        for (id, at) in &self.owed {
            let every = self
                .every_ms
                .unwrap_or_else(|| world.source_number(id, "sync_every") * 1000);
            let may = self.caught_up.get(id).map_or(0, |last| last + every);
            let at = (*at).max(may).max(now_ms + 1);
            next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
        }
        let mut due = Due {
            events,
            work,
            next_ms,
        };
        self.reports_due(world, now_ms, &mut due);
        due
    }

    fn schedule_texts(&mut self, read: temet_work_world::schedule_report::TextOf) {
        self.reports.texts = Some(read);
    }

    fn schedule_finder(&self) -> Option<temet_work_world::schedule_report::Finder> {
        Some(self.finder())
    }

    fn problem(&self) -> Option<String> {
        let refused = self.refused.iter().map(|(project, why)| {
            format!("{project}: a delivery on its channel was refused: {why}")
        });
        let problems: Vec<String> = self
            .errors
            .iter()
            .map(|(source, why)| match self.retries.get(source) {
                Some((n, at)) if *n > 1 => {
                    format!("{why}; sync failed {n} time(s), next attempt at {at} ms")
                }
                _ => why.clone(),
            })
            .chain(self.plan_errors.values().cloned())
            .chain(refused)
            .collect();
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    fn wake_with(&mut self, wake: Wake) {
        for channel in self.adapters.iter().filter_map(|a| a.channel.as_ref()) {
            channel.wake_with(wake.clone());
        }
        self.wake = wake;
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        let note = match note.downcast::<temet_work_world::schedule_report::Ended>() {
            Ok(ended) => return self.reports.settled(*ended, world),
            Err(note) => note,
        };
        let note = match note.downcast::<publish::Answer>() {
            Ok(answer) => return self.published(*answer, world, now_ms),
            Err(note) => note,
        };
        let note = match note.downcast::<finding::Answer>() {
            Ok(answer) => return self.finding_answered(*answer, world, now_ms),
            Err(note) => note,
        };
        let note = match note.downcast::<schedule::Reply>() {
            Ok(reply) => return self.opening_answered(*reply, world, now_ms),
            Err(note) => note,
        };
        let note = match note.downcast::<Read>() {
            Ok(read) => return self.after_read(*read, world, now_ms),
            Err(note) => note,
        };
        let note = match note.downcast::<Checks>() {
            Ok(checked) => {
                return match *checked {
                    Ok(checked) => {
                        let effects = checked.closes.clone();
                        Outcome::Done {
                            events: self.after_checks(checked, world, now_ms),
                            effects,
                        }
                    }
                    Err((SyncLost { source, name }, why)) => {
                        self.syncing.remove(&source);
                        self.sync_failed(world, source, format!("{name}: {why}"), now_ms);
                        Outcome::done()
                    }
                };
            }
            Err(note) => note,
        };
        match note.downcast::<Called>() {
            Ok(called) => self.after_call(*called, world, now_ms),
            Err(_) => Outcome::done(),
        }
    }

    fn read(
        &mut self,
        world: &World,
        command: &temet_work_world::Command,
    ) -> Option<Result<temet_work_world::Answer, String>> {
        use temet_work_world::{
            Answer, Command,
            search::{ListedIssue, matching_issues},
        };
        let Command::SearchIssues {
            project,
            words,
            hide,
        } = command
        else {
            return None;
        };
        Some(self.listing(world, project).map(|(texts, _, _)| {
            let (texts, project, words, hide) = (
                Arc::clone(texts),
                project.clone(),
                words.clone(),
                hide.clone(),
            );
            Answer::Later(Box::new(move || {
                let rows =
                    texts
                        .iter()
                        .filter(|(key, _)| !hide.contains(*key))
                        .map(|(key, kept)| ListedIssue {
                            project: &project,
                            key,
                            title: &kept.title,
                            body: &kept.text,
                            listed_last: kept.listed_last,
                        });
                let numbers = matching_issues(&project, &words, rows)?;
                Ok(serde_json::json!({"numbers":numbers}).to_string())
            }))
        }))
    }

    fn issue_text(&self, world: &World, issue: &IssueId) -> Option<Result<IssueText, String>> {
        Some(self.read(world, issue))
    }

    fn addresses(&self, world: &World) -> BTreeMap<ProjectId, Addresses> {
        sources(world)
            .into_iter()
            .filter_map(|(id, tracker, name)| {
                let issues = self.adapter(&tracker)?.address(&name)?;
                Some((
                    id,
                    Addresses {
                        issues: Some(issues),
                        code: None,
                        issue: self.adapter(&tracker)?.issue_address(&name),
                        pull: None,
                    },
                ))
            })
            .collect()
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, _now_ms: u64) -> Outcome {
        if let Effect::CloseFinding { issue } = effect {
            return self.close_finding(world, issue, _now_ms);
        }
        if let Effect::PublishPlan { issue } = effect {
            return self
                .publish(world, issue, _now_ms)
                .0
                .map_or_else(Outcome::done, Outcome::later);
        }
        if let Effect::RunSchedule { project, run } = effect {
            return self.open_issue(world, project, run, _now_ms);
        }
        if let Effect::ReadCaseText {
            project,
            key,
            at_ms,
        } = effect
        {
            return self.read_case_text(world, project, key, *at_ms);
        }
        self.closing
            .retain(|id| !world.issues.get(id).is_some_and(|i| i.stage == Stage::Done));
        if let Effect::Close { issue } = effect
            && (self.closing.contains(issue)
                || world
                    .issues
                    .get(issue)
                    .is_some_and(|i| !i.after_merge.is_empty()))
        {
            return Outcome::done();
        }
        if let Effect::Reopen { issue } = effect
            && (self.reopening.contains(issue)
                || world
                    .issues
                    .get(issue)
                    .is_none_or(|i| i.after_merge.is_empty()))
        {
            return Outcome::done();
        }
        let source = match effect {
            Effect::Close { issue }
            | Effect::Reopen { issue }
            | Effect::ReadIssue { issue }
            | Effect::Retitle { issue, .. }
            | Effect::BlockedBy { issue, .. } => &issue.project,
            Effect::File { source, .. } => source,
            _ => return Outcome::NotMine,
        };
        let gone = !matches!(effect, Effect::File { .. });
        let (tracker, tracker_id, name) = match self.writes_to(world, source, gone) {
            Ok(found) => found,
            Err(why) => return Outcome::Failed(why),
        };
        let blocks = tracker.blocks();
        let filing = match effect {
            Effect::File {
                source,
                group,
                agent,
                ..
            } => (source.clone(), name.clone(), group.clone(), agent.clone()),
            _ => (
                source.clone(),
                name.clone(),
                temet_work_world::ids::GroupId::new(""),
                temet_work_world::ids::AgentId::new(""),
            ),
        };
        let work = match effect.clone() {
            Effect::File {
                source,
                group,
                agent,
                title,
                body,
                labels,
                milestone,
                depends_on,
                part_of,
            } => {
                let mut links: Vec<(IssueId, String)> = depends_on
                    .into_iter()
                    .map(|on| {
                        let key = tracker_key(world, &source, &on);
                        (on, key)
                    })
                    .collect();
                let body = if links.is_empty() || tracker.links() {
                    body
                } else {
                    let line = depends_on_line(&links);
                    links.clear();
                    if body.trim().is_empty() {
                        line
                    } else {
                        format!("{}\n\n{line}", body.trim_end())
                    }
                };
                let lost_parent = part_of.clone();
                work(
                    blocks,
                    async move {
                        let milestone = milestone.as_ref().map(|m| m.0.as_str());
                        let (created, unlabelled) = if !labels.is_empty() && tracker.sets_labels() {
                            (
                                tracker
                                    .create_labelled(&name, &title, &body, milestone, &labels)
                                    .await,
                                Vec::new(),
                            )
                        } else {
                            (
                                tracker.create(&name, &title, &body, milestone).await,
                                labels,
                            )
                        };
                        let (mut linked, mut unlinked) = (Vec::new(), Vec::new());
                        if let Ok(new) = &created {
                            for (on, key) in links {
                                match tracker.block(&name, &new.key, &key).await {
                                    Ok(()) => linked.push((on, key)),
                                    Err(e) => unlinked.push((on, e.to_string())),
                                }
                            }
                        }
                        Called::Filed {
                            source,
                            name,
                            group,
                            agent,
                            part_of,
                            created,
                            unlabelled,
                            linked,
                            unlinked,
                        }
                    },
                    {
                        let (source, name, group, agent) = filing;
                        move |why| Called::Filed {
                            source,
                            name,
                            group,
                            agent,
                            part_of: lost_parent,
                            unlabelled: Vec::new(),
                            created: Err(TrackerError::Other(why)),
                            linked: Vec::new(),
                            unlinked: Vec::new(),
                        }
                    },
                )
            }
            Effect::BlockedBy { issue, on } => {
                let key = tracker_key(world, &issue.project, &on);
                let lost = (issue.clone(), on.clone(), name.clone());
                work(
                    blocks,
                    async move {
                        let result = tracker.block(&name, &issue.key, &key).await;
                        Called::Linked {
                            issue,
                            on,
                            tracker_id,
                            name,
                            result,
                        }
                    },
                    move |why| Called::Linked {
                        issue: lost.0,
                        on: lost.1,
                        tracker_id,
                        name: lost.2,
                        result: Err(TrackerError::Other(why)),
                    },
                )
            }
            Effect::Reopen { issue } => {
                self.reopening.insert(issue.clone());
                let lost = issue.clone();
                work(
                    blocks,
                    async move {
                        let result = tracker.reopen(&name, &issue.key).await;
                        Called::Reopened { issue, result }
                    },
                    move |why| Called::Reopened {
                        issue: lost,
                        result: Err(TrackerError::Other(why)),
                    },
                )
            }
            Effect::Close { issue } => {
                self.closing.insert(issue.clone());
                let lost = issue.clone();
                let comment = world
                    .issues
                    .get(&issue)
                    .filter(|i| !i.pieces.is_empty() && !self.commented_closes.contains(&issue))
                    .map(|i| {
                        format!(
                            "Completed in pieces: {}.",
                            i.pieces
                                .iter()
                                .map(ToString::to_string)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    });
                work(
                    blocks,
                    async move {
                        let commented = if let Some(text) = comment {
                            if let Err(e) = tracker.comment(&name, &issue.key, &text).await {
                                return Called::Closed {
                                    issue,
                                    commented: false,
                                    result: Err(e),
                                };
                            }
                            true
                        } else {
                            false
                        };
                        let result = finding::close(&*tracker, &name, &issue.key).await;
                        Called::Closed {
                            issue,
                            commented,
                            result,
                        }
                    },
                    move |why| Called::Closed {
                        issue: lost,
                        commented: false,
                        result: Err(TrackerError::Other(why)),
                    },
                )
            }
            Effect::ReadIssue { issue } if world.issues.contains_key(&issue) => {
                return Outcome::done();
            }
            Effect::ReadIssue { issue } => {
                let lost = issue.clone();
                work(
                    blocks,
                    async move {
                        let result = tracker.issue(&name, &issue.key).await;
                        Called::IssueRead { issue, result }
                    },
                    move |why| Called::IssueRead {
                        issue: lost,
                        result: Err(TrackerError::Other(why)),
                    },
                )
            }
            Effect::Retitle { issue, title } => {
                let lost = (issue.clone(), title.clone(), name.clone());
                work(
                    blocks,
                    async move {
                        let result = tracker.retitle(&name, &issue.key, &title).await;
                        Called::Retitled {
                            issue,
                            title,
                            tracker_id,
                            name,
                            result,
                        }
                    },
                    move |why| Called::Retitled {
                        issue: lost.0,
                        title: lost.1,
                        tracker_id,
                        name: lost.2,
                        result: Err(TrackerError::Other(why)),
                    },
                )
            }
            _ => return Outcome::NotMine,
        };
        Outcome::later(work)
    }
}

impl Trackers {
    /// Reads case `key`'s issue text as it stood at `at_ms` from `project`'s tracker,
    /// away from the loop. A read of the same case already running gives nothing; a
    /// project with no tracker to read gives the case's text as unread, with why.
    fn read_case_text(
        &mut self,
        world: &World,
        project: &ProjectId,
        key: &str,
        at_ms: u64,
    ) -> Outcome {
        let reading = (project.clone(), key.to_string());
        if self.reading_cases.contains(&reading) {
            return Outcome::done();
        }
        let unread = |why: String| Outcome::Done {
            events: vec![Event::CaseText {
                project: project.clone(),
                key: key.to_string(),
                from: Err(why),
            }],
            effects: Vec::new(),
        };
        let Some((_, tracker_id, name)) =
            sources(world).into_iter().find(|(id, _, _)| id == project)
        else {
            return unread(format!("{project} has no tracker configured"));
        };
        let Some(adapter) = self.adapter(&tracker_id) else {
            return unread(format!("no tracker \"{tracker_id}\" in this build"));
        };
        let tracker = Arc::clone(&adapter.tracker);
        let blocks = tracker.blocks();
        self.reading_cases.insert(reading.clone());
        let (project, key) = reading.clone();
        Outcome::later(work(
            blocks,
            async move {
                let read = tracker
                    .issue_text_at(&name, &key, at_ms)
                    .await
                    .map_err(|e| format!("reading issue {key} of {name}: {e}"));
                Called::CaseText { project, key, read }
            },
            move |why| Called::CaseText {
                project: reading.0,
                key: reading.1,
                read: Err(why),
            },
        ))
    }

    /// Takes in what a sync read: with nothing to write or check, its changes
    /// now; otherwise the work that writes and checks what the read shows,
    /// decided against the world as it is when the read comes back.
    fn after_read(&mut self, read: Read, world: &World, now_ms: u64) -> Outcome {
        let observed = match (&read.open, &read.stamp) {
            (Ok(open), Some(stamp))
                if world
                    .configured(&read.source)
                    .is_ok_and(|p| p.name == read.name) =>
            {
                world
                    .sample(&read.source, feed::Part::Issues, Some(stamp))
                    .map(|mut sample| {
                        sample.listed(
                            now_ms,
                            open.iter()
                                .filter(|t| !t.closed)
                                .map(TrackedIssue::observation),
                        );
                        sample.finish()
                    })
                    .unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let observed_plans = self.observe_plans(world, &read);
        let mut outcome = self.apply_read(read, world, now_ms);
        if let Outcome::Done { events, .. } | Outcome::Later { events, .. } = &mut outcome {
            events.splice(0..0, observed_plans);
            events.extend(observed);
        }
        outcome
    }

    fn apply_read(&mut self, read: Read, world: &World, now_ms: u64) -> Outcome {
        let Read {
            source,
            name,
            open,
            milestones,
            ..
        } = read;
        let open = match open {
            Ok(open) => open,
            Err(e) => {
                self.syncing.remove(&source);
                self.sync_failed(world, source, format!("{name}: {e}"), now_ms);
                return Outcome::done();
            }
        };
        let open = self.keep_written(&source, open, now_ms);
        let open = self.keep_linked(world, &source, open, now_ms);
        let sources = sources(world);
        let tracker = sources
            .iter()
            .find(|(id, _, _)| id == &source)
            .and_then(|(_, tracker_id, _)| self.adapter(tracker_id))
            .map(|a| Arc::clone(&a.tracker));
        let Some(tracker) = tracker else {
            self.syncing.remove(&source);
            return Outcome::done();
        };
        let by_loop = |id: &IssueId| {
            world
                .issues
                .get(id)
                .is_some_and(|i| i.closed_by_loop && i.after_merge.is_empty())
        };
        self.failed_closes
            .retain(|id| id.project != source || by_loop(id));
        let mut closes: Vec<Effect> = open
            .iter()
            .map(|t| IssueId::new(source.0.clone(), t.key.as_str()))
            .filter(|id| by_loop(id))
            .chain(
                self.failed_closes
                    .iter()
                    .filter(|id| id.project == source)
                    .cloned(),
            )
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|issue| Effect::Close { issue })
            .collect();
        closes.extend(
            world
                .projects
                .values()
                .flat_map(|p| &p.after_merge.failed)
                .filter(|id| id.project == source && !open.iter().any(|t| t.key == id.key))
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .map(|issue| Effect::Reopen { issue }),
        );
        closes.extend(self.key_titles(world, &source, &open));
        let dependencies: Vec<(IssueId, String, Route)> =
            unknown_dependencies(world, &source, &open)
                .into_iter()
                .map(|(issue, written)| {
                    let route = self.route(&sources, &issue);
                    (issue, written, route)
                })
                .collect();
        if dependencies.is_empty() {
            let checked = Checked {
                source,
                name,
                open,
                milestones,
                closes: closes.clone(),
                dependencies: Vec::new(),
            };
            return Outcome::Done {
                events: self.after_checks(checked, world, now_ms),
                effects: closes,
            };
        }
        let lost = SyncLost {
            source: source.clone(),
            name: name.clone(),
        };
        let blocks = tracker.blocks()
            || dependencies
                .iter()
                .any(|(_, _, r)| r.as_ref().is_ok_and(|(t, ..)| t.blocks()));
        Outcome::later(work(
            blocks,
            async move {
                let mut checked = Vec::new();
                for (issue, written, route) in dependencies {
                    let closed = match route {
                        Ok((held, tracker_id, name)) => {
                            held.closed(&name, &issue.key).await.map_err(|e| {
                                format!(
                                    ", which the {tracker_id} tracker cannot confirm closed: {e}"
                                )
                            })
                        }
                        Err(why) => Err(why),
                    };
                    checked.push((issue, written, closed));
                }
                Ok::<Checked, (SyncLost, String)>(Checked {
                    source,
                    name,
                    open,
                    milestones,
                    closes,
                    dependencies: checked,
                })
            },
            move |why| Err((lost, why)),
        ))
    }

    /// Takes in a whole sync: the changes it found, and what it could not do.
    fn after_checks(&mut self, checked: Checked, world: &World, now_ms: u64) -> Vec<Event> {
        let Checked {
            source,
            name,
            open,
            milestones,
            dependencies,
            ..
        } = checked;
        self.syncing.remove(&source);
        self.errors.remove(&source);
        let mut events = Vec::new();
        let mut unsure = Vec::new();
        let filed = self.filed_during.remove(&source).unwrap_or_default();
        let milestones = match milestones {
            Ok(listed) => {
                let current =
                    |(id, _, as_of): &(ProjectId, String, String)| (id, as_of) == (&source, &name);
                if to_sync(world).iter().any(current) {
                    let read = self.count_open(world, &source, &open, &filed);
                    self.open_issues.insert(source.clone(), read);
                }
                milestone_changes(world, &source, &listed)
            }
            Err(e) => {
                unsure.push(format!("its milestones cannot be read: {e}"));
                Vec::new()
            }
        };
        for (issue, written, closed) in dependencies {
            let listed_elsewhere = issue.project != source
                && self
                    .texts
                    .get(&issue.project)
                    .is_none_or(|t| t.contains_key(&issue.key));
            match closed {
                Ok(true) => events.push(Event::IssueSynced {
                    labels: None,
                    issue,
                    title: String::new(),
                    milestone: None,
                    depends_on: Vec::new(),
                    order: 0,
                    from_outside: false,
                    closed: true,
                }),
                Ok(false) if listed_elsewhere => {}
                Ok(false) => unsure.push(format!(
                    "an issue depends on {written}, which is open but was not listed"
                )),
                Err(why) => unsure.push(format!("an issue depends on {written}{why}")),
            }
        }
        if unsure.is_empty() {
            self.failed_since.remove(&source);
            self.read_ok_ms.insert(source.clone(), now_ms);
            self.retries.remove(&source);
        } else {
            self.sync_failed(
                world,
                source.clone(),
                format!("{}: {}", name, unsure.join("; ")),
                now_ms,
            );
        }
        events.extend(changes(world, &source, &open).into_iter().filter(|e| {
            !matches!(e, Event::IssueSynced { issue, closed: true, .. } if filed.contains(issue))
        }));
        events.extend(milestones);
        let mut texts: BTreeMap<String, Kept> = open
            .into_iter()
            .map(|t| {
                let kept = Kept {
                    title: t.title,
                    text: t.body,
                    meta: t.meta,
                    listed_last: true,
                };
                (t.key, kept)
            })
            .collect();
        if let Some(last) = self.texts.get(&source) {
            for i in world
                .issues
                .values()
                .filter(|i| i.id.project == source && held(i))
            {
                if let Some(kept) = last.get(&i.id.key) {
                    texts.entry(i.id.key.clone()).or_insert_with(|| Kept {
                        listed_last: false,
                        ..kept.clone()
                    });
                }
            }
        }
        self.texts.insert(source, Arc::new(texts));
        events
    }

    /// Takes in what a call an effect asked for did.
    fn after_call(&mut self, called: Called, world: &World, now_ms: u64) -> Outcome {
        match called {
            Called::Filed {
                source,
                name,
                group,
                agent,
                part_of,
                created,
                unlabelled,
                linked,
                unlinked,
            } => match created {
                Ok(mut created) => {
                    for (_, key) in &linked {
                        if !created.depends_on.contains(key) {
                            created.depends_on.push(key.clone());
                        }
                    }
                    let synced = synced(world, &source, &created);
                    let issue = IssueId::new(source.0.clone(), created.key.as_str());
                    let made = linked.into_iter().map(|(on, _)| Event::DependencyLinked {
                        issue: issue.clone(),
                        on,
                        at_ms: now_ms,
                    });
                    if self.syncing.contains(&source) {
                        self.filed_during
                            .entry(source.clone())
                            .or_default()
                            .insert(issue.clone());
                    }
                    let mut events = Vec::new();
                    let observed = world.observe_body(&issue, &created.body);
                    let filed = Event::IssueFiled {
                        group,
                        agent,
                        issue: issue.clone(),
                        title: created.title,
                        milestone: created.milestone.map(MilestoneId::new),
                        part_of: part_of.clone(),
                        unlinked,
                        unlabelled,
                    };
                    if part_of.is_some() {
                        events.push(filed.clone());
                    }
                    events.push(synced);
                    events.extend(made);
                    if part_of.is_none() {
                        events.push(filed);
                    }
                    events.extend(observed);
                    Outcome::Done {
                        events,
                        effects: Vec::new(),
                    }
                }
                Err(e) => Outcome::Failed(format!("filing in {name}: {e}")),
            },
            Called::Reopened { issue, result } => {
                self.reopening.remove(&issue);
                match result {
                    Ok(()) => Outcome::done(),
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
            Called::Closed {
                issue,
                commented,
                result,
            } => {
                if commented {
                    self.commented_closes.insert(issue.clone());
                }
                match result {
                    Ok(()) => {
                        self.failed_closes.remove(&issue);
                        Outcome::done()
                    }
                    Err(e) => {
                        self.closing.remove(&issue);
                        self.failed_closes.insert(issue);
                        Outcome::Failed(e.to_string())
                    }
                }
            }
            Called::IssueRead { issue, result } => match result {
                Ok(Some(t)) if !world.issues.contains_key(&issue) => {
                    let mut event = synced(world, &issue.project, &t);
                    if let Event::IssueSynced { closed, .. } = &mut event {
                        *closed = t.closed;
                    }
                    Outcome::Done {
                        events: std::iter::once(event)
                            .chain(world.observe_body(&issue, &t.body))
                            .collect(),
                        effects: Vec::new(),
                    }
                }
                Ok(Some(t)) => Outcome::Done {
                    events: world.observe_body(&issue, &t.body).into_iter().collect(),
                    effects: Vec::new(),
                },
                Ok(None) | Err(TrackerError::NotFound(_)) => Outcome::done(),
                Err(e) => Outcome::Failed(format!("reading {issue} from its tracker: {e}")),
            },
            Called::Retitled {
                issue,
                title,
                tracker_id,
                name,
                result,
            } => match result {
                Ok(()) => {
                    self.written.insert(issue, Written { title, at_ms: None });
                    Outcome::done()
                }
                Err(e) => Outcome::Failed(format!(
                    "the {tracker_id} tracker did not take the title of issue {} of {name}: {e}",
                    issue.key
                )),
            },
            Called::Linked {
                issue,
                on,
                tracker_id,
                name,
                result,
            } => match result {
                Ok(()) => Outcome::Done {
                    events: vec![Event::DependencyLinked {
                        issue,
                        on,
                        at_ms: now_ms,
                    }],
                    effects: Vec::new(),
                },
                Err(e) => Outcome::Failed(format!(
                    "the {tracker_id} tracker did not link issue {} of {name} as blocked by {on}: {e}",
                    issue.key
                )),
            },
            Called::CaseText { project, key, read } => {
                self.reading_cases.remove(&(project.clone(), key.clone()));
                let (from, effects) = match read {
                    Ok((text, from)) => (
                        Ok(from),
                        vec![Effect::KeepCaseBody {
                            project: project.clone(),
                            key: key.clone(),
                            diff: None,
                            text: Some(text),
                        }],
                    ),
                    Err(why) => (Err(why), Vec::new()),
                };
                Outcome::Done {
                    events: vec![Event::CaseText { project, key, from }],
                    effects,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use temet_work_core::host::{Reported, carry_out_here, due_here};
    use temet_work_core::ids::{AgentId, GroupId};

    fn issue(key: &str, milestone: Option<&str>) -> TrackedIssue {
        TrackedIssue {
            meta: None,
            key: key.into(),
            title: format!("issue {key}"),
            body: String::new(),
            milestone: milestone.map(String::from),
            depends_on: vec![],
            order: key.parse().unwrap_or(0),
            from_outside: false,
            closed: false,
        }
    }

    fn fake() -> FakeTracker {
        FakeTracker {
            issues: vec![
                ("ankh/morpork".into(), issue("1", Some("Watch"))),
                ("ankh/morpork".into(), issue("2", None)),
            ],
            milestones: vec![
                (
                    "ankh/morpork".into(),
                    TrackedMilestone {
                        title: "Watch".into(),
                        open: 1,
                        due: Some("2026-12-12".into()),
                        number: Some(1),
                    },
                ),
                (
                    "ankh/morpork".into(),
                    TrackedMilestone {
                        title: "Snuff".into(),
                        open: 0,
                        due: None,
                        number: None,
                    },
                ),
            ],
            ..FakeTracker::default()
        }
    }

    /// The milestone events among `events`, as (milestone, due date, open).
    fn milestones_in(events: &[Event]) -> Vec<(&str, Option<&str>, bool)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::MilestoneSynced {
                    milestone,
                    due,
                    open,
                    ..
                } => Some((milestone.0.as_str(), due.as_deref(), *open)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_sync_runs_as_work_one_per_source_at_a_time_and_names_when_the_next_is_due() {
        let w = configured();
        let mut part = Trackers::default().every(60_000);
        part.add(Box::new(fake()));
        let due = part.due(&w, 1_000);
        assert!(due.events.is_empty(), "nothing is read on the loop");
        assert_eq!(due.work.len(), 1, "one sync, as work");
        assert_eq!(due.next_ms, None, "its source is syncing");
        let again = part.due(&w, 2_000);
        assert!(again.work.is_empty(), "no second sync while the first runs");
        let mut events = Vec::new();
        for work in due.work {
            if let Outcome::Done { events: e, .. } = part.settled(work.wait(), &w, 3_000) {
                events.extend(e);
            }
        }
        assert!(
            !events.is_empty(),
            "the sync's changes come back with its work"
        );
        let after = part.due(&w, 4_000);
        assert!(after.work.is_empty());
        assert_eq!(after.next_ms, Some(61_000), "a minute after it started");
        assert_eq!(part.due(&w, 61_000).work.len(), 1, "due again then");
    }

    #[test]
    fn a_milestones_due_date_is_logged_once_and_again_only_when_it_changes() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        assert_eq!(
            milestones_in(&first),
            [("Watch", Some("2026-12-12"), true), ("Snuff", None, true)]
        );
        apply(&mut w, &first);
        assert_eq!(
            w.milestones[&ProjectId::new("ankh")][&MilestoneId::new("Watch")],
            temet_work_core::model::OpenMilestone {
                due: Some("2026-12-12".into()),
                number: Some(1),
            }
        );
        assert_eq!(
            due_here(&mut part, &w, 1).events,
            [],
            "an unchanged sync logs nothing"
        );
        let mut moved = fake();
        moved.milestones[0].1.due = Some("2026-12-19".into());
        moved.milestones.pop();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(moved));
        let next = due_here(&mut part, &w, 2).events;
        assert_eq!(
            milestones_in(&next),
            [("Watch", Some("2026-12-19"), true), ("Snuff", None, false)]
        );
        apply(&mut w, &next);
        assert_eq!(due_here(&mut part, &w, 3).events, []);
    }

    #[test]
    fn each_projects_issues_have_the_address_its_tracker_gives() {
        let mut w = configured();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("klatch"),
            tracker: "jira".into(),
            name: "KLA".into(),
            code_host: None,
            repo: None,
        });
        let mut part = Trackers::default();
        part.add(Box::new(fake()));
        let addresses = part.addresses(&w);
        assert_eq!(
            addresses[&ProjectId::new("ankh")].issues.as_deref(),
            Some("https://fake.example.com/ankh/morpork/issues")
        );
        assert!(!addresses.contains_key(&ProjectId::new("klatch")));
    }

    fn configured() -> World {
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "ankh/morpork".into(),
            code_host: None,
            repo: None,
        });
        w
    }

    fn apply(w: &mut World, events: &[Event]) {
        for e in events {
            w.apply(e);
        }
    }

    #[test]
    fn syncs_open_issues_once_then_only_changes() {
        let mut w = configured();
        let mut part = Trackers::default();
        let shared = Shared(Arc::new(Mutex::new(fake())));
        part.add(Box::new(shared.clone()));
        let first = due_here(&mut part, &w, 0);
        assert_eq!(first.problem, None);
        assert_eq!(first.events.len(), 6);
        assert_eq!(
            first
                .events
                .iter()
                .filter(|e| matches!(e, Event::IssueBodyObserved { .. }))
                .count(),
            2
        );
        apply(&mut w, &first.events);
        assert_eq!(
            due_here(&mut part, &w, 60_000 - 1).events,
            vec![],
            "not due yet"
        );
        assert_eq!(
            due_here(&mut part, &w, 60_000).events,
            vec![],
            "nothing changed"
        );
        let two = IssueId::new("ankh", "2");
        shared.fake().issues[1].1.from_outside = true;
        let changed = due_here(&mut part, &w, 120_000).events;
        assert!(matches!(
            changed.as_slice(),
            [Event::IssueSynced { issue, from_outside: true, .. }] if *issue == two
        ));
        apply(&mut w, &changed);
        assert!(due_here(&mut part, &w, 180_000).events.is_empty());
        for (minute, labels, count) in [
            (4, Some(vec!["night", "lamps", "lamps"]), 1),
            (5, Some(vec!["lamps", "night"]), 0),
            (6, Some(vec![]), 1),
            (7, Some(vec!["lamps"]), 1),
            (8, None, 0),
        ] {
            shared.fake().issues[1].1.meta = labels.map(|names| IssueMeta {
                labels: names
                    .into_iter()
                    .map(|name| Label {
                        name: name.into(),
                        colour: String::new(),
                    })
                    .collect(),
                ..Default::default()
            });
            let events = due_here(&mut part, &w, minute * 60_000).events;
            assert_eq!(events.len(), count, "minute {minute}");
            apply(&mut w, &events);
            if minute == 6 {
                assert_eq!(w.issues[&two].labels, Some(vec![]));
            }
        }
        shared.fake().issues[1].1.body = format!("{}é", "a".repeat(8191));
        let edit = due_here(&mut part, &w, 540_000).events;
        assert!(
            matches!(edit.as_slice(), [Event::IssueBodyObserved { issue, excerpt, .. }] if *issue == two && excerpt.len() == 8191)
        );
        apply(&mut w, &edit);
        assert!(due_here(&mut part, &w, 600_000).events.is_empty());
        assert_eq!(
            shared
                .fake()
                .conditional
                .load(std::sync::atomic::Ordering::SeqCst),
            10
        );
        shared.fake().issues[1].1.closed = true;
        let closed = due_here(&mut part, &w, 660_000).events;
        apply(&mut w, &closed);
        assert_eq!(w.issues[&two].labels, Some(vec!["lamps".into()]));
        assert_eq!(
            shared
                .fake()
                .conditional
                .load(std::sync::atomic::Ordering::SeqCst),
            11
        );
        assert!(matches!(
            closed.as_slice(),
            [Event::IssueSynced { issue, from_outside: true, closed: true, .. }] if *issue == two
        ));
    }

    /// A daemon that takes a project over, or starts again, starts from the
    /// ETags the last one kept, so its first read of each list is conditional.
    #[test]
    fn a_daemon_taking_a_project_over_reads_it_with_the_etags_kept() {
        let w = configured();
        let mut first = Trackers::default();
        first.add(Box::new(fake()));
        due_here(&mut first, &w, 0);
        let kept = first.kept();
        assert_eq!(
            kept.iter().map(|f| f.kind.as_str()).collect::<Vec<_>>(),
            ["tracker fake"]
        );
        assert!(first.kept().is_empty(), "each is given once");

        let cold = fake();
        let cold_conditional = Arc::clone(&cold.conditional);
        let mut fresh = Trackers::default();
        fresh.add(Box::new(cold));
        due_here(&mut fresh, &w, 0);
        assert_eq!(
            cold_conditional.load(std::sync::atomic::Ordering::SeqCst),
            0
        );

        let taking = fake();
        let conditional = Arc::clone(&taking.conditional);
        let mut next = Trackers::default();
        next.add(Box::new(taking));
        next.seed(&kept);
        due_here(&mut next, &w, 0);
        assert_eq!(conditional.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// Of two daemons sharing a store, only the one holding a project's claim
    /// asks its tracker; the other hears what it read as its events.
    #[test]
    fn only_the_daemon_holding_a_projects_claim_reads_its_tracker() {
        use temet_work_core::Claims;
        let w = configured();
        let project = w.projects.keys().next().expect("a project").clone();
        let as_daemon = |name: &str, holds: bool| {
            let mut w = w.clone();
            let mut claims = Claims {
                daemon: name.into(),
                ..Claims::default()
            };
            if holds {
                claims.projects.insert(project.clone());
            } else {
                claims
                    .others
                    .insert(Stream::Project(project.clone()), "vimes".into());
            }
            w.claims = Some(claims);
            w
        };
        let mut vimes = Trackers::default();
        vimes.add(Box::new(fake()));
        let read = due_here(&mut vimes, &as_daemon("vimes", true), 0);
        assert!(vimes.synced_at.contains_key(&project));
        assert!(!read.events.is_empty());
        let mut carrot = Trackers::default();
        carrot.add(Box::new(fake()));
        let read = due_here(&mut carrot, &as_daemon("carrot", false), 0);
        assert!(carrot.synced_at.is_empty(), "carrot asks no tracker");
        assert!(read.events.is_empty());
    }

    #[test]
    fn a_persons_ask_reads_once_even_while_held_and_is_consumed_while_syncing_or_on_replay() {
        use std::sync::atomic::Ordering;
        let mut w = configured();
        let id = ProjectId::new("ankh");
        let ask = Event::TrackerReadAsked {
            project: id.clone(),
        };
        w.apply(&ask);
        w.apply(&Event::Held);
        let tracker = fake();
        let reads = Arc::clone(&tracker.conditional);
        let mut part = Trackers::default().every(60_000);
        part.add(Box::new(tracker));
        due_here(&mut part, &w, 0);
        due_here(&mut part, &w, 1);
        assert_eq!(reads.load(Ordering::SeqCst), 0, "replay adds no read");
        w.apply(&ask);
        let mut jobs = part.due(&w, 2).work;
        assert_eq!(jobs.len(), 1);
        assert!(part.tracker_reads(&w)[&id].reading);
        w.apply(&ask);
        assert!(part.due(&w, 3).work.is_empty());
        let _ = part.settled(jobs.pop().unwrap().wait(), &w, 4);
        for now in 5..9 {
            due_here(&mut part, &w, now);
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        let state = &part.tracker_reads(&w)[&id];
        assert_eq!(state.read_ms, Some(4));
        assert!(!state.reading);
    }

    #[test]
    fn the_sync_every_setting_sets_how_often_a_project_is_synced() {
        use temet_work_core::settings::{Scope, Value};
        let mut w = configured();
        let source = w.projects.keys().next().expect("a project").clone();
        w.apply(&Event::SettingSet {
            scope: Scope::Project(source.clone()),
            role: None,
            key: "sync_every".into(),
            value: Value::Number(5),
            by: "person".into(),
        });
        let mut part = Trackers::default();
        part.add(Box::new(fake()));
        due_here(&mut part, &w, 0);
        due_here(&mut part, &w, 4_999);
        assert_eq!(part.synced_at[&source], 0, "five seconds have not passed");
        due_here(&mut part, &w, 5_000);
        assert_eq!(part.synced_at[&source], 5_000);
    }

    #[test]
    fn an_issue_closed_in_the_tracker_is_synced_as_closed() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let mut gone = fake();
        gone.issues.retain(|(_, i)| i.key != "2");
        let mut part = Trackers::default().every(0);
        part.add(Box::new(gone));
        let events = due_here(&mut part, &w, 1).events;
        assert!(
            matches!(events.as_slice(), [Event::IssueSynced { issue, closed: true, .. }, Event::RepositoryChanged{ change }, Event::RepositoryObserved { .. }] if issue.key == "2" && matches!(&change.detail,super::feed::Detail::Closed(t) if t.number=="2")),
            "{events:?}"
        );
    }

    /// A world that synced issue 2, took it to `stage` and then changed it with
    /// `change`.
    fn with_issue_two(stage: Stage, change: impl FnOnce(&mut Issue)) -> World {
        let mut w = configured();
        let t = issue("2", None);
        w.apply(&super::synced(&w, &ProjectId::new("ankh"), &t));
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "2")) {
            i.stage = stage;
            change(i);
        }
        w
    }

    const NOT_DONE: [Stage; 8] = [
        Stage::New,
        Stage::Refining,
        Stage::Ready,
        Stage::Working,
        Stage::InReview { round: 1 },
        Stage::Fixing { round: 1 },
        Stage::Arbitration { round: 3 },
        Stage::Merging,
    ];

    /// Whether `events` is one close of issue 2.
    fn closes_two(events: &[Event]) -> bool {
        matches!(events, [Event::IssueSynced { issue, closed: true, .. }] if issue.key == "2")
    }

    #[test]
    fn changes_leaves_out_a_close_only_while_the_issue_finishes() {
        let ankh = ProjectId::new("ankh");
        for stage in NOT_DONE {
            let finishing = stage == Stage::Merging;
            let w = with_issue_two(stage, |i| i.has_merged = true);
            let events = changes(&w, &ankh, &[]);
            assert_eq!(closes_two(&events), !finishing, "{stage:?}: {events:?}");
        }
        let w = with_issue_two(Stage::Fixing { round: 1 }, |i| {
            i.merged.insert(ProjectId::new("ankh"));
        });
        assert_eq!(changes(&w, &ankh, &[]), []);
    }

    #[test]
    fn changes_reports_the_close_of_an_issue_that_merged_nothing() {
        let w = with_issue_two(Stage::Working, |_| ());
        let events = changes(&w, &ProjectId::new("ankh"), &[]);
        assert!(closes_two(&events), "{events:?}");
    }

    /// A fake the test still reaches after the part has taken it.
    #[derive(Clone)]
    struct Shared(std::sync::Arc<std::sync::Mutex<FakeTracker>>);

    impl Shared {
        fn fake(&self) -> std::sync::MutexGuard<'_, FakeTracker> {
            self.0.lock().expect("the fake")
        }
    }

    impl BlockingTracker for Shared {
        fn issue(&mut self, p: &str, k: &str) -> Result<Option<TrackedIssue>, TrackerError> {
            self.fake().issue(p, k)
        }
        fn plan_issue(&mut self, p: &str, k: &str) -> Result<Document, TrackerError> {
            self.fake().plan_issue(p, k)
        }
        fn add_labels(&mut self, p: &str, k: &str, labels: &[String]) -> Result<(), TrackerError> {
            self.fake().add_labels(p, k, labels)
        }
        fn plan_block(&mut self, p: &str, k: &str, on: &str) -> Result<bool, TrackerError> {
            self.fake().plan_block(p, k, on)
        }
        fn unblock(&mut self, p: &str, k: &str, on: &str) -> Result<(), TrackerError> {
            self.fake().unblock(p, k, on)
        }
        fn edit_lines(
            &mut self,
            p: &str,
            k: &str,
            doc: &Document,
            edit: &LineEdit,
        ) -> Result<(), TrackerError> {
            self.fake().edit_lines(p, k, doc, edit)
        }
        fn id(&self) -> &'static str {
            "fake"
        }
        fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
            self.fake().issues(project)
        }
        fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
            self.fake().milestones(project)
        }
        fn address(&self, project: &str) -> Option<String> {
            self.fake().address(project)
        }
        fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
            self.fake().closed(project, key)
        }
        fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
            self.fake().comment(project, key, text)
        }
        fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
            self.fake().close(project, key)
        }
        fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
            self.fake().reopen(project, key)
        }
        fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
            self.fake().retitle(project, key, title)
        }
        fn block(&mut self, project: &str, key: &str, on: &str) -> Result<(), TrackerError> {
            self.fake().block(project, key, on)
        }
        fn links(&self) -> bool {
            self.fake().links
        }
        fn create(
            &mut self,
            project: &str,
            title: &str,
            body: &str,
            milestone: Option<&str>,
        ) -> Result<TrackedIssue, TrackerError> {
            self.fake().create(project, title, body, milestone)
        }
    }

    #[test]
    fn publish_once_across_revisions_sync_and_claim_transfer() {
        use temet_work_core::{Claims, model::Plan, plans::Entry};
        let mut w = configured();
        let shared = Shared(Arc::new(Mutex::new(fake())));
        let mut part = Trackers::default().every(100);
        part.add(Box::new(shared.clone()));
        let id = |key: &str| IssueId::new("ankh", key);
        {
            let mut fake = shared.fake();
            fake.issues.push(("ankh/morpork".into(), issue("7", None)));
            fake.issues[0].1.meta = listing_meta(Some(&serde_json::json!(["night"])), None);
            fake.issues[0].1.depends_on.push("2".into());
        }
        apply(&mut w, &due_here(&mut part, &configured(), 0).events);
        let submit = |w: &mut World, key: &str, wait: bool| {
            w.issues.get_mut(&id(key)).unwrap().stage = Stage::Refining;
            w.apply(&Event::PlanWritten {
                issue: id(key),
                plan: Plan {
                    labels: if key == "1" {
                        vec!["lamps".into()]
                    } else {
                        vec![]
                    },
                    functions: vec!["light_lamp".into(), "trim_wick".into()],
                    depends_on: if wait { vec![id("2"), id("7")] } else { vec![] },
                    ..Default::default()
                },
            });
            let revision = w.issues[&id(key)].publication.revision;
            w.apply(&Event::PlanCompared {
                issue: id(key),
                revision,
            });
        };
        let tick = |part: &mut Trackers, w: &mut World, at| {
            let report = due_here(part, w, at);
            for event in &report.events {
                w.apply_at(at, event);
            }
            report.events
        };
        submit(&mut w, "1", true);
        w.claims = Some(Claims::default());
        assert!(part.due(&w, 1).work.is_empty());
        w.claims = Some(Claims {
            issues: [id("1")].into(),
            ..Default::default()
        });
        let delayed = part.due(&w, 2).work;
        assert_eq!(delayed.len(), 1);
        assert!(part.due(&w, 3).work.is_empty());
        let Outcome::Done { events, .. } =
            part.settled(delayed.into_iter().next().unwrap().wait(), &w, 4)
        else {
            panic!("published")
        };
        for event in events {
            w.apply_at(4, &event);
        }
        assert_eq!(shared.fake().mutations, ["block 1 7", "labels 1"]);
        assert_eq!(
            shared.fake().issues[0]
                .1
                .meta
                .as_ref()
                .unwrap()
                .labels
                .len(),
            2
        );
        w.claims = None;
        tick(&mut part, &mut w, 100);
        shared.fake().issues[0]
            .1
            .meta
            .as_mut()
            .unwrap()
            .labels
            .retain(|l| l.name != "lamps");
        let observed = tick(&mut part, &mut w, 200);
        assert_eq!(
            observed
                .iter()
                .filter(|e| matches!(e, Event::PlanObserved { .. }))
                .count(),
            1
        );
        assert!(observed.iter().any(|e| matches!(
            e,
            Event::IssueSynced {
                issue,
                labels: Some(labels),
                ..
            } if issue == &id("1") && labels == &["night"]
        )));
        assert!(
            w.issues[&id("1")]
                .publication
                .deleted
                .contains(&Entry::Label("lamps".into()))
        );
        let mut w = World::from_loaded(w.objects(), Default::default());
        submit(&mut w, "1", false);
        tick(&mut part, &mut w, 201);
        assert_eq!(shared.fake().issues[0].1.depends_on, ["2"]);
        assert_eq!(
            shared.fake().mutations,
            ["block 1 7", "labels 1", "unblock 1 7"]
        );
        submit(&mut w, "2", false);
        tick(&mut part, &mut w, 202);
        assert_eq!(shared.fake().issues[0].1.body, "Related: #2");
        assert_eq!(shared.fake().issues[1].1.body, "Related: #1");
        assert_eq!(shared.fake().mutations.len(), 5);
        tick(&mut part, &mut w, 300);
        shared.fake().issues[0].1.body.clear();
        tick(&mut part, &mut w, 400);
        submit(&mut w, "1", false);
        assert!(part.due(&w, 401).work.is_empty());
        assert_eq!(shared.fake().single_reads, 4);
        w.issues.get_mut(&id("2")).unwrap().stage = Stage::Refining;
        w.apply(&Event::PlanWritten {
            issue: id("2"),
            plan: Plan::default(),
        });
        tick(&mut part, &mut w, 402);
        assert_eq!(shared.fake().mutations.len(), 6);
        assert!(shared.fake().issues[1].1.body.is_empty());
        assert!(w.plans.dirty.is_empty());
        {
            let mut fake = shared.fake();
            fake.links = false;
            fake.issues[0].1.body = "Watch rota\nDepends on #2".into();
        }
        let mut text_part = Trackers::default();
        text_part.add(Box::new(shared.clone()));
        w.claims = Some(Claims {
            issues: [id("1")].into(),
            ..Default::default()
        });
        submit(&mut w, "1", true);
        tick(&mut text_part, &mut w, 500);
        assert_eq!(
            shared.fake().issues[0].1.body,
            "Watch rota\nDepends on #2\nDepends on #7"
        );
        submit(&mut w, "1", false);
        tick(&mut text_part, &mut w, 501);
        assert_eq!(shared.fake().issues[0].1.body, "Watch rota\nDepends on #2");
        assert_eq!(shared.fake().mutations.len(), 8);
        submit(&mut w, "7", false);
        shared.fake().line_before_edit = Some("Related: #7".into());
        tick(&mut text_part, &mut w, 502);
        let related = Entry::Related(id("7"));
        let retry = w.issues[&id("1")].publication.retry_ms;
        assert!(!w.issues[&id("1")].publication.present.contains(&related));
        tick(&mut text_part, &mut w, retry.expect("the edit was refused"));
        let publication = &w.issues[&id("1")].publication;
        assert!(publication.present.contains(&related));
        assert!(!publication.owned.contains(&related));
        w.issues.get_mut(&id("1")).unwrap().stage = Stage::Refining;
        w.apply(&Event::PlanWritten {
            issue: id("1"),
            plan: Plan::default(),
        });
        tick(&mut text_part, &mut w, retry.unwrap() + 1);
        assert_eq!(
            shared.fake().issues[0].1.body,
            "Watch rota\nDepends on #2\nRelated: #7"
        );
        assert_eq!(shared.fake().mutations.len(), 8);
    }

    #[test]
    fn a_freshly_restored_plan_blocker_is_observed_before_any_absent_sync() {
        use temet_work_core::{model::Plan, plans::Entry};
        let mut w = configured();
        let shared = Shared(Arc::new(Mutex::new(fake())));
        let mut part = Trackers::default().every(0);
        part.add(Box::new(shared.clone()));
        let initial = due_here(&mut part, &w, 0).events;
        apply(&mut w, &initial);
        let id = IssueId::new("ankh", "1");
        let on = IssueId::new("ankh", "2");
        let submit = |w: &mut World, plan: Plan| {
            w.issues.get_mut(&id).unwrap().stage = Stage::Refining;
            w.apply(&Event::PlanWritten {
                issue: id.clone(),
                plan,
            });
        };
        submit(
            &mut w,
            Plan {
                depends_on: vec![on.clone()],
                ..Default::default()
            },
        );
        let published = due_here(&mut part, &w, 1).events;
        apply(&mut w, &published);
        assert_eq!(shared.fake().mutations, ["block 1 2"]);
        submit(&mut w, Plan::default());
        let unblocked = due_here(&mut part, &w, 2).events;
        apply(&mut w, &unblocked);
        let blocker = Entry::Blocker(on.clone());
        assert_eq!(shared.fake().mutations, ["block 1 2", "unblock 1 2"]);
        assert!(w.issues[&id].publication.removed.contains(&blocker));

        shared.fake().issues[0].1.depends_on.push("2".into());
        let restored = due_here(&mut part, &w, 3).events;
        assert!(
            restored.iter().any(|event| matches!(
                event,
                Event::PlanObserved { issue, seen, .. }
                    if issue == &id && seen.contains(&blocker)
            )),
            "{restored:?}"
        );
        apply(&mut w, &restored);
        let reloaded = World::from_loaded(w.objects(), Default::default());
        assert!(reloaded.issues[&id].depends_on.contains(&on));
        assert!(!reloaded.issues[&id].publication.owned.contains(&blocker));
        assert_eq!(shared.fake().mutations, ["block 1 2", "unblock 1 2"]);
    }

    #[test]
    fn a_claim_transfer_during_the_plan_read_cancels_the_former_publication() {
        use temet_work_core::{Claims, model::Plan, stream::Stream};
        let mut w = configured();
        let id = IssueId::new("ankh", "1");
        let shared = Shared(Arc::new(Mutex::new(fake())));
        shared
            .fake()
            .issues
            .push(("ankh/morpork".into(), issue("1", None)));
        let mut part = Trackers::default();
        part.add(Box::new(shared.clone()));
        apply(&mut w, &due_here(&mut part, &configured(), 0).events);
        w.issues.get_mut(&id).unwrap().stage = Stage::Refining;
        w.apply(&Event::PlanWritten {
            issue: id.clone(),
            plan: Plan {
                labels: vec!["lamps".into()],
                ..Default::default()
            },
        });
        w.apply(&Event::PlanCompared {
            issue: id.clone(),
            revision: 1,
        });
        w.claims = Some(Claims {
            daemon: "old".into(),
            issues: [id.clone()].into(),
            ..Default::default()
        });
        part.claims_changed(&w);
        let started = Arc::new(std::sync::Barrier::new(2));
        let release = Arc::new(std::sync::Barrier::new(2));
        shared.fake().plan_issue_gate = Some((started.clone(), release.clone()));
        let jobs = part.due(&w, 1).work;
        assert_eq!(jobs.len(), 1);
        let work = jobs.into_iter().next().unwrap();
        let pending = std::thread::spawn(move || work.wait());
        started.wait();
        w.claims = Some(Claims {
            daemon: "new".into(),
            others: [(Stream::Issue(id.clone()), "new".into())].into(),
            ..Default::default()
        });
        part.claims_changed(&w);
        release.wait();
        let note = pending.join().unwrap();
        let former = part.settled(note, &w, 2);
        assert!(matches!(former, Outcome::Done { ref events, .. } if events.is_empty()));
        assert!(shared.fake().mutations.is_empty());

        w.claims = Some(Claims {
            daemon: "new".into(),
            issues: [id.clone()].into(),
            ..Default::default()
        });
        part.claims_changed(&w);
        let jobs = part.due(&w, 3).work;
        assert_eq!(jobs.len(), 1);
        let outcome = part.settled(jobs.into_iter().next().unwrap().wait(), &w, 4);
        assert!(matches!(outcome, Outcome::Done { .. }));
        assert_eq!(shared.fake().mutations, ["labels 1"]);
    }

    #[test]
    fn a_plan_retries_with_backoff_and_a_fresh_read() {
        let mut w = configured();
        let mut part = Trackers::default().every(10);
        let shared = Shared(Arc::new(Mutex::new(fake())));
        part.add(Box::new(shared.clone()));
        let initial = due_here(&mut part, &w, 0);
        apply(&mut w, &initial.events);
        let id = IssueId::new("ankh", "1");
        w.issues.get_mut(&id).unwrap().stage = Stage::Refining;
        w.apply(&Event::PlanWritten {
            issue: id.clone(),
            plan: temet_work_core::model::Plan {
                depends_on: vec![IssueId::new("ankh", "7")],
                ..Default::default()
            },
        });
        w.claims = Some(temet_work_core::Claims {
            issues: [id.clone()].into(),
            ..Default::default()
        });
        for (at, due) in [(1, 11), (11, 31)] {
            let failure = due_here(&mut part, &w, at);
            apply(&mut w, &failure.events);
            assert!(part.problem().unwrap().contains("ankh#1"));
            assert_eq!(w.issues[&id].publication.retry_ms, Some(due));
            assert!(part.due(&w, due - 1).work.is_empty());
        }
        shared
            .fake()
            .issues
            .push(("ankh/morpork".into(), issue("7", None)));
        let success = due_here(&mut part, &w, 31);
        apply(&mut w, &success.events);
        assert_eq!(part.problem(), None);
        assert_eq!(shared.fake().single_reads, 3);
        assert_eq!(shared.fake().mutations, ["block 1 7"]);
        assert!(part.due(&w, 32).work.is_empty());
        shared.fake().issues[0].1.depends_on.clear();
        let before = part.due(&w, KEEP_WRITTEN_MS - 1);
        assert!(before.work.is_empty());
        assert_eq!(before.next_ms, Some(KEEP_WRITTEN_MS));
        let verified = due_here(&mut part, &w, KEEP_WRITTEN_MS);
        apply(&mut w, &verified.events);
        assert_eq!(shared.fake().single_reads, 4);
        assert!(w.issues[&id].blockers().next().is_none());
        assert!(part.due(&w, KEEP_WRITTEN_MS + 1).work.is_empty());
        assert_eq!(shared.fake().mutations, ["block 1 7"]);
    }

    #[test]
    fn a_dependency_counts_as_done_only_when_the_tracker_says_it_is_closed() {
        let mut tracker = fake();
        let mut closed = issue("40", None);
        closed.closed = true;
        tracker.issues.push(("ankh/morpork".into(), closed));
        tracker.issues[0].1.depends_on = vec!["40".into(), "ENG-41".into()];
        let mut part = Trackers::default();
        part.add(Box::new(tracker));
        let polled = due_here(&mut part, &configured(), 0);
        let closed: Vec<&str> = polled
            .events
            .iter()
            .filter_map(|e| match e {
                Event::IssueSynced {
                    issue,
                    closed: true,
                    ..
                } => Some(issue.key.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(closed, ["40"], "ENG-41 is not confirmed closed");
        assert!(polled.problem.is_some_and(|p| p.contains("ENG-41")));
    }

    /// Adds project `id`, whose issues `tracker` holds as `name`.
    fn add_project(w: &mut World, id: &str, tracker: &str, name: &str) {
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new(id),
            tracker: tracker.into(),
            name: name.into(),
            code_host: None,
            repo: None,
        });
    }

    /// The fake with `line` as what issue 1 of ankh depends on.
    fn depending(line: &str) -> FakeTracker {
        let mut tracker = fake();
        tracker.issues[0].1.depends_on = depends_on(line);
        tracker
    }

    /// Closed issue `key` of `name`: never listed, as GitHub has a merged pull
    /// request.
    fn closed_issue(name: &str, key: &str) -> (String, TrackedIssue) {
        let closed = TrackedIssue {
            meta: None,
            closed: true,
            ..issue(key, None)
        };
        (name.into(), closed)
    }

    /// The issues `events` sync as closed.
    fn synced_closed(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::IssueSynced {
                    issue,
                    closed: true,
                    ..
                } => Some(issue.to_string()),
                _ => None,
            })
            .collect()
    }

    /// Asserts that ankh#1 depends on `on` alone, and that it is done.
    fn depends_on_done(w: &World, on: &IssueId) {
        assert_eq!(
            w.issues[&IssueId::new("ankh", "1")].depends_on,
            std::slice::from_ref(on)
        );
        assert_eq!(w.issues[on].stage, Stage::Done);
    }

    #[test]
    fn a_dependency_on_a_merged_pull_request_is_synced_as_closed() {
        for line in ["Depends on #57.", "Depends on ankh/morpork#57."] {
            let mut tracker = depending(line);
            tracker.issues.push(closed_issue("ankh/morpork", "57"));
            let mut part = Trackers::default().every(0);
            part.add(Box::new(tracker));
            let mut w = configured();
            let polled = due_here(&mut part, &w, 0);
            assert_eq!(polled.problem, None, "{line}");
            assert_eq!(synced_closed(&polled.events), ["ankh#57"], "{line}");
            apply(&mut w, &polled.events);
            depends_on_done(&w, &IssueId::new("ankh", "57"));
            assert_eq!(due_here(&mut part, &w, 1).events, [], "{line}");
        }
    }

    #[test]
    fn a_dependency_on_another_projects_closed_issue_is_asked_of_its_tracker() {
        for (line, closed) in [
            ("Depends on klatch#4", true),
            ("Depends on desert/klatch#4", true),
            ("Depends on klatch#4", false),
        ] {
            let mut w = configured();
            add_project(&mut w, "klatch", "other", "desert/klatch");
            let mut ankh = depending(line);
            ankh.issues.push(("desert/klatch".into(), issue("4", None)));
            let mut klatch = FakeTracker::named("other");
            let mut four = closed_issue("desert/klatch", "4");
            four.1.closed = closed;
            klatch.issues.push(four);
            let mut part = Trackers::default().every(0);
            part.add(Box::new(ankh));
            part.add(Box::new(klatch));
            let polled = due_here(&mut part, &w, 0);
            assert_eq!(polled.problem, None, "{line} {closed}");
            let expected: &[&str] = if closed { &["klatch#4"] } else { &[] };
            assert_eq!(synced_closed(&polled.events), expected, "{line} {closed}");
            apply(&mut w, &polled.events);
            if closed {
                depends_on_done(&w, &IssueId::new("klatch", "4"));
            } else {
                assert_ne!(w.issues[&IssueId::new("klatch", "4")].stage, Stage::Done);
            }
            assert_eq!(due_here(&mut part, &w, 1).events, [], "{line} {closed}");
        }
    }

    #[test]
    fn another_projects_open_issue_its_sync_does_not_list_is_a_problem() {
        let mut w = configured();
        add_project(&mut w, "klatch", "other", "desert/klatch");
        let mut klatch = FakeTracker::named("other");
        klatch
            .issues
            .push(("desert/klatch".into(), issue("4", None)));
        klatch.unlisted.push(("desert/klatch".into(), "4".into()));
        let mut part = Trackers::default().every(0);
        part.add(Box::new(depending("Depends on klatch#4")));
        part.add(Box::new(klatch));
        let first = due_here(&mut part, &w, 0);
        assert_eq!(first.problem, None);
        apply(&mut w, &first.events);
        assert!(!w.issues.contains_key(&IssueId::new("klatch", "4")));
        assert_eq!(
            due_here(&mut part, &w, 1).problem.as_deref(),
            Some("ankh/morpork: an issue depends on klatch#4, which is open but was not listed")
        );
    }

    #[test]
    fn a_dependency_no_tracker_can_be_asked_about_is_a_problem() {
        let mut w = configured();
        add_project(&mut w, "uberwald", "", "ankh/uberwald");
        add_project(&mut w, "klatch", "nonesuch", "desert/klatch");
        add_project(&mut w, "quirm", "other", "ankh/quirm");
        let mut ankh = depending(
            "Depends on nowhere#5, ankh/ramtops#6, uberwald#7, klatch#8 and ankh/quirm#9",
        );
        for (name, key) in [
            ("ankh/ramtops", "6"),
            ("ankh/uberwald", "7"),
            ("desert/klatch", "8"),
            ("ankh/quirm", "9"),
        ] {
            ankh.issues.push(closed_issue(name, key));
        }
        let mut quirm = FakeTracker::named("other");
        quirm.issues.push(("ankh/quirm".into(), issue("1", None)));
        let mut part = Trackers::default();
        part.add(Box::new(ankh));
        part.add(Box::new(quirm));
        let polled = due_here(&mut part, &w, 0);
        assert_eq!(synced_closed(&polled.events), Vec::<String>::new());
        let problem = polled.problem.expect("problems");
        for line in [
            "nowhere#5, and no configured project or area is named nowhere",
            "ankh/ramtops#6, and no configured project or area is named ankh/ramtops",
            "uberwald#7, and uberwald has no tracker configured",
            "klatch#8, and no tracker \"nonesuch\" in this build reads klatch",
            "ankh/quirm#9, which the other tracker cannot confirm closed: not found: ankh/quirm#9",
        ] {
            let line = format!("an issue depends on {line}");
            assert!(problem.contains(&line), "{line}\nnot in: {problem}");
        }
        apply(&mut w, &polled.events);
        assert!(!w.issues.values().any(|i| i.stage == Stage::Done));
        assert!(due_here(&mut part, &w, 1).problem.is_some(), "still shown");
    }

    #[test]
    fn a_failing_project_stays_a_problem_until_it_syncs() {
        let mut w = configured();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("klatch"),
            tracker: "fake".into(),
            name: "no-such/project".into(),
            code_host: None,
            repo: None,
        });
        let mut part = Trackers::default();
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0);
        assert_eq!(
            first
                .events
                .iter()
                .filter(|e| !matches!(e, Event::RepositoryObserved { .. }))
                .count(),
            6,
            "the project that works still syncs"
        );
        assert!(
            matches!(first.events.last(), Some(Event::RepositoryObserved{project,..}) if project.0=="ankh")
        );
        assert!(
            first
                .problem
                .as_deref()
                .is_some_and(|p| p.contains("no-such/project"))
        );
        assert!(
            due_here(&mut part, &w, 1).problem.is_some(),
            "still shown between syncs"
        );
    }

    #[test]
    fn a_reopened_issue_is_a_change_and_a_failed_close_is_retried() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        for (key, by_loop) in [("1", false), ("2", true)] {
            if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", key)) {
                i.stage = Stage::Done;
                i.closed_by_loop = by_loop;
            }
        }
        let source = ProjectId::new("ankh");
        let due = part.due(&w, 1);
        let mut asked = Vec::new();
        let mut events = due.events;
        for work in due.work {
            match part.settled(work.wait(), &w, 1) {
                Outcome::Done {
                    events: more,
                    effects,
                } => {
                    events.extend(more);
                    asked.extend(effects);
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            asked,
            [Effect::Close {
                issue: IssueId::new(source.0.as_str(), "2")
            }],
            "the sync asks for the close; it closes nothing itself"
        );
        let polled = Reported {
            events,
            problem: part.problem(),
        };
        let synced: Vec<&str> = polled
            .events
            .iter()
            .filter_map(|e| match e {
                Event::IssueSynced {
                    issue,
                    closed: false,
                    ..
                } => Some(issue.key.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(synced, ["1"], "only the reopened one");
        assert_eq!(polled.problem, None, "the sync lists no problem of its own");
    }

    #[test]
    fn after_merge_failure_reopens_and_suppresses_reclosing() {
        let mut w = configured();
        let fake = Shared(std::sync::Arc::new(std::sync::Mutex::new(fake())));
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake.clone()));
        let events = due_here(&mut part, &w, 0).events;
        apply(&mut w, &events);
        let id = IssueId::new("ankh", "2");
        let i = w.issues.get_mut(&id).expect("issue");
        i.stage = Stage::Merging;
        i.has_merged = true;
        i.after_merge.insert(ProjectId::new("ankh"));
        i.closed_by_loop = true;
        fake.fake()
            .close("ankh/morpork", "2")
            .expect("closed by pull request");
        assert_eq!(
            carry_out_here(&mut part, &Effect::Reopen { issue: id.clone() }, &w, 0),
            Outcome::done()
        );
        assert!(!fake.fake().closed("ankh/morpork", "2").expect("state"));
        assert_eq!(
            carry_out_here(&mut part, &Effect::Close { issue: id.clone() }, &w, 0),
            Outcome::done()
        );
        assert!(!fake.fake().closed("ankh/morpork", "2").expect("still open"));
        let due = part.due(&w, 1);
        for work in due.work {
            if let Outcome::Done { effects, .. } = part.settled(work.wait(), &w, 1) {
                assert!(!effects.contains(&Effect::Close { issue: id.clone() }));
            }
        }
    }

    #[test]
    fn closes_a_merged_issue_in_its_tracker() {
        let w = configured();
        let mut part = Trackers::default();
        part.add(Box::new(fake()));
        let close = Effect::Close {
            issue: IssueId::new("ankh", "2"),
        };
        assert_eq!(carry_out_here(&mut part, &close, &w, 0), Outcome::done());
        let unknown = Effect::Close {
            issue: IssueId::new("klatch", "1"),
        };
        assert!(matches!(
            carry_out_here(&mut part, &unknown, &w, 0),
            Outcome::Failed(_)
        ));
    }

    mod findings;

    #[test]
    fn closing_a_split_comments_its_pieces_once_before_closing() {
        for fails in [false, true] {
            let mut w = configured();
            let shared = Shared(Arc::new(std::sync::Mutex::new(fake())));
            let mut part = Trackers::default();
            part.add(Box::new(shared.clone()));
            let events = due_here(&mut part, &w, 0).events;
            apply(&mut w, &events);
            let parent = IssueId::new("ankh", "2");
            let i = w.issues.get_mut(&parent).unwrap();
            i.pieces = vec![IssueId::new("ankh", "12"), IssueId::new("ankh", "13")];
            i.stage = Stage::Done;
            i.closed_by_loop = true;
            if fails {
                shared.fake().refuse_close = Some("locked".into());
            }
            let close = Effect::Close {
                issue: parent.clone(),
            };
            let result = carry_out_here(&mut part, &close, &w, 1);
            assert_eq!(
                shared.fake().comments,
                [(
                    "ankh/morpork".into(),
                    "2".into(),
                    "Completed in pieces: ankh#12, ankh#13.".into()
                )]
            );
            assert_eq!(shared.fake().closes.len(), 1);
            if fails {
                assert!(matches!(result, Outcome::Failed(_)));
                shared.fake().refuse_close = None;
                assert_eq!(carry_out_here(&mut part, &close, &w, 2), Outcome::done());
            } else {
                assert_eq!(result, Outcome::done());
            }
            assert!(due_here(&mut part, &w, 3).events.is_empty());
            assert_eq!(shared.fake().comments.len(), 1);
            assert_eq!(shared.fake().closes.len(), if fails { 2 } else { 1 });
            let plain = Effect::Close {
                issue: IssueId::new("ankh", "1"),
            };
            assert_eq!(carry_out_here(&mut part, &plain, &w, 4), Outcome::done());
            assert_eq!(
                shared.fake().comments.len(),
                1,
                "no comment for an unsplit issue"
            );
        }
    }

    #[test]
    fn a_close_running_or_done_is_not_sent_again_until_the_issue_is_done() {
        let mut w = configured();
        let mut part = Trackers::default();
        part.add(Box::new(fake()));
        let two = IssueId::new("ankh", "2");
        let synced = |closed| Event::IssueSynced {
            labels: None,
            issue: two.clone(),
            title: "Feed the dragons".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 2,
            from_outside: false,
            closed,
        };
        w.apply(&synced(false));
        let close = Effect::Close { issue: two.clone() };
        let sent = |o: &Outcome| matches!(o, Outcome::Later { .. });
        let running = part.carry_out(&close, &w, 0);
        assert!(sent(&running), "{running:?}");
        assert_eq!(part.carry_out(&close, &w, 0), Outcome::done());
        let Outcome::Later { work, .. } = running else {
            unreachable!()
        };
        assert_eq!(part.settled(work.wait(), &w, 0), Outcome::done());
        assert_eq!(part.carry_out(&close, &w, 0), Outcome::done());
        w.apply(&synced(true));
        assert_eq!(w.issues[&two].stage, Stage::Done);
        assert!(sent(&part.carry_out(&close, &w, 0)));
    }

    #[test]
    fn a_failed_close_is_sent_again() {
        let w = configured();
        let mut tracker = fake();
        tracker.refuse_close = Some("the issue is locked".into());
        let mut part = Trackers::default();
        part.add(Box::new(tracker));
        let close = Effect::Close {
            issue: IssueId::new("ankh", "2"),
        };
        assert!(matches!(
            carry_out_here(&mut part, &close, &w, 0),
            Outcome::Failed(_)
        ));
        assert!(matches!(
            part.carry_out(&close, &w, 0),
            Outcome::Later { .. }
        ));
    }

    #[test]
    fn reads_an_issue_never_taken_in_as_its_tracker_has_it_closed_or_open() {
        let w = configured();
        let two = IssueId::new("ankh", "2");
        assert!(!w.issues.contains_key(&two));
        let mut tracker = fake();
        tracker.issues[1].1.closed = true;
        let mut part = Trackers::default();
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        part.add(Box::new(Counting {
            tracker,
            reads: reads.clone(),
        }));
        let read = |key: &str| Effect::ReadIssue {
            issue: IssueId::new("ankh", key),
        };
        let events = |outcome: Outcome| match outcome {
            Outcome::Done { events, .. } => events,
            other => panic!("{other:?}"),
        };
        let closed = events(carry_out_here(&mut part, &read("2"), &w, 0));
        assert!(
            matches!(closed.as_slice(), [Event::IssueSynced { issue, closed: true, .. }, Event::IssueBodyObserved { issue: body, .. }] if *issue == two && body == issue),
            "{closed:?}"
        );
        let open = events(carry_out_here(&mut part, &read("1"), &w, 0));
        assert!(
            matches!(
                open.as_slice(),
                [Event::IssueSynced { closed: false, milestone: Some(m), .. }, Event::IssueBodyObserved { .. }] if m.0 == "Watch"
            ),
            "{open:?}"
        );
        assert_eq!(
            carry_out_here(&mut part, &read("404"), &w, 0),
            Outcome::done()
        );
        let mut known = w.clone();
        apply(&mut known, &closed);
        assert_eq!(
            carry_out_here(&mut part, &read("2"), &known, 0),
            Outcome::done()
        );
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    /// Asks for case `key` of ankh's issue text at a merge time.
    fn case_text(key: &str) -> Effect {
        Effect::ReadCaseText {
            project: ProjectId::new("ankh"),
            key: key.into(),
            at_ms: 1_000,
        }
    }

    #[test]
    fn a_cases_text_goes_to_the_store_and_its_event_says_where_it_came_from() {
        let w = configured();
        let mut tracker = fake();
        tracker.issues[0].1.body = "Wind the clock so it strikes.".into();
        let mut part = Trackers::default();
        part.add(Box::new(tracker));
        assert_eq!(
            carry_out_here(&mut part, &case_text("1"), &w, 0),
            Outcome::Done {
                events: vec![Event::CaseText {
                    project: ProjectId::new("ankh"),
                    key: "1".into(),
                    from: Ok(TextFrom::Now),
                }],
                effects: vec![Effect::KeepCaseBody {
                    project: ProjectId::new("ankh"),
                    key: "1".into(),
                    diff: None,
                    text: Some("Wind the clock so it strikes.".into()),
                }],
            },
            "the fake keeps no history, so the text is the one it has now"
        );
        match carry_out_here(&mut part, &case_text("404"), &w, 0) {
            Outcome::Done { events, effects } => {
                assert_eq!(effects, vec![]);
                assert!(
                    matches!(
                        events.as_slice(),
                        [Event::CaseText { key, from: Err(why), .. }]
                            if key == "404" && why.contains("issue 404 of ankh/morpork")
                    ),
                    "{events:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        let elsewhere = Effect::ReadCaseText {
            project: ProjectId::new("klatch"),
            key: "1".into(),
            at_ms: 0,
        };
        assert_eq!(
            carry_out_here(&mut part, &elsewhere, &w, 0),
            Outcome::Done {
                events: vec![Event::CaseText {
                    project: ProjectId::new("klatch"),
                    key: "1".into(),
                    from: Err("klatch has no tracker configured".into()),
                }],
                effects: vec![],
            }
        );
    }

    #[test]
    fn a_cases_text_being_read_is_not_read_again_until_the_read_ends() {
        let w = configured();
        let mut part = Trackers::default();
        part.add(Box::new(fake()));
        let first = part.carry_out(&case_text("1"), &w, 0);
        assert!(matches!(first, Outcome::Later { .. }), "{first:?}");
        assert_eq!(part.carry_out(&case_text("1"), &w, 0), Outcome::done());
        let Outcome::Later { work, .. } = first else {
            unreachable!()
        };
        let read = settle(&mut part, work.wait(), &w);
        assert!(
            matches!(&read, Outcome::Done { events, .. } if events.len() == 1),
            "{read:?}"
        );
        assert!(matches!(
            part.carry_out(&case_text("1"), &w, 0),
            Outcome::Later { .. }
        ));
    }

    fn refusing_close(closed: bool) -> FakeTracker {
        let mut tracker = fake();
        tracker.issues[1].1.closed = closed;
        tracker.refuse_close = Some("Validation Failed (HTTP 422)".into());
        tracker
    }

    #[test]
    fn a_refused_close_of_an_issue_the_tracker_shows_closed_is_done() {
        let w = configured();
        let mut part = Trackers::default();
        part.add(Box::new(refusing_close(true)));
        let close = Effect::Close {
            issue: IssueId::new("ankh", "2"),
        };
        assert_eq!(carry_out_here(&mut part, &close, &w, 0), Outcome::done());
    }

    #[test]
    fn a_refused_close_of_an_issue_the_tracker_shows_open_fails_with_the_refusal() {
        let w = configured();
        let mut part = Trackers::default();
        part.add(Box::new(refusing_close(false)));
        let close = Effect::Close {
            issue: IssueId::new("ankh", "2"),
        };
        assert_eq!(
            carry_out_here(&mut part, &close, &w, 0),
            Outcome::Failed("Validation Failed (HTTP 422)".into())
        );
    }

    #[test]
    fn a_refused_close_whose_closed_check_fails_too_fails_with_the_refusal() {
        let w = configured();
        let mut part = Trackers::default();
        part.add(Box::new(refusing_close(false)));
        let close = Effect::Close {
            issue: IssueId::new("ankh", "9"),
        };
        assert_eq!(
            carry_out_here(&mut part, &close, &w, 0),
            Outcome::Failed("Validation Failed (HTTP 422)".into())
        );
    }

    #[test]
    fn a_sync_whose_checks_were_lost_ends_and_says_why() {
        let w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let source = ProjectId::new("ankh");
        part.syncing.insert(source.clone());
        let lost: Checks = Err((
            SyncLost {
                source: source.clone(),
                name: "ankh/morpork".into(),
            },
            "the work panicked: no clacks".into(),
        ));
        assert_eq!(part.settled(Box::new(lost), &w, 1), Outcome::done());
        assert!(part.syncing.is_empty(), "the next sync can start");
        assert!(
            part.problem().is_some_and(|p| p.contains("no clacks")),
            "{:?}",
            part.problem()
        );
        assert_eq!(part.due(&w, 2).work.len(), 1, "and does");
    }

    #[test]
    fn an_issue_filed_while_a_sync_runs_is_not_closed_by_that_sync() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let due = part.due(&w, 1);
        let read: Vec<_> = due.work.into_iter().map(Work::wait).collect();
        assert_eq!(read.len(), 1);
        let file = Effect::File {
            labels: Vec::new(),
            part_of: None,
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            source: ProjectId::new("ankh"),
            title: "Wind the clock".into(),
            body: String::new(),
            milestone: Some(MilestoneId::new("Watch")),
            depends_on: Vec::new(),
        };
        let Outcome::Done { events, .. } = carry_out_here(&mut part, &file, &w, 1) else {
            panic!("not filed");
        };
        apply(&mut w, &events);
        let filed = IssueId::new("ankh", "3");
        let mut after = Vec::new();
        for note in read {
            if let Outcome::Done { events, .. } = settle(&mut part, note, &w) {
                after.extend(events);
            }
        }
        assert!(
            !after.iter().any(
                |e| matches!(e, Event::IssueSynced { issue, closed: true, .. } if *issue == filed)
            ),
            "the list was read before the issue existed: {after:?}"
        );
        apply(&mut w, &after);
        assert_eq!(w.issues[&filed].stage, temet_work_core::model::Stage::New);
        let next = due_here(&mut part, &w, 2).events;
        assert!(
            matches!(next.as_slice(), [Event::RepositoryObserved { .. }]),
            "only the baseline learns about the filed issue: {next:?}"
        );
        apply(&mut w, &next);
        assert!(due_here(&mut part, &w, 3).events.is_empty());
    }

    /// Settles `note` with `part`, running any work it asks for next here.
    fn settle(part: &mut Trackers, note: temet_work_core::Note, w: &World) -> Outcome {
        let mut outcome = part.settled(note, w, 1);
        while let Outcome::Later { work, .. } = outcome {
            outcome = part.settled(work.wait(), w, 1);
        }
        outcome
    }

    #[test]
    fn a_filed_issue_is_reported_at_once_and_the_next_sync_finds_nothing_changed() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let file = Effect::File {
            labels: Vec::new(),
            part_of: None,
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            source: ProjectId::new("ankh"),
            title: "Wind the clock".into(),
            body: "Wind it".into(),
            milestone: Some(MilestoneId::new("Watch")),
            depends_on: vec![IssueId::new("ankh", "1")],
        };
        let Outcome::Done { events, effects } = carry_out_here(&mut part, &file, &w, 0) else {
            panic!("not filed");
        };
        assert!(effects.is_empty());
        let issue = IssueId::new("ankh", "3");
        assert_eq!(
            events,
            [
                Event::IssueSynced {
                    labels: None,
                    issue: issue.clone(),
                    title: "Wind the clock".into(),
                    milestone: Some(MilestoneId::new("Watch")),
                    depends_on: vec![IssueId::new("ankh", "1")],
                    order: 3,
                    from_outside: false,
                    closed: false,
                },
                Event::DependencyLinked {
                    issue: issue.clone(),
                    on: IssueId::new("ankh", "1"),
                    at_ms: 0,
                },
                Event::IssueFiled {
                    unlabelled: Vec::new(),
                    part_of: None,
                    group: GroupId::new("watch"),
                    agent: AgentId::new("investigator-1"),
                    issue,
                    title: "Wind the clock".into(),
                    milestone: Some(MilestoneId::new("Watch")),
                    unlinked: Vec::new(),
                },
                w.observe_body(&IssueId::new("ankh", "3"), "Wind it")
                    .unwrap(),
            ]
        );
        apply(&mut w, &events);
        let next = due_here(&mut part, &w, 1).events;
        assert!(
            matches!(next.as_slice(), [Event::RepositoryObserved { .. }]),
            "the next sync records only the new membership: {next:?}"
        );
        apply(&mut w, &next);
        assert!(due_here(&mut part, &w, 2).events.is_empty());
        let mut labelled = file.clone();
        if let Effect::File {
            labels, depends_on, ..
        } = &mut labelled
        {
            labels.push("boots".into());
            depends_on.clear();
        }
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut capable = Trackers::default();
        capable.add(Box::new(Counting {
            tracker: fake(),
            reads: calls.clone(),
        }));
        for (target, omitted) in [(&mut capable, vec![]), (&mut part, vec!["boots"])] {
            let Outcome::Done { events, .. } = carry_out_here(target, &labelled, &w, 3) else {
                panic!("filing failed")
            };
            assert!(
                matches!(events.get(1),Some(Event::IssueFiled {unlabelled,..}) if *unlabelled==omitted),
                "{events:?}"
            );
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let elsewhere = Effect::File {
            labels: Vec::new(),
            part_of: None,
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            source: ProjectId::new("klatch"),
            title: "Wind the clock".into(),
            body: String::new(),
            milestone: None,
            depends_on: Vec::new(),
        };
        assert!(matches!(
            carry_out_here(&mut part, &elsewhere, &w, 0),
            Outcome::Failed(_)
        ));
    }

    #[test]
    fn a_link_the_tracker_does_not_make_is_said_and_the_issue_stays_filed() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let file = Effect::File {
            labels: Vec::new(),
            part_of: None,
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            source: ProjectId::new("ankh"),
            title: "Wind the clock".into(),
            body: String::new(),
            milestone: None,
            depends_on: vec![IssueId::new("ankh", "2"), IssueId::new("ankh", "99")],
        };
        let Outcome::Done { events, .. } = carry_out_here(&mut part, &file, &w, 0) else {
            panic!("not filed");
        };
        let issue = IssueId::new("ankh", "3");
        assert!(matches!(
            &events[0],
            Event::IssueSynced { issue: i, depends_on, .. }
                if *i == issue && *depends_on == [IssueId::new("ankh", "2")]
        ));
        assert!(matches!(
            &events[2],
            Event::IssueFiled { unlinked, .. }
                if *unlinked == [(IssueId::new("ankh", "99"), "not found: ankh/morpork#99".to_string())]
        ));
    }

    #[test]
    fn a_tracker_that_does_not_link_gets_a_depends_on_line_in_the_filed_issues_text() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        let shared = Shared(std::sync::Arc::new(std::sync::Mutex::new(FakeTracker {
            links: false,
            ..fake()
        })));
        part.add(Box::new(shared.clone()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let file = Effect::File {
            labels: Vec::new(),
            part_of: None,
            group: GroupId::new("watch"),
            agent: AgentId::new("investigator-1"),
            source: ProjectId::new("ankh"),
            title: "Wind the clock".into(),
            body: "Wind it nightly.\n".into(),
            milestone: None,
            depends_on: vec![IssueId::new("ankh", "1"), IssueId::new("ankh", "2")],
        };
        let Outcome::Done { events, .. } = carry_out_here(&mut part, &file, &w, 0) else {
            panic!("not filed");
        };
        let issue = IssueId::new("ankh", "3");
        assert!(matches!(
            &events[0],
            Event::IssueSynced { issue: i, depends_on, .. }
                if *i == issue
                    && *depends_on == [IssueId::new("ankh", "1"), IssueId::new("ankh", "2")]
        ));
        assert!(matches!(
            &events[1],
            Event::IssueFiled { unlinked, .. } if unlinked.is_empty()
        ));
        assert_eq!(events.len(), 3, "no link was asked for: {events:?}");
        let body = shared.fake().issues[2].1.body.clone();
        assert_eq!(body, "Wind it nightly.\n\nDepends on #1, #2");
    }

    #[test]
    fn a_sync_read_before_a_link_does_not_drop_it_until_a_list_includes_it() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        let shared = Shared(std::sync::Arc::new(std::sync::Mutex::new(fake())));
        part.add(Box::new(shared.clone()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let two = IssueId::new("ankh", "2");
        let read: Vec<_> = part.due(&w, 1).work.into_iter().map(Work::wait).collect();
        assert_eq!(read.len(), 1);
        let link = Effect::BlockedBy {
            issue: two.clone(),
            on: IssueId::new("ankh", "1"),
        };
        let Outcome::Done { events, .. } = carry_out_here(&mut part, &link, &w, 1) else {
            panic!("not linked");
        };
        apply(&mut w, &events);
        let mut after = Vec::new();
        for note in read {
            if let Outcome::Done { events, .. } = settle(&mut part, note, &w) {
                after.extend(events);
            }
        }
        assert!(
            !after
                .iter()
                .any(|e| matches!(e, Event::IssueSynced { issue, .. } if *issue == two)),
            "the list was read before the link: {after:?}"
        );
        apply(&mut w, &after);
        assert_eq!(w.issues[&two].depends_on, [IssueId::new("ankh", "1")]);
        assert_eq!(due_here(&mut part, &w, 2).events, vec![]);
        shared.fake().issues[1].1.depends_on.clear();
        let removed = due_here(&mut part, &w, 3).events;
        assert!(
            removed.iter().any(|e| matches!(
                e,
                Event::IssueSynced { issue, depends_on, .. } if *issue == two && depends_on.is_empty()
            )),
            "{removed:?}"
        );
    }

    #[test]
    fn a_link_no_list_has_included_is_kept_only_for_keep_written_ms() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let two = IssueId::new("ankh", "2");
        w.apply(&Event::DependencyLinked {
            issue: two.clone(),
            on: IssueId::new("ankh", "1"),
            at_ms: 1,
        });
        assert_eq!(due_here(&mut part, &w, 2).events, vec![], "kept");
        let later = due_here(&mut part, &w, 1 + KEEP_WRITTEN_MS).events;
        assert!(
            later.iter().any(|e| matches!(
                e,
                Event::IssueSynced { issue, depends_on, .. } if *issue == two && depends_on.is_empty()
            )),
            "{later:?}"
        );
    }

    #[test]
    fn a_link_is_made_in_the_tracker_and_the_world_has_it_at_once() {
        let mut w = configured();
        let mut part = Trackers::default().every(0);
        part.add(Box::new(fake()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let link = Effect::BlockedBy {
            issue: IssueId::new("ankh", "2"),
            on: IssueId::new("ankh", "1"),
        };
        let Outcome::Done { events, .. } = carry_out_here(&mut part, &link, &w, 0) else {
            panic!("not linked");
        };
        assert_eq!(
            events,
            [Event::DependencyLinked {
                issue: IssueId::new("ankh", "2"),
                on: IssueId::new("ankh", "1"),
                at_ms: 0,
            }]
        );
        apply(&mut w, &events);
        assert_eq!(
            w.issues[&IssueId::new("ankh", "2")].depends_on,
            [IssueId::new("ankh", "1")]
        );
        assert_eq!(
            due_here(&mut part, &w, 1).events,
            vec![],
            "the next sync lists the link the tracker made"
        );
        let missing = Effect::BlockedBy {
            issue: IssueId::new("ankh", "2"),
            on: IssueId::new("ankh", "99"),
        };
        assert_eq!(
            carry_out_here(&mut part, &missing, &w, 0),
            Outcome::Failed(
                "the fake tracker did not link issue 2 of ankh/morpork as blocked by ankh#99: \
                 not found: ankh/morpork#99"
                    .into()
            )
        );
    }

    #[test]
    fn an_issue_of_another_project_is_named_as_its_tracker_names_that_project() {
        let mut w = configured();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("klatch"),
            tracker: "fake".into(),
            name: "klatch/desert".into(),
            code_host: None,
            repo: None,
        });
        let on = IssueId::new("klatch", "4");
        assert_eq!(
            tracker_key(&w, &ProjectId::new("ankh"), &on),
            "klatch/desert#4"
        );
        assert_eq!(tracker_key(&w, &ProjectId::new("klatch"), &on), "4");
        assert_eq!(
            dependency(&w, &ProjectId::new("ankh"), "klatch/desert#4"),
            on,
            "and read back"
        );
    }

    /// A part whose one tracker is the fake with `body` as issue 1's text.
    fn reading(body: &str) -> Trackers {
        let mut tracker = fake();
        tracker.issues[0].1.body = body.into();
        tracker.issues[0].1.meta = Some(IssueMeta {
            labels: vec![Label {
                name: "area: Watch".into(),
                colour: "339955".into(),
            }],
            assignees: vec!["Carrot".into()],
            author: Some("Vimes".into()),
            opened_ms: Some(1),
            closed_ms: None,
            comments: Some(4),
        });
        let mut part = Trackers::default();
        part.add(Box::new(tracker));
        part
    }

    /// What `part` gives for issue `key` of ankh: its text, or why not.
    fn text_of(part: &Trackers, w: &World, key: &str) -> Result<String, String> {
        part.issue_text(w, &IssueId::new("ankh", key))
            .expect("a tracker part reads issue text")
            .map(|t| t.text)
    }

    fn searched(
        part: &mut Trackers,
        w: &World,
        source: &str,
        words: &str,
    ) -> Result<String, String> {
        let command = temet_work_core::Command::SearchIssues {
            project: ProjectId::new(source),
            words: words.into(),
            hide: Default::default(),
        };
        Part::read(part, w, &command)
            .expect("a tracker read")?
            .wait()
    }

    struct Counting {
        tracker: FakeTracker,
        reads: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Counting {
        fn read(&self) {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl BlockingTracker for Counting {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn address(&self, _: &str) -> Option<String> {
            None
        }
        fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
            self.read();
            self.tracker.issues(project)
        }
        fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
            self.read();
            self.tracker.milestones(project)
        }
        fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
            self.read();
            self.tracker.closed(project, key)
        }
        fn issue(
            &mut self,
            project: &str,
            key: &str,
        ) -> Result<Option<TrackedIssue>, TrackerError> {
            self.read();
            self.tracker.issue(project, key)
        }
        fn comment(&mut self, _: &str, _: &str, _: &str) -> Result<(), TrackerError> {
            panic!("unexpected write")
        }
        fn close(&mut self, _: &str, _: &str) -> Result<(), TrackerError> {
            panic!("unexpected write")
        }
        fn reopen(&mut self, _: &str, _: &str) -> Result<(), TrackerError> {
            panic!("unexpected write")
        }
        fn retitle(&mut self, _: &str, _: &str, _: &str) -> Result<(), TrackerError> {
            panic!("unexpected write")
        }
        fn create(
            &mut self,
            _: &str,
            _: &str,
            _: &str,
            _: Option<&str>,
        ) -> Result<TrackedIssue, TrackerError> {
            panic!("unexpected write")
        }

        fn sets_labels(&self) -> bool {
            true
        }
        fn create_labelled(
            &mut self,
            project: &str,
            title: &str,
            body: &str,
            milestone: Option<&str>,
            labels: &[String],
        ) -> Result<TrackedIssue, TrackerError> {
            assert_eq!(labels, ["boots"]);
            self.read();
            self.tracker.create(project, title, body, milestone)
        }
    }

    fn search_uses_only_the_last_successful_open_listing() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let w = with_issue_two(Stage::Merging, |_| ());
        let mut part = Trackers::default();
        let reads = Arc::new(AtomicUsize::new(0));
        let count = || reads.load(Ordering::SeqCst);
        let adapter = |tracker| Counting {
            tracker,
            reads: Arc::clone(&reads),
        };
        let mut first = fake();
        first.issues[0].1.title = "Watch lamp".into();
        first.issues[0].1.body = "Add oil.".into();
        first.issues[1].1.body = "Hold the lamp.".into();
        part.add(Box::new(adapter(first)));
        assert!(searched(&mut part, &w, "ankh", "lamp").is_err());
        assert_eq!(count(), 0);
        due_here(&mut part, &w, 0);
        let baseline = count();
        assert!(baseline > 0);
        let request = temet_work_core::Command::SearchIssues {
            project: ProjectId::new("ankh"),
            words: "lamp".into(),
            hide: Default::default(),
        };
        let old = Part::read(&mut part, &w, &request).unwrap().unwrap();
        assert!(matches!(old, temet_work_core::Answer::Later(_)));
        assert_eq!(
            searched(&mut part, &w, "ankh", "LAMP oil").unwrap(),
            r#"{"numbers":[1]}"#
        );
        assert_eq!(
            searched(&mut part, &w, "ankh", "lamp").unwrap(),
            r#"{"numbers":[1,2]}"#
        );
        due_here(&mut part, &w, 59_999);
        assert_eq!(count(), baseline);
        let mut second = fake();
        second.issues.truncate(1);
        second.issues[0].1.title = "Clock".into();
        second.issues[0].1.body = "Wind twice.".into();
        part.adapters.clear();
        part.add(Box::new(adapter(second)));
        due_here(&mut part, &w, 60_000);
        let changed = count();
        assert!(changed > baseline);
        assert_eq!(old.wait().unwrap(), r#"{"numbers":[1,2]}"#);
        assert_eq!(text_of(&part, &w, "2").as_deref(), Ok("Hold the lamp."));
        assert_eq!(
            searched(&mut part, &w, "ankh", "lamp").unwrap(),
            r#"{"numbers":[]}"#
        );
        assert_eq!(
            searched(&mut part, &w, "ankh", "twice CLOck").unwrap(),
            r#"{"numbers":[1]}"#
        );
        assert_eq!(count(), changed);
        part.adapters.clear();
        part.add(Box::new(adapter(FakeTracker::default())));
        assert!(due_here(&mut part, &w, 120_000).problem.is_some());
        let failed = count();
        assert!(failed > changed);
        assert_eq!(
            searched(&mut part, &w, "ankh", "clock").unwrap(),
            r#"{"numbers":[1]}"#
        );
        assert_eq!(
            searched(&mut part, &w, "ankh", "lamp").unwrap(),
            r#"{"numbers":[]}"#
        );
        assert_eq!(count(), failed);
    }

    #[test]
    fn an_issues_text_is_the_one_the_last_sync_listed() {
        search_uses_only_the_last_successful_open_listing();
        let w = configured();
        let mut part = reading("Wind it.\nDone is a clock that strikes.");
        due_here(&mut part, &w, 0);
        let read = part.issue_text(&w, &IssueId::new("ankh", "1"));
        assert_eq!(
            read,
            Some(Ok(IssueText {
                meta: Some(IssueMeta {
                    labels: vec![Label {
                        name: "area: Watch".into(),
                        colour: "339955".into()
                    }],
                    assignees: vec!["Carrot".into()],
                    author: Some("Vimes".into()),
                    opened_ms: Some(1),
                    closed_ms: None,
                    comments: Some(4),
                }),
                from: "issue 1 of ankh/morpork, as the fake tracker returned it at the last \
                       sync that worked"
                    .into(),
                text: "Wind it.\nDone is a clock that strikes.".into(),
            }))
        );
        part.adapters = reading("Wind it twice.").adapters;
        due_here(&mut part, &w, 60_000 - 1);
        assert_eq!(
            text_of(&part, &w, "1").as_deref(),
            Ok("Wind it.\nDone is a clock that strikes."),
            "not synced since the edit"
        );
        due_here(&mut part, &w, 60_000);
        assert_eq!(text_of(&part, &w, "1").as_deref(), Ok("Wind it twice."));
    }

    #[test]
    fn an_issue_asked_about_before_any_sync_has_not_been_read() {
        let w = configured();
        let mut part = reading("Wind it.");
        assert_eq!(
            searched(&mut part, &w, "ankh", "lamp"),
            text_of(&part, &w, "1")
        );
        assert_eq!(
            text_of(&part, &w, "1"),
            Err("ankh has not synced since the daemon started".into())
        );
        let mut part = Trackers::default();
        part.add(Box::new(FakeTracker::default()));
        due_here(&mut part, &w, 0);
        assert_eq!(
            searched(&mut part, &w, "ankh", "lamp"),
            text_of(&part, &w, "1")
        );
        assert_eq!(
            text_of(&part, &w, "1"),
            Err(
                "ankh has not synced since the daemon started: ankh/morpork: not found: \
                 ankh/morpork"
                    .into()
            )
        );
    }

    #[test]
    fn an_issue_the_last_sync_did_not_list_has_no_text() {
        let w = configured();
        let mut part = reading("Wind it.");
        due_here(&mut part, &w, 0);
        assert_eq!(
            text_of(&part, &w, "9"),
            Err(
                "the last sync of ankh/morpork that worked did not list issue 9; a sync lists \
                 open issues only"
                    .into()
            )
        );
        let mut gone = fake();
        gone.issues.retain(|(_, i)| i.key != "1");
        part.adapters = vec![Adapter::new(Arc::new(Blocked::new(gone)))];
        due_here(&mut part, &w, 60_000);
        assert!(text_of(&part, &w, "1").is_err_and(|why| why.contains("did not list issue 1")));
    }

    #[test]
    fn a_sync_that_fails_keeps_the_text_of_the_last_one_that_worked() {
        let w = configured();
        let mut part = reading("Wind it.");
        due_here(&mut part, &w, 0);
        part.adapters = vec![Adapter::new(Arc::new(Blocked::new(FakeTracker::default())))];
        assert!(
            due_here(&mut part, &w, 60_000).problem.is_some(),
            "the sync failed"
        );
        assert_eq!(text_of(&part, &w, "1").as_deref(), Ok("Wind it."));
    }

    #[test]
    fn an_empty_text_is_read_as_empty() {
        let w = configured();
        let mut part = reading("");
        due_here(&mut part, &w, 0);
        assert_eq!(text_of(&part, &w, "1").as_deref(), Ok(""));
    }

    #[test]
    fn a_project_no_tracker_in_the_build_reads_has_no_text() {
        let mut w = two_sources();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("klatch"),
            tracker: "nonesuch".into(),
            name: "desert/klatch".into(),
            code_host: None,
            repo: None,
        });
        let mut part = two();
        due_here(&mut part, &w, 0);
        let read = |source: &str| part.issue_text(&w, &IssueId::new(source, "1"));
        assert_eq!(
            read("klatch"),
            Some(Err(
                "no tracker \"nonesuch\" in this build reads klatch".into()
            ))
        );
        assert_eq!(
            read("uberwald"),
            Some(Err("uberwald has no tracker configured".into()))
        );
        assert!(read("guild").is_some_and(|r| {
            r.is_ok_and(|t| t.from.starts_with("issue 1 of GLD, as the other tracker"))
        }));
        for source in ["klatch", "uberwald"] {
            let why = part
                .issue_text(&w, &IssueId::new(source, "1"))
                .unwrap()
                .unwrap_err();
            assert_eq!(searched(&mut part, &w, source, "lamp"), Err(why));
        }
    }

    #[test]
    fn keeps_adapters_in_the_order_added() {
        let mut part = Trackers::default();
        part.add(Box::new(FakeTracker::default()));
        assert_eq!(part.ids(), ["fake"]);
        assert_eq!(part.id(), "tracker");
    }

    /// The tracker's names for the sources of [`two_sources`] and of a project
    /// whose tracker the build lacks.
    const NAMES: [&str; 3] = ["ankh/morpork", "GLD", "desert/klatch"];

    /// Project ankh on tracker "fake" and area guild on tracker "other".
    fn two_sources() -> World {
        let mut w = configured();
        w.apply(&Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Guild".into(),
            projects: vec![],
            tracker: "other".into(),
            tracker_name: "GLD".into(),
        });
        w
    }

    /// Trackers "fake" and "other", in that order. Each has an issue 1, titled
    /// with its id, under every name, so reaching the wrong one shows.
    fn two() -> Trackers {
        let mut part = Trackers::default();
        for id in ["fake", "other"] {
            let mut tracker = FakeTracker::named(id);
            tracker.issues = NAMES
                .map(|name| {
                    let titled = TrackedIssue {
                        meta: None,
                        title: id.into(),
                        ..issue("1", None)
                    };
                    (name.into(), titled)
                })
                .into();
            part.add(Box::new(tracker));
        }
        part
    }

    /// Each synced issue, as (issue, title).
    fn synced(events: &[Event]) -> Vec<(String, &str)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::IssueSynced { issue, title, .. } => {
                    Some((issue.to_string(), title.as_str()))
                }
                _ => None,
            })
            .collect()
    }

    /// Whether issue 1 under `name` is closed, in "fake" and in "other".
    fn closed_in(part: &mut Trackers, name: &str) -> Vec<bool> {
        part.adapters
            .iter()
            .map(|a| temet_work_core::work::block_on(a.tracker.closed(name, "1")).expect("there"))
            .collect()
    }

    #[test]
    fn two_adapters_a_project_and_an_area_each_sync_from_their_own() {
        let polled = due_here(&mut two(), &two_sources(), 0);
        assert_eq!(polled.problem, None);
        assert_eq!(
            synced(&polled.events),
            [("ankh#1".into(), "fake"), ("guild#1".into(), "other")]
        );
    }

    #[test]
    fn a_project_the_configuration_no_longer_lists_is_not_synced_but_its_issues_still_close() {
        let mut w = two_sources();
        if let Some(p) = w.projects.get_mut(&ProjectId::new("ankh")) {
            p.leaving = true;
        }
        let polled = due_here(&mut two(), &w, 0);
        assert_eq!(synced(&polled.events), [("guild#1".into(), "other")]);
        let mut part = two();
        let close = Effect::Close {
            issue: IssueId::new("ankh", "1"),
        };
        assert_eq!(carry_out_here(&mut part, &close, &w, 0), Outcome::done());
        assert_eq!(closed_in(&mut part, "ankh/morpork"), [true, false]);
    }

    #[test]
    fn the_last_issue_of_a_removed_project_closes_in_the_event_that_takes_the_project_out() {
        use temet_work_core::event::Verdict;
        use temet_work_core::ids::{FolderId, MachineId, MilestoneId};
        use temet_work_core::model::{Plan, Role};
        let ankh_1 = IssueId::new("ankh", "1");
        let mut w = configured();
        apply(
            &mut w,
            &[
                Event::GroupCreated {
                    group: GroupId::new("watch"),
                    name: "Night watch".into(),
                    projects: vec![ProjectId::new("ankh")],
                    areas: Vec::new(),
                    milestones: Vec::new(),
                    refining_at_once: 1,
                    model: None,
                    queue_low: None,
                    investigate_every: None,
                    does: None,
                    agents: Default::default(),
                },
                Event::FolderAdded {
                    folder: FolderId::new("ankh-1"),
                    project: ProjectId::new("ankh"),
                    machine: MachineId::new("morpork"),
                    path: "/srv/ankh-1".into(),
                    kind: Default::default(),
                },
                Event::IssueSynced {
                    labels: None,
                    issue: ankh_1.clone(),
                    title: "Mend the clock".into(),
                    milestone: None::<MilestoneId>,
                    depends_on: Vec::new(),
                    order: 1,
                    from_outside: false,
                    closed: false,
                },
                Event::PlanWritten {
                    issue: ankh_1.clone(),
                    plan: Plan::default(),
                },
                Event::AgentStarted {
                    effort: None,
                    brief: None,
                    base: None,
                    issue_text: None,
                    agent: AgentId::new("author-1"),
                    group: GroupId::new("watch"),
                    role: Role::Author,
                    issue: Some(ankh_1.clone()),
                    machine: MachineId::new("morpork"),
                    folder: Some(FolderId::new("ankh-1")),
                    fresh: None,
                    secret_digest: None,
                    runtime: None,
                    model: None,
                    session_id: None,
                },
                Event::ProjectRemoved {
                    project: ProjectId::new("ankh"),
                },
                Event::PullRequestReady {
                    issue: ankh_1.clone(),
                    pull: None,
                    pulls: Default::default(),
                    replies: Vec::new(),
                    tests: None,
                },
                Event::ReviewFinished {
                    size: None,
                    opened: None,
                    took_ms: None,
                    issue: ankh_1.clone(),
                    round: 1,
                    verdict: Verdict::Approve,
                    failed: None,
                    open: None,
                },
                Event::ChecksFinished {
                    issue: ankh_1.clone(),
                    passed: true,
                    failing: vec![],
                    on_main: Vec::new(),
                },
            ],
        );
        let effects = w.apply(&Event::Merged {
            snapshot: None,
            commit: None,
            issue: ankh_1.clone(),
            repo: None,
        });
        let close = Effect::Close { issue: ankh_1 };
        assert!(effects.contains(&close), "{effects:?}");
        assert!(w.projects.is_empty(), "the merge took the project out");
        let mut part = two();
        assert_eq!(carry_out_here(&mut part, &close, &w, 0), Outcome::done());
        assert_eq!(closed_in(&mut part, "ankh/morpork"), [true, false]);
        assert_eq!(due_here(&mut two(), &w, 0).events, vec![]);
    }

    #[test]
    fn two_adapters_each_close_only_their_own_issue() {
        let w = two_sources();
        for (source, name, closed) in [
            ("ankh", "ankh/morpork", [true, false]),
            ("guild", "GLD", [false, true]),
        ] {
            let mut part = two();
            let close = Effect::Close {
                issue: IssueId::new(source, "1"),
            };
            assert_eq!(carry_out_here(&mut part, &close, &w, 0), Outcome::done());
            assert_eq!(closed_in(&mut part, name), closed, "{source}");
            for other in NAMES.into_iter().filter(|n| *n != name) {
                assert_eq!(closed_in(&mut part, other), [false, false], "{other}");
            }
        }
    }

    #[test]
    fn two_adapters_a_tracker_the_build_lacks_is_a_problem_and_the_others_still_sync() {
        let mut w = two_sources();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("klatch"),
            tracker: "nonesuch".into(),
            name: "desert/klatch".into(),
            code_host: None,
            repo: None,
        });
        let mut part = two();
        let polled = due_here(&mut part, &w, 0);
        assert_eq!(
            polled.problem.as_deref(),
            Some("klatch: no tracker \"nonesuch\" in this build")
        );
        assert_eq!(
            synced(&polled.events),
            [("ankh#1".into(), "fake"), ("guild#1".into(), "other")]
        );
        let close = Effect::Close {
            issue: IssueId::new("klatch", "1"),
        };
        assert_eq!(
            carry_out_here(&mut part, &close, &w, 0),
            Outcome::Failed("no tracker \"nonesuch\" in this build".into())
        );
        assert_eq!(closed_in(&mut part, "desert/klatch"), [false, false]);
    }

    #[test]
    fn a_dependency_on_another_project_is_found_by_its_id_or_its_trackers_name() {
        let mut w = configured();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("klatch"),
            tracker: "fake".into(),
            name: "desert/klatch".into(),
            code_host: None,
            repo: None,
        });
        let mut tracker = fake();
        tracker.issues[0].1.depends_on =
            depends_on("Depends on klatch#3 and desert/klatch#4, and nowhere#5.");
        let events = changes(&w, &ProjectId::new("ankh"), &[tracker.issues[0].1.clone()]);
        let Some(Event::IssueSynced { depends_on, .. }) = events.first() else {
            panic!("{events:?}");
        };
        assert_eq!(
            depends_on,
            &[
                IssueId::new("klatch", "3"),
                IssueId::new("klatch", "4"),
                IssueId::new("ankh", "nowhere#5")
            ],
            "an unknown name stays unknown, so the issue waits"
        );
    }

    #[test]
    fn reads_dependencies_from_depends_on_lines() {
        let body = "Change the codes.\n\nDepends on #491.\n- depends on #12, #13 and ENG-41\nSee #77 for context.";
        assert_eq!(depends_on(body), ["491", "12", "13", "ENG-41"]);
        assert_eq!(
            depends_on("Depends on ankh/morpork.watch#4, klatch#5.#6 and e.g.#7."),
            ["ankh/morpork.watch#4", "klatch#5", "6", "7"]
        );
        assert_eq!(
            depends_on("No dependencies here, see #5."),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_depends_on_line_that_gives_its_reason_names_only_its_keys() {
        let body = "## Out of scope\n\n- More than one change.\n\nPart of #392 (evals).\nDepends on #390: it starts experiments, as #12 does\nRelated: #382";
        assert_eq!(depends_on(body), ["390"]);
        assert_eq!(
            depends_on("Depends on #371 (the plan says: #371's outcomes, which #9 reads)"),
            ["371"]
        );
        assert_eq!(depends_on("Depends on #385, #387: both"), ["385", "387"]);
        assert_eq!(depends_on("Depends on klatch#5: why"), ["klatch#5"]);
        assert_eq!(depends_on("Depends on: #12"), ["12"]);
        assert_eq!(depends_on("- **Depends on:** #12, #13"), ["12", "13"]);
        assert_eq!(depends_on("Depends on: #12: why, unlike #4"), ["12"]);
    }

    /// A part over the fake, synced once into `w`, with the fake still in reach.
    fn retitled_world() -> (World, Trackers, Shared) {
        let mut w = configured();
        let shared = Shared(std::sync::Arc::new(std::sync::Mutex::new(fake())));
        let mut part = Trackers::default().every(0);
        part.add(Box::new(shared.clone()));
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        assert_eq!(w.issues[&IssueId::new("ankh", "2")].title, "issue 2");
        (w, part, shared)
    }

    fn retitle(key: &str, title: &str) -> Effect {
        Effect::Retitle {
            issue: IssueId::new("ankh", key),
            title: title.into(),
        }
    }

    /// Writes `title` to ankh#2 through the part, and applies the refine that
    /// follows, as the daemon does.
    fn write_title(w: &mut World, part: &mut Trackers, title: &str) {
        assert_eq!(
            carry_out_here(part, &retitle("2", title), w, 0),
            Outcome::done()
        );
        w.apply(&Event::Refined {
            issue: IssueId::new("ankh", "2"),
            title: Some(title.into()),
            checks: None,
            send: false,
        });
    }

    fn titles(events: &[Event]) -> Vec<(String, &str)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::IssueSynced { issue, title, .. } => {
                    Some((issue.to_string(), title.as_str()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_retitle_writes_the_title_to_the_tracker_and_an_unknown_issue_fails() {
        let (mut w, mut part, shared) = retitled_world();
        write_title(&mut w, &mut part, "The gate shuts at dusk");
        let listed = shared.fake().issues("ankh/morpork").expect("issues");
        assert!(
            listed
                .iter()
                .any(|t| t.key == "2" && t.title == "The gate shuts at dusk")
        );
        assert_eq!(
            due_here(&mut part, &w, 1).events,
            vec![],
            "the next sync finds nothing changed"
        );
        let Outcome::Failed(why) = carry_out_here(&mut part, &retitle("9", "A lamp"), &w, 0) else {
            panic!("an unknown issue is retitled");
        };
        assert_eq!(
            why,
            "the fake tracker did not take the title of issue 9 of ankh/morpork: not found: \
             ankh/morpork#9"
        );
    }

    #[test]
    fn a_sync_puts_an_issues_key_in_its_typed_title_with_one_write() {
        let mut w = configured();
        let shared = Shared(Arc::new(Mutex::new(fake())));
        {
            let mut fake = shared.fake();
            fake.issues[0].1.title = "fix: the gate stays open".into();
            let mut outside = issue("3", None);
            outside.title = "fix: the bell is cracked".into();
            outside.from_outside = true;
            fake.issues.push(("ankh/morpork".into(), outside));
        }
        let mut part = Trackers::default().every(0);
        part.add(Box::new(shared.clone()));
        let mut asked = Vec::new();
        for now in 0..4 {
            let due = part.due(&w, now);
            let mut events = due.events;
            for work in due.work {
                if let Outcome::Done {
                    events: more,
                    effects,
                } = part.settled(work.wait(), &w, now)
                {
                    events.extend(more);
                    asked.extend(effects);
                }
            }
            apply(&mut w, &events);
            if now == 2 {
                assert_eq!(
                    carry_out_here(&mut part, &asked[0], &w, now),
                    Outcome::done()
                );
            }
        }
        assert_eq!(asked, [retitle("1", "fix(1): the gate stays open")]);
        assert_eq!(
            w.issues[&IssueId::new("ankh", "1")].title,
            "fix(1): the gate stays open"
        );
    }

    #[test]
    fn a_sync_that_still_lists_the_old_title_does_not_put_it_back_for_ten_minutes() {
        let (mut w, mut part, shared) = retitled_world();
        write_title(&mut w, &mut part, "The gate shuts at dusk");
        shared
            .fake()
            .stale_titles
            .push(("ankh/morpork".into(), "2".into(), "issue 2".into()));
        let start = 1_000;
        assert_eq!(titles(&due_here(&mut part, &w, start).events), vec![]);
        assert_eq!(
            titles(&due_here(&mut part, &w, start + KEEP_WRITTEN_MS - 1).events),
            vec![]
        );
        assert_eq!(
            w.issues[&IssueId::new("ankh", "2")].title,
            "The gate shuts at dusk"
        );
        let events = due_here(&mut part, &w, start + KEEP_WRITTEN_MS).events;
        assert_eq!(titles(&events), vec![("ankh#2".to_string(), "issue 2")]);
    }

    #[test]
    fn once_a_sync_lists_the_written_title_a_later_edit_in_the_tracker_comes_through() {
        let (mut w, mut part, shared) = retitled_world();
        write_title(&mut w, &mut part, "The gate shuts at dusk");
        shared
            .fake()
            .stale_titles
            .push(("ankh/morpork".into(), "2".into(), "issue 2".into()));
        assert_eq!(titles(&due_here(&mut part, &w, 10).events), vec![]);
        shared.fake().stale_titles.clear();
        assert_eq!(titles(&due_here(&mut part, &w, 20).events), vec![]);
        shared
            .fake()
            .retitle("ankh/morpork", "2", "The gate shuts at nine")
            .expect("edit");
        let events = due_here(&mut part, &w, 60_020).events;
        assert_eq!(
            titles(&events),
            vec![("ankh#2".to_string(), "The gate shuts at nine")]
        );
    }
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod channel_tests;
