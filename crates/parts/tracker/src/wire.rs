//! The tracker contract as it crosses a process boundary: one [`Request`] for
//! each [`Tracker`](crate::Tracker) method a tracker outside this process
//! answers, the [`Reply`] to it, and [`TrackerError`] when it fails. The
//! methods in [`IN_PROCESS`] stay in this process. [`schema`] writes the three
//! as one JSON Schema document, committed at `schema/tracker/v<MAJOR>.json`.
//!
//! Removing or renaming a method or a field, making a field required, or
//! changing a field's type raises [`MAJOR`]; adding a method or an optional
//! field raises [`MINOR`] (`docs/extensions.md`, "The contracts").

use crate::{TrackedIssue, TrackedMilestone, Tracker, TrackerError};

/// The family, as its schema folder names it.
pub const FAMILY: &str = "tracker";

/// The contract's major version.
pub const MAJOR: u32 = 1;

/// The contract's minor version.
pub const MINOR: u32 = 2;

/// The trait methods no request names: the service's id, its channel, which
/// hands back a live object, whether its calls block this process's threads,
/// the answers it keeps with their ETags and is seeded with, a cache that
/// only makes reads cheaper, and whether it links issues, which a bridged
/// extension answers by the contract version it speaks (1.2 added `block`).
pub const IN_PROCESS: &[&str] = &["id", "channel", "blocks", "kept", "seed", "links"];

/// A call to a tracker, by its method's name.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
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
    /// The web address of the project's issues, when the service can say.
    Address(Option<String>),
    /// The template of an issue's address, when the service can say.
    IssueAddress(Option<String>),
}

/// Calls `adapter`'s method named by `request`: what a bridge does with a
/// request on the adapter's side. The match names every request and field, so
/// a trait method whose parameters or answer change does not compile until its
/// request or reply changes too, which changes the schema.
pub async fn answer(adapter: &dyn Tracker, request: Request) -> Result<Reply, TrackerError> {
    Ok(match request {
        Request::Issues { project } => Reply::Issues(adapter.issues(&project).await?),
        Request::Milestones { project } => Reply::Milestones(adapter.milestones(&project).await?),
        Request::Closed { project, key } => Reply::Closed(adapter.closed(&project, &key).await?),
        Request::Issue { project, key } => Reply::Issue(adapter.issue(&project, &key).await?),
        Request::Comment { project, key, text } => {
            adapter.comment(&project, &key, &text).await?;
            Reply::Comment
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
        Request::Address { project } => Reply::Address(adapter.address(&project)),
        Request::IssueAddress { project } => Reply::IssueAddress(adapter.issue_address(&project)),
    })
}

/// The contract as one JSON Schema document.
pub fn schema() -> serde_json::Value {
    temet_work_core::wire::document::<Request, Reply, TrackerError>(
        FAMILY, MAJOR, MINOR, IN_PROCESS,
    )
}
