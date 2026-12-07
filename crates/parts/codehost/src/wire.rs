//! The code-host contract as it crosses a process boundary: one [`Request`]
//! for each [`CodeHost`](crate::CodeHost) method a code host outside this
//! process answers, the [`Reply`] to it, and [`CodeHostError`] when it fails.
//! The methods in [`IN_PROCESS`] stay in this process. [`schema`] writes the
//! three as one JSON Schema document, committed at
//! `schema/codehost/v<MAJOR>.json`.
//!
//! Removing or renaming a method or a field, making a field required, or
//! changing a field's type raises [`MAJOR`]; adding a method or an optional
//! field raises [`MINOR`] (`docs/extensions.md`, "The contracts").

use crate::{CheckRun, Checks, CodeHost, CodeHostError, Pull, PullOfCommit};

/// The family, as its schema folder names it.
pub const FAMILY: &str = "codehost";

/// The contract's major version.
pub const MAJOR: u32 = 1;

/// The contract's minor version.
pub const MINOR: u32 = 1;

/// The trait methods no request names: the service's id, its channel, which
/// hands back a live object, whether its calls block this process's threads,
/// and the clone address for the daemon's loop, which a bridge answers with
/// `clone_address`.
pub const IN_PROCESS: &[&str] = &["id", "channel", "blocks", "clone_address_now"];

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
}

/// Calls `adapter`'s method named by `request`: what a bridge does with a
/// request on the adapter's side. The match names every request and field, so
/// a trait method whose parameters or answer change does not compile until its
/// request or reply changes too, which changes the schema.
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
    })
}

/// The contract as one JSON Schema document.
pub fn schema() -> serde_json::Value {
    temet_work_core::wire::document::<Request, Reply, CodeHostError>(
        FAMILY, MAJOR, MINOR, IN_PROCESS,
    )
}
