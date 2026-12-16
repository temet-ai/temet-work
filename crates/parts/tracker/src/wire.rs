//! The tracker contract as it crosses a process boundary: one [`Request`] for
//! each [`Tracker`] method answered outside this process, its
//! [`Reply`], and [`TrackerError`]; [`schema`] writes them as one JSON Schema.

use crate::{Comment, TrackedIssue, TrackedMilestone, Tracker, TrackerError};

/// The family, as its schema folder names it.
pub const FAMILY: &str = "tracker";

/// The contract's major version. Raised when a method or field is removed or renamed, a field
/// becomes required, or a field's type changes.
pub const MAJOR: u32 = 1;

/// The contract's minor version, raised for any change that is not major, such as an added
/// method or optional field or a changed description.
pub const MINOR: u32 = 13;

/// The trait methods no request names, which stay in this process: the id, the channel, change offers, whether
/// calls block, the kept answers and their seed, whether it links issues, and an issue's text at
/// a time, which a bridge answers from the contract version it speaks or with the text now.
pub const IN_PROCESS: &[&str] = &[
    "id",
    "held_until_ms",
    "channel",
    "changes",
    "blocks",
    "kept",
    "seed",
    "links",
    "sets_labels",
    "create_labelled",
    "issue_text_at",
    "plan_issue",
    "recent",
];

/// A call to a tracker, by its method's name.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    /// Edits managed lines after a fresh read. Lines named by `reject_existing`
    /// refuse if they appeared since publication preflight.
    EditLines {
        project: String,
        key: String,
        edit: crate::LineEdit,
    },
    PlanBlock {
        project: String,
        key: String,
        on: String,
    },
    Unblock {
        project: String,
        key: String,
        on: String,
    },
    AddLabels {
        project: String,
        key: String,
        labels: Vec<String>,
    },
    /// The project's open issues.
    Issues {
        /// The tracker's name for the project.
        project: String,
    },
    /// The project's open milestones.
    Milestones {
        /// The tracker's name for the project.
        project: String,
    },
    /// Whether the issue is closed.
    Closed {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
    },
    /// One issue, open or closed.
    Issue {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
    },
    /// Adds a comment to an issue.
    Comment {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
        /// The comment.
        text: String,
    },
    /// Adds a comment to an issue and gives its id. Added in 1.12.
    PostComment {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
        /// The comment.
        text: String,
    },
    /// The comments on an issue that the tracker's own account wrote and that have
    /// `marker` as a line of their own, or the one with `id`. It fails when it cannot
    /// read them all. Added in 1.12.
    FindComments {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
        /// The line that marks the comments asked for.
        marker: String,
        /// The id of the one comment asked for.
        id: Option<String>,
    },
    /// Replaces a comment's text, or answers `NotFound` when the issue has no such
    /// comment. Added in 1.12.
    EditComment {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
        /// The comment's id, as `post_comment` or `find_comments` gave it.
        id: String,
        /// The whole new text.
        text: String,
    },
    /// Closes an issue.
    Close {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
    },
    /// Reopens a closed issue.
    Reopen {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
    },
    /// Gives an issue a new title.
    Retitle {
        /// The tracker's name for the project.
        project: String,
        /// The issue's key.
        key: String,
        /// The new title.
        title: String,
    },
    /// Links an issue as blocked by another. Added in 1.2.
    Block {
        /// The tracker's name for the project.
        project: String,
        /// The key of the issue that waits.
        key: String,
        /// The issue it waits for: a key of the same project, or
        /// `owner/repo#N` for another's.
        on: String,
    },
    /// Files a new open issue.
    Create {
        /// The tracker's name for the project.
        project: String,
        /// Its title.
        title: String,
        /// Its text.
        body: String,
        /// The milestone to file it in, when one is named.
        milestone: Option<String>,
    },
    /// Files a new open issue with its labels and milestone in one call. Added in 1.13. A tracker
    /// that cannot set them answers `NotOffered` and files nothing.
    Open {
        /// The tracker's name for the project.
        project: String,
        draft: crate::Draft,
    },
    /// The web address of the project's issues.
    Address {
        /// The tracker's name for the project.
        project: String,
    },
    /// Where one of the project's issues is on the web, `{}` for its key.
    IssueAddress {
        /// The tracker's name for the project.
        project: String,
    },
}

