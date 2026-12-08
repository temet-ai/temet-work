//! The code-host contract as it crosses a process boundary: one [`Request`]
//! for each [`CodeHost`] method answered outside this
//! process, the [`Reply`] to it, and [`CodeHostError`] when it fails.

use crate::{
    CheckRun, Checks, CodeHost, CodeHostError, FileText, ProposedPull, Pull, PullOfCommit,
};

/// The family, as its schema folder names it.
pub const FAMILY: &str = "codehost";

/// The contract's major version. Raised when a method or field is removed or renamed, a field
/// becomes required, or a field's type changes.
pub const MAJOR: u32 = 1;

/// The contract's minor version, raised for any change that is not major, such as an added
/// method or optional field or a changed description.
pub const MINOR: u32 = 3;

/// The trait methods no request names: the id, the channel, whether calls block, the
/// clone address for the loop, and the eval-case reads, which a bridge answers
/// [`crate::NOT_OFFERED`].
pub const IN_PROCESS: &[&str] = &[
    "id",
    "channel",
    "blocks",
    "clone_address_now",
    "merged_closers",
    "merged_pull",
];

/// A call to a code host, by its method's name.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    /// A pull request, with its CI when `ci` is true.
    Pull {
        /// The code host's name for the repository.
        repo: String,
        /// The pull request's number.
        number: String,
        /// Whether to read its CI too.
        ci: bool,
    },
    /// Merges a pull request.
    Merge {
        /// The code host's name for the repository.
        repo: String,
        /// The pull request's number.
        number: String,
        /// How: `squash`, `merge` or `rebase`.
        how: String,
        /// The head commit it merges only while it is still at.
        head: Option<String>,
    },
    /// The CI of the default branch at the commit a merged pull request made.
    MainPipeline {
        /// The code host's name for the repository.
        repo: String,
        /// The merged pull request's number.
        number: String,
    },
    /// The merged pull request whose merge made a commit on the default
    /// branch, with its description.
    PullOfCommit {
        /// The code host's name for the repository.
        repo: String,
        /// The commit's id.
        commit: String,
    },
    /// Every check of a pull request's latest commit, with failing ones' logs.
    Ci {
        /// The code host's name for the repository.
        repo: String,
        /// The pull request's number.
        number: String,
    },
    /// The checks a read gave, with failing ones' logs.
    Logs {
        /// The code host's name for the repository.
        repo: String,
        /// The checks, as the read gave them.
        runs: Vec<CheckRun>,
    },
    /// The web address of the repository's code.
    Address {
        /// The code host's name for the repository.
        repo: String,
    },
    /// Where one of the repository's pull requests is on the web, `{}` for
    /// its number.
    PullAddress {
        /// The code host's name for the repository.
        repo: String,
    },
    /// The address git clones and fetches the repository from.
    CloneAddress {
        /// The code host's name for the repository.
        repo: String,
    },
    /// The ref the head of a pull request is kept under.
    PullRef {
        /// The pull request's number.
        number: String,
    },
    /// Puts files on a branch in one commit on the head of a base branch, and gives the open
    /// pull request from it, opening one when there is none.
    ProposeFiles {
        /// The code host's name for the repository.
        repo: String,
        /// The branch the commit starts from and the pull request merges into; none for the
        /// default branch.
        base: Option<String>,
        /// The branch the commit goes on.
        branch: String,
        /// The files the commit writes or deletes.
        files: Vec<FileText>,
        /// The pull request's title, when one is opened.
        title: String,
        /// The pull request's description, when one is opened.
        body: String,
    },
    /// Closes a pull request without merging it.
    ClosePull {
        /// The code host's name for the repository.
        repo: String,
        /// The pull request's number.
        number: String,
    },
}

/// A code host's answer to a [`Request`] of the same method.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "result", rename_all = "snake_case")]
pub enum Reply {
    /// The pull request.
    Pull(Pull),
    /// It merged.
    Merge,
    /// The default branch's CI at that commit.
    MainPipeline(Checks),
    /// The pull request, or none when no pull request made the commit.
    PullOfCommit(Option<PullOfCommit>),
    /// The checks, with failing ones' logs.
    Ci(Vec<CheckRun>),
    /// The checks, with failing ones' logs.
    Logs(Vec<CheckRun>),
    /// The web address of the repository's code, when the service can say.
    Address(Option<String>),
    /// The template of a pull request's address, when the service can say.
    PullAddress(Option<String>),
    /// The clone address, when the service can say.
    CloneAddress(Option<String>),
    /// The ref, such as `refs/pull/57/head`.
    PullRef(String),
    /// The open pull request that carries the files.
    ProposeFiles(ProposedPull),
    /// It is closed.
    ClosePull,
}

/// Calls `adapter`'s method named by `request`: what a bridge does with a
/// request on the adapter's side.
pub async fn answer(adapter: &dyn CodeHost, request: Request) -> Result<Reply, CodeHostError> {
    Ok(match request {
        Request::Pull { repo, number, ci } => Reply::Pull(adapter.pull(&repo, &number, ci).await?),
        Request::Merge {
            repo,
            number,
            how,
            head,
        } => {
            adapter.merge(&repo, &number, &how, head.as_deref()).await?;
            Reply::Merge
        }
        Request::MainPipeline { repo, number } => {
            Reply::MainPipeline(adapter.main_pipeline(&repo, &number).await?)
        }
        Request::PullOfCommit { repo, commit } => {
            Reply::PullOfCommit(adapter.pull_of_commit(&repo, &commit).await?)
        }
        Request::Ci { repo, number } => Reply::Ci(adapter.ci(&repo, &number).await?),
        Request::Logs { repo, runs } => Reply::Logs(adapter.logs(&repo, runs).await?),
        Request::Address { repo } => Reply::Address(adapter.address(&repo)),
        Request::PullAddress { repo } => Reply::PullAddress(adapter.pull_address(&repo)),
        Request::CloneAddress { repo } => Reply::CloneAddress(adapter.clone_address(&repo)),
        Request::PullRef { number } => Reply::PullRef(adapter.pull_ref(&number)),
        Request::ProposeFiles {
            repo,
            base,
            branch,
            files,
            title,
            body,
        } => Reply::ProposeFiles(
            adapter
                .propose_files(&repo, base.as_deref(), &branch, files, &title, &body)
                .await?,
        ),
        Request::ClosePull { repo, number } => {
            adapter.close_pull(&repo, &number).await?;
            Reply::ClosePull
        }
    })
}

/// The contract as one JSON Schema document.
pub fn schema() -> serde_json::Value {
    temet_work_core::wire::document::<Request, Reply, CodeHostError>(
        FAMILY, MAJOR, MINOR, IN_PROCESS,
    )
}