/// A tracker's answer to a [`Request`] of the same method.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "result", rename_all = "snake_case")]
pub enum Reply {
    EditLines,
    PlanBlock(bool),
    Unblock,
    AddLabels,
    /// The project's open issues.
    Issues(Vec<TrackedIssue>),
    /// The project's open milestones.
    Milestones(Vec<TrackedMilestone>),
    /// Whether the issue is closed.
    Closed(bool),
    /// The issue as the tracker has it; none when the project has no such
    /// issue.
    Issue(Option<TrackedIssue>),
    /// The comment was added.
    Comment,
    /// The id of the comment added.
    PostComment(String),
    /// The comments found.
    FindComments(Vec<Comment>),
    /// The comment has its new text.
    EditComment,
    /// The issue is closed.
    Close,
    /// The issue is open again.
    Reopen,
    /// The issue has its new title.
    Retitle,
    /// The issue is linked as blocked by the other.
    Block,
    /// The issue filed, as the tracker will list it.
    Create(TrackedIssue),
    /// The issue filed, with the labels and milestone it got.
    Open(TrackedIssue),
    /// The web address of the project's issues, when the service can say.
    Address(Option<String>),
    /// The template of an issue's address, when the service can say.
    IssueAddress(Option<String>),
}

/// Calls `adapter`'s method named by `request`: what a bridge does with a
/// request on the adapter's side. The match names every request and field.
pub async fn answer(adapter: &dyn Tracker, request: Request) -> Result<Reply, TrackerError> {
    Ok(match request {
        Request::EditLines { project, key, edit } => {
            adapter
                .edit_lines(
                    &project,
                    &key,
                    &adapter.plan_issue(&project, &key).await?,
                    &edit,
                )
                .await?;
            Reply::EditLines
        }
        Request::PlanBlock { project, key, on } => {
            Reply::PlanBlock(adapter.plan_block(&project, &key, &on).await?)
        }
        Request::Unblock { project, key, on } => {
            adapter.unblock(&project, &key, &on).await?;
            Reply::Unblock
        }
        Request::AddLabels {
            project,
            key,
            labels,
        } => {
            adapter.add_labels(&project, &key, &labels).await?;
            Reply::AddLabels
        }
        Request::Issues { project } => Reply::Issues(adapter.issues(&project).await?),
        Request::Milestones { project } => Reply::Milestones(adapter.milestones(&project).await?),
        Request::Closed { project, key } => Reply::Closed(adapter.closed(&project, &key).await?),
        Request::Issue { project, key } => Reply::Issue(adapter.issue(&project, &key).await?),
        Request::Comment { project, key, text } => {
            adapter.comment(&project, &key, &text).await?;
            Reply::Comment
        }
        Request::PostComment { project, key, text } => {
            Reply::PostComment(adapter.post_comment(&project, &key, &text).await?)
        }
        Request::FindComments {
            project,
            key,
            marker,
            id,
        } => Reply::FindComments(
            adapter
                .find_comments(&project, &key, &marker, id.as_deref())
                .await?,
        ),
        Request::EditComment {
            project,
            key,
            id,
            text,
        } => {
            adapter.edit_comment(&project, &key, &id, &text).await?;
            Reply::EditComment
        }
        Request::Close { project, key } => {
            adapter.close(&project, &key).await?;
            Reply::Close
        }
        Request::Reopen { project, key } => {
            adapter.reopen(&project, &key).await?;
            Reply::Reopen
        }
        Request::Retitle {
            project,
            key,
            title,
        } => {
            adapter.retitle(&project, &key, &title).await?;
            Reply::Retitle
        }
        Request::Block { project, key, on } => {
            adapter.block(&project, &key, &on).await?;
            Reply::Block
        }
        Request::Create {
            project,
            title,
            body,
            milestone,
        } => Reply::Create(
            adapter
                .create(&project, &title, &body, milestone.as_deref())
                .await?,
        ),
        Request::Open { project, draft } => Reply::Open(adapter.open(&project, &draft).await?),
        Request::Address { project } => Reply::Address(adapter.address(&project)),
        Request::IssueAddress { project } => Reply::IssueAddress(adapter.issue_address(&project)),
    })
}

/// The contract as one JSON Schema document.
pub fn schema() -> serde_json::Value {
    temet_work_world::wire::document::<Request, Reply, TrackerError>(
        FAMILY, MAJOR, MINOR, IN_PROCESS,
    )
}
