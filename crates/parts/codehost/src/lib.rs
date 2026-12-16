//! Code hosts: where an issue's pull request lives, what its CI says, and where
//! it is merged. This crate holds the [`CodeHost`] contract, its [`wire`] types
//! and schema, the code-host part, and a [`FakeCodeHost`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::{Addresses, Channel as ChannelState, Issue, MainRed, Stage};
use temet_work_core::settings::Scope;
use temet_work_core::tests_changed::{ReadyTests, TestChange};
use temet_work_core::workflow::{PullChecks, PullReadiness};
use temet_work_core::{Answer, At, Command, Due, Effect, Event, Note, Outcome, Part, Work, World};

mod changes;
pub mod channel;
mod observations;
mod report;
pub use changes::{Observed, ObservedRun, RangeRead};
pub mod copy;
mod functions;
mod handover;
pub mod read;
pub mod share;
pub mod tests_diff;
pub mod tidy;
pub mod wire;

use copy::{Copies, Point};

pub use channel::{Channel, FakeChannel, Heard, Wake};
pub use temet_work_core::repository_change as feed;
pub use temet_work_core::schedule_report;
pub use temet_work_core::schedule_report::{Comment, FakeThreads, Item, Recent};

/// What a pull request's CI says about its latest commit.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum Checks {
    /// Some are still running.
    Pending,
    /// Every one passed, or was skipped.
    Passed,
    /// These failed.
    Failed {
        /// Their names.
        failing: Vec<String>,
    },
    /// The repository runs none.
    None,
}

/// Whether a pull request is open.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum PullState {
    /// Open.
    Open,
    /// Merged.
    Merged,
    /// Closed without merging.
    Closed,
}

/// A pull request as its code host reports it.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Pull {
    /// Its title.
    #[serde(default)]
    pub title: Option<String>,
    /// The branch it merges into.
    #[serde(default)]
    pub base: Option<String>,
    /// Its number.
    pub number: String,
    /// Whether it is open.
    pub state: PullState,
    /// Its CI, when the read asked for it ([`CodeHost::pull`]); none when it
    /// did not, as once its CI has been reported.
    pub checks: Option<Checks>,
    /// Whether it conflicts with the branch it merges into.
    pub conflicting: bool,
    /// Whether it is a draft, which its code host will not merge until its author
    /// marks it ready for review.
    pub draft: bool,
    /// Whether the source branch belongs to another repository.
    #[serde(default)]
    pub from_fork: bool,
    /// The branch it merges from; empty when the code host gave none.
    pub branch: String,
    /// The commit at its head; empty when the code host gave none.
    pub head: String,
    /// Each check of its head commit, without logs, when the read asked for its
    /// CI and the code host gives them with it; none otherwise. The part keeps
    /// them to answer `ci` without asking again ([`CodeHost::logs`]).
    pub runs: Option<Vec<CheckRun>>,
}

/// What one check of a pull request's CI says now.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum RunState {
    /// It passed.
    Passed,
    /// It failed.
    Failed,
    /// It is queued or running.
    Running,
    /// It waits for a person, such as a job started by hand.
    Waiting,
    /// It was skipped.
    Skipped,
    /// It was cancelled.
    Cancelled,
}

impl RunState {
    /// The state in one word, as `temet-work ci` prints it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Skipped => "skipped",
            Self::Cancelled => "cancelled",
        }
    }
}

/// One check of a pull request's CI, as `temet-work ci` prints it.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct CheckRun {
    /// Its name.
    pub name: String,
    /// What it says now.
    pub state: RunState,
    /// For a failing check, the output of its failed steps, whole, as the code
    /// host gives it; none when the code host keeps no log of it, as for a check
    /// an outside app reports.
    pub log: Option<String>,
    /// What the check says of itself, such as an outside app's summary; empty
    /// when it says nothing.
    pub summary: String,
    /// Its web address, when the code host gives one.
    pub address: Option<String>,
}

/// The merged pull request whose merge made a commit on a repository's
/// default branch, as [`CodeHost::pull_of_commit`] gives it.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct PullOfCommit {
    /// Its number.
    pub number: String,
    /// Its description, as its author wrote it; empty when it has none.
    pub text: String,
}

/// Why a code-host call failed.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum CodeHostError {
    /// No such repository or pull request.
    NotFound(String),
    /// Signed out, or not allowed.
    Denied(String),
    /// Anything else, as the code host reported it.
    Other(String),
}

impl fmt::Display for CodeHostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(what) => write!(f, "not found: {what}"),
            Self::Denied(what) => write!(f, "not allowed: {what}"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for CodeHostError {}

/// What a code host that cannot say which pull request closed an issue
/// answers [`CodeHost::merged_closers`] and [`CodeHost::merged_pull`] with, as
/// [`CodeHostError::Other`].
pub const NOT_OFFERED: &str = "this code host does not say which pull request closed an issue";

/// The error a code host that does not offer a read gives.
fn not_offered() -> CodeHostError {
    CodeHostError::Other(NOT_OFFERED.to_string())
}

/// What a code host that does not take or give its pull requests' comments and recent
/// pull requests answers, as [`CodeHostError::Other`].
pub const NO_COMMENTS: &str = "not offered by this code host";

fn no_comments() -> CodeHostError {
    CodeHostError::Other(NO_COMMENTS.to_string())
}

/// Whether `e` is [`NOT_OFFERED`].
pub fn is_not_offered(e: &CodeHostError) -> bool {
    matches!(e, CodeHostError::Other(why) if why == NOT_OFFERED)
}

/// Same-repository branches in the order the code host lists them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IssueBranches {
    pub pulls: Vec<String>,
    pub linked: Vec<String>,
}

/// A merged pull request that closed an issue, as
/// [`CodeHost::merged_closers`] lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Closer {
    /// The issue's key in the project's tracker: its number on GitHub.
    pub issue: String,
    /// The pull request's number.
    pub pull: String,
    /// When it merged, in milliseconds since 1970.
    pub merged_ms: u64,
}

/// A comment on a pull request, as [`CodeHost::comments`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullComment {
    /// Who posted it.
    pub by: String,
    /// Its text.
    pub text: String,
    /// When it was posted, in milliseconds since 1970.
    pub at_ms: u64,
}

/// A merged pull request, as [`CodeHost::merged_pull`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedPull {
    /// The commit at its head when it merged.
    pub head: String,
    /// The commit that merged it into the default branch.
    pub merge: String,
    /// When it merged, in milliseconds since 1970.
    pub merged_ms: u64,
}

/// What a call to a code host comes back as: a future of its answer. The part
/// runs it on the daemon's runtime, or, for a service whose calls block
/// ([`CodeHost::blocks`]), on a thread of the daemon's pool.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = Result<T, CodeHostError>> + Send + 'a>>;

/// One code host, added by a service. `repo` is the code host's name for
/// the repository (`owner/repo`). Its calls take `&self`, so the part may
/// make several at once.
pub trait CodeHost: Send + Sync {
    /// Verify the source heads in one repository before any conditional deletion.
    fn delete_branch<'a>(
        &'a self,
        _repo: &'a str,
        _targets: &'a [tidy::Delete],
    ) -> Call<'a, Vec<tidy::Checked>> {
        Box::pin(std::future::ready(Err(not_offered())))
    }

    fn changes(&self) -> feed::Offers {
        feed::Offers::default()
    }

    fn compare_push<'a>(
        &'a self,
        _repo: &'a str,
        _before: &'a str,
        _after: &'a str,
    ) -> Call<'a, RangeRead> {
        Box::pin(std::future::ready(Err(not_offered())))
    }

    fn pull_observed<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        ci: bool,
    ) -> Call<'a, Observed<Pull>> {
        Box::pin(async move { self.pull(repo, number, ci).await.map(Observed::from) })
    }

    fn main_observed<'a>(&'a self, repo: &'a str) -> Call<'a, Observed<Vec<CheckRun>>> {
        Box::pin(async move { self.main_ci(repo).await.map(Observed::from) })
    }

    /// A short, stable id: the name of the service that adds it (`github`).
    fn id(&self) -> &'static str;

    /// The pull request `number`, with its CI when `ci` is true. Without it the
    /// code host is asked nothing about the pull request's checks, and
    /// [`Pull::checks`] is `None`.
    fn pull<'a>(&'a self, repo: &'a str, number: &'a str, ci: bool) -> Call<'a, Pull>;

    /// Merges the pull request `number` the way `how` says: `squash`, `merge` or
    /// `rebase`. With `head`, it merges only while the pull request's head is
    /// still that commit, and fails otherwise.
    fn merge<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        how: &'a str,
        head: Option<&'a str>,
    ) -> Call<'a, ()>;

    /// The CI of the repository's default branch at the commit the merged pull
    /// request `number` made; `None` when there is no run for it. An error when
    /// that pull request has not merged, or when its run waits for a person.
    fn main_pipeline<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, Checks>;

    /// The merged pull request, with its description, whose merge or squash commit `commit` is,
    /// else the only merged one the code host links to it. None for a push straight to the
    /// branch, or a commit the code host does not have.
    fn pull_of_commit<'a>(
        &'a self,
        repo: &'a str,
        commit: &'a str,
    ) -> Call<'a, Option<PullOfCommit>>;

    /// The web address of the repository's code, made from its name and the
    /// service's own settings, such as the host it reaches; none when the
    /// service cannot say. It asks the code host nothing.
    fn address(&self, repo: &str) -> Option<String>;

    /// Where one of the repository's pull requests is on the web, as a
    /// template in which `{}` stands for its number; none when the service
    /// cannot say. It asks the code host nothing.
    fn pull_address(&self, repo: &str) -> Option<String> {
        let _ = repo;
        None
    }

    /// The address git clones and fetches the repository from, for the part's
    /// one shared copy of it; none when the service cannot say. It asks the code
    /// host nothing.
    fn clone_address(&self, repo: &str) -> Option<String>;

    /// [`CodeHost::clone_address`] for the daemon's loop, which never waits on
    /// a call: none while one holds the service, so the part asks again later.
    fn clone_address_now(&self, repo: &str) -> Option<String> {
        self.clone_address(repo)
    }

    /// The ref the code host keeps the head of pull request `number` under, which
    /// a fetch from [`CodeHost::clone_address`] reads, such as
    /// `refs/pull/57/head`.
    fn pull_ref(&self, number: &str) -> String;

    /// Every check of the latest commit of pull request `number`, with the output
    /// of each failing one's failed steps.
    fn ci<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, Vec<CheckRun>>;

    /// Every check of the default branch's head, without logs. A code host that
    /// cannot say answers [`NOT_OFFERED`].
    fn main_ci<'a>(&'a self, repo: &'a str) -> Call<'a, Vec<CheckRun>> {
        let _ = repo;
        Box::pin(std::future::ready(Err(not_offered())))
    }

    /// Asks the code host to run again the failed checks of pull request
    /// `number`'s head. A code host that cannot answers [`NOT_OFFERED`].
    fn rerun<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, ()> {
        let _ = (repo, number);
        Box::pin(std::future::ready(Err(not_offered())))
    }

    /// `runs` ([`Pull::runs`]) with each failing one's failed steps' output, as [`CodeHost::ci`]
    /// gives them. A service that keeps logs asks only for those it does not hold; one that gives
    /// no runs with a read gives `runs` back as they are.
    fn logs<'a>(&'a self, repo: &'a str, runs: Vec<CheckRun>) -> Call<'a, Vec<CheckRun>> {
        let _ = repo;
        Box::pin(std::future::ready(Ok(runs)))
    }

    /// Open pull request heads and branches linked to this issue in the repository.
    fn linked_branches<'a>(&'a self, repo: &'a str, issue: &'a str) -> Call<'a, IssueBranches> {
        let _ = (repo, issue);
        Box::pin(std::future::ready(Err(not_offered())))
    }

    /// Each merged pull request into the default branch that closed an issue of the
    /// repository, one entry per pull request and issue; with `since_ms`, only issues
    /// changed since then. A code host that cannot say answers [`NOT_OFFERED`].
    fn merged_closers<'a>(&'a self, repo: &'a str, since_ms: Option<u64>) -> Call<'a, Vec<Closer>> {
        let _ = (repo, since_ms);
        Box::pin(std::future::ready(Err(not_offered())))
    }

    /// The merged pull request `number`: its head, the commit that merged it,
    /// and when; an error when it has not merged. A code host that cannot say
    /// answers [`NOT_OFFERED`].
    fn merged_pull<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, MergedPull> {
        let _ = (repo, number);
        Box::pin(std::future::ready(Err(not_offered())))
    }

    /// The comments posted on pull request `number` at or after `since_ms`, oldest first, from
    /// its conversation and, where the code host has them, its reviews' lines. A code host that
    /// cannot say answers [`NOT_OFFERED`].
    fn comments<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        since_ms: u64,
    ) -> Call<'a, Vec<PullComment>> {
        let _ = (repo, number, since_ms);
        Box::pin(std::future::ready(Err(not_offered())))
    }

    /// Adds a comment to a pull request and gives the id the service has for it. One that cannot say
    /// answers that it is not offered.
    fn post_comment<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        text: &'a str,
    ) -> Call<'a, String> {
        let _ = (repo, number, text);
        Box::pin(std::future::ready(Err(no_comments())))
    }

    /// The comments on a pull request that this account wrote and that have `marker` as a line of
    /// their own, or with `id` that one comment, if it is there. It reads at most four pages
    /// of a hundred, and fails when a pull request has more.
    fn find_comments<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<Comment>> {
        let _ = (repo, number, marker, id);
        Box::pin(std::future::ready(Err(no_comments())))
    }

    /// Replaces the text of the comment `id` of a pull request. `NotFound` when the comment is not
    /// there.
    fn edit_comment<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        id: &'a str,
        text: &'a str,
    ) -> Call<'a, ()> {
        let _ = (repo, number, id, text);
        Box::pin(std::future::ready(Err(no_comments())))
    }

    /// The pull requests made at or after `since_ms`, open and closed, newest first, in at most
    /// four pages of a hundred.
    fn recent_pulls<'a>(&'a self, repo: &'a str, since_ms: u64) -> Call<'a, Recent> {
        let _ = (repo, since_ms);
        Box::pin(std::future::ready(Err(no_comments())))
    }

    /// Where the service hears, without asking, that a repository's pull
    /// requests or their CI changed ([`channel`]); none for a service that has
    /// no such channel. The part asks for it once, when the service is added.
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        None
    }

    /// Whether its calls block the thread that polls them, as a service that
    /// runs a program per call does ([`Blocked`]): the part then runs them on a
    /// thread of the daemon's pool, not on its runtime.
    fn blocks(&self) -> bool {
        false
    }
}

/// A code host whose calls block, as one that runs a program for each and
/// waits on it. The part holds it in a [`Blocked`], which makes one call at a
/// time, on a thread of the daemon's pool.
pub trait BlockingCodeHost: Send {
    /// As [`CodeHost::post_comment`].
    fn post_comment(
        &mut self,
        repo: &str,
        number: &str,
        text: &str,
    ) -> Result<String, CodeHostError> {
        let _ = (repo, number, text);
        Err(no_comments())
    }
    /// As [`CodeHost::find_comments`].
    fn find_comments(
        &mut self,
        repo: &str,
        number: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, CodeHostError> {
        let _ = (repo, number, marker, id);
        Err(no_comments())
    }
    /// As [`CodeHost::edit_comment`].
    fn edit_comment(
        &mut self,
        repo: &str,
        number: &str,
        id: &str,
        text: &str,
    ) -> Result<(), CodeHostError> {
        let _ = (repo, number, id, text);
        Err(no_comments())
    }
    /// As [`CodeHost::recent_pulls`].
    fn recent_pulls(&mut self, repo: &str, since_ms: u64) -> Result<Recent, CodeHostError> {
        let _ = (repo, since_ms);
        Err(no_comments())
    }
    fn delete_branch(
        &mut self,
        _repo: &str,
        _targets: &[tidy::Delete],
    ) -> Result<Vec<tidy::Checked>, CodeHostError> {
        Err(not_offered())
    }

    fn changes(&self) -> feed::Offers {
        feed::Offers::default()
    }

    fn compare_push(
        &mut self,
        _repo: &str,
        _before: &str,
        _after: &str,
    ) -> Result<RangeRead, CodeHostError> {
        Err(not_offered())
    }

    /// See [`CodeHost::id`].
    fn id(&self) -> &'static str;

    /// See [`CodeHost::pull`].
    fn pull(&mut self, repo: &str, number: &str, ci: bool) -> Result<Pull, CodeHostError>;

    /// The pull and the check observations from that same read.
    fn pull_observed(
        &mut self,
        repo: &str,
        number: &str,
        ci: bool,
    ) -> Result<Observed<Pull>, CodeHostError> {
        self.pull(repo, number, ci).map(Observed::from)
    }

    /// See [`CodeHost::merge`].
    fn merge(
        &mut self,
        repo: &str,
        number: &str,
        how: &str,
        head: Option<&str>,
    ) -> Result<(), CodeHostError>;

    /// See [`CodeHost::main_pipeline`].
    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError>;

    /// See [`CodeHost::pull_of_commit`].
    fn pull_of_commit(
        &mut self,
        repo: &str,
        commit: &str,
    ) -> Result<Option<PullOfCommit>, CodeHostError>;

    /// See [`CodeHost::address`].
    fn address(&self, repo: &str) -> Option<String>;

    /// See [`CodeHost::pull_address`].
    fn pull_address(&self, repo: &str) -> Option<String> {
        let _ = repo;
        None
    }

    /// See [`CodeHost::clone_address`].
    fn clone_address(&self, repo: &str) -> Option<String>;

    /// See [`CodeHost::pull_ref`].
    fn pull_ref(&self, number: &str) -> String;

    /// See [`CodeHost::ci`].
    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError>;

    /// See [`CodeHost::main_ci`].
    fn main_ci(&mut self, repo: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        let _ = repo;
        Err(not_offered())
    }

    /// See [`CodeHost::rerun`].
    fn rerun(&mut self, repo: &str, number: &str) -> Result<(), CodeHostError> {
        let _ = (repo, number);
        Err(not_offered())
    }

    /// See [`CodeHost::logs`].
    fn logs(&mut self, repo: &str, runs: Vec<CheckRun>) -> Result<Vec<CheckRun>, CodeHostError> {
        let _ = repo;
        Ok(runs)
    }

    fn linked_branches(&mut self, repo: &str, issue: &str) -> Result<IssueBranches, CodeHostError> {
        let _ = (repo, issue);
        Err(not_offered())
    }

    /// See [`CodeHost::merged_closers`].
    fn merged_closers(
        &mut self,
        repo: &str,
        since_ms: Option<u64>,
    ) -> Result<Vec<Closer>, CodeHostError> {
        let _ = (repo, since_ms);
        Err(not_offered())
    }

    /// See [`CodeHost::merged_pull`].
    fn merged_pull(&mut self, repo: &str, number: &str) -> Result<MergedPull, CodeHostError> {
        let _ = (repo, number);
        Err(not_offered())
    }

    /// See [`CodeHost::comments`].
    fn comments(
        &mut self,
        repo: &str,
        number: &str,
        since_ms: u64,
    ) -> Result<Vec<PullComment>, CodeHostError> {
        let _ = (repo, number, since_ms);
        Err(not_offered())
    }

    /// See [`CodeHost::channel`].
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        None
    }
}

impl<T: BlockingCodeHost + ?Sized> BlockingCodeHost for Box<T> {
    fn post_comment(
        &mut self,
        repo: &str,
        number: &str,
        text: &str,
    ) -> Result<String, CodeHostError> {
        (**self).post_comment(repo, number, text)
    }
    fn find_comments(
        &mut self,
        repo: &str,
        number: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, CodeHostError> {
        (**self).find_comments(repo, number, marker, id)
    }
    fn edit_comment(
        &mut self,
        repo: &str,
        number: &str,
        id: &str,
        text: &str,
    ) -> Result<(), CodeHostError> {
        (**self).edit_comment(repo, number, id, text)
    }
    fn recent_pulls(&mut self, repo: &str, since_ms: u64) -> Result<Recent, CodeHostError> {
        (**self).recent_pulls(repo, since_ms)
    }
    fn delete_branch(
        &mut self,
        repo: &str,
        targets: &[tidy::Delete],
    ) -> Result<Vec<tidy::Checked>, CodeHostError> {
        (**self).delete_branch(repo, targets)
    }
    fn id(&self) -> &'static str {
        (**self).id()
    }
    fn changes(&self) -> feed::Offers {
        (**self).changes()
    }
    fn compare_push(
        &mut self,
        repo: &str,
        before: &str,
        after: &str,
    ) -> Result<RangeRead, CodeHostError> {
        (**self).compare_push(repo, before, after)
    }
    fn pull(&mut self, repo: &str, number: &str, ci: bool) -> Result<Pull, CodeHostError> {
        (**self).pull(repo, number, ci)
    }
    fn pull_observed(
        &mut self,
        repo: &str,
        number: &str,
        ci: bool,
    ) -> Result<Observed<Pull>, CodeHostError> {
        (**self).pull_observed(repo, number, ci)
    }
    fn merge(
        &mut self,
        repo: &str,
        number: &str,
        how: &str,
        head: Option<&str>,
    ) -> Result<(), CodeHostError> {
        (**self).merge(repo, number, how, head)
    }
    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError> {
        (**self).main_pipeline(repo, number)
    }
    fn pull_of_commit(
        &mut self,
        repo: &str,
        commit: &str,
    ) -> Result<Option<PullOfCommit>, CodeHostError> {
        (**self).pull_of_commit(repo, commit)
    }
    fn address(&self, repo: &str) -> Option<String> {
        (**self).address(repo)
    }
    fn pull_address(&self, repo: &str) -> Option<String> {
        (**self).pull_address(repo)
    }
    fn clone_address(&self, repo: &str) -> Option<String> {
        (**self).clone_address(repo)
    }
    fn pull_ref(&self, number: &str) -> String {
        (**self).pull_ref(number)
    }
    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        (**self).ci(repo, number)
    }
    fn main_ci(&mut self, repo: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        (**self).main_ci(repo)
    }
    fn rerun(&mut self, repo: &str, number: &str) -> Result<(), CodeHostError> {
        (**self).rerun(repo, number)
    }
    fn logs(&mut self, repo: &str, runs: Vec<CheckRun>) -> Result<Vec<CheckRun>, CodeHostError> {
        (**self).logs(repo, runs)
    }
    fn linked_branches(&mut self, repo: &str, issue: &str) -> Result<IssueBranches, CodeHostError> {
        (**self).linked_branches(repo, issue)
    }
    fn merged_closers(
        &mut self,
        repo: &str,
        since_ms: Option<u64>,
    ) -> Result<Vec<Closer>, CodeHostError> {
        (**self).merged_closers(repo, since_ms)
    }
    fn merged_pull(&mut self, repo: &str, number: &str) -> Result<MergedPull, CodeHostError> {
        (**self).merged_pull(repo, number)
    }
    fn comments(
        &mut self,
        repo: &str,
        number: &str,
        since_ms: u64,
    ) -> Result<Vec<PullComment>, CodeHostError> {
        (**self).comments(repo, number, since_ms)
    }
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        (**self).channel()
    }
}

impl<T: BlockingCodeHost + ?Sized> BlockingCodeHost for &mut T {
    fn post_comment(
        &mut self,
        repo: &str,
        number: &str,
        text: &str,
    ) -> Result<String, CodeHostError> {
        (**self).post_comment(repo, number, text)
    }
    fn find_comments(
        &mut self,
        repo: &str,
        number: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, CodeHostError> {
        (**self).find_comments(repo, number, marker, id)
    }
    fn edit_comment(
        &mut self,
        repo: &str,
        number: &str,
        id: &str,
        text: &str,
    ) -> Result<(), CodeHostError> {
        (**self).edit_comment(repo, number, id, text)
    }
    fn recent_pulls(&mut self, repo: &str, since_ms: u64) -> Result<Recent, CodeHostError> {
        (**self).recent_pulls(repo, since_ms)
    }
    fn delete_branch(
        &mut self,
        repo: &str,
        targets: &[tidy::Delete],
    ) -> Result<Vec<tidy::Checked>, CodeHostError> {
        (**self).delete_branch(repo, targets)
    }
    fn id(&self) -> &'static str {
        (**self).id()
    }
    fn changes(&self) -> feed::Offers {
        (**self).changes()
    }
    fn compare_push(
        &mut self,
        repo: &str,
        before: &str,
        after: &str,
    ) -> Result<RangeRead, CodeHostError> {
        (**self).compare_push(repo, before, after)
    }
    fn pull(&mut self, repo: &str, number: &str, ci: bool) -> Result<Pull, CodeHostError> {
        (**self).pull(repo, number, ci)
    }
    fn pull_observed(
        &mut self,
        repo: &str,
        number: &str,
        ci: bool,
    ) -> Result<Observed<Pull>, CodeHostError> {
        (**self).pull_observed(repo, number, ci)
    }
    fn merge(
        &mut self,
        repo: &str,
        number: &str,
        how: &str,
        head: Option<&str>,
    ) -> Result<(), CodeHostError> {
        (**self).merge(repo, number, how, head)
    }
    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError> {
        (**self).main_pipeline(repo, number)
    }
    fn pull_of_commit(
        &mut self,
        repo: &str,
        commit: &str,
    ) -> Result<Option<PullOfCommit>, CodeHostError> {
        (**self).pull_of_commit(repo, commit)
    }
    fn address(&self, repo: &str) -> Option<String> {
        (**self).address(repo)
    }
    fn pull_address(&self, repo: &str) -> Option<String> {
        (**self).pull_address(repo)
    }
    fn clone_address(&self, repo: &str) -> Option<String> {
        (**self).clone_address(repo)
    }
    fn pull_ref(&self, number: &str) -> String {
        (**self).pull_ref(number)
    }
    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        (**self).ci(repo, number)
    }
    fn main_ci(&mut self, repo: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        (**self).main_ci(repo)
    }
    fn rerun(&mut self, repo: &str, number: &str) -> Result<(), CodeHostError> {
        (**self).rerun(repo, number)
    }
    fn logs(&mut self, repo: &str, runs: Vec<CheckRun>) -> Result<Vec<CheckRun>, CodeHostError> {
        (**self).logs(repo, runs)
    }
    fn linked_branches(&mut self, repo: &str, issue: &str) -> Result<IssueBranches, CodeHostError> {
        (**self).linked_branches(repo, issue)
    }
    fn merged_closers(
        &mut self,
        repo: &str,
        since_ms: Option<u64>,
    ) -> Result<Vec<Closer>, CodeHostError> {
        (**self).merged_closers(repo, since_ms)
    }
    fn merged_pull(&mut self, repo: &str, number: &str) -> Result<MergedPull, CodeHostError> {
        (**self).merged_pull(repo, number)
    }
    fn comments(
        &mut self,
        repo: &str,
        number: &str,
        since_ms: u64,
    ) -> Result<Vec<PullComment>, CodeHostError> {
        (**self).comments(repo, number, since_ms)
    }
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        (**self).channel()
    }
}

/// A [`BlockingCodeHost`] as a [`CodeHost`]: one call at a time, each made
/// when its future is first polled, which the part does on a thread of the
/// daemon's pool ([`CodeHost::blocks`]).
pub struct Blocked<T> {
    offers: feed::Offers,
    host: Mutex<T>,
    id: &'static str,
    channel: Option<Arc<dyn Channel>>,
}

impl<T: BlockingCodeHost> Blocked<T> {
    /// `host`, made one call at a time.
    pub fn new(host: T) -> Self {
        Self {
            id: host.id(),
            channel: host.channel(),
            offers: host.changes(),
            host: Mutex::new(host),
        }
    }

    fn now<R>(
        &self,
        f: impl FnOnce(&mut T) -> Result<R, CodeHostError>,
    ) -> Result<R, CodeHostError> {
        f(&mut self.host.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl<T: BlockingCodeHost> CodeHost for Blocked<T> {
    fn post_comment<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        text: &'a str,
    ) -> Call<'a, String> {
        Box::pin(async move { self.now(|t| t.post_comment(repo, number, text)) })
    }

    fn find_comments<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<Comment>> {
        Box::pin(async move { self.now(|t| t.find_comments(repo, number, marker, id)) })
    }

    fn edit_comment<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        id: &'a str,
        text: &'a str,
    ) -> Call<'a, ()> {
        Box::pin(async move { self.now(|t| t.edit_comment(repo, number, id, text)) })
    }

    fn recent_pulls<'a>(&'a self, repo: &'a str, since_ms: u64) -> Call<'a, Recent> {
        Box::pin(async move { self.now(|t| t.recent_pulls(repo, since_ms)) })
    }

    fn delete_branch<'a>(
        &'a self,
        repo: &'a str,
        targets: &'a [tidy::Delete],
    ) -> Call<'a, Vec<tidy::Checked>> {
        Box::pin(async move { self.now(|h| h.delete_branch(repo, targets)) })
    }
    fn changes(&self) -> feed::Offers {
        self.offers
    }
    fn compare_push<'a>(
        &'a self,
        repo: &'a str,
        before: &'a str,
        after: &'a str,
    ) -> Call<'a, RangeRead> {
        Box::pin(async move { self.now(|h| h.compare_push(repo, before, after)) })
    }
    fn id(&self) -> &'static str {
        self.id
    }

    fn pull<'a>(&'a self, repo: &'a str, number: &'a str, ci: bool) -> Call<'a, Pull> {
        Box::pin(async move { self.now(|h| h.pull(repo, number, ci)) })
    }
    fn pull_observed<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        ci: bool,
    ) -> Call<'a, Observed<Pull>> {
        Box::pin(async move { self.now(|h| h.pull_observed(repo, number, ci)) })
    }

    fn merge<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        how: &'a str,
        head: Option<&'a str>,
    ) -> Call<'a, ()> {
        Box::pin(async move { self.now(|h| h.merge(repo, number, how, head)) })
    }

    fn main_pipeline<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, Checks> {
        Box::pin(async move { self.now(|h| h.main_pipeline(repo, number)) })
    }

    fn pull_of_commit<'a>(
        &'a self,
        repo: &'a str,
        commit: &'a str,
    ) -> Call<'a, Option<PullOfCommit>> {
        Box::pin(async move { self.now(|h| h.pull_of_commit(repo, commit)) })
    }

    /// None while a call holds the host; the part asks again later.
    fn address(&self, repo: &str) -> Option<String> {
        self.host.try_lock().ok()?.address(repo)
    }

    /// None while a call holds the host, as [`CodeHost::address`].
    fn pull_address(&self, repo: &str) -> Option<String> {
        self.host.try_lock().ok()?.pull_address(repo)
    }

    fn clone_address(&self, repo: &str) -> Option<String> {
        self.host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone_address(repo)
    }

    /// None while a call holds the host, as [`CodeHost::address`].
    fn clone_address_now(&self, repo: &str) -> Option<String> {
        self.host.try_lock().ok()?.clone_address(repo)
    }

    fn pull_ref(&self, number: &str) -> String {
        self.host
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pull_ref(number)
    }

    fn ci<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, Vec<CheckRun>> {
        Box::pin(async move { self.now(|h| h.ci(repo, number)) })
    }

    fn main_ci<'a>(&'a self, repo: &'a str) -> Call<'a, Vec<CheckRun>> {
        Box::pin(async move { self.now(|h| h.main_ci(repo)) })
    }

    fn rerun<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, ()> {
        Box::pin(async move { self.now(|h| h.rerun(repo, number)) })
    }

    fn logs<'a>(&'a self, repo: &'a str, runs: Vec<CheckRun>) -> Call<'a, Vec<CheckRun>> {
        Box::pin(async move { self.now(|h| h.logs(repo, runs)) })
    }

    fn linked_branches<'a>(&'a self, repo: &'a str, issue: &'a str) -> Call<'a, IssueBranches> {
        Box::pin(async move { self.now(|h| h.linked_branches(repo, issue)) })
    }

    fn merged_closers<'a>(&'a self, repo: &'a str, since_ms: Option<u64>) -> Call<'a, Vec<Closer>> {
        Box::pin(async move { self.now(|h| h.merged_closers(repo, since_ms)) })
    }

    fn merged_pull<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, MergedPull> {
        Box::pin(async move { self.now(|h| h.merged_pull(repo, number)) })
    }

    fn comments<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        since_ms: u64,
    ) -> Call<'a, Vec<PullComment>> {
        Box::pin(async move { self.now(|h| h.comments(repo, number, since_ms)) })
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.channel.clone()
    }

    fn blocks(&self) -> bool {
        true
    }
}

pub type LinkedAnswers =
    Arc<Mutex<BTreeMap<(String, String), Result<IssueBranches, CodeHostError>>>>;

/// A code host in memory, for tests.
pub struct FakeCodeHost {
    pub tidy: tidy::Fake,
    pub linked: LinkedAnswers,
    pub linked_asked: Arc<Mutex<Vec<(String, String)>>>,
    pub compared: Comparisons,
    pub range: Option<Result<RangeRead, CodeHostError>>,
    /// Its id.
    pub id: &'static str,
    /// Pull requests, as (repo, pull).
    pub pulls: Vec<(String, Pull)>,
    /// How each merge was asked for (`squash`, `merge` or `rebase`), in order.
    pub merges: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// What each repository's default-branch CI says after a merge; a repository
    /// not named here passes.
    pub mains: std::sync::Arc<std::sync::Mutex<BTreeMap<String, Checks>>>,
    /// The repository of each merge, in order.
    pub merged_repos: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// The pull request number of each merge, in order.
    pub merged_numbers: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// The head each merge was asked to hold to, in order: `None` when it
    /// named none.
    pub merged_at: std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>,
    /// Where git clones each repository from, by repository; one not named
    /// here has no clone address.
    pub clones: BTreeMap<String, String>,
    /// The checks of each pull request, as (repo, number, checks); one not
    /// named here has none.
    pub runs: Vec<(String, String, Vec<CheckRun>)>,
    /// The stable ids alongside each pull's runs, in the same order.
    pub run_ids: BTreeMap<(String, String), Vec<String>>,
    /// Each read of a pull request, as (repo, number, whether its CI was asked
    /// for), in order.
    pub reads: Reads,
    /// Each `ci` asked of it, as (repo, number), in order.
    pub ci_asked: Arc<Mutex<Vec<(String, String)>>>,
    /// When set, each `ci` waits until the gate is opened ([`Gate::open`]).
    pub ci_gate: Option<Gate>,
    /// The channel it hears changes on, when a test gives it one.
    pub channel: Option<Arc<FakeChannel>>,
    /// What a pull request reads as from now on, by (repo, number), in place
    /// of its entry in `pulls`.
    pub answers: Answers,
    /// Whether a read with CI gives each check of the pull request (its entry
    /// in `runs`, without logs), as GitHub's does.
    pub gives_runs: bool,
    /// Each `logs` asked of it, as (repo, how many checks), in order.
    pub logs_asked: Arc<Mutex<Vec<(String, usize)>>>,
    /// What [`BlockingCodeHost::pull_of_commit`] answers for each commit, by
    /// its id: the pull request, none, or an error. A commit not named here
    /// is one no pull request made.
    pub commit_pulls: CommitPulls,
    /// Each `pull_of_commit` asked of it, as (repo, commit), in order.
    pub commits_asked: Arc<Mutex<Vec<(String, String)>>>,
    /// What `merged_closers` answers for each repository; one not named here
    /// answers [`NOT_OFFERED`]. Shared with the test that holds the fake.
    pub closers: Closers,
    /// Each `merged_closers` asked of it, as (repo, since), in order.
    pub closers_asked: ClosersAsked,
    /// What `merged_pull` answers for each (repo, number); one not named here
    /// is not found in a repository named in `closers`, and answers
    /// [`NOT_OFFERED`] in any other. Shared, as `closers` is.
    pub merged_pulls: MergedPulls,
    pub commit_reads: Arc<std::sync::Mutex<Vec<String>>>,
    /// What `main_ci` answers for each repository; one not named here answers
    /// [`NOT_OFFERED`]. Shared with the test that holds the fake.
    pub main_runs: MainRuns,
    /// Each `main_ci` asked of it, as its repository, in order.
    pub main_asked: Arc<Mutex<Vec<String>>>,
    /// Each `rerun` asked of it, as (repo, number), in order; a repository
    /// with no entry in `main_runs` answers [`NOT_OFFERED`].
    pub reran: Arc<Mutex<Vec<(String, String)>>>,
    /// What `comments` answers for each (repo, number); one not named here
    /// answers [`NOT_OFFERED`]. Shared, as `closers` is.
    pub comments: Comments,
    /// Each `comments` asked of it, as (repo, number, since), in order.
    pub comments_asked: Arc<Mutex<Vec<(String, String, u64)>>>,
    /// The comments it keeps by id. Shared, as `closers` is.
    pub threads: Arc<Mutex<FakeThreads>>,
}

pub type Comparisons = Arc<Mutex<Vec<(String, String, String)>>>;

/// What a [`FakeCodeHost`]'s `main_ci` answers, by repository.
pub type MainRuns = Arc<Mutex<BTreeMap<String, Vec<CheckRun>>>>;

/// What a [`FakeCodeHost`]'s `comments` answers, by (repo, number).
pub type Comments = Arc<Mutex<BTreeMap<(String, String), Result<Vec<PullComment>, CodeHostError>>>>;

/// What a [`FakeCodeHost`] answers when asked which pull request made a
/// commit, by the commit's id.
pub type CommitPulls = Arc<Mutex<BTreeMap<String, Result<Option<PullOfCommit>, CodeHostError>>>>;

/// The `merged_closers` a [`FakeCodeHost`] was asked for, as (repo, since).
pub type ClosersAsked = Arc<Mutex<Vec<(String, Option<u64>)>>>;

/// What a [`FakeCodeHost`]'s `merged_closers` answers, by repository.
pub type Closers = Arc<Mutex<BTreeMap<String, Result<Vec<Closer>, CodeHostError>>>>;

/// What a [`FakeCodeHost`]'s `merged_pull` answers, by (repo, number).
pub type MergedPulls = Arc<Mutex<BTreeMap<(String, String), Result<MergedPull, CodeHostError>>>>;

/// What a [`FakeCodeHost`]'s pull requests read as from now on, by (repo,
/// number).
pub type Answers = Arc<Mutex<BTreeMap<(String, String), Pull>>>;

/// The reads of pull requests a [`FakeCodeHost`] was asked for, as (repo,
/// number, whether its CI was asked for).
pub type Reads = Arc<Mutex<Vec<(String, String, bool)>>>;

/// A gate a fake's call waits at until a test opens it.
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<bool>, std::sync::Condvar)>);

impl Gate {
    /// Lets every call waiting at the gate, and every later one, through.
    pub fn open(&self) {
        let (open, opened) = &*self.0;
        *open.lock().unwrap_or_else(PoisonError::into_inner) = true;
        opened.notify_all();
    }

    fn pass(&self) {
        let (open, opened) = &*self.0;
        let mut is = open.lock().unwrap_or_else(PoisonError::into_inner);
        while !*is {
            is = opened.wait(is).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Default for FakeCodeHost {
    fn default() -> Self {
        Self::named("fake")
    }
}

impl FakeCodeHost {
    fn conversation(&self) -> std::sync::MutexGuard<'_, FakeThreads> {
        self.threads.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A fake code host with the given id.
    pub fn named(id: &'static str) -> Self {
        Self {
            id,
            pulls: Vec::new(),
            merges: Default::default(),
            mains: Default::default(),
            merged_repos: Default::default(),
            merged_numbers: Default::default(),
            merged_at: Default::default(),
            clones: BTreeMap::new(),
            runs: Vec::new(),
            run_ids: BTreeMap::new(),
            reads: Arc::default(),
            compared: Arc::default(),
            tidy: Default::default(),
            range: None,
            ci_asked: Arc::default(),
            ci_gate: None,
            channel: None,
            answers: Arc::default(),
            gives_runs: false,
            logs_asked: Arc::default(),
            commit_pulls: Arc::default(),
            commits_asked: Arc::default(),
            closers: Arc::default(),
            linked: Arc::default(),
            linked_asked: Arc::default(),
            closers_asked: Arc::default(),
            merged_pulls: Arc::default(),
            commit_reads: Arc::default(),
            main_runs: Arc::default(),
            main_asked: Arc::default(),
            reran: Arc::default(),
            comments: Arc::default(),
            comments_asked: Arc::default(),
            threads: Arc::default(),
        }
    }
}

impl BlockingCodeHost for FakeCodeHost {
    fn post_comment(
        &mut self,
        repo: &str,
        number: &str,
        text: &str,
    ) -> Result<String, CodeHostError> {
        if !self
            .pulls
            .iter()
            .any(|(r, p)| r == repo && p.number == number)
        {
            return Err(CodeHostError::NotFound(format!("{repo} {number}")));
        }
        Ok(self.conversation().create(repo, number, text)?)
    }
    fn find_comments(
        &mut self,
        repo: &str,
        number: &str,
        marker: &str,
        id: Option<&str>,
    ) -> Result<Vec<Comment>, CodeHostError> {
        Ok(self.conversation().find(repo, number, marker, id))
    }
    fn edit_comment(
        &mut self,
        repo: &str,
        number: &str,
        id: &str,
        text: &str,
    ) -> Result<(), CodeHostError> {
        Ok(self.conversation().edit(repo, number, id, text)?)
    }
    fn recent_pulls(&mut self, repo: &str, since_ms: u64) -> Result<Recent, CodeHostError> {
        let _ = (repo, since_ms);
        self.conversation().calls.push("recent");
        Ok(self.conversation().recent.clone())
    }
    fn delete_branch(
        &mut self,
        repo: &str,
        targets: &[tidy::Delete],
    ) -> Result<Vec<tidy::Checked>, CodeHostError> {
        Ok(self.tidy.delete(repo, targets, &self.pulls))
    }
    fn changes(&self) -> feed::Offers {
        feed::Offers {
            reads: feed::CODE,
            channel: feed::CODE,
        }
    }

    fn compare_push(
        &mut self,
        repo: &str,
        before: &str,
        after: &str,
    ) -> Result<RangeRead, CodeHostError> {
        self.compared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.into(), before.into(), after.into()));
        self.range.clone().unwrap_or_else(|| {
            Ok(RangeRead {
                commits: vec![after.into()],
                complete: true,
            })
        })
    }
    fn id(&self) -> &'static str {
        self.id
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.channel.clone().map(|c| c as Arc<dyn Channel>)
    }

    fn pull_observed(
        &mut self,
        repo: &str,
        number: &str,
        ci: bool,
    ) -> Result<Observed<Pull>, CodeHostError> {
        let value = self.pull(repo, number, ci)?;
        if !ci {
            return Ok(value.into());
        }
        let Some(ids) = self.run_ids.get(&(repo.into(), number.into())) else {
            return Ok(value.into());
        };
        let checks = self
            .runs
            .iter()
            .find(|(r, n, _)| r == repo && n == number)
            .into_iter()
            .flat_map(|(_, _, runs)| runs)
            .zip(ids)
            .filter_map(|(run, id)| {
                let passed = match run.state {
                    RunState::Passed => Some(true),
                    RunState::Failed => Some(false),
                    RunState::Running | RunState::Waiting => None,
                    RunState::Skipped | RunState::Cancelled => return None,
                };
                Some(ObservedRun {
                    check: feed::Check {
                        branch: value.branch.clone(),
                        head: value.head.clone(),
                        name: run.name.clone(),
                        run: id.clone(),
                    },
                    passed,
                })
            })
            .collect();
        Ok(Observed { value, checks })
    }

    fn pull(&mut self, repo: &str, number: &str, ci: bool) -> Result<Pull, CodeHostError> {
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.to_string(), number.to_string(), ci));
        let answer = self
            .answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(repo.to_string(), number.to_string()))
            .cloned();
        let mut pull = answer
            .or_else(|| {
                self.pulls
                    .iter()
                    .find(|(r, p)| r == repo && p.number == number)
                    .map(|(_, p)| p.clone())
            })
            .ok_or_else(|| CodeHostError::NotFound(format!("{repo} pull request {number}")))?;
        if !ci {
            pull.checks = None;
        }
        pull.runs = (ci && self.gives_runs).then(|| {
            self.runs
                .iter()
                .find(|(r, n, _)| r == repo && n == number)
                .map(|(_, _, runs)| {
                    runs.iter()
                        .map(|r| CheckRun {
                            log: None,
                            ..r.clone()
                        })
                        .collect()
                })
                .unwrap_or_default()
        });
        Ok(pull)
    }

    fn merge(
        &mut self,
        repo: &str,
        number: &str,
        how: &str,
        head: Option<&str>,
    ) -> Result<(), CodeHostError> {
        let (_, pull) = self
            .pulls
            .iter_mut()
            .find(|(r, p)| r == repo && p.number == number)
            .ok_or_else(|| CodeHostError::NotFound(format!("{repo} pull request {number}")))?;
        if pull.state != PullState::Open {
            return Err(CodeHostError::Other(format!(
                "pull request {number} is not open"
            )));
        }
        if let Some(head) = head
            && !pull.head.is_empty()
            && pull.head != head
        {
            return Err(CodeHostError::Other(format!(
                "Head branch was modified: {} is not {head}",
                pull.head
            )));
        }
        pull.state = PullState::Merged;
        if let Ok(mut merges) = self.merges.lock() {
            merges.push(how.to_string());
        }
        if let Ok(mut repos) = self.merged_repos.lock() {
            repos.push(repo.to_string());
        }
        if let Ok(mut numbers) = self.merged_numbers.lock() {
            numbers.push(number.to_string());
        }
        if let Ok(mut at) = self.merged_at.lock() {
            at.push(head.map(str::to_string));
        }
        Ok(())
    }

    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError> {
        let pull = self.pull(repo, number, false)?;
        if pull.state != PullState::Merged {
            return Err(CodeHostError::Other(format!(
                "pull request {number} has not merged"
            )));
        }
        Ok(self
            .mains
            .lock()
            .ok()
            .and_then(|m| m.get(repo).cloned())
            .unwrap_or(Checks::Passed))
    }

    fn pull_of_commit(
        &mut self,
        repo: &str,
        commit: &str,
    ) -> Result<Option<PullOfCommit>, CodeHostError> {
        self.commits_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.to_string(), commit.to_string()));
        self.commit_pulls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(commit)
            .cloned()
            .unwrap_or(Ok(None))
    }

    fn address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}.example.com/{repo}", self.id))
    }

    fn pull_address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}.example.com/{repo}/pull/{{}}", self.id))
    }

    fn clone_address(&self, repo: &str) -> Option<String> {
        self.clones.get(repo).cloned()
    }

    fn pull_ref(&self, number: &str) -> String {
        format!("refs/pull/{number}/head")
    }

    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        self.ci_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.to_string(), number.to_string()));
        if let Some(gate) = &self.ci_gate {
            gate.pass();
        }
        self.pull(repo, number, false)?;
        Ok(self
            .runs
            .iter()
            .find(|(r, n, _)| r == repo && n == number)
            .map(|(_, _, runs)| runs.clone())
            .unwrap_or_default())
    }

    fn main_ci(&mut self, repo: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        self.main_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(repo.to_string());
        self.main_runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(repo)
            .cloned()
            .ok_or_else(not_offered)
    }

    fn rerun(&mut self, repo: &str, number: &str) -> Result<(), CodeHostError> {
        self.reran
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.to_string(), number.to_string()));
        if self
            .main_runs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(repo)
        {
            Ok(())
        } else {
            Err(not_offered())
        }
    }

    fn linked_branches(&mut self, repo: &str, issue: &str) -> Result<IssueBranches, CodeHostError> {
        let key = (repo.to_string(), issue.to_string());
        self.linked_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(key.clone());
        self.linked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
            .unwrap_or_else(|| Err(not_offered()))
    }

    fn merged_closers(
        &mut self,
        repo: &str,
        since_ms: Option<u64>,
    ) -> Result<Vec<Closer>, CodeHostError> {
        self.closers_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.to_string(), since_ms));
        self.closers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(repo)
            .cloned()
            .unwrap_or_else(|| Err(not_offered()))
    }

    fn comments(
        &mut self,
        repo: &str,
        number: &str,
        since_ms: u64,
    ) -> Result<Vec<PullComment>, CodeHostError> {
        self.comments_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.to_string(), number.to_string(), since_ms));
        self.comments
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(repo.to_string(), number.to_string()))
            .cloned()
            .unwrap_or_else(|| Err(not_offered()))
    }

    fn merged_pull(&mut self, repo: &str, number: &str) -> Result<MergedPull, CodeHostError> {
        self.commit_reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(number.into());
        let answer = self
            .merged_pulls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(repo.to_string(), number.to_string()))
            .cloned();
        let offered = self
            .closers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(repo);
        match answer {
            Some(answer) => answer,
            None if offered => Err(CodeHostError::NotFound(format!(
                "{repo} pull request {number}"
            ))),
            None => Err(not_offered()),
        }
    }

    fn logs(&mut self, repo: &str, runs: Vec<CheckRun>) -> Result<Vec<CheckRun>, CodeHostError> {
        self.logs_asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((repo.to_string(), runs.len()));
        let logged = |name: &str| {
            self.runs
                .iter()
                .filter(|(r, ..)| r == repo)
                .flat_map(|(_, _, runs)| runs)
                .find(|r| r.name == name)
                .and_then(|r| r.log.clone())
        };
        Ok(runs
            .into_iter()
            .map(|r| CheckRun {
                log: if r.state == RunState::Failed {
                    logged(&r.name)
                } else {
                    None
                },
                ..r
            })
            .collect())
    }
}

/// An issue's pull requests on record, by repository, in the order they merge;
/// one in a repository the plan no longer names comes after those.
fn pulls_in_order(world: &World, issue: &Issue) -> Vec<(ProjectId, String)> {
    let mut pulls: Vec<(ProjectId, String)> = world
        .repos_of(issue)
        .into_iter()
        .filter_map(|r| issue.pulls.get(&r).map(|n| (r, n.clone())))
        .collect();
    for (r, n) in &issue.pulls {
        if !pulls.iter().any(|(p, _)| p == r) {
            pulls.push((r.clone(), n.clone()));
        }
    }
    pulls
}

/// How long after a failed merge it is tried again.
pub const MERGE_RETRY_AFTER: Duration = Duration::from_secs(60);

fn read_retry_delay(base: u64, failures: u32) -> u64 {
    if failures == 0 {
        return base;
    }
    base.max(1)
        .saturating_mul(1u64 << failures.saturating_sub(1).min(31))
        .min(base.max(30 * 60_000))
}

fn merge_retry_delay(failures: u32) -> u64 {
    millis(MERGE_RETRY_AFTER)
        .saturating_mul(1u64 << failures.saturating_sub(1).min(31))
        .min(30 * 60_000)
}

/// The code-host part. Every `ci_every` seconds (30 by default) it reads the CI of each pull
/// request in review, with no run counting as a problem and closed unmerged as closed. It merges
/// in plan order, reads each project's file, and refuses `.temet-work/` changes at ready and merge.
#[derive(Default)]
pub struct CodeHosts {
    reports: temet_work_core::schedule_report::Deliveries,
    seen: observations::Pulls,
    reading_branches: BTreeSet<(IssueId, ProjectId)>,
    branches_failed: BTreeMap<(IssueId, ProjectId), (String, u64)>,
    omitted_paths: BTreeSet<ProjectId>,
    inbox: changes::Inbox,
    adapters: Vec<Adapter>,
    /// The issues whose pull requests are being read, so a second read does
    /// not start.
    reading: BTreeSet<IssueId>,
    /// The issues whose merge is running, so the loop asking again starts no
    /// second one.
    merging: BTreeSet<IssueId>,
    /// Overrides the `ci_every` setting, for tests.
    every_ms: Option<u64>,
    read_at: BTreeMap<IssueId, u64>,
    errors: BTreeMap<IssueId, String>,
    read_retries: BTreeMap<IssueId, (u32, u64)>,
    /// The pull requests under review that showed no run when last read, though
    /// their repository runs CI, by issue, repository and pull request: true once
    /// the read before had found none either.
    no_run: BTreeMap<(IssueId, ProjectId, String), bool>,
    /// Why each issue's last merge failed, and when, on the daemon's clock.
    merge_failed: BTreeMap<IssueId, (String, u64, u32)>,
    /// What the main pipeline after a merge said when last read, by issue,
    /// repository and pull request.
    main_read: BTreeMap<(IssueId, ProjectId, String), Main>,
    /// The checks the last read of each pull request in review with its CI
    /// found, by repository and pull request, so `ci` is answered without
    /// asking the code host again ([`HeldRuns`]).
    held: BTreeMap<(ProjectId, String), HeldRuns>,
    /// The shared copies of the repositories that `change`, `show` and `search`
    /// read; none when no folder for them was given.
    copies: Option<Arc<Copies>>,
    /// The `ci` calls in flight, by code host, repository and pull request, so
    /// asks for the same one at once share a call.
    ci_asks: Arc<CiAsks>,
    pull_asks: Arc<share::Shared<(&'static str, String, String), Pull>>,
    /// The repositories whose default branch's checks are being read for issues
    /// they hold.
    main_reading: BTreeSet<ProjectId>,
    /// When the default branch's checks of each repository with a held issue
    /// were last read, and how many reads in a row failed.
    main_checked: BTreeMap<ProjectId, (u64, u32)>,
    /// The repositories a delivery says the default branch's checks changed in.
    main_woken: BTreeSet<ProjectId>,
    /// Why the last read or re-run for each repository's held issues failed.
    main_errors: BTreeMap<ProjectId, String>,
    /// The repositories whose channel is followed, each with what it is
    /// followed on: the code host, its name for the repository and the address.
    followed: BTreeMap<ProjectId, Followed>,
    /// The repositories whose channel is connected now, as their service says.
    connected: BTreeSet<ProjectId>,
    /// The connects of each followed channel the part has taken in.
    connects: BTreeMap<ProjectId, u64>,
    /// The repositories whose channel connected again and whose pull requests
    /// in review are owed one read, with the time that read may start, at most
    /// one each `ci_every`.
    owed: BTreeMap<ProjectId, u64>,
    /// When each repository's last read for a connect started.
    caught_up: BTreeMap<ProjectId, u64>,
    /// The issues a delivery or a connect says to read, until the read starts.
    pending: BTreeSet<IssueId>,
    /// What each issue in review was when a read of it last started: its
    /// round and its pull requests, and whether its CI had been reported. While
    /// its channel is connected, a change here is read at once.
    reviewed: BTreeMap<IssueId, Reviewed>,
    /// The issues a delivery said the base branch of moved under, until the
    /// read it woke starts.
    base_moved: BTreeSet<IssueId>,
    /// When each issue is read again after its base branch moved: by then the
    /// code host has worked out whether its pull requests conflict, which the
    /// read at once may not have seen, and no delivery says so.
    recheck: BTreeMap<IssueId, u64>,
    /// Why the last delivery on a repository's channel was refused, until one
    /// is taken in.
    refused: BTreeMap<ProjectId, String>,
    /// The wake each service's channel is given.
    wake: Wake,
    /// The read of each project's own file at its default branch's head, by
    /// project.
    files: BTreeMap<ProjectId, Watched>,
    /// The projects whose merged issues are being listed for their cases.
    listing: BTreeSet<ProjectId>,
    /// When each project's last listing of its merged issues failed, on the
    /// daemon's clock: it is not asked again before [`LIST_RETRY_AFTER`].
    list_failed: BTreeMap<ProjectId, u64>,
    /// The cases being read, by project and key.
    finding: BTreeSet<(ProjectId, String)>,
    /// The replaced authors whose pull requests are being read.
    handing: BTreeSet<temet_work_core::ids::AgentId>,
}

/// How long after a failed listing of a project's merged issues the next one
/// may start.
pub const LIST_RETRY_AFTER: Duration = Duration::from_secs(60);

/// What listing a project's merged issues for its cases found, and when the
/// listing started.
struct CasesRead {
    project: ProjectId,
    at_ms: u64,
    closers: Result<Vec<Closer>, CodeHostError>,
}

/// What reading a case's merged pull request from the code host found.
struct CasePulled {
    project: ProjectId,
    key: String,
    pull: String,
    /// Its repository, as the copy reads it, and the ref of its head.
    at: Result<read::Pull, String>,
    merged: Result<MergedPull, CodeHostError>,
}

/// What reading a case's change from the copy found.
struct CaseRead {
    project: ProjectId,
    key: String,
    found: Result<temet_work_core::cases::Found, temet_work_core::cases::Refusal>,
    diff: String,
}

/// The issues `closers` lists, each with its merged pull requests, once each
/// and in order, and when the last of them merged.
fn by_issue(closers: Vec<Closer>) -> Vec<temet_work_core::cases::Listed> {
    let mut by_issue: BTreeMap<String, (BTreeSet<String>, u64)> = BTreeMap::new();
    for c in closers {
        let (pulls, merged_ms) = by_issue.entry(c.issue).or_default();
        pulls.insert(c.pull);
        *merged_ms = (*merged_ms).max(c.merged_ms);
    }
    by_issue
        .into_iter()
        .map(|(key, (pulls, merged_ms))| temet_work_core::cases::Listed {
            key,
            pulls: pulls.into_iter().collect(),
            merged_ms,
        })
        .collect()
}

/// `refusal` of case `key` of `project`, reported.
fn case_refused(
    project: &ProjectId,
    key: &str,
    refusal: temet_work_core::cases::Refusal,
) -> Outcome {
    Outcome::Done {
        events: vec![Event::CaseRefused {
            project: project.clone(),
            key: key.to_string(),
            refusal,
        }],
        effects: Vec::new(),
    }
}

/// The read of one project's own file (`.temet-work/config.toml`) and its
/// brief files at the head of its default branch: at start, every `sync_every`
/// without a connected channel, and after a push or a reconnect.
#[derive(Default)]
struct Watched {
    /// When the last read started, on the daemon's clock; none before the
    /// first.
    at_ms: Option<u64>,
    /// Whether a read runs now.
    reading: bool,
    /// Whether a delivery since the last read started says a push moved the
    /// default branch, so it is read at once.
    pushed: bool,
    /// Whether the channel connected again since: it is then read once,
    /// `sync_every` after the last read at the earliest.
    owed: bool,
    /// Why the last read failed, until one works.
    error: Option<String>,
    retry: Option<(u32, u64)>,
    /// Whether the code host is being asked for the pull requests of a range
    /// of commits that landed ([`Landing`]). A read of the file still runs
    /// meanwhile, and lists nothing new.
    looking: bool,
    /// Why the last report of what landed could not be made, until one is:
    /// the commits could not be listed, or a pull request lookup failed.
    landing: Option<String>,
}

/// The most pull request lookups one read of a project's own file asks for:
/// a range with more landed commits is reported up to the last one in, and
/// the rest a `sync_every` later.
pub const LANDED_PER_READ: usize = 50;

/// What a read of a project's own file found.
struct FileRead {
    observation: Option<feed::Stamp>,
    project: ProjectId,
    /// Where it was asked to start listing what landed.
    since: read::Since,
    read: Result<read::ProjectFileAt, String>,
}

/// What asking the code host for the pull request of each commit of a range
/// that landed found: each landed commit's pull request, or none, by commit;
/// or why a lookup failed, which stopped the rest.
struct Landing {
    project: ProjectId,
    range: read::Range,
    found: Result<BTreeMap<String, Option<PullOfCommit>>, String>,
}

/// Where a read of `project`'s own file starts listing what landed on its
/// default branch: nowhere while this daemon does not write its stream or
/// `looking`, else at the head or after the last commit reported.
fn since_of(world: &World, project: &ProjectId, looking: bool) -> read::Since {
    if looking || !world.writes(&temet_work_core::Stream::Project(project.clone())) {
        return read::Since::Off;
    }
    match world
        .project_files
        .get(project)
        .and_then(|s| s.landed.clone())
    {
        None => read::Since::Start,
        Some(commit) => read::Since::After(commit),
    }
}

/// The report of `range`, with each landed commit's pull request from
/// `pulls` and the issues its description closes.
fn landed_event(
    world: &World,
    project: ProjectId,
    range: read::Range,
    pulls: &BTreeMap<String, Option<PullOfCommit>>,
) -> Event {
    let state = world.project_files.get(&project);
    let mut active = state.is_some_and(|s| s.history_from.is_some() && s.history_from == s.landed);
    let mut history = Vec::new();
    let commits = range
        .commits
        .into_iter()
        .map(|c| {
            let pull = pulls.get(&c.commit).cloned().flatten();
            let commit = temet_work_core::model::LandedCommit {
                closes: pull
                    .as_ref()
                    .map(|p| temet_work_core::links::closes_in(&p.text))
                    .unwrap_or_default(),
                pull: pull.map(|p| p.number),
                commit: c.commit,
                at_ms: c.at_ms,
                landed: c.landed,
                reverts: c.reverts,
            };
            if active {
                history.extend(world.landing_records(&project, &commit, c.files));
            } else if state.and_then(|s| s.history_from.as_ref()) == Some(&commit.commit) {
                active = true;
            }
            commit
        })
        .collect();
    Event::Landed {
        history,
        baseline: (active || !range.cut).then(|| range.upto.clone()),
        project,
        upto: range.upto,
        commits,
    }
}

/// Asks `host` for the pull request of each landed commit of `range`, in
/// order, away from the loop, stopping at the first that fails.
fn look_up(project: ProjectId, range: read::Range, route: Route) -> Work {
    let (host, _, name) = route;
    let blocks = host.blocks();
    let lost = (project.clone(), range.clone());
    work(
        blocks,
        async move {
            let mut pulls = BTreeMap::new();
            let mut failed = None;
            for c in range.commits.iter().filter(|c| c.landed) {
                match host.pull_of_commit(&name, &c.commit).await {
                    Ok(pull) => {
                        pulls.insert(c.commit.clone(), pull);
                    }
                    Err(e) => {
                        failed = Some(format!("commit {}: {e}", read::short(&c.commit)));
                        break;
                    }
                }
            }
            Landing {
                project,
                range,
                found: failed.map_or(Ok(pulls), Err),
            }
        },
        move |why| Landing {
            project: lost.0,
            range: lost.1,
            found: Err(why),
        },
    )
}

/// What a read of a manifest's work half found: the instruction files of the
/// commit, with their texts, or why they could not be read. It has no `Debug`:
/// it holds texts.
struct WorkRead {
    subject: temet_work_core::corpus::Subject,
    project: ProjectId,
    /// Where it was read, in words.
    from: String,
    found: Result<Vec<read::Instruction>, String>,
}

/// Takes in a work half's read: the event that says what it listed, and the
/// texts of the files whose key the world has no mark for, once each. A read
/// that failed lists nothing and says why.
fn work_read(world: &World, read: WorkRead) -> Outcome {
    use temet_work_core::corpus::{self, Half, Side};
    let WorkRead {
        subject,
        project,
        from,
        found,
    } = read;
    let (files, texts, why) = match found {
        Ok(found) => {
            let files: Vec<_> = found.iter().map(|i| i.file.clone()).collect();
            let texts: Vec<(String, String)> = corpus::unkept(world, &project, &files)
                .into_iter()
                .filter_map(|file| {
                    let text = found
                        .iter()
                        .find(|i| i.file.sha256 == file.sha256)?
                        .text
                        .clone()?;
                    Some((file.key(), text))
                })
                .collect();
            (files, texts, None)
        }
        Err(why) => (Vec::new(), Vec::new(), Some(why)),
    };
    let effects = if texts.is_empty() {
        Vec::new()
    } else {
        vec![Effect::KeepTexts {
            project,
            texts: corpus::Texts(texts),
        }]
    };
    Outcome::Done {
        events: vec![Event::CorpusRead {
            subject,
            side: Side::Work,
            half: Half { from, files, why },
        }],
        effects,
    }
}

/// A pull request ready names, or one about to merge, with the files its
/// change adds, edits or removes under `.temet-work/` and the commit at its
/// head they were read at.
struct Touched {
    paths: Option<Vec<String>>,
    main: String,
    project: ProjectId,
    name: String,
    number: String,
    head: String,
    /// Where its branch left the default branch.
    base: String,
    files: Vec<(String, read::Touch)>,
    /// The tests its change removes or skips and the assertions it removes;
    /// read at the ready check only, empty at the merge.
    tests: Vec<TestChange>,
    size: Option<temet_work_core::tests_changed::ChangeSize>,
}

struct WorkflowRead(
    Box<temet_work_core::workflow::RoleRead>,
    Result<BTreeMap<String, String>, String>,
);

/// What reading the change of each pull request an author named ready found,
/// with the event the ready leads to.
struct ReadyChecked {
    submission: (Stage, u64),
    event: Event,
    found: Result<Vec<Touched>, String>,
}

/// The folder of a project's configuration in its repository, which only a
/// person changes.
const CONFIG_FOLDER: &str = ".temet-work";

/// `items` as a list in words: `a`, `a and b`, `a, b and c`.
fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Why a ready whose pull requests change files under `.temet-work/` is
/// refused, naming each file and what the change does to it.
fn config_refusal(touching: &[&Touched]) -> String {
    let clauses: Vec<String> = touching
        .iter()
        .map(|t| {
            let files: Vec<String> = t
                .files
                .iter()
                .map(|(path, touch)| format!("{} {path}", touch.word()))
                .collect();
            format!(
                "pull request {} in {} ({}) {}",
                t.number,
                t.project,
                t.name,
                listed(&files)
            )
        })
        .collect();
    let files: usize = touching.iter().map(|t| t.files.len()).sum();
    let (them, pulls) = match (files, touching.len()) {
        (1, _) => ("that change", "the pull request"),
        (_, 1) => ("those changes", "the pull request"),
        _ => ("those changes", "the pull requests"),
    };
    format!(
        "{}; only a person changes the project's configuration under {CONFIG_FOLDER}/, so take \
         {them} out of {pulls} and run ready again",
        clauses.join("; ")
    )
}

/// Reads the files each of `wanted` changes under `.temet-work/`, each from
/// the copy at its pull request's head, against where its branch left the
/// default branch.
fn read_touched(
    copies: &Arc<Copies>,
    wanted: Vec<(Route, ProjectId, String)>,
) -> Result<Vec<Touched>, String> {
    wanted
        .into_iter()
        .map(|(route, project, number)| {
            let mut touched = touched_by(copies, &route, project, number)?;
            let repo = repo_of(&route, &touched.project)?;
            let diff = read::test_diff(Arc::clone(copies), &repo, &touched.base, &touched.head)?;
            touched.tests = tests_diff::test_changes(&touched.project, &diff);
            touched.size = Some(read::size(
                Arc::clone(copies),
                &repo,
                &touched.project,
                &touched.base,
                &touched.head,
            )?);
            Ok(touched)
        })
        .collect()
}

/// Reads the files pull request `number` of `project` changes under
/// `.temet-work/`, from the copy at its head, fetched first, against where its
/// branch left the default branch.
fn touched_by(
    copies: &Arc<Copies>,
    route: &Route,
    project: ProjectId,
    number: String,
) -> Result<Touched, String> {
    let repo = repo_of(route, &project)?;
    let name = repo.name.clone();
    let pull = read::Pull {
        repo,
        number: number.clone(),
        head: route.0.pull_ref(&number),
    };
    let read::TouchedAt {
        paths,
        head,
        main,
        base,
        files,
    } = read::touched(Arc::clone(copies), pull, CONFIG_FOLDER)?;
    Ok(Touched {
        paths,
        main,
        project,
        name,
        number,
        head,
        base,
        files,
        tests: Vec::new(),
        size: None,
    })
}

/// What a repository's channel is followed on: the code host, its name for
/// the repository, and the channel's address.
type Followed = (String, String, String);

/// An issue in review as a read started, its round and its pull requests, and
/// whether its CI had been reported at the last `due`.
type Reviewed = (u8, BTreeMap<ProjectId, String>, bool, bool);

/// The `ci` calls in flight, by code host, the code host's name for the
/// repository, and pull request.
type CiAsks = share::Shared<(&'static str, String, String), Observed<Vec<CheckRun>>>;

/// A code-host service, shared with the work that calls it. Its calls take
/// `&self`, so any number run at once.
type Service = Arc<dyn CodeHost>;

/// A code-host service in the part, with the addresses it gave.
struct Adapter {
    id: &'static str,
    host: Service,
    /// The address of each repository's code, as the service gave it.
    addresses: Mutex<BTreeMap<String, String>>,
    /// The template of each repository's pull requests' addresses, as the
    /// service gave it.
    pull_addresses: Mutex<BTreeMap<String, String>>,
    /// The address each repository is cloned from, as the service gave it.
    clone_addresses: Mutex<BTreeMap<String, String>>,
    /// Where the service hears that a repository changed, if it can.
    channel: Option<Arc<dyn Channel>>,
}

impl Adapter {
    fn new(host: Service) -> Self {
        Self {
            id: host.id(),
            channel: host.channel(),
            host,
            addresses: Mutex::default(),
            pull_addresses: Mutex::default(),
            clone_addresses: Mutex::default(),
        }
    }

    /// The address `repo` is cloned from, asked of the service until it gives
    /// one, and kept, as [`Adapter::address`].
    fn clone_address(&self, repo: &str) -> Option<String> {
        let mut kept = self
            .clone_addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = kept.get(repo) {
            return Some(a.clone());
        }
        let given = self.host.clone_address_now(repo)?;
        kept.insert(repo.to_string(), given.clone());
        Some(given)
    }

    /// The template of `repo`'s pull requests' addresses, asked of the service
    /// until it gives one, and kept, as [`Adapter::address`].
    fn pull_address(&self, repo: &str) -> Option<String> {
        let mut kept = self
            .pull_addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = kept.get(repo) {
            return Some(a.clone());
        }
        let given = self.host.pull_address(repo)?;
        kept.insert(repo.to_string(), given.clone());
        Some(given)
    }

    /// The address of `repo`'s code. It is asked of the service until it gives
    /// one, and kept: it changes only with the configuration.
    fn address(&self, repo: &str) -> Option<String> {
        let mut kept = self
            .addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = kept.get(repo) {
            return Some(a.clone());
        }
        let given = self.host.address(repo)?;
        kept.insert(repo.to_string(), given.clone());
        Some(given)
    }
}

/// Work that runs `f`, bringing back `lost` with the reason when it panics:
/// on the daemon's runtime, or, when `blocks`, on a thread of its pool, as a
/// call to a [`Blocked`] code host needs.
fn work<T: std::any::Any + Send>(
    blocks: bool,
    f: impl Future<Output = T> + Send + 'static,
    lost: impl FnOnce(String) -> T + Send + 'static,
) -> Work {
    if blocks {
        Work::blocking_or(move || temet_work_core::work::block_on(f), lost)
    } else {
        Work::future_or(f, lost)
    }
}

/// Where a read goes: the service, its id and its name for the repository.
type Route = (Service, &'static str, String);

/// The repository of `project` as a read needs it, asked of the service from
/// the read's own work.
fn repo_of(route: &Route, project: &ProjectId) -> Result<read::Repo, String> {
    let (host, id, name) = route;
    let url = host
        .clone_address(name)
        .ok_or_else(|| format!("code host \"{id}\" gives no address to clone {name} from"))?;
    Ok(read::Repo {
        project: project.clone(),
        name: name.clone(),
        host: (*id).to_string(),
        url,
    })
}

/// Where a read of code points before the service is asked: a pull request's
/// head is named by its ref, which the service gives.
enum Aim {
    Default,
    Commit(String),
    Pull(String),
}

impl Aim {
    fn point(self, host: &Service) -> Point {
        match self {
            Self::Default => Point::Default,
            Self::Commit(id) => Point::Commit(id),
            Self::Pull(number) => {
                let head = host.pull_ref(&number);
                Point::Pull { number, head }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ReviewInput {
    generation: u32,
    sequence: u64,
    round: u8,
    passive: bool,
    pulls: BTreeMap<ProjectId, String>,
    heads: BTreeMap<ProjectId, String>,
    merged: BTreeSet<ProjectId>,
}

/// Whether the issue's pull requests are read to show its state while a person
/// has to start its next stage, with nothing reported to the round.
fn passive(world: &World, i: &Issue) -> bool {
    i.waiting_for_review() || world.observes_waiting_merge(i)
}

impl ReviewInput {
    fn of(world: &World, i: &Issue) -> Self {
        Self {
            generation: i.flow.as_ref().map_or(0, |f| f.generation),
            sequence: i.preparation.sequence,
            round: i.round,
            passive: passive(world, i),
            pulls: i.pulls.clone(),
            heads: i.heads.clone(),
            merged: i.merged.iter().cloned().collect(),
        }
    }
}

fn readiness(
    pull: &Pull,
    previous: Option<&PullReadiness>,
    main: Option<&Result<Vec<CheckRun>, String>>,
) -> PullReadiness {
    let checks = match &pull.checks {
        None => previous
            .filter(|p| p.head == pull.head && p.number == pull.number)
            .map_or(PullChecks::Unknown, |p| p.checks),
        Some(Checks::Passed) => PullChecks::Passed,
        Some(Checks::None) => PullChecks::None,
        Some(Checks::Pending) => PullChecks::Pending,
        Some(Checks::Failed { failing }) => {
            if main.is_some_and(|runs| {
                runs.as_ref().is_ok_and(|runs| {
                    runs.iter()
                        .any(|r| r.state == RunState::Failed && failing.contains(&r.name))
                })
            }) {
                PullChecks::MainRed
            } else {
                PullChecks::Failed
            }
        }
    };
    PullReadiness {
        number: pull.number.clone(),
        head: pull.head.clone(),
        draft: pull.draft,
        conflicting: pull.conflicting,
        checks,
    }
}

/// What reading an issue's pull requests found: each one's repository, number
/// and what the code host said.
struct PullsRead {
    input: ReviewInput,
    observations: changes::Reads,
    execution: u32,
    merged: Vec<Event>,
    issue: IssueId,
    pulls: Vec<(ProjectId, String, Result<Pull, String>)>,
    /// The checks of the default branch's head of each repository whose pull
    /// request's CI failed.
    main: BTreeMap<ProjectId, Result<Vec<CheckRun>, String>>,
}

/// What reading the default branch's checks of a repository for its held issues
/// found, and what asking for the pull requests' checks to run again answered.
struct MainChecksRead {
    observations: changes::Reads,
    repo: ProjectId,
    main: Result<Vec<CheckRun>, String>,
    reruns: Vec<(IssueId, Result<(), CodeHostError>)>,
}

/// An issue held on a repository's default branch: its pull request there and
/// the checks that hold it.
#[derive(Clone)]
struct Held {
    issue: IssueId,
    number: String,
    checks: Vec<String>,
}

/// Whether `runs` has a check `name` and every one of that name passed.
fn passes(runs: &[CheckRun], name: &str) -> bool {
    let mut named = runs.iter().filter(|r| r.name == name).peekable();
    named.peek().is_some() && named.all(|r| r.state == RunState::Passed)
}

/// What reading the main pipeline before a merge found.
struct MainRead {
    attempt: Attempt,
    issue: IssueId,
    repo: ProjectId,
    number: String,
    checks: Result<Checks, String>,
}

/// The merge execution and accepted request a job was started under
/// ([`Issue::merge_attempt`]).
type Attempt = (u32, Option<u64>);

/// What a try to merge found.
struct MergeTried {
    execution: u32,
    issue: IssueId,
    repo: ProjectId,
    number: String,
    tried: Result<Tried, String>,
}

/// The merge of one pull request, about to be asked for: its issue,
/// repository and number, how to merge it, where it goes, and the head review
/// judged ([`Issue::heads`]), when the daemon has read one.
#[derive(Clone)]
struct Merge {
    seen: observations::Pulls,
    issue: IssueId,
    repo: ProjectId,
    number: String,
    how: String,
    route: Route,
    judged: Option<String>,
    checked_main: Option<String>,
    read_commit: bool,
    issued: Option<temet_work_core::model::MergeAttempt>,
    execution: u32,
    request: Option<u64>,
}

/// What reading the change of a pull request about to merge found, at the
/// commit its head was at then.
struct MergeChecked {
    merge: Merge,
    found: Result<Touched, String>,
}

impl Merge {
    /// Reads the pull request's change from the copy at its head, fetched
    /// first, away from the loop; the merge is asked for once it is read
    /// ([`Merge::preflight`]).
    fn check(self, copies: Arc<Copies>) -> Outcome {
        let lost = self.clone();
        Outcome::later(Work::blocking_or(
            move || {
                let found =
                    touched_by(&copies, &self.route, self.repo.clone(), self.number.clone());
                MergeChecked { merge: self, found }
            },
            move |why| MergeChecked {
                merge: lost,
                found: Err(why),
            },
        ))
    }

    fn preflight(self, checked: Option<Result<Touched, String>>) -> Outcome {
        let lost = self.clone();
        let reading = self.seen.start(self.route.1, &self.route.2, &self.number);
        Outcome::later(work(
            self.route.0.blocks(),
            async move {
                let result = inspect_merge(&self, checked, reading).await;
                Inspected(self, result)
            },
            move |why| Inspected(lost, Err(why)),
        ))
    }

    fn current(&self, world: &World) -> bool {
        world.issues.get(&self.issue).is_some_and(|i| {
            (i.stage == Stage::Merging || !world.issue_flows_enabled() && i.move_serial().is_none())
                && i.merge_attempt() == (self.execution, self.request)
                && i.selection.issued == self.issued
                && world.stopped_by(&i.id).is_none()
                && world.can_merge(i)
                && i.heads.get(&self.repo) == self.judged.as_ref()
                && i.pulls.get(&self.repo) == Some(&self.number)
                && !i.merged.contains(&self.repo)
                && world
                    .projects
                    .get(&self.repo)
                    .and_then(|p| p.merge_check.as_ref())
                    .filter(|c| c.issue == i.id)
                    .and_then(|c| c.main.as_ref())
                    == self.checked_main.as_ref()
        })
    }

    fn result(self, tried: Result<Tried, String>) -> MergeTried {
        MergeTried {
            execution: self.execution,
            issue: self.issue,
            repo: self.repo,
            number: self.number,
            tried,
        }
    }

    fn issue_write(self, serial: u64, open: OpenMerge) -> Outcome {
        let OpenMerge {
            head,
            files,
            expected,
            source,
        } = open;
        let attempt = temet_work_core::model::MergeAttempt {
            execution: self.execution,
            serial,
            repo: self.repo.clone(),
            number: self.number.clone(),
            head: head.clone(),
        };
        let events = vec![Event::MergeIssued {
            issue: self.issue.clone(),
            attempt: attempt.clone(),
        }];
        let lost = (self.clone(), attempt.clone());
        let writing = self.seen.start(self.route.1, &self.route.2, &self.number);
        let work = work(
            self.route.0.blocks(),
            async move {
                let (host, _, name) = &self.route;
                let tried = match host
                    .merge(name, &self.number, &self.how, expected.as_deref())
                    .await
                {
                    Ok(()) => {
                        writing.accept(PullState::Merged, "");
                        merge_commit(&self, Tried::Merged(None, head, files, source)).await
                    }
                    Err(e)
                        if ["not mergeable", "merge conflict", "conflicts"]
                            .iter()
                            .any(|w| e.to_string().to_lowercase().contains(w)) =>
                    {
                        Ok(Tried::Refused(format!(
                            "pull request {} is not mergeable: {e}",
                            self.number
                        )))
                    }
                    Err(e) => Err(e.to_string()),
                };
                WrittenMerge(attempt, self.result(tried))
            },
            move |why| WrittenMerge(lost.1, lost.0.result(Err(why))),
        );
        Outcome::Later { events, work }
    }
}

struct Inspected(Merge, Result<Inspection, String>);
struct WrittenMerge(temet_work_core::model::MergeAttempt, MergeTried);
enum Inspection {
    Outstanding,
    Finished(Tried),
    Open(OpenMerge),
}

struct OpenMerge {
    head: String,
    files: Option<Vec<String>>,
    expected: Option<String>,
    source: Option<Box<tidy::Source>>,
}

/// Why the next repository does not merge yet.
enum Wait {
    /// It passed: the next one merges.
    Passed,
    /// The main pipeline is running.
    Running,
    /// No run for the merge: `again` once a later read still found none.
    NoRun { again: bool },
    /// Something a person may have to look at.
    Stuck(String),
}

impl Wait {
    fn outcome(&self, issue: &IssueId, repo: &ProjectId) -> Outcome {
        match self {
            Self::Passed | Self::Running | Self::NoRun { again: false } => Outcome::done(),
            Self::NoRun { again: true } => Outcome::Failed(format!(
                "{issue} waits to merge after {repo}: still no CI run on the main branch of \
                 {repo} for its merge; set ci to false for {repo} if it runs none there"
            )),
            Self::Stuck(why) => {
                Outcome::Failed(format!("{issue} waits to merge after {repo}: {why}"))
            }
        }
    }
}

/// The main pipeline after a merge, as last read.
struct Main {
    failures: u32,
    /// When it was read, on the daemon's clock.
    at_ms: u64,
    /// What it said.
    wait: Wait,
    /// Whether a delivery since has said the default branch or its CI changed,
    /// so it is read again at the next ask to merge.
    woken: bool,
}

/// The checks a read of a pull request with its CI found, without logs, which
/// `ci` answers with until a delivery names the pull request, a read finds
/// another head, or the issue leaves review without a channel.
struct HeldRuns {
    /// The issue whose read found them.
    issue: IssueId,
    /// The head commit they are the checks of.
    head: String,
    runs: Vec<CheckRun>,
}

/// What a try to merge one pull request found.
enum Tried {
    /// It merged, now or before, at this commit when read.
    Merged(
        Option<String>,
        String,
        Option<Vec<String>>,
        Option<Box<tidy::Source>>,
    ),
    /// Its head is this commit, not the one review judged: nothing merged,
    /// and the loop hears of the new head ([`Event::PullHead`]).
    Moved(String),
    MainMoved(String),
    /// A person closed it without merging.
    Closed,
    /// The code host would not merge it, for this reason.
    Refused(String),
}

/// The code host would not let it merge: its author has to hear why.
fn refused(issue: &IssueId, reason: String) -> Outcome {
    Outcome::Done {
        events: vec![Event::MergeRefused {
            issue: issue.clone(),
            reason,
        }],
        effects: Vec::new(),
    }
}

/// `d` in milliseconds.
fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

async fn inspect_merge(
    merge: &Merge,
    checked: Option<Result<Touched, String>>,
    reading: observations::Reading,
) -> Result<Inspection, String> {
    let (host, _, name) = &merge.route;
    let number = &merge.number;
    let judged = merge.judged.as_deref();
    let mut read_at = None;
    let mut paths = None;
    let pull = host
        .pull(name, number, false)
        .await
        .map_err(|e| e.to_string())?;
    reading.read(&pull);
    if pull.state == PullState::Open && merge.issued.is_some() {
        return Ok(Inspection::Outstanding);
    }
    if pull.state == PullState::Open
        && !pull.head.is_empty()
        && judged.is_some_and(|j| j != pull.head)
    {
        return Ok(Inspection::Finished(Tried::Moved(pull.head)));
    }
    if pull.state == PullState::Open
        && let Some(Ok(touched)) = &checked
        && merge
            .checked_main
            .as_ref()
            .is_some_and(|m| m != &touched.main)
    {
        return Ok(Inspection::Finished(Tried::MainMoved(touched.main.clone())));
    }
    if pull.state == PullState::Open
        && !pull.conflicting
        && !pull.draft
        && let Some(checked) = checked
    {
        let touched = checked.map_err(|e| {
            format!("pull request {number}'s change could not be read to check it: {e}")
        })?;
        if !touched.files.is_empty() {
            return Ok(Inspection::Finished(Tried::Refused(config_refusal(&[
                &touched,
            ]))));
        }
        paths = touched.paths;
        read_at = Some(touched.head.clone());
        if !pull.head.is_empty() && pull.head != touched.head {
            return Err(format!(
                "pull request {number}'s head moved from {} to {} while its change was read, so \
                 nothing merged; its change is read again first",
                read::short(&touched.head),
                read::short(&pull.head)
            ));
        }
    }
    let observed = temet_work_core::tidy::full_oid(&pull.head).then_some(pull.head.as_str());
    let expected = read_at.as_deref().or(judged).or(observed);
    let tried = match pull.state {
        PullState::Merged => Tried::Merged(None, pull.head, None, None),
        PullState::Closed => Tried::Closed,
        PullState::Open if pull.conflicting => Tried::Refused(format!(
            "pull request {number} conflicts with the branch it merges into"
        )),
        PullState::Open if pull.draft => Tried::Refused(format!(
            "pull request {number} is a draft: mark it ready for review with \
             `gh pr ready {number} -R {name}`"
        )),
        PullState::Open => {
            let source = (observed.is_some()
                && observed == expected
                && !pull.from_fork
                && !pull.branch.is_empty()
                && pull.number == *number)
                .then(|| {
                    Box::new(tidy::Source {
                        project: merge.repo.clone(),
                        host: merge.route.1.into(),
                        repo: name.clone(),
                        number: number.clone(),
                        branch: pull.branch,
                        head: pull.head.clone(),
                    })
                });
            return Ok(Inspection::Open(OpenMerge {
                expected: expected.map(str::to_owned),
                head: read_at.unwrap_or(pull.head),
                files: paths,
                source,
            }));
        }
    };
    merge_commit(merge, tried).await.map(Inspection::Finished)
}

async fn merge_commit(merge: &Merge, mut tried: Tried) -> Result<Tried, String> {
    let (host, _, name) = &merge.route;
    let number = &merge.number;
    if let Tried::Merged(commit, ..) = &mut tried
        && merge.read_commit
    {
        let merged = host
            .merged_pull(name, number)
            .await
            .map_err(|e| e.to_string())?;
        if merged.merge.trim().is_empty() {
            return Err("merged pull request has no merge commit".into());
        }
        *commit = Some(merged.merge);
    }
    Ok(tried)
}

impl CodeHosts {
    fn read_failed(&mut self, world: &World, issue: IssueId, why: String, now_ms: u64) {
        let n = self
            .read_retries
            .get(&issue)
            .map_or(1, |(n, _)| n.saturating_add(1));
        let base = self.every_ms.unwrap_or_else(|| {
            world
                .setting_number(&issue, None, "ci_every")
                .saturating_mul(1000)
        });
        self.read_retries.insert(
            issue.clone(),
            (n, now_ms.saturating_add(read_retry_delay(base, n))),
        );
        self.errors.insert(issue, why);
    }

    /// Adds a code host whose calls block, as one that runs a program per
    /// call: the part makes one call to it at a time, on a thread of the
    /// daemon's pool ([`Blocked`]).
    pub fn add(&mut self, host: Box<dyn BlockingCodeHost>) {
        self.add_async(Arc::new(Blocked::new(host)));
    }

    /// Adds a code host whose calls are futures, run on the daemon's runtime,
    /// as many at once as there is work for.
    pub fn add_async(&mut self, host: Arc<dyn CodeHost>) {
        let adapter = Adapter::new(host);
        if let Some(channel) = &adapter.channel {
            channel.wake_with(self.wake.clone());
        }
        self.adapters.push(adapter);
    }

    /// The channel of the code host `id`, if it has one.
    fn channel_of(&self, id: &str) -> Option<Arc<dyn Channel>> {
        self.adapters
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.channel.clone())
    }

    /// How often `project`'s pull requests are read on the timer.
    fn every_of(&self, world: &World, project: &ProjectId) -> u64 {
        self.every_ms
            .unwrap_or_else(|| world.source_number(project, "ci_every") * 1000)
            .max(1)
    }

    /// Follows each `webhook_channel`: reads the pull requests a delivery names, or all in review
    /// after a connect, at most once each `ci_every`; wakes default-branch reads, drops held checks
    /// and gives the states, not yet in the world, of the channels this part reports.
    fn hear(&mut self, world: &World, waiting: &[&Issue], now_ms: u64) -> Vec<Event> {
        let channel_url = |id: &ProjectId| {
            world
                .text_at(&Scope::Project(id.clone()), None, "webhook_channel")
                .unwrap_or_default()
        };
        let mut now: BTreeMap<ProjectId, Followed> = BTreeMap::new();
        for p in world.projects.values().filter(|p| !p.code_host.is_empty()) {
            let url = channel_url(&p.id);
            if !url.is_empty() && self.channel_of(&p.code_host).is_some() {
                now.insert(p.id.clone(), (p.code_host.clone(), p.repo.clone(), url));
            }
        }
        for (id, followed) in &self.followed {
            if now.get(id) != Some(followed) {
                let (host, repo, _) = followed;
                if let Some(channel) = self.channel_of(host) {
                    channel.follow(repo, "");
                }
                self.connects.remove(id);
                self.connected.remove(id);
                self.refused.remove(id);
                self.owed.remove(id);
            }
        }
        let mut heard: BTreeMap<ProjectId, (Heard, bool)> = BTreeMap::new();
        let mut by_repo = BTreeMap::new();
        for (id, (host, repo, url)) in &now {
            let Some(channel) = self.channel_of(host) else {
                continue;
            };
            channel.follow(repo, url);
            let h = by_repo
                .entry((host, repo))
                .or_insert_with(|| {
                    let mut h = channel.take(repo);
                    for (number, (state, branch)) in std::mem::take(&mut h.sources) {
                        self.seen.start(host, repo, &number).accept(state, &branch);
                    }
                    self.inbox.hear(host, repo, &h.changes);
                    h.changes.clear();
                    h
                })
                .clone();
            let seen = self.connects.entry(id.clone()).or_default();
            let reconnected = h.connects > *seen;
            *seen = h.connects;
            if h.connected {
                self.connected.insert(id.clone());
            } else {
                self.connected.remove(id);
                self.owed.remove(id);
            }
            if reconnected && h.connected {
                self.owed.entry(id.clone()).or_insert(now_ms);
                self.main_woken.insert(id.clone());
                self.held.retain(|(repo, _), _| repo != id);
                for ((_, repo, _), main) in &mut self.main_read {
                    if repo == id {
                        main.woken = true;
                    }
                }
            }
            if let Some(file) = self.files.get_mut(id) {
                file.pushed |= h.base_moved;
                file.owed |= reconnected && h.connected;
            }
            let every = self.every_of(world, id);
            let catch_up = match self.owed.get(id) {
                Some(at) => {
                    let may = self.caught_up.get(id).map_or(0, |last| last + every);
                    let read = now_ms >= (*at).max(may);
                    if read {
                        self.owed.remove(id);
                        self.caught_up.insert(id.clone(), now_ms);
                    }
                    read
                }
                None => false,
            };
            match &h.refused {
                Some(why) => self.refused.insert(id.clone(), why.clone()),
                None => self.refused.remove(id),
            };
            if h.every_pull {
                self.held.retain(|(repo, _), _| repo != id);
            }
            for number in &h.pulls {
                self.held.remove(&(id.clone(), number.clone()));
            }
            if h.main_ci {
                self.main_woken.insert(id.clone());
                for ((_, repo, _), main) in &mut self.main_read {
                    if repo == id {
                        main.woken = true;
                    }
                }
            }
            heard.insert(id.clone(), (h, catch_up));
        }
        self.followed = now;
        for i in waiting {
            let open = |repo: &ProjectId| !i.merged.contains(repo);
            let named = i.pulls.iter().any(|(repo, number)| {
                open(repo)
                    && heard.get(repo).is_some_and(|(h, catch_up)| {
                        *catch_up || h.every_pull || h.pulls.contains(number)
                    })
            });
            if named {
                self.pending.insert(i.id.clone());
            }
            let moved = i
                .pulls
                .keys()
                .any(|repo| open(repo) && heard.get(repo).is_some_and(|(h, _)| h.base_moved));
            if moved {
                self.base_moved.insert(i.id.clone());
            }
        }
        let mut events = Vec::new();
        for p in world.projects.values() {
            let id = &p.id;
            let reports = self
                .channel_of(&p.code_host)
                .is_some_and(|c| c.reports(&p.repo));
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

    /// The ids of the code hosts in this build.
    pub fn ids(&self) -> Vec<&'static str> {
        self.adapters.iter().map(|a| a.id).collect()
    }

    /// Reads CI every `ms` whatever the `ci_every` setting says.
    pub fn every(mut self, ms: u64) -> Self {
        self.every_ms = Some(ms);
        self
    }

    /// Keeps the shared copies of the repositories under `root`, the folder
    /// beside the daemon's event log.
    pub fn copies(mut self, root: impl Into<std::path::PathBuf>) -> Self {
        self.copies = Some(Arc::new(Copies::new(root)));
        self
    }

    /// The shared copies, for a test that counts what git was asked.
    pub fn copies_kept(&self) -> Option<Arc<Copies>> {
        self.copies.clone()
    }

    /// How many asks for CI wait on a call another ask is making: for a test
    /// that asks at once share one call.
    pub fn ci_waiting(&self) -> usize {
        self.ci_asks.waiting()
    }

    /// The copies, or why there are none.
    fn shared_copies(&self) -> Result<Arc<Copies>, String> {
        self.copies.clone().ok_or_else(|| {
            "this daemon keeps no copies of repositories: it was started without a folder for \
             them"
                .into()
        })
    }

    /// Where `at` points in `project`, and the point in words.
    fn aim(world: &World, project: &ProjectId, at: Option<&At>) -> Result<(Aim, String), String> {
        Ok(match at {
            None => (Aim::Default, "the default branch's head".into()),
            Some(At::Commit(id)) => (Aim::Commit(id.clone()), format!("commit {id}")),
            Some(At::Issue(issue)) => {
                let i = world
                    .issues
                    .get(issue)
                    .ok_or_else(|| format!("there is no issue {issue}"))?;
                let number = i
                    .pulls
                    .get(project)
                    .ok_or_else(|| format!("{issue} has no pull request in {project} on record"))?;
                (
                    Aim::Pull(number.clone()),
                    format!("the head of pull request {number} ({issue})"),
                )
            }
        })
    }

    /// The answer to `change`, `show`, `search` or `ci`.
    fn answer(&mut self, world: &World, command: &Command) -> Result<Answer, String> {
        match command {
            Command::Change {
                issue,
                project,
                by_commit,
                hide,
                json,
            } => {
                let i = world
                    .issues
                    .get(issue)
                    .ok_or_else(|| format!("there is no issue {issue}"))?;
                let open: Vec<(ProjectId, String)> = pulls_in_order(world, i)
                    .into_iter()
                    .filter(|(r, _)| !i.merged.contains(r))
                    .collect();
                if open.is_empty() {
                    return Err(format!(
                        "{issue} has no open pull request on record; its author names one with \
                         ready"
                    ));
                }
                let picked: Vec<(ProjectId, String)> = match project {
                    None => open,
                    Some(p) => {
                        let names: Vec<String> = open.iter().map(|(r, _)| r.to_string()).collect();
                        let one: Vec<_> = open.into_iter().filter(|(r, _)| r == p).collect();
                        if one.is_empty() {
                            return Err(format!(
                                "{issue} has no open pull request in {p}; it has one in: {}",
                                names.join(", ")
                            ));
                        }
                        one
                    }
                };
                let copies = self.shared_copies()?;
                let mut wanted = Vec::new();
                for (project, number) in picked {
                    wanted.push((self.host_for(world, &project)?, project, number));
                }
                let (by_commit, hide, json) = (*by_commit, hide.clone(), *json);
                if json && by_commit {
                    return Err("json and by_commit cannot be combined".into());
                }
                Ok(Answer::Later(Box::new(move || {
                    let mut pulls = Vec::new();
                    for (route, project, number) in wanted {
                        let repo = repo_of(&route, &project)?;
                        let head = route.0.pull_ref(&number);
                        pulls.push(read::Pull { head, repo, number });
                    }
                    if json {
                        read::files(copies, pulls, hide)
                    } else {
                        read::change(copies, pulls, by_commit, hide)
                    }
                })))
            }
            Command::Offers { project, hide } => {
                let route = self.host_for(world, project)?;
                let copies = self.shared_copies()?;
                let runtimes = world.runtime_offers();
                let (project, hide) = (project.clone(), hide.clone());
                Ok(Answer::Later(Box::new(move || {
                    let repo = repo_of(&route, &project)?;
                    read::offers(copies, repo, runtimes, hide)
                })))
            }
            Command::Docs { project } => {
                let route = self.host_for(world, project)?;
                let copies = self.shared_copies()?;
                let project = project.clone();
                Ok(Answer::Later(Box::new(move || {
                    let (send, receive) = std::sync::mpsc::sync_channel(1);
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
                    std::thread::Builder::new()
                        .spawn(move || {
                            let result = repo_of(&route, &project)
                                .and_then(|repo| read::docs(copies, repo, deadline));
                            let _ = send.send(result);
                        })
                        .map_err(|e| e.to_string())?;
                    receive
                        .recv_timeout(std::time::Duration::from_secs(20))
                        .map_err(|_| {
                            "document snapshot did not finish within 20 seconds".to_owned()
                        })?
                })))
            }
            Command::Show {
                project,
                path,
                at,
                on: None,
            } => {
                let route = self.host_for(world, project)?;
                let (aim, words) = Self::aim(world, project, at.as_ref())?;
                let copies = self.shared_copies()?;
                let (path, project) = (path.clone(), project.clone());
                Ok(Answer::Later(Box::new(move || {
                    let repo = repo_of(&route, &project)?;
                    let point = aim.point(&route.0);
                    read::show(copies, repo, path, point, words)
                })))
            }
            Command::Search {
                project,
                pattern,
                at,
                hide,
            } => {
                let route = self.host_for(world, project)?;
                let (aim, words) = Self::aim(world, project, at.as_ref())?;
                let copies = self.shared_copies()?;
                let (pattern, project, hide) = (pattern.clone(), project.clone(), hide.clone());
                Ok(Answer::Later(Box::new(move || {
                    let repo = repo_of(&route, &project)?;
                    let point = aim.point(&route.0);
                    read::search(copies, repo, pattern, point, words, hide)
                })))
            }
            Command::Code {
                project,
                query,
                callers,
                at,
                hide,
            } => {
                let route = self.host_for(world, project)?;
                let copies = self.shared_copies()?;
                let (project, query, hide) = (project.clone(), query.clone(), hide.clone());
                let (callers, at) = (*callers, at.clone());
                Ok(Answer::Later(Box::new(move || {
                    let repo = repo_of(&route, &project)?;
                    read::code(copies, repo, query, callers, at, hide)
                })))
            }
            Command::Ci { issue, json } => {
                let i = world
                    .issues
                    .get(issue)
                    .ok_or_else(|| format!("there is no issue {issue}"))?;
                let pulls: Vec<(ProjectId, String, bool)> = pulls_in_order(world, i)
                    .into_iter()
                    .map(|(r, n)| {
                        let merged = i.merged.contains(&r);
                        (r, n, merged)
                    })
                    .collect();
                if pulls.is_empty() {
                    return Err(format!(
                        "{issue} has no pull request on record; its author names one with ready"
                    ));
                }
                let mut asked = Vec::new();
                for (project, number, merged) in pulls {
                    let route = self.host_for(world, &project)?;
                    let held = self
                        .held
                        .get(&(project.clone(), number.clone()))
                        .filter(|_| !merged && self.connected.contains(&project))
                        .map(|h| h.runs.clone());
                    asked.push((route, project, number, merged, held));
                }
                let blocks = asked.iter().any(|((host, ..), ..)| host.blocks());
                let asks = Arc::clone(&self.ci_asks);
                let pull_asks = Arc::clone(&self.pull_asks);
                let seen = self.seen.clone();
                let json = *json;
                let answer = async move {
                    let (mut parts, mut failed) = (Vec::new(), Vec::new());
                    let mut data = Vec::new();
                    for ((host, id, name), project, number, merged, held) in asked {
                        let what = format!("{project} ({name})");
                        let key = (id, name.clone(), number.clone());
                        let pull = if json {
                            Some(
                                pull_asks
                                    .ask(key.clone(), || async {
                                        let reading = seen.start(id, &name, &number);
                                        let pull = host
                                            .pull(&name, &number, false)
                                            .await
                                            .map_err(|e| e.to_string())?;
                                        reading.read(&pull);
                                        Ok(pull)
                                    })
                                    .await?,
                            )
                        } else {
                            None
                        };
                        let runs = match held {
                            Some(runs) => {
                                asks.ask(key, || async {
                                    host.logs(&name, runs)
                                        .await
                                        .map(Observed::from)
                                        .map_err(|e| e.to_string())
                                })
                                .await
                            }
                            None => {
                                asks.ask(key, || async {
                                    host.ci(&name, &number)
                                        .await
                                        .map(Observed::from)
                                        .map_err(|e| e.to_string())
                                })
                                .await
                            }
                        };
                        match runs {
                            Ok(Observed { value: runs, .. }) => {
                                if let Some(pull) = pull {
                                    data.push(temet_work_core::pane::PullChecks {
                                        project,
                                        number: number.clone(),
                                        title: pull.title,
                                        state: if merged || pull.state == PullState::Merged {
                                            "merged"
                                        } else if pull.conflicting {
                                            "conflicting"
                                        } else if pull.draft {
                                            "draft"
                                        } else if pull.state == PullState::Closed {
                                            "closed"
                                        } else {
                                            "open"
                                        }
                                        .into(),
                                        base: pull.base,
                                        url: host
                                            .pull_address(&name)
                                            .map(|url| url.replace("{}", &number)),
                                        checks: runs
                                            .iter()
                                            .map(|run| temet_work_core::pane::Check {
                                                name: run.name.clone(),
                                                state: run.state.word().into(),
                                                link: run.address.clone(),
                                                output: run.log.clone().or_else(|| {
                                                    (!run.summary.is_empty())
                                                        .then(|| run.summary.clone())
                                                }),
                                            })
                                            .collect(),
                                    });
                                }
                                parts.push(read::ci(&what, &number, merged, &runs));
                            }
                            Err(e) => {
                                let why = format!("{what}: pull request {number}: {e}");
                                parts.push(format!("{why}\n"));
                                failed.push(why);
                            }
                        }
                    }
                    if failed.len() == parts.len() {
                        return Err(failed.join("; "));
                    }
                    if json {
                        if !failed.is_empty() {
                            return Err(failed.join("; "));
                        }
                        serde_json::to_string(&data).map_err(|e| e.to_string())
                    } else {
                        Ok(parts.join("\n"))
                    }
                };
                Ok(if blocks {
                    Answer::Later(Box::new(move || temet_work_core::work::block_on(answer)))
                } else {
                    Answer::Future(Box::pin(answer))
                })
            }
            other => Err(format!(
                "the code-host part does not answer {}",
                other.name()
            )),
        }
    }

    /// The service, its id and the code host's name for the repository of
    /// project `repo`.
    fn host_for(&self, world: &World, repo: &ProjectId) -> Result<Route, String> {
        let project = world
            .projects
            .get(repo)
            .ok_or_else(|| format!("{repo} has no repository configured"))?;
        let adapter = self
            .adapters
            .iter()
            .find(|a| a.id == project.code_host)
            .ok_or_else(|| format!("no code host \"{}\" in this build", project.code_host))?;
        Ok((Arc::clone(&adapter.host), adapter.id, project.repo.clone()))
    }

    /// What to report from `read`, the answer for each unmerged pull request of an issue: each
    /// branch that changed, a conflict, pull requests closed unmerged, and, while CI is unreported,
    /// a failure at once (naming the repository when there are several) or a pass.
    fn found(
        &mut self,
        world: &World,
        issue: &Issue,
        read: Vec<(ProjectId, String, Result<Pull, String>)>,
        main: &BTreeMap<ProjectId, Result<Vec<CheckRun>, String>>,
    ) -> Result<Vec<Event>, String> {
        let passive = passive(world, issue);
        let several = issue.pulls.len() > 1;
        let mut failed = Vec::new();
        let mut pending = issue.pulls.iter().any(|(repo, number)| {
            !issue.merged.contains(repo) && !read.iter().any(|(r, n, _)| r == repo && n == number)
        });
        let mut on_main: Vec<MainRed> = Vec::new();
        let mut events = Vec::new();
        let (mut conflict, mut closed) = (None, Vec::new());
        for (repo, number, pull) in read {
            let mut pull = pull?;
            if issue.merged.contains(&repo)
                || issue.pulls.get(&repo) != Some(&number)
                || pull.number != number
            {
                return Ok(Vec::new());
            }
            let number = &number;
            if !pull.branch.is_empty()
                && (issue.branches.get(&repo) != Some(&pull.branch)
                    || issue.fork_pulls.contains(&repo) != pull.from_fork)
            {
                events.push(Event::PullBranch {
                    from_fork: pull.from_fork,
                    issue: issue.id.clone(),
                    repo: repo.clone(),
                    number: number.clone(),
                    branch: pull.branch.clone(),
                });
            }
            if pull.state == PullState::Open
                && ((issue.preparing().is_some() && !passive)
                    || issue.preparation.stale(&repo, &pull.head)
                    || (pull.head.is_empty() && issue.preparation.awaiting_head(&repo)))
            {
                pending = true;
                continue;
            }
            let at = (repo.clone(), number.clone());
            match pull.runs.take() {
                Some(runs) => {
                    self.held.insert(
                        at,
                        HeldRuns {
                            issue: issue.id.clone(),
                            head: pull.head.clone(),
                            runs,
                        },
                    );
                }
                None if self.held.get(&at).is_some_and(|h| h.head != pull.head) => {
                    self.held.remove(&at);
                }
                None => {}
            }
            if pull.state == PullState::Open
                && !pull.head.is_empty()
                && (issue.heads.get(&repo) != Some(&pull.head)
                    || issue.preparation.awaiting_head(&repo))
            {
                events.push(Event::PullHead {
                    issue: issue.id.clone(),
                    repo: repo.clone(),
                    number: number.clone(),
                    head: pull.head.clone(),
                });
            }
            if (issue.stage != Stage::Merging || passive)
                && pull.state != PullState::Closed
                && (issue.flow.is_some() || passive)
            {
                let previous = issue.selection.readiness.get(&repo);
                let current = (pull.state == PullState::Open && !pull.head.is_empty())
                    .then(|| readiness(&pull, previous, main.get(&repo)));
                if previous != current.as_ref()
                    && let Some(observation) = current.as_ref().or(previous)
                {
                    events.push(Event::PullReadiness {
                        issue: issue.id.clone(),
                        repo: repo.clone(),
                        observation: observation.clone(),
                        withdrawn: current.is_none(),
                    });
                }
            }
            let key = (issue.id.clone(), repo.clone(), number.clone());
            if issue.stage == Stage::Merging {
                match pull.state {
                    PullState::Merged if world.needs_merge_commit(&issue.id, &repo) => {}
                    PullState::Merged => events.push(Event::Merged {
                        snapshot: Some(Box::new(
                            world.snapshot_merge(issue, &repo, number, &pull.head, None),
                        )),
                        commit: None,
                        issue: issue.id.clone(),
                        repo: Some(repo),
                    }),
                    PullState::Closed => {
                        self.no_run.remove(&key);
                        closed.push(Event::PullClosed {
                            issue: issue.id.clone(),
                            repo,
                            number: number.clone(),
                        });
                    }
                    PullState::Open => {}
                }
                continue;
            }
            if pull.state == PullState::Closed {
                self.no_run.remove(&key);
                closed.push(Event::PullClosed {
                    issue: issue.id.clone(),
                    repo,
                    number: number.clone(),
                });
                continue;
            }
            if conflict.is_some() {
                continue;
            }
            if !passive && pull.state == PullState::Open && pull.conflicting {
                conflict = Some(Event::PullConflicts {
                    issue: issue.id.clone(),
                    repo: Some(repo),
                });
                continue;
            }
            let Some(checks) = pull.checks else {
                self.no_run.remove(&key);
                pending = true;
                continue;
            };
            let awaited = checks == Checks::None && world.repo_flag(&issue.id, &repo, "ci");
            if awaited {
                self.no_run
                    .entry(key)
                    .and_modify(|again| *again = true)
                    .or_insert(false);
            } else {
                self.no_run.remove(&key);
            }
            match checks {
                Checks::Pending => pending = true,
                Checks::None if awaited => pending = true,
                Checks::Passed | Checks::None => {}
                Checks::Failed { failing } => {
                    let runs = match main.get(&repo) {
                        Some(Ok(runs)) => runs.as_slice(),
                        Some(Err(e)) if !e.as_str().eq(NOT_OFFERED) => return Err(e.clone()),
                        _ => &[],
                    };
                    for c in failing {
                        if runs
                            .iter()
                            .any(|r| r.name == c && r.state == RunState::Failed)
                        {
                            on_main.push(MainRed {
                                repo: repo.clone(),
                                check: c,
                                filed: None,
                            });
                        } else {
                            failed.push(if several { format!("{c} ({repo})") } else { c });
                        }
                    }
                }
            }
        }
        if issue.stage == Stage::Merging || passive {
            events.extend(closed);
            return Ok(events);
        }
        if conflict.is_some() || !closed.is_empty() {
            events.extend(conflict);
            events.extend(closed);
            return Ok(events);
        }
        let passed = failed.is_empty() && on_main.is_empty();
        events.extend(
            (issue.checks_ok.is_none() && (!passed || !pending)).then(|| Event::ChecksFinished {
                issue: issue.id.clone(),
                passed,
                failing: failed,
                on_main,
            }),
        );
        Ok(events)
    }

    /// Starts one read of the default branch's checks for each repository with
    /// a held issue ([`Issue::main_red`]), asking each pull request whose held
    /// checks pass there to run its checks again; and when the next is due.
    fn read_mains(&mut self, world: &World, now_ms: u64) -> (Vec<Work>, Option<u64>) {
        let mut held: BTreeMap<ProjectId, Vec<Held>> = BTreeMap::new();
        for i in world
            .issues
            .values()
            .filter(|i| reads_pulls(world, i) && !i.main_red.is_empty())
        {
            let repos: BTreeSet<&ProjectId> = i.main_red.iter().map(|m| &m.repo).collect();
            for repo in repos {
                let Some(number) = i.pulls.get(repo).filter(|_| !i.merged.contains(repo)) else {
                    continue;
                };
                held.entry(repo.clone()).or_default().push(Held {
                    issue: i.id.clone(),
                    number: number.clone(),
                    checks: i
                        .main_red
                        .iter()
                        .filter(|m| &m.repo == repo)
                        .map(|m| m.check.clone())
                        .collect(),
                });
            }
        }
        self.main_checked.retain(|repo, _| held.contains_key(repo));
        self.main_woken.retain(|repo| held.contains_key(repo));
        self.main_errors.retain(|repo, _| held.contains_key(repo));
        let (mut work, mut next) = (Vec::new(), None::<u64>);
        for (repo, issues) in held {
            if self.main_reading.contains(&repo) {
                continue;
            }
            let every = self.every_of(world, &repo);
            let due_at = match self.main_checked.get(&repo) {
                None => 0,
                Some(_) if self.main_woken.contains(&repo) => 0,
                Some((_, 0)) if self.connected.contains(&repo) => continue,
                Some((at, failures)) => at.saturating_add(read_retry_delay(every, *failures)),
            };
            if now_ms < due_at {
                next = Some(next.map_or(due_at, |n| n.min(due_at)));
                continue;
            }
            let failures = self.main_checked.get(&repo).map_or(0, |(_, f)| *f);
            self.main_woken.remove(&repo);
            self.main_checked.insert(repo.clone(), (now_ms, failures));
            let (host, _, name) = match self.host_for(world, &repo) {
                Ok(route) => route,
                Err(e) => {
                    self.main_errors.insert(repo.clone(), e);
                    self.main_checked.insert(repo, (now_ms, failures + 1));
                    continue;
                }
            };
            self.main_reading.insert(repo.clone());
            let mut observations = changes::Reads::start(world, [&repo]);
            let lost = repo.clone();
            let blocks = host.blocks();
            work.push(self::work(
                blocks,
                async move {
                    let main = host
                        .main_observed(&name)
                        .await
                        .map(|read| observations.runs(&repo, read));
                    let mut reruns = Vec::new();
                    if let Ok(runs) = &main {
                        for held in issues
                            .iter()
                            .filter(|h| h.checks.iter().all(|c| passes(runs, c)))
                        {
                            let again = host.rerun(&name, &held.number).await;
                            reruns.push((held.issue.clone(), again));
                        }
                    }
                    MainChecksRead {
                        observations,
                        repo,
                        main: main.map_err(|e| e.to_string()),
                        reruns,
                    }
                },
                move |why| MainChecksRead {
                    observations: changes::Reads::default(),
                    repo: lost,
                    main: Err(why),
                    reruns: Vec::new(),
                },
            ));
        }
        (work, next)
    }

    /// What reading the default branch's checks for a repository's held issues
    /// found: each whose pull request was asked to run its checks again is
    /// released; a failed read or re-run is reported and tried again later.
    fn main_settled(&mut self, world: &World, read: MainChecksRead, now_ms: u64) -> Outcome {
        let MainChecksRead {
            repo,
            main,
            reruns,
            observations,
        } = read;
        self.main_reading.remove(&repo);
        let mut error = main.err();
        let mut events = observations.finish(world);
        for (issue, again) in reruns {
            let held = world
                .issues
                .get(&issue)
                .is_some_and(|i| i.main_red.iter().any(|m| m.repo == repo));
            match again {
                Err(e) if !is_not_offered(&e) => error = Some(format!("{issue}: {e}")),
                Ok(()) | Err(_) => {
                    if held {
                        if again.is_err() {
                            self.pending.insert(issue.clone());
                        }
                        events.push(Event::MainRecovered {
                            issue,
                            repo: repo.clone(),
                        });
                    }
                }
            }
        }
        let (at, failures) = self.main_checked.get(&repo).copied().unwrap_or((now_ms, 0));
        match error {
            Some(why) => {
                self.main_checked
                    .insert(repo.clone(), (at, failures.saturating_add(1)));
                self.main_errors.insert(repo, why);
            }
            None => {
                self.main_checked.insert(repo.clone(), (at, 0));
                self.main_errors.remove(&repo);
            }
        }
        Outcome::Done {
            events,
            effects: Vec::new(),
        }
    }

    /// Whether the main pipeline of `repo`, after its pull request `number` merged, lets the next
    /// repository merge: `None` when it does, else a read or what to do instead. It reads at most
    /// once each `ci_every`, and only on a delivery while the channel is up and the pipeline runs.
    fn wait_for_main(
        &mut self,
        world: &World,
        issue: &IssueId,
        repo: &ProjectId,
        number: &str,
        now_ms: u64,
    ) -> Option<Outcome> {
        let every = self
            .every_ms
            .unwrap_or_else(|| world.setting_number(issue, None, "ci_every") * 1000);
        let key = (issue.clone(), repo.clone(), number.to_string());
        let connected = self.connected.contains(repo);
        if let Some(last) = self.main_read.get(&key)
            && !last.woken
            && (now_ms
                < last
                    .at_ms
                    .saturating_add(read_retry_delay(every, last.failures))
                || (connected && matches!(last.wait, Wait::Running)))
        {
            return match &last.wait {
                Wait::Passed => None,
                wait => Some(wait.outcome(issue, repo)),
            };
        }
        if let Some(last) = self.main_read.get_mut(&key) {
            last.woken = false;
        }
        let (host, _, name) = match self.host_for(world, repo) {
            Ok(route) => route,
            Err(e) => {
                return self.waited(issue.clone(), repo.clone(), number.into(), Err(e), now_ms);
            }
        };
        self.merging.insert(issue.clone());
        let (issue, repo, number) = (issue.clone(), repo.clone(), number.to_string());
        let lost = (issue.clone(), repo.clone(), number.clone());
        let attempt = world.issues[&issue].merge_attempt();
        let blocks = host.blocks();
        Some(Outcome::later(work(
            blocks,
            async move {
                let checks = host
                    .main_pipeline(&name, &number)
                    .await
                    .map_err(|e| e.to_string());
                MainRead {
                    attempt,
                    issue,
                    repo,
                    number,
                    checks,
                }
            },
            move |why| MainRead {
                attempt,
                issue: lost.0,
                repo: lost.1,
                number: lost.2,
                checks: Err(why),
            },
        )))
    }

    /// Takes in what the main pipeline of `repo` said after its pull request
    /// `number` merged: `None` once it passed, so the next repository merges,
    /// else the outcome for the issue's merge.
    fn waited(
        &mut self,
        issue: IssueId,
        repo: ProjectId,
        number: String,
        checks: Result<Checks, String>,
        now_ms: u64,
    ) -> Option<Outcome> {
        let key = (issue.clone(), repo.clone(), number);
        let failures = if checks.is_err() {
            self.main_read
                .get(&key)
                .map_or(1, |m| m.failures.saturating_add(1))
        } else {
            0
        };
        let wait = match checks {
            Ok(Checks::Passed) => Wait::Passed,
            Ok(Checks::Pending) => Wait::Running,
            Ok(Checks::None) => Wait::NoRun {
                again: matches!(
                    self.main_read.get(&key),
                    Some(Main {
                        wait: Wait::NoRun { .. },
                        ..
                    })
                ),
            },
            Ok(Checks::Failed { failing }) => {
                self.main_read.remove(&key);
                return Some(refused(
                    &issue,
                    format!(
                        "the main pipeline of {repo} failed ({}); run it again, or fix it with \
                         a new pull request in {repo} and name that with ready",
                        failing.join(", ")
                    ),
                ));
            }
            Err(e) => Wait::Stuck(e),
        };
        let outcome = (!matches!(wait, Wait::Passed)).then(|| wait.outcome(&issue, &repo));
        let woken = self.main_read.get(&key).is_some_and(|m| m.woken);
        self.main_read.insert(
            key,
            Main {
                failures,
                at_ms: now_ms,
                wait,
                woken,
            },
        );
        outcome
    }

    /// Merges the next unmerged pull request of the issue, in the plan's order,
    /// once the one before it has a passing main pipeline, which `main_passed`
    /// says was just read.
    fn merge_next(
        &mut self,
        world: &World,
        issue: &IssueId,
        main_passed: bool,
        now_ms: u64,
    ) -> Outcome {
        let Some(i) = world.issues.get(issue) else {
            return Outcome::Failed(format!("{issue} is not known"));
        };
        if !world.decides(&temet_work_core::Stream::Issue(issue.clone()))
            || (world.issue_flows_enabled() && i.stage != Stage::Merging)
        {
            return Outcome::done();
        }
        let repos: Vec<ProjectId> = world
            .repos_of(i)
            .into_iter()
            .filter(|r| i.pulls.contains_key(r))
            .collect();
        if repos.is_empty() {
            return Outcome::Failed(format!("{issue} has no pull request on record"));
        }
        let Some(at) = repos.iter().position(|r| !i.merged.contains(r)) else {
            if !i.after_merge.is_empty() {
                return Outcome::done();
            }
            return Outcome::Done {
                events: vec![Event::Merged {
                    snapshot: None,
                    commit: None,
                    issue: issue.clone(),
                    repo: None,
                }],
                effects: Vec::new(),
            };
        };
        if !world.can_merge(i) {
            return Outcome::done();
        }
        let repo = repos[at].clone();
        let Some(number) = i.pulls.get(&repo).cloned() else {
            return Outcome::Failed(format!("{issue} has no pull request on record for {repo}"));
        };
        if let Some((why, at, failures)) = self.merge_failed.get(issue)
            && now_ms < at.saturating_add(merge_retry_delay(*failures))
        {
            return Outcome::Failed(format!(
                "{why}; merge failed {failures} time(s), next attempt at {} ms",
                at.saturating_add(merge_retry_delay(*failures))
            ));
        }
        if let Some(before) = at.checked_sub(1).map(|b| &repos[b])
            && !main_passed
            && world.repo_flag(issue, before, "ci")
            && let Some(prev) = i.pulls.get(before)
            && let Some(wait) = self.wait_for_main(world, issue, before, prev, now_ms)
        {
            return wait;
        }
        let how = world
            .setting_text(issue, None, "merge")
            .unwrap_or_else(|| "squash".into());
        let route = match self.host_for(world, &repo) {
            Ok(found) => found,
            Err(e) => return Outcome::Failed(e),
        };
        self.merging.insert(issue.clone());
        let judged = i.heads.get(&repo).cloned();
        let checked_main = world
            .projects
            .get(&repo)
            .and_then(|p| p.merge_check.as_ref())
            .filter(|check| check.issue == *issue)
            .and_then(|check| check.main.clone());
        let merge = Merge {
            seen: self.seen.clone(),
            checked_main,
            issue: issue.clone(),
            repo,
            number,
            how,
            route,
            judged,
            issued: i.selection.issued.clone(),
            read_commit: world.needs_merge_commit(issue, &repos[at]),
            execution: i.selection.merge_execution,
            request: i.merge_attempt().1,
        };
        match self.copies.clone() {
            Some(copies) => merge.check(copies),
            None => merge.preflight(None),
        }
    }

    fn finish_merge(
        &mut self,
        world: &World,
        attempt: Option<temet_work_core::model::MergeAttempt>,
        result: MergeTried,
        now_ms: u64,
    ) -> Outcome {
        let issue = result.issue.clone();
        self.merging.remove(&issue);
        if !world.decides(&temet_work_core::Stream::Issue(issue.clone()))
            || world.issues.get(&issue).is_none_or(|i| {
                i.selection.issued != attempt
                    || i.selection.merge_execution != result.execution
                    || i.pulls.get(&result.repo) != Some(&result.number)
                    || i.merged.contains(&result.repo)
            })
        {
            return Outcome::done();
        }
        let mut outcome = self.merge_tried(world, result, now_ms);
        if let Some(attempt) = attempt
            && let Outcome::Done { events, .. } = &mut outcome
        {
            events.insert(0, Event::MergeSettled { issue, attempt });
        }
        outcome
    }

    /// Takes in what a try to merge found.
    fn merge_tried(&mut self, world: &World, tried: MergeTried, now_ms: u64) -> Outcome {
        let MergeTried {
            execution: _,
            issue,
            repo,
            number,
            tried,
        } = tried;
        match tried {
            Ok(Tried::Merged(commit, head, files, source)) => {
                self.merge_failed.remove(&issue);
                let evidence = source
                    .filter(|s| world.owns_branch(&issue, &repo, &s.branch))
                    .map(|s| {
                        temet_work_core::tidy::proof(
                            &issue,
                            temet_work_core::tidy::Proof::Merged(*s),
                        )
                    });
                Outcome::Done {
                    events: evidence
                        .into_iter()
                        .chain([Event::Merged {
                            snapshot: world.issues.get(&issue).map(|i| {
                                Box::new(world.snapshot_merge(i, &repo, &number, &head, files))
                            }),
                            commit,
                            issue,
                            repo: Some(repo),
                        }])
                        .collect(),
                    effects: Vec::new(),
                }
            }
            Ok(Tried::MainMoved(main)) => {
                self.merge_failed.remove(&issue);
                Outcome::Done {
                    events: vec![Event::MainMovedBeforeMerge { issue, repo, main }],
                    effects: Vec::new(),
                }
            }
            Ok(Tried::Moved(head)) => {
                self.merge_failed.remove(&issue);
                Outcome::Done {
                    events: vec![Event::PullHead {
                        issue,
                        repo,
                        number,
                        head,
                    }],
                    effects: Vec::new(),
                }
            }
            Ok(Tried::Closed) => {
                self.merge_failed.remove(&issue);
                Outcome::Done {
                    events: vec![Event::PullClosed {
                        issue,
                        repo,
                        number,
                    }],
                    effects: Vec::new(),
                }
            }
            Ok(Tried::Refused(reason)) => {
                self.merge_failed.remove(&issue);
                refused(&issue, reason)
            }
            Err(e) => {
                let failures = self
                    .merge_failed
                    .get(&issue)
                    .map_or(1, |(_, _, n)| n.saturating_add(1));
                self.merge_failed
                    .insert(issue, (e.clone(), now_ms, failures));
                Outcome::Failed(e)
            }
        }
    }

    /// Starts a read of each project's own file that is due, from the copy at the head of its
    /// default branch, away from the loop, and says when the next is due. Only projects whose
    /// code host is in this build are read, and only by a part that keeps copies.
    fn read_files(&mut self, world: &World, now_ms: u64) -> (Vec<Work>, Option<u64>) {
        let Some(copies) = self.copies.clone() else {
            return (Vec::new(), None);
        };
        let projects: Vec<(ProjectId, Route)> = world
            .projects
            .values()
            .filter(|p| !p.leaving)
            .filter_map(|p| Some((p.id.clone(), self.host_for(world, &p.id).ok()?)))
            .collect();
        self.files
            .retain(|id, _| projects.iter().any(|(p, _)| p == id));
        let (mut work, mut next_ms) = (Vec::new(), None::<u64>);
        for (project, route) in projects {
            let every = world
                .source_number(&project, "sync_every")
                .saturating_mul(1000)
                .max(1);
            let connected = self.connected.contains(&project);
            let file = self.files.entry(project.clone()).or_default();
            if !world.writes(&temet_work_core::Stream::Project(project.clone())) {
                file.landing = None;
            }
            if file.reading {
                continue;
            }
            let at = match file.at_ms {
                None => now_ms,
                Some(_) if file.pushed => now_ms,
                Some(_) if file.retry.is_some() && !file.owed => file.retry.expect("checked").1,
                Some(last)
                    if file.error.is_some()
                        || file.owed
                        || file.landing.is_some()
                        || !connected =>
                {
                    last.saturating_add(every)
                }
                Some(_) => continue,
            };
            if now_ms < at {
                next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
                continue;
            }
            file.reading = true;
            file.pushed = false;
            file.owed = false;
            file.at_ms = Some(now_ms);
            let last = world
                .project_files
                .get(&project)
                .map(|s| s.commit.clone())
                .filter(|c| !c.is_empty());
            let again = world
                .project_files
                .get(&project)
                .is_some_and(|s| s.flow_unread.is_some());
            let since = since_of(world, &project, file.looking);
            let copies = Arc::clone(&copies);
            let lost = (project.clone(), since.clone());
            let observation = route
                .0
                .changes()
                .reads
                .contains(&feed::Kind::Push)
                .then(|| world.observation(&project, feed::Part::Code))
                .flatten();
            work.push(Work::blocking_or(
                move || {
                    let read = repo_of(&route, &project).and_then(|repo| {
                        read::project_file(
                            copies,
                            repo,
                            last,
                            again,
                            since.clone(),
                            LANDED_PER_READ,
                        )
                    });
                    FileRead {
                        observation,
                        project,
                        since,
                        read,
                    }
                },
                move |why| FileRead {
                    observation: None,
                    project: lost.0,
                    since: lost.1,
                    read: Err(why),
                },
            ));
        }
        (work, next_ms)
    }

    /// Takes in what a read of a project's own file found: the file and its
    /// briefs at a new head, or why it failed, and the commits since the last
    /// report, which waits for the lookups of its pull requests ([`Landing`]).
    fn file_read(&mut self, world: &World, read: FileRead, now_ms: u64) -> Outcome {
        let FileRead {
            observation,
            project,
            since,
            read,
        } = read;
        let route = self.host_for(world, &project);
        let Some(file) = self.files.get_mut(&project) else {
            return Outcome::done();
        };
        file.reading = false;
        let tried = file.retry.map_or(0, |(n, _)| n);
        let again_after = |tried: u32| {
            let n = tried.saturating_add(1);
            let base = world
                .source_number(&project, "sync_every")
                .saturating_mul(1000);
            (n, now_ms.saturating_add(read_retry_delay(base, n)))
        };
        let at = match read {
            Ok(at) => at,
            Err(e) => {
                file.error = Some(e);
                file.retry = Some(again_after(tried));
                return Outcome::done();
            }
        };
        file.error = None;
        file.retry = None;
        let held = world.project_files.get(&project);
        let unread = at.file.as_ref().and_then(|f| f.flow_unread.clone());
        if unread.is_some() {
            file.retry = Some(again_after(tried));
        }
        let known = held.is_some_and(|s| s.commit == at.commit && s.flow_unread == unread);
        let mut events = match at.file {
            Some(found) if !known => {
                let commit = at.commit.clone();
                std::iter::once(Event::ProjectFileRead {
                    project: project.clone(),
                    commit: commit.clone(),
                    text: found.text,
                    briefs: found.briefs,
                })
                .chain(unread.map(|why| Event::FlowFileUnread {
                    project: project.clone(),
                    commit,
                    why,
                }))
                .collect()
            }
            _ => Vec::new(),
        };
        if let (Some(stamp), Some(push)) = (observation, at.push)
            && let Some(mut sample) = world.sample(&project, feed::Part::Code, Some(&stamp))
        {
            sample.code_read(feed::Detail::Push(push));
            events.extend(sample.finish());
        }
        let done = |events| Outcome::Done {
            events,
            effects: Vec::new(),
        };
        if let read::Since::After(cursor) = &since
            && world
                .project_files
                .get(&project)
                .is_some_and(|s| s.history_from.is_none())
        {
            events.push(Event::Landed {
                project: project.clone(),
                upto: cursor.clone(),
                baseline: Some(at.commit),
                history: vec![],
                commits: vec![],
            });
        }
        let range = match at.landed {
            Some(_) if file.looking || since == read::Since::Off => return done(events),
            None => return done(events),
            Some(Err(why)) => {
                file.landing = Some(why);
                return done(events);
            }
            Some(Ok(range)) => range,
        };
        if range.commits.iter().any(|c| c.landed && c.files.is_none()) {
            self.omitted_paths.insert(project.clone());
        }
        if !range.commits.iter().any(|c| c.landed) {
            file.landing = None;
            events.push(landed_event(world, project, range, &BTreeMap::new()));
            return done(events);
        }
        let route = match route {
            Ok(route) => route,
            Err(why) => {
                file.landing = Some(why);
                return done(events);
            }
        };
        file.looking = true;
        Outcome::Later {
            events,
            work: look_up(project, range, route),
        }
    }

    /// Takes in what the lookups of a range that landed found: the report of
    /// the range once every lookup worked, nothing when one failed. A read of
    /// the project's file is owed either way.
    fn landed(&mut self, world: &World, landing: Landing) -> Outcome {
        let Landing {
            project,
            range,
            found,
        } = landing;
        let Some(file) = self.files.get_mut(&project) else {
            return Outcome::done();
        };
        file.looking = false;
        file.owed = true;
        match found {
            Ok(pulls) => {
                file.landing = None;
                Outcome::Done {
                    events: vec![landed_event(world, project, range, &pulls)],
                    effects: Vec::new(),
                }
            }
            Err(why) => {
                file.landing = Some(why);
                Outcome::done()
            }
        }
    }

    /// Reads the work half of a manifest: the instruction files `rules` take in the project's
    /// repository at `commit`, from the shared copy, away from the daemon's loop. A project with no
    /// repository here, or a part that keeps no copies, leaves it to another part.
    fn read_work(
        &mut self,
        world: &World,
        subject: &temet_work_core::corpus::Subject,
        project: &ProjectId,
        commit: &str,
        rules: &[temet_work_core::corpus::Rule],
    ) -> Outcome {
        let Ok(copies) = self.shared_copies() else {
            return Outcome::NotMine;
        };
        let Ok(route) = self.host_for(world, project) else {
            return Outcome::NotMine;
        };
        let from = format!("{project} at {commit}");
        let (subject, project, commit, rules) = (
            subject.clone(),
            project.clone(),
            commit.to_string(),
            rules.to_vec(),
        );
        let (lost_subject, lost_project, lost_from) =
            (subject.clone(), project.clone(), from.clone());
        Outcome::later(Work::blocking_or(
            move || {
                let found = repo_of(&route, &project)
                    .and_then(|repo| read::instructions(copies, repo, commit, &rules));
                WorkRead {
                    subject,
                    project,
                    from,
                    found,
                }
            },
            move |why| WorkRead {
                subject: lost_subject,
                project: lost_project,
                from: lost_from,
                found: Err(why),
            },
        ))
    }

    /// Refuses a ready when a pull request the issue has open changes a file under `.temet-work/`.
    /// A part with no copies leaves the check to another part; a pull request in a project with no
    /// code host here fails it.
    fn check_ready(&mut self, world: &World, event: &Event) -> Outcome {
        let Event::PullRequestReady {
            issue, pull, pulls, ..
        } = event
        else {
            return Outcome::NotMine;
        };
        let Ok(copies) = self.shared_copies() else {
            return Outcome::NotMine;
        };
        let Some(i) = world.issues.get(issue) else {
            return Outcome::Failed(format!("there is no issue {issue}"));
        };
        let mut open: BTreeMap<ProjectId, String> = i
            .pulls
            .iter()
            .filter(|(repo, _)| !i.merged.contains(*repo))
            .map(|(repo, number)| (repo.clone(), number.clone()))
            .collect();
        if let Some(number) = pull
            && let Some(first) = world.repos_of(i).into_iter().next()
        {
            open.insert(first, number.clone());
        }
        open.extend(pulls.iter().map(|(r, n)| (r.clone(), n.clone())));
        if open.is_empty() {
            return Outcome::Done {
                events: vec![event.clone()],
                effects: Vec::new(),
            };
        }
        let mut wanted = Vec::new();
        for (project, number) in open {
            match self.host_for(world, &project) {
                Ok(route) => wanted.push((route, project, number)),
                Err(e) => return Outcome::Failed(format!("{issue}: {e}")),
            }
        }
        let (event, lost) = (event.clone(), event.clone());
        let submission = (i.stage, i.preparation.sequence);
        Outcome::later(Work::blocking_or(
            move || {
                let found = read_touched(&copies, wanted);
                ReadyChecked {
                    submission,
                    event,
                    found,
                }
            },
            move |why| ReadyChecked {
                submission,
                event: lost,
                found: Err(why),
            },
        ))
    }
}

/// Eval cases ([`temet_work_core::cases`]): listing a project's merged issues,
/// and reading a case's merged pull request and its change.
impl CodeHosts {
    /// Lists the merged issues of `project` for its cases, away from the loop.
    /// One already being listed, or one whose last listing failed less than
    /// [`LIST_RETRY_AFTER`] ago, starts nothing.
    fn list_cases(
        &mut self,
        world: &World,
        project: &ProjectId,
        since_ms: Option<u64>,
        now_ms: u64,
    ) -> Outcome {
        if self.listing.contains(project) {
            return Outcome::done();
        }
        if self
            .list_failed
            .get(project)
            .is_some_and(|at| now_ms < at.saturating_add(millis(LIST_RETRY_AFTER)))
        {
            return Outcome::done();
        }
        let (host, _, name) = match self.host_for(world, project) {
            Ok(route) => route,
            Err(e) => {
                self.list_failed.insert(project.clone(), now_ms);
                return Outcome::Failed(format!(
                    "the merged issues of {project} were not listed: {e}"
                ));
            }
        };
        self.listing.insert(project.clone());
        let (project, lost) = (project.clone(), project.clone());
        Outcome::later(work(
            host.blocks(),
            async move {
                let closers = host.merged_closers(&name, since_ms).await;
                CasesRead {
                    project,
                    at_ms: now_ms,
                    closers,
                }
            },
            move |why| CasesRead {
                project: lost,
                at_ms: now_ms,
                closers: Err(CodeHostError::Other(why)),
            },
        ))
    }

    /// Takes in a listing: the issues it found, grouped by issue; none from a code host
    /// that cannot say. A listing that failed is not asked for again before
    /// [`LIST_RETRY_AFTER`].
    fn cases_read(&mut self, read: CasesRead, now_ms: u64) -> Outcome {
        let CasesRead {
            project,
            at_ms,
            closers,
        } = read;
        self.listing.remove(&project);
        let listed = match closers {
            Ok(closers) => by_issue(closers),
            Err(e) if is_not_offered(&e) => Vec::new(),
            Err(e) => {
                self.list_failed.insert(project.clone(), now_ms);
                return Outcome::Failed(format!(
                    "the merged issues of {project} were not listed: {e}"
                ));
            }
        };
        self.list_failed.remove(&project);
        Outcome::Done {
            events: vec![Event::CasesListed {
                project,
                at_ms,
                listed,
            }],
            effects: Vec::new(),
        }
    }

    /// Reads case `key` of `project`: its merged pull request `pull` from the code host,
    /// then its change from the shared copy, away from the loop. A case with no pull
    /// request is refused at once; one already being read starts nothing.
    fn find_case(
        &mut self,
        world: &World,
        project: &ProjectId,
        key: &str,
        pull: Option<&str>,
    ) -> Outcome {
        use temet_work_core::cases::Refusal;
        let Some(pull) = pull else {
            return case_refused(project, key, Refusal::NoMergedPull);
        };
        let wanted = (project.clone(), key.to_string());
        if self.finding.contains(&wanted) {
            return Outcome::done();
        }
        let route = match self.host_for(world, project) {
            Ok(route) => route,
            Err(why) => return case_refused(project, key, Refusal::Unreadable { why }),
        };
        self.finding.insert(wanted);
        let host = Arc::clone(&route.0);
        let (project, key, pull) = (project.clone(), key.to_string(), pull.to_string());
        let (lost_project, lost_key, lost_pull) = (project.clone(), key.clone(), pull.clone());
        Outcome::later(work(
            host.blocks(),
            async move {
                let merged = route.0.merged_pull(&route.2, &pull).await;
                let at = repo_of(&route, &project).map(|repo| read::Pull {
                    repo,
                    head: route.0.pull_ref(&pull),
                    number: pull.clone(),
                });
                CasePulled {
                    project,
                    key,
                    pull,
                    at,
                    merged,
                }
            },
            move |why| CasePulled {
                project: lost_project,
                key: lost_key,
                pull: lost_pull,
                at: Err(why.clone()),
                merged: Err(CodeHostError::Other(why)),
            },
        ))
    }

    /// Takes in what the code host said of a case's pull request, and reads
    /// its change from the shared copy next.
    fn case_pulled(&mut self, pulled: CasePulled) -> Outcome {
        use temet_work_core::cases::Refusal;
        let CasePulled {
            project,
            key,
            pull,
            at,
            merged,
        } = pulled;
        let refused = |this: &mut Self, refusal| {
            this.finding.remove(&(project.clone(), key.clone()));
            case_refused(&project, &key, refusal)
        };
        let merged = match merged {
            Ok(merged) => merged,
            Err(e) if is_not_offered(&e) => {
                return refused(
                    self,
                    Refusal::NotOffered {
                        what: NOT_OFFERED.to_string(),
                    },
                );
            }
            Err(e) => {
                return refused(
                    self,
                    Refusal::Unreadable {
                        why: format!("pull request {pull}: {e}"),
                    },
                );
            }
        };
        let at = match at {
            Ok(at) => at,
            Err(why) => return refused(self, Refusal::Unreadable { why }),
        };
        let copies = match self.shared_copies() {
            Ok(copies) => copies,
            Err(why) => return refused(self, Refusal::Unreadable { why }),
        };
        let (lost_project, lost_key) = (project.clone(), key.clone());
        Outcome::later(Work::blocking_or(
            move || {
                let read = read::merged_change(
                    &copies,
                    &at,
                    &merged.head,
                    &merged.merge,
                    temet_work_core::cases::DIFF_BYTES,
                );
                let (found, diff) = match read {
                    Ok(change) => (
                        Ok(temet_work_core::cases::Found {
                            pull,
                            pull_ref: at.head.clone(),
                            head: change.head,
                            merge: merged.merge,
                            base: change.base,
                            tests: change.tests,
                            merged_ms: merged.merged_ms,
                        }),
                        change.diff,
                    ),
                    Err(refusal) => (Err(refusal), String::new()),
                };
                CaseRead {
                    project,
                    key,
                    found,
                    diff,
                }
            },
            move |why| CaseRead {
                project: lost_project,
                key: lost_key,
                found: Err(Refusal::Unreadable { why }),
                diff: String::new(),
            },
        ))
    }

    /// Takes in a case's change: what was found, with its diff for the store
    /// to keep, or why it is refused.
    fn case_read(&mut self, read: CaseRead) -> Outcome {
        let CaseRead {
            project,
            key,
            found,
            diff,
        } = read;
        self.finding.remove(&(project.clone(), key.clone()));
        match found {
            Ok(found) => Outcome::Done {
                events: vec![Event::CaseFound {
                    project: project.clone(),
                    key: key.clone(),
                    found,
                }],
                effects: vec![Effect::KeepCaseBody {
                    project,
                    key,
                    diff: Some(diff),
                    text: None,
                }],
            },
            Err(refusal) => case_refused(&project, &key, refusal),
        }
    }
}

/// Takes in what reading a ready's pull requests found: the event it leads
/// to, when none changes a file under `.temet-work/` and the issue is still
/// being worked on; else why it is refused.
fn ready_checked(world: &World, checked: ReadyChecked) -> Outcome {
    let ReadyChecked {
        submission,
        event,
        found,
    } = checked;
    let Event::PullRequestReady { issue, .. } = &event else {
        return Outcome::done();
    };
    let issue = issue.clone();
    let found = match found {
        Ok(found) => found,
        Err(e) => {
            return Outcome::Failed(format!(
                "{issue}: its pull requests' change could not be read to check it: {e}; run \
                 ready again"
            ));
        }
    };
    let touching: Vec<&Touched> = found.iter().filter(|t| !t.files.is_empty()).collect();
    if !touching.is_empty() {
        return Outcome::Failed(config_refusal(&touching));
    }
    if let Some(i) = world.issues.get(&issue)
        && (i.preparation.pending() || (i.stage, i.preparation.sequence) != submission)
    {
        return Outcome::Failed(format!(
            "{issue} changed while checking ready. Check its current stage before submitting again"
        ));
    }
    let event = with_tests(world, event, &found);
    let mut events = vec![event];
    for t in found
        .iter()
        .filter(|t| t.paths.is_none() && !t.head.is_empty())
    {
        if world
            .issues
            .get(&issue)
            .is_some_and(|i| world.repos_of(i).first() != Some(&t.project))
        {
            events.push(Event::PullHead {
                issue: issue.clone(),
                repo: t.project.clone(),
                number: t.number.clone(),
                head: t.head.clone(),
            });
        }
    }
    match world.issues.get(&issue).map(|i| i.stage) {
        Some(Stage::Working | Stage::Fixing { .. }) => Outcome::Done {
            events,
            effects: Vec::new(),
        },
        Some(now) => Outcome::Failed(format!(
            "{issue} is {}, not being worked on",
            temet_work_core::text::stage(now)
        )),
        None => Outcome::Failed(format!("there is no issue {issue}")),
    }
}

/// `event`, a ready, with what its pull requests' changes do to their tests ([`ReadyTests`]), in
/// merge order, and the merge base and head of the first repository's pull request for the plan's
/// bug test; none when that repository has no open pull request read.
fn with_tests(world: &World, event: Event, found: &[Touched]) -> Event {
    let Event::PullRequestReady {
        issue,
        pull,
        pulls,
        replies,
        ..
    } = event
    else {
        return event;
    };
    let repos = world
        .issues
        .get(&issue)
        .map(|i| world.repos_of(i))
        .unwrap_or_default();
    let place = |t: &&Touched| {
        repos
            .iter()
            .position(|r| *r == t.project)
            .unwrap_or(usize::MAX)
    };
    let mut ordered: Vec<&Touched> = found.iter().collect();
    ordered.sort_by_key(place);
    let first = ordered
        .first()
        .filter(|t| repos.first() == Some(&t.project));
    let mut preparation = world
        .before_review(&issue, !found.is_empty())
        .map(|t| t.preparation)
        .unwrap_or_default();
    for job in &mut preparation {
        if let Some(pull) = found.iter().find(|t| t.project == job.repo) {
            job.head.clone_from(&pull.head);
        }
    }
    let tests = ReadyTests {
        paths: ordered
            .iter()
            .filter_map(|t| {
                Some(temet_work_core::history::Paths {
                    repo: t.project.clone(),
                    pull: t.number.clone(),
                    head: t.head.clone(),
                    files: t.paths.clone()?,
                })
            })
            .collect(),
        preparation,
        size: ordered.iter().filter_map(|t| t.size.clone()).collect(),
        changes: ordered
            .iter()
            .flat_map(|t| t.tests.iter().cloned())
            .collect(),
        base: first.map(|t| t.base.clone()).unwrap_or_default(),
        head: first.map(|t| t.head.clone()).unwrap_or_default(),
    };
    Event::PullRequestReady {
        issue,
        pull,
        pulls,
        replies,
        tests: Some(tests),
    }
}

/// Whether the part reads an issue's pull requests: in review, and while an
/// issue merging by a person waits for them to merge ([`World::person_merges`]).
fn reads_pulls(world: &World, i: &Issue) -> bool {
    if !world.decides(&temet_work_core::Stream::Issue(i.id.clone())) {
        return false;
    }
    if let Some(job) = i.pending_command() {
        return !job.pre && !i.pulls.is_empty();
    }
    world.observes_waiting_review(i)
        || world.observes_waiting_merge(i)
        || matches!(i.stage, Stage::InReview { .. } | Stage::Arbitration { .. })
        || (i.stage == Stage::Merging
            && world.person_merges(&i.id)
            && i.pulls.keys().any(|p| !i.merged.contains(p)))
}

const READ_BRANCHES_AGAIN_MS: u64 = 60_000;

struct BranchesRead((IssueId, ProjectId), Result<IssueBranches, CodeHostError>);

fn branches_read((issue, project): (IssueId, ProjectId), branches: IssueBranches) -> Outcome {
    Outcome::Done {
        events: vec![Event::IssueBranchesRead {
            issue,
            project,
            pulls: branches.pulls,
            linked: branches.linked,
        }],
        effects: vec![],
    }
}

impl Part for CodeHosts {
    fn tidy_sources(
        &self,
        world: &World,
        request: &temet_work_core::tidy::Request,
    ) -> Option<temet_work_core::tidy::Checks> {
        Some(self.check_sources(world, request))
    }

    fn observations(&mut self) -> Vec<temet_work_core::unheld::Observation> {
        self.seen.take()
    }

    fn id(&self) -> &'static str {
        "codehost"
    }

    fn reads_issue_branches(&self) -> bool {
        true
    }

    fn reloaded(&mut self, before: &World, after: &World) {
        self.merging.retain(|id| {
            before
                .issues
                .get(id)
                .and_then(|i| i.selection.issued.as_ref())
                == after
                    .issues
                    .get(id)
                    .and_then(|i| i.selection.issued.as_ref())
        });
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        let waiting: Vec<&Issue> = world
            .issues
            .values()
            .filter(|i| reads_pulls(world, i) && !i.pulls.is_empty())
            .collect();
        let still_waiting = |id: &IssueId| waiting.iter().any(|w| &w.id == id);
        self.errors.retain(|id, _| still_waiting(id));
        self.read_retries.retain(|id, _| still_waiting(id));
        self.no_run.retain(|(id, ..), _| still_waiting(id));
        let mut events = self.hear(world, &waiting, now_ms);
        let connected = &self.connected;
        self.held
            .retain(|(repo, _), h| still_waiting(&h.issue) || connected.contains(repo));
        self.pending.retain(|id| still_waiting(id));
        self.reviewed.retain(|id, _| still_waiting(id));
        self.base_moved.retain(|id| still_waiting(id));
        self.recheck.retain(|id, _| still_waiting(id));
        let mut work = Vec::new();
        self.drain_changes(world, &mut events, &mut work);
        let mut next_ms: Option<u64> = None;
        self.branches_failed.retain(|(issue, project), (_, at)| {
            let needed = world
                .issues
                .get(issue)
                .is_some_and(|i| i.stage != Stage::Done && !i.branches_checked.contains(project));
            if needed && *at > now_ms {
                next_ms = Some(next_ms.map_or(*at, |n| n.min(*at)));
            }
            needed
        });
        for i in waiting {
            let issue = i.id.clone();
            if self.reading.contains(&issue) {
                continue;
            }
            let recheck = self.recheck.get(&issue).copied();
            let rechecked = recheck.is_some_and(|at| now_ms >= at);
            let woken = self.pending.contains(&issue) || rechecked;
            let quiet = !self.errors.contains_key(&issue)
                && !self.no_run.iter().any(|((id, repo, _), again)| {
                    *id == issue && (!*again || !world.repo_flag(id, repo, "ci"))
                })
                && i.pulls
                    .keys()
                    .filter(|repo| !i.merged.contains(*repo))
                    .all(|repo| {
                        self.connected.contains(repo) && !i.preparation.awaiting_head(repo)
                    });
            let preparing = i.preparing().is_some();
            let reported = i.checks_ok.is_some() && !passive(world, i);
            let changed = match self.reviewed.get_mut(&issue) {
                None => true,
                Some((round, pulls, was, preparing_before)) => {
                    let again = (*was && !reported) || (*preparing_before && !preparing);
                    *was = reported;
                    *preparing_before = preparing;
                    *round != i.round || *pulls != i.pulls || again
                }
            };
            let every = self
                .every_ms
                .unwrap_or_else(|| world.setting_number(&issue, None, "ci_every") * 1000);
            if changed {
                self.read_retries.remove(&issue);
            }
            if !woken && !changed {
                if quiet && !changed {
                    if let Some(at) = recheck {
                        next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
                    }
                    continue;
                }
                if !quiet
                    && let Some(at) = self
                        .read_retries
                        .get(&issue)
                        .map(|(_, at)| *at)
                        .or_else(|| self.read_at.get(&issue).map(|at| at.saturating_add(every)))
                    && now_ms < at
                {
                    next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
                    continue;
                }
            }
            self.reviewed.insert(
                issue.clone(),
                (i.round, i.pulls.clone(), reported, preparing),
            );
            self.pending.remove(&issue);
            self.read_at.insert(issue.clone(), now_ms);
            let next = (now_ms + every).max(now_ms + 1);
            if self.base_moved.remove(&issue) {
                self.recheck.insert(issue.clone(), next);
            } else if rechecked {
                self.recheck.remove(&issue);
            }
            let active = i.flow.is_some()
                && matches!(i.stage, Stage::InReview { .. } | Stage::Arbitration { .. });
            let mut reads = Vec::new();
            let mut missing = None;
            for repo in world.repos_of(i) {
                let Some(number) = i.pulls.get(&repo).filter(|_| !i.merged.contains(&repo)) else {
                    continue;
                };
                let needs_ci = active
                    && i.selection.readiness.get(&repo).is_none_or(|obs| {
                        obs.number != *number
                            || i.heads.get(&repo) != Some(&obs.head)
                            || matches!(obs.checks, PullChecks::Unknown | PullChecks::Pending)
                    });
                let ci = (!reported || needs_ci) && i.main_red.is_empty();
                match self.host_for(world, &repo) {
                    Ok(route) => reads.push((repo, number.clone(), route, ci)),
                    Err(e) => {
                        missing = Some(e);
                        break;
                    }
                }
            }
            if let Some(e) = missing {
                self.read_failed(world, issue.clone(), format!("{issue}: {e}"), now_ms);
                let next = self.read_retries[&issue].1;
                next_ms = Some(next_ms.map_or(next, |n| n.min(next)));
                continue;
            }
            self.reading.insert(issue.clone());
            let asked: Vec<(ProjectId, String)> = reads
                .iter()
                .map(|(repo, number, ..)| (repo.clone(), number.clone()))
                .collect();
            let execution = i.selection.merge_execution;
            let input = ReviewInput::of(world, i);
            let lost_input = input.clone();
            let run_repos: BTreeSet<_> = reads
                .iter()
                .filter(|(repo, ..)| {
                    i.stage == Stage::Merging && world.needs_merge_commit(&issue, repo)
                })
                .map(|(repo, ..)| repo.clone())
                .collect();
            let tickets: Vec<_> = reads
                .iter()
                .map(|(_, number, (_, host, name), _)| self.seen.start(host, name, number))
                .collect();
            let mut observations = changes::Reads::start(world, asked.iter().map(|(repo, _)| repo));
            let lost_issue = issue.clone();
            let blocks = reads.iter().any(|(_, _, (host, ..), _)| host.blocks());
            let asks = Arc::clone(&self.ci_asks);
            work.push(self::work(
                blocks,
                async move {
                    let (mut pulls, mut main) = (Vec::new(), BTreeMap::new());
                    let mut merged = Vec::new();
                    for ((repo, number, (host, id, name), ci), ticket) in
                        reads.into_iter().zip(tickets)
                    {
                        let mut pull = host
                            .pull_observed(&name, &number, ci)
                            .await
                            .map(|read| {
                                ticket.read(&read.value);
                                observations.pull(&repo, host.changes(), read)
                            })
                            .map_err(|e| e.to_string());
                        if pull.as_ref().is_ok_and(|p| p.state == PullState::Merged)
                            && run_repos.contains(&repo)
                        {
                            match host.merged_pull(&name, &number).await {
                                Ok(m) if !m.merge.trim().is_empty() => merged.push(Event::Merged {
                                    snapshot: None,
                                    issue: issue.clone(),
                                    repo: Some(repo.clone()),
                                    commit: Some(m.merge),
                                }),
                                Ok(_) => {
                                    pull = Err("merged pull request has no merge commit".into())
                                }
                                Err(e) => pull = Err(e.to_string()),
                            }
                        }
                        let failed = matches!(
                            &pull,
                            Ok(Pull {
                                checks: Some(Checks::Failed { .. }),
                                ..
                            })
                        );
                        if failed && !main.contains_key(&repo) {
                            let key = (id, name.clone(), "main".to_string());
                            let runs = asks
                                .ask(key, || async {
                                    host.main_observed(&name).await.map_err(|e| e.to_string())
                                })
                                .await;
                            main.insert(
                                repo.clone(),
                                runs.map(|read| observations.runs(&repo, read)),
                            );
                        }
                        pulls.push((repo, number, pull));
                    }
                    PullsRead {
                        input,
                        observations,
                        execution,
                        issue,
                        pulls,
                        main,
                        merged,
                    }
                },
                move |why| PullsRead {
                    input: lost_input,
                    observations: changes::Reads::default(),
                    execution,
                    merged: Vec::new(),
                    issue: lost_issue,
                    pulls: asked
                        .into_iter()
                        .map(|(repo, number)| (repo, number, Err(why.clone())))
                        .collect(),
                    main: BTreeMap::new(),
                },
            ));
        }
        let (mains, main_next) = self.read_mains(world, now_ms);
        work.extend(mains);
        let (files, file_next) = self.read_files(world, now_ms);
        work.extend(files);
        let merging = |id: &IssueId| {
            world
                .issues
                .get(id)
                .is_some_and(|i| i.stage == Stage::Merging)
        };
        self.merge_failed.retain(|id, _| merging(id));
        self.main_read
            .retain(|(id, ..), main| merging(id) && !matches!(main.wait, Wait::Passed));
        let offered = |id: &IssueId| {
            !self.merging.contains(id) && world.issues.get(id).is_some_and(|i| world.can_merge(i))
        };
        let left = |at: u64, wait: u64| (at + wait).max(now_ms + 1);
        let retries = self
            .merge_failed
            .iter()
            .filter(|(id, _)| offered(id))
            .map(|(_, (_, at, failures))| left(*at, merge_retry_delay(*failures)));
        let rereads = self
            .main_read
            .iter()
            .filter(|((id, repo, _), main)| {
                offered(id)
                    && !(self.connected.contains(repo)
                        && !main.woken
                        && matches!(main.wait, Wait::Running))
            })
            .map(|((issue, ..), main)| {
                let every = self
                    .every_ms
                    .unwrap_or_else(|| world.setting_number(issue, None, "ci_every") * 1000);
                if main.woken {
                    now_ms + 1
                } else {
                    left(main.at_ms, read_retry_delay(every, main.failures))
                }
            });
        let owed: Vec<u64> = self
            .owed
            .iter()
            .map(|(id, at)| {
                let may = self
                    .caught_up
                    .get(id)
                    .map_or(0, |last| last + self.every_of(world, id));
                (*at).max(may).max(now_ms + 1)
            })
            .collect();
        let next_ms = next_ms
            .into_iter()
            .chain(retries)
            .chain(rereads)
            .chain(owed)
            .chain(main_next)
            .chain(file_next)
            .min();
        let mut due = Due {
            events,
            work,
            next_ms,
        };
        self.reports_due(world, now_ms, &mut due);
        due
    }

    fn schedule_texts(&mut self, read: temet_work_core::schedule_report::TextOf) {
        self.reports.texts = Some(read);
    }

    fn schedule_finder(&self) -> Option<temet_work_core::schedule_report::Finder> {
        Some(self.finder())
    }

    fn claims_changed(&mut self, world: &World) {
        self.reports.claims_changed(world);
    }

    fn wake_with(&mut self, wake: Wake) {
        for channel in self.adapters.iter().filter_map(|a| a.channel.as_ref()) {
            channel.wake_with(wake.clone());
        }
        self.wake = wake;
    }

    fn problem(&self) -> Option<String> {
        let no_run = self.no_run.iter().filter(|(_, again)| **again);
        let problems: Vec<String> =
            self.errors
                .iter()
                .map(|(issue, why)| match self.read_retries.get(issue) {
                    Some((n, at)) if *n > 1 => format!("{why}; read failed {n} time(s), next attempt at {at} ms"),
                    _ => why.clone(),
                })
                .chain(self.branches_failed.iter().map(|((issue, project), (why, at))| format!("{issue}: reading branches in {project} failed: {why}; next attempt at {at} ms")))
                .chain(no_run.map(|((issue, repo, number), _)| {
                    format!(
                        "{issue}: still no CI run on pull request {number} in {repo}; set ci to \
                     false for {repo} if it runs none there"
                    )
                }))
                .chain(self.merge_failed.iter().map(|(issue, (why, at, failures))| format!("{issue}: merge failed {failures} time(s): {why}; next attempt at {} ms", at.saturating_add(merge_retry_delay(*failures)))))
                .chain(self.main_read.iter().filter_map(|((issue, repo, _), main)| match &main.wait {
                    Wait::Stuck(why) if main.failures > 1 => Some(format!("{issue}: reading main CI in {repo} failed {} time(s): {why}; retry delay increases up to thirty minutes", main.failures)),
                    _ => None,
                }))
                .chain(self.main_errors.iter().map(|(repo, why)| {
                    format!("{repo}: the default branch's checks, which hold pull requests, could not be read or run again: {why}")
                }))
                .chain(self.omitted_paths.iter().map(|repo|format!("{repo}: changed file list omitted from merge history because it was too large or not UTF-8")))
                .chain(self.inbox.problems())
                .chain(self.refused.iter().map(|(repo, why)| {
                    format!("{repo}: a delivery on its channel was refused: {why}")
                }))
                .chain(self.files.iter().filter_map(|(project, file)| {
                    let why = file.error.as_ref()?;
                    let suffix = file.retry.filter(|(n, _)| *n > 1).map_or(String::new(), |(n, at)| format!("; read failed {n} time(s), next attempt at {at} ms"));
                    Some(format!(
                        "{project}: its {} at the default branch's head could not be read: {why}{suffix}",
                        temet_work_core::files::File::Project.path()
                    ))
                }))
                .chain(self.files.iter().filter_map(|(project, file)| {
                    let why = file.landing.as_ref()?;
                    Some(format!(
                        "{project}: the pull requests of the commits that landed on its default \
                         branch could not be read: {why}"
                    ))
                }))
                .collect();
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        let note = match note.downcast::<temet_work_core::schedule_report::Ended>() {
            Ok(ended) => return self.reports.settled(*ended, world),
            Err(note) => note,
        };
        let note = match note.downcast::<BranchesRead>() {
            Ok(read) => {
                let BranchesRead(key, result) = *read;
                self.reading_branches.remove(&key);
                self.branches_failed.remove(&key);
                return match result {
                    Ok(branches) => branches_read(key, branches),
                    Err(e) if is_not_offered(&e) => branches_read(key, IssueBranches::default()),
                    Err(e) => {
                        self.branches_failed.insert(
                            key,
                            (e.to_string(), now_ms.saturating_add(READ_BRANCHES_AGAIN_MS)),
                        );
                        Outcome::done()
                    }
                };
            }
            Err(note) => note,
        };
        let note = match note.downcast::<WorkflowRead>() {
            Ok(result) => {
                let WorkflowRead(read, found) = *result;
                return match found.and_then(|texts| {
                    temet_work_core::workflow::finish_role_read(world, &read, texts)
                }) {
                    Ok(events) => Outcome::Done {
                        events,
                        effects: vec![],
                    },
                    Err(why) => Outcome::Failed(why),
                };
            }
            Err(note) => note,
        };
        let note = match note.downcast::<changes::Compared>() {
            Ok(batch) => return self.compared(*batch, world),
            Err(note) => note,
        };
        let note = match note.downcast::<PullsRead>() {
            Ok(read) => {
                let PullsRead {
                    input,
                    observations,
                    execution,
                    issue,
                    pulls,
                    main,
                    merged,
                } = *read;
                self.reading.remove(&issue);
                let observed = observations.finish(world);
                let Some(i) = world.issues.get(&issue).filter(|i| reads_pulls(world, i)) else {
                    return Outcome::Done {
                        events: observed,
                        effects: vec![],
                    };
                };
                if input != ReviewInput::of(world, i) {
                    self.reviewed.remove(&issue);
                    return Outcome::Done {
                        events: observed,
                        effects: vec![],
                    };
                }
                if execution != i.selection.merge_execution || merged.iter().any(|event| {
                    matches!(event, Event::Merged { repo: Some(repo), .. } if i.merged.contains(repo)
                        || !pulls.iter().any(|(p, n, _)| p == repo && i.pulls.get(p) == Some(n)))
                }) {
                    return Outcome::Done { events: observed, effects: Vec::new() };
                }
                let mut merged = merged;
                for event in &mut merged {
                    if let Event::Merged {
                        repo: Some(repo),
                        snapshot,
                        ..
                    } = event
                        && let Some((_, number, Ok(pull))) =
                            pulls.iter().find(|(p, _, _)| p == repo)
                    {
                        *snapshot = Some(Box::new(
                            world.snapshot_merge(i, repo, number, &pull.head, None),
                        ));
                    }
                }
                let i = i.clone();
                return match self.found(world, &i, pulls, &main) {
                    Ok(mut events) => {
                        events.extend(merged);
                        events.extend(observed);
                        self.errors.remove(&issue);
                        self.read_retries.remove(&issue);
                        Outcome::Done {
                            events,
                            effects: Vec::new(),
                        }
                    }
                    Err(e) => {
                        self.read_failed(world, issue.clone(), format!("{issue}: {e}"), now_ms);
                        Outcome::Done {
                            events: observed,
                            effects: vec![],
                        }
                    }
                };
            }
            Err(note) => note,
        };
        let note = match note.downcast::<MainChecksRead>() {
            Ok(read) => return self.main_settled(world, *read, now_ms),
            Err(note) => note,
        };
        let note = match note.downcast::<MainRead>() {
            Ok(read) => {
                let MainRead {
                    attempt,
                    issue,
                    repo,
                    number,
                    checks,
                } = *read;
                self.merging.remove(&issue);
                if world
                    .issues
                    .get(&issue)
                    .is_none_or(|i| i.merge_attempt() != attempt || !world.can_merge(i))
                {
                    return Outcome::done();
                }
                return match self.waited(issue.clone(), repo, number, checks, now_ms) {
                    Some(outcome) => outcome,
                    None => self.merge_next(world, &issue, true, now_ms),
                };
            }
            Err(note) => note,
        };
        let note = match note.downcast::<MergeChecked>() {
            Ok(checked) => {
                let MergeChecked { merge, found } = *checked;
                if !merge.current(world) {
                    self.merging.remove(&merge.issue);
                    return Outcome::done();
                }
                if let Ok(t) = &found
                    && t.paths.is_none()
                {
                    self.omitted_paths.insert(t.project.clone());
                }
                return merge.preflight(Some(found));
            }
            Err(note) => note,
        };
        let note = match note.downcast::<Inspected>() {
            Ok(inspected) => {
                let Inspected(merge, read) = *inspected;
                if !merge.current(world) {
                    self.merging.remove(&merge.issue);
                    return Outcome::done();
                }
                let issued = world.issues[&merge.issue].selection.issued.clone();
                let result = match read {
                    Ok(Inspection::Open(open)) if issued.is_none() => {
                        return merge.issue_write(world.applied, open);
                    }
                    Ok(Inspection::Outstanding | Inspection::Open(_)) => {
                        Err("merge still outstanding on an open pull request".into())
                    }
                    Ok(Inspection::Finished(tried)) => Ok(tried),
                    Err(why) => Err(why),
                };
                return self.finish_merge(world, issued, merge.result(result), now_ms);
            }
            Err(note) => note,
        };
        let note = match note.downcast::<WrittenMerge>() {
            Ok(written) => {
                let WrittenMerge(attempt, result) = *written;
                return self.finish_merge(world, Some(attempt), result, now_ms);
            }
            Err(note) => note,
        };
        let note = match note.downcast::<FileRead>() {
            Ok(read) => return self.file_read(world, *read, now_ms),
            Err(note) => note,
        };
        let note = match note.downcast::<Landing>() {
            Ok(landing) => return self.landed(world, *landing),
            Err(note) => note,
        };
        let note = match note.downcast::<WorkRead>() {
            Ok(read) => return work_read(world, *read),
            Err(note) => note,
        };
        let note = match note.downcast::<CasesRead>() {
            Ok(read) => return self.cases_read(*read, now_ms),
            Err(note) => note,
        };
        let note = match note.downcast::<CasePulled>() {
            Ok(pulled) => return self.case_pulled(*pulled),
            Err(note) => note,
        };
        let note = match note.downcast::<CaseRead>() {
            Ok(read) => return self.case_read(*read),
            Err(note) => note,
        };
        let note = match note.downcast::<handover::HandoverPulled>() {
            Ok(pulled) => return self.handover_pulled(*pulled),
            Err(note) => note,
        };
        let note = match note.downcast::<handover::HandoverDone>() {
            Ok(done) => return self.handover_done(*done),
            Err(note) => note,
        };
        match note.downcast::<ReadyChecked>() {
            Ok(checked) => {
                if let Ok(found) = &checked.found {
                    self.omitted_paths.extend(
                        found
                            .iter()
                            .filter(|t| t.paths.is_none())
                            .map(|t| t.project.clone()),
                    );
                }
                ready_checked(world, *checked)
            }
            Err(_) => Outcome::done(),
        }
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        if let Effect::ReadIssueBranches { issue, project } = effect {
            let key = (issue.clone(), project.clone());
            if world
                .issues
                .get(issue)
                .is_some_and(|i| i.branches_checked.contains(project))
                || self.reading_branches.contains(&key)
                || self
                    .branches_failed
                    .get(&key)
                    .is_some_and(|(_, at)| now_ms < *at)
            {
                return Outcome::done();
            }
            let Ok((host, _, repo)) = self.host_for(world, project) else {
                return branches_read(key, IssueBranches::default());
            };
            if project != &issue.project || repo.is_empty() {
                return branches_read(key, IssueBranches::default());
            }
            self.reading_branches.insert(key.clone());
            let lost = key.clone();
            return Outcome::later(work(
                host.blocks(),
                async move {
                    let branches = host.linked_branches(&repo, &key.0.key).await;
                    BranchesRead(key, branches)
                },
                move |why| BranchesRead(lost, Err(CodeHostError::Other(why))),
            ));
        }
        if let Effect::CheckWorkflow(read) = effect {
            let project = &read.issue.project;
            let setup = self.shared_copies().and_then(|copies| {
                let route = self.host_for(world, project)?;
                Ok((copies, repo_of(&route, project)?))
            });
            let (copies, repo) = match setup {
                Ok(pair) => pair,
                Err(why) => return Outcome::Failed(why),
            };
            let (read, lost) = (read.clone(), read.clone());
            return Outcome::later(Work::blocking_or(
                move || {
                    let found = read::workflow_agents(copies, repo, &read);
                    WorkflowRead(read, found)
                },
                move |why| WorkflowRead(lost, Err(why)),
            ));
        }
        if let Effect::CheckReady { event } = effect {
            return self.check_ready(world, event);
        }
        if let Effect::ReadWork {
            subject,
            project,
            commit,
            rules,
        } = effect
        {
            return self.read_work(world, subject, project, commit, rules);
        }
        if let Effect::ListCases { project, since_ms } = effect {
            return self.list_cases(world, project, *since_ms, now_ms);
        }
        if let Effect::FindCase { project, key, pull } = effect {
            return self.find_case(world, project, key, pull.as_deref());
        }
        if let Effect::ReadHandover {
            issue,
            from,
            since_ms,
            asks,
        } = effect
        {
            return self.read_handover(world, issue, from, *since_ms, asks);
        }
        let Effect::Merge { issue } = effect else {
            return Outcome::NotMine;
        };
        if self.merging.contains(issue) || !world.acts_on(effect) {
            return Outcome::done();
        }
        self.merge_next(world, issue, false, now_ms)
    }

    fn gather(
        &self,
        world: &World,
        request: &temet_work_core::prompt::Request,
    ) -> Option<temet_work_core::prompt::Read> {
        let copies = self.shared_copies();
        let request = request.clone();
        let wanted: Vec<_> = pulls_in_order(world, world.issues.get(&request.issue)?)
            .into_iter()
            .map(|(project, number)| {
                let route = self.host_for(world, &project);
                (project, number, route)
            })
            .collect();
        Some(Box::new(move || {
            wanted
                .into_iter()
                .map(|(project, number, route)| {
                    let read = || {
                        let route = route?;
                        let repo = repo_of(&route, &project)?;
                        let head = route.0.pull_ref(&number);
                        read::gather(
                            copies.as_ref().map_err(Clone::clone)?,
                            &read::Pull { repo, number, head },
                            &request,
                        )
                    };
                    read().unwrap_or_else(|why| request.failed(&project, &why))
                })
                .collect()
        }))
    }

    /// A pull request's change, a file, a search, or CI's results. The first
    /// three read the shared copy away from the daemon's loop.
    fn read(&mut self, world: &World, command: &Command) -> Option<Result<Answer, String>> {
        command.reads_code().then(|| self.answer(world, command))
    }

    /// Where each project's code is, from the code host it names.
    fn addresses(&self, world: &World) -> BTreeMap<ProjectId, Addresses> {
        world
            .projects
            .values()
            .filter_map(|p| {
                let host = self.adapters.iter().find(|a| a.id == p.code_host)?;
                let code = host.address(&p.repo)?;
                Some((
                    p.id.clone(),
                    Addresses {
                        issues: None,
                        code: Some(code),
                        issue: None,
                        pull: host.pull_address(&p.repo),
                    },
                ))
            })
            .collect()
    }

    /// The address git clones each project's repository from, from the code
    /// host it names: a work folder whose checkout is missing is cloned from it.
    fn clone_addresses(&self, world: &World) -> BTreeMap<ProjectId, String> {
        world
            .projects
            .values()
            .filter_map(|p| {
                let host = self.adapters.iter().find(|a| a.id == p.code_host)?;
                Some((p.id.clone(), host.clone_address(&p.repo)?))
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "../tests/common/merge.rs"]
mod merge_fixture;

#[cfg(test)]
mod tests {
    use temet_work_core::Commands as _;

    use super::merge_fixture::carry_out_here;
    use super::*;
    use temet_work_core::host::due_here;
    use temet_work_core::ids::ProjectId;
    use temet_work_core::settings::{Scope, Value};

    /// The work loop's reports apart from the project's persisted read baselines.
    fn work_reports(part: &mut dyn Part, world: &World, at: u64) -> temet_work_core::Reported {
        let mut polled = due_here(part, world, at);
        polled
            .events
            .retain(|event| !matches!(event, Event::RepositoryObserved { .. }));
        polled
    }

    fn pull(number: &str, checks: Checks) -> Pull {
        Pull {
            title: None,
            base: None,
            number: number.into(),
            state: PullState::Open,
            checks: Some(checks),
            conflicting: false,
            draft: false,
            from_fork: false,
            branch: String::new(),
            head: String::new(),
            runs: None,
        }
    }

    fn fake() -> FakeCodeHost {
        FakeCodeHost {
            pulls: vec![
                ("city/ankh".into(), pull("57", Checks::Passed)),
                ("city/ankh".into(), pull("58", Checks::Pending)),
                (
                    "city/ankh".into(),
                    pull(
                        "59",
                        Checks::Failed {
                            failing: vec!["rust".into()],
                        },
                    ),
                ),
            ],
            ..Default::default()
        }
    }

    /// A world where ankh#1, #2 and #3 are in review with pull requests 57, 58 and 59.
    fn in_review() -> World {
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        });
        for (key, number) in [("1", "57"), ("2", "58"), ("3", "59")] {
            let issue = IssueId::new("ankh", key);
            w.apply(&Event::IssueSynced {
                labels: None,
                issue: issue.clone(),
                title: format!("issue {key}"),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
            if let Some(i) = w.issues.get_mut(&issue) {
                i.stage = Stage::InReview { round: 1 };
                i.pulls.insert(ProjectId::new("ankh"), number.into());
            }
        }
        w
    }

    #[test]
    fn reads_issue_branches_once_and_backs_off_on_error() {
        let mut world = in_review();
        let host = fake();
        let answers = host.linked.clone();
        let asked = host.linked_asked.clone();
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        assert!(part.reads_issue_branches());
        let issue = IssueId::new("ankh", "1");
        let project = issue.project.clone();
        let key = ("city/ankh".to_string(), issue.key.clone());
        let read = Effect::ReadIssueBranches {
            issue: issue.clone(),
            project: project.clone(),
        };
        answers
            .lock()
            .unwrap()
            .insert(key.clone(), Err(CodeHostError::Other("busy".into())));
        let Outcome::Later { work, .. } = part.carry_out(&read, &world, 0) else {
            panic!("no read")
        };
        assert_eq!(part.carry_out(&read, &world, 0), Outcome::done());
        assert_eq!(part.settled(work.wait(), &world, 0), Outcome::done());
        assert!(part.problem().unwrap().contains("busy"));
        assert_eq!(
            carry_out_here(&mut part, &read, &world, READ_BRANCHES_AGAIN_MS - 1),
            Outcome::done()
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
        let branches = IssueBranches {
            pulls: vec!["vimes/lamps".into()],
            linked: vec!["carrot/watch".into()],
        };
        answers
            .lock()
            .unwrap()
            .insert(key.clone(), Ok(branches.clone()));
        let event = Event::IssueBranchesRead {
            issue: issue.clone(),
            project: project.clone(),
            pulls: branches.pulls,
            linked: branches.linked,
        };
        assert_eq!(
            carry_out_here(&mut part, &read, &world, READ_BRANCHES_AGAIN_MS),
            Outcome::Done {
                events: vec![event.clone()],
                effects: vec![]
            }
        );
        assert!(part.problem().is_none());
        world.apply(&event);
        assert_eq!(
            carry_out_here(&mut part, &read, &world, 2 * READ_BRANCHES_AGAIN_MS),
            Outcome::done()
        );
        assert_eq!(*asked.lock().unwrap(), [key.clone(), key]);
        let issue = IssueId::new("ankh", "2");
        let read = Effect::ReadIssueBranches {
            issue: issue.clone(),
            project: project.clone(),
        };
        assert_eq!(
            carry_out_here(&mut part, &read, &world, 0),
            Outcome::Done {
                events: vec![Event::IssueBranchesRead {
                    issue,
                    project,
                    pulls: vec![],
                    linked: vec![]
                }],
                effects: vec![]
            }
        );
        assert_eq!(asked.lock().unwrap().len(), 3);
    }

    /// A code host whose every `pull` waits until `wanted` are in flight at
    /// once: reads that held one lock for the service would never all start.
    struct Together {
        wanted: usize,
        in_flight: Mutex<(usize, Vec<std::task::Waker>)>,
    }

    impl CodeHost for Together {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn pull<'a>(&'a self, _repo: &'a str, number: &'a str, ci: bool) -> Call<'a, Pull> {
            {
                let mut f = self.in_flight.lock().expect("in flight");
                f.0 += 1;
                for w in f.1.drain(..) {
                    w.wake();
                }
            }
            Box::pin(async move {
                std::future::poll_fn(|cx| {
                    let mut f = self.in_flight.lock().expect("in flight");
                    if f.0 >= self.wanted {
                        std::task::Poll::Ready(())
                    } else {
                        f.1.push(cx.waker().clone());
                        std::task::Poll::Pending
                    }
                })
                .await;
                let mut p = pull(number, Checks::Passed);
                if !ci {
                    p.checks = None;
                }
                Ok(p)
            })
        }
        fn merge<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
            _: &'a str,
            _: Option<&'a str>,
        ) -> Call<'a, ()> {
            Box::pin(std::future::ready(Ok(())))
        }
        fn main_pipeline<'a>(&'a self, _: &'a str, _: &'a str) -> Call<'a, Checks> {
            Box::pin(std::future::ready(Ok(Checks::Passed)))
        }
        fn pull_of_commit<'a>(&'a self, _: &'a str, _: &'a str) -> Call<'a, Option<PullOfCommit>> {
            Box::pin(std::future::ready(Ok(None)))
        }
        fn address(&self, repo: &str) -> Option<String> {
            Some(format!("https://fake.example.com/{repo}"))
        }
        fn clone_address(&self, _: &str) -> Option<String> {
            None
        }
        fn pull_ref(&self, number: &str) -> String {
            format!("refs/pull/{number}/head")
        }
        fn ci<'a>(&'a self, _: &'a str, _: &'a str) -> Call<'a, Vec<CheckRun>> {
            Box::pin(std::future::ready(Ok(Vec::new())))
        }
    }

    #[test]
    fn reads_of_one_code_host_run_side_by_side_as_futures() {
        let w = in_review();
        let mut part = CodeHosts::default();
        part.add_async(Arc::new(Together {
            wanted: 3,
            in_flight: Mutex::default(),
        }));
        let due = part.due(&w, 0);
        assert_eq!(due.work.len(), 3, "one read for each issue in review");
        assert!(
            due.work.iter().all(|w| matches!(w, Work::Future(_))),
            "on the runtime, not on threads of the pool"
        );
        let (done, ended) = std::sync::mpsc::channel();
        for work in due.work {
            let done = done.clone();
            std::thread::spawn(move || done.send(work.wait()).expect("send"));
        }
        for _ in 0..3 {
            let note = ended
                .recv_timeout(Duration::from_secs(1))
                .expect("every read ends");
            assert!(matches!(part.settled(note, &w, 0), Outcome::Done { .. }));
        }
    }

    #[test]
    fn a_ci_ask_is_answered_from_the_checks_the_review_read_holds_with_their_logs() {
        let w = in_review();
        let mut host = fake();
        host.gives_runs = true;
        host.runs.push((
            "city/ankh".into(),
            "59".into(),
            vec![CheckRun {
                name: "rust".into(),
                state: RunState::Failed,
                log: Some("test clock::strikes_thirteen ... FAILED".into()),
                summary: String::new(),
                address: None,
            }],
        ));
        let (asked, logs) = (Arc::clone(&host.ci_asked), Arc::clone(&host.logs_asked));
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        due_here(&mut part, &w, 0);
        part.connected.insert(ProjectId::new("ankh"));
        let ci = Command::Ci {
            json: false,
            issue: IssueId::new("ankh", "3"),
        };
        let text = part
            .read(&w, &ci)
            .expect("ci")
            .and_then(Answer::wait)
            .expect("an answer");
        assert!(
            text.contains("strikes_thirteen"),
            "the failing check's log: {text}"
        );
        assert!(
            asked.lock().expect("asked").is_empty(),
            "no ci asked of the host"
        );
        assert_eq!(*logs.lock().expect("logs"), [("city/ankh".to_string(), 1)]);

        part.connected.remove(&ProjectId::new("ankh"));
        part.read(&w, &ci)
            .expect("ci")
            .and_then(Answer::wait)
            .expect("an answer");
        assert_eq!(asked.lock().expect("asked").len(), 1, "asked of the host");
    }

    #[test]
    fn a_failed_merge_and_a_main_read_keep_the_hosts_time() {
        let mut part = CodeHosts::default();
        let issue = IssueId::new("ankh", "1");
        assert!(
            part.waited(
                issue.clone(),
                ProjectId::new("ankh"),
                "57".into(),
                Ok(Checks::Pending),
                7_000
            )
            .is_some()
        );
        let main = part.main_read.values().next().expect("held");
        assert_eq!(main.at_ms, 7_000);
        let tried = MergeTried {
            execution: 0,
            issue: issue.clone(),
            repo: ProjectId::new("ankh"),
            number: "57".into(),
            tried: Err("the clacks are down".into()),
        };
        let _ = part.merge_tried(&World::default(), tried, 9_000);
        assert_eq!(
            part.merge_failed.get(&issue).map(|(_, at, _)| *at),
            Some(9_000)
        );
    }

    #[test]
    fn rebased_from_head_cannot_release_the_review() {
        use temet_work_core::stage_check::{Action, Job, ResultOf, Update};
        let mut w = in_review();
        let id = IssueId::new("ankh", "1");
        let repo = id.project.clone();
        w.issues.retain(|key, _| key == &id);
        w.issues.get_mut(&id).unwrap().stage = Stage::Working;
        let ready = Event::PullRequestReady {
            issue: id.clone(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: vec![],
            tests: Some(ReadyTests {
                paths: Default::default(),
                preparation: vec![Job {
                    head: "cafe".into(),
                    repo: repo.clone(),
                    action: Action::Rebase {
                        branch: "issue-1".into(),
                    },
                }],
                changes: vec![],
                size: vec![],
                base: "abcd".into(),
                head: "cafe".into(),
            }),
        };
        w.apply(&ready);
        let mut host = fake();
        host.pulls[0].1.head = "cafe".into();
        host.pulls[0].1.branch = "issue-1".into();
        let reads = Arc::clone(&host.reads);
        let mut polling = CodeHosts::default();
        polling.add(Box::new(host));
        let due = due_here(&mut polling, &w, 0);
        assert!(matches!(
            due.events.as_slice(),
            [Event::PullBranch { .. }, Event::RepositoryObserved { project, .. }] if project == &repo
        ));
        for event in &due.events {
            w.apply(event);
        }
        assert_eq!(reads_of(&reads), asked(&[("57", true)]));
        let mut failed = w.clone();
        failed.apply(&Event::ReviewWorkFinished {
            issue: id.clone(),
            repo: repo.clone(),
            sequence: failed.issues[&id].preparation.sequence,
            result: Box::new(ResultOf::Dirty {
                reason: "commit your changes".into(),
            }),
        });
        assert!(matches!(
            ready_checked(
                &failed,
                ReadyChecked {
                    event: ready,
                    submission: (Stage::Working, 0),
                    found: Ok(vec![]),
                }
            ),
            Outcome::Failed(_)
        ));
        w.apply(&Event::ReviewWorkFinished {
            issue: id.clone(),
            repo: repo.clone(),
            sequence: w.issues[&id].preparation.sequence,
            result: Box::new(ResultOf::Updated(Update {
                head: "feed".into(),
                previous: "cafe".into(),
                base: "face".into(),
                ..Default::default()
            })),
        });
        assert!(due_here(&mut polling, &w, 1).events.is_empty());
        assert_eq!(reads_of(&reads), asked(&[("57", true)]));
        assert!(due_here(&mut polling, &w, 2).events.is_empty());
        assert!(reads_of(&reads).is_empty());
        let mut part = CodeHosts::default();
        let mut read = |w: &World, head: &str| {
            let mut p = pull("57", Checks::Passed);
            p.head = head.into();
            part.found(
                w,
                &w.issues[&id],
                vec![(repo.clone(), "57".into(), Ok(p))],
                &BTreeMap::new(),
            )
            .unwrap()
        };
        assert!(read(&w, "cafe").is_empty());
        let events = read(&w, "feed");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::ChecksFinished { passed: true, .. })),
            "{events:?}"
        );
        for e in &events {
            w.apply(e);
        }
        assert!(!w.issues[&id].preparation.awaiting_head(&repo));
        assert!(read(&w, "feed").is_empty());
    }

    #[test]
    fn a_command_with_a_pull_keeps_reading_it_and_an_earlier_command_reads_nothing() {
        use temet_work_core::{flow::Run, ids::MachineId, stage_run::Pending};
        let mut w = in_review();
        for i in w.issues.values_mut() {
            let pre = i.id == IssueId::new("ankh", "2");
            if pre {
                i.pulls.clear();
                i.stage = Stage::Refining;
            }
            i.flow.get_or_insert_with(Default::default).command = Some(Pending {
                stage: "integration".into(),
                run: Run {
                    command: "make".into(),
                    on: MachineId::new("morpork"),
                    check: None,
                    timeout_minutes: 20,
                },
                pre,
                step: Some(1),
                head: None,
                problem: None,
            });
        }
        let mut host = fake();
        host.pulls[0].1.head = "cafe".into();
        host.pulls[2].1.state = PullState::Closed;
        let calls = host.reads.clone();
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let read = due_here(&mut part, &w, 0);
        assert!(read.problem.is_none());
        assert!(read.events.iter().any(
            |e| matches!(e,Event::ChecksFinished{issue,..} if issue == &IssueId::new("ankh","1"))
        ));
        assert!(read.events.iter().any(|e| matches!(e, Event::PullHead { number, head, .. } if number == "57" && head == "cafe")));
        assert!(
            read.events
                .iter()
                .any(|e| matches!(e, Event::PullClosed { number, .. } if number == "59"))
        );
        due_here(&mut part, &w, 1);
        assert_eq!(reads_of(&calls), asked(&[("57", true), ("59", true)]));
    }

    #[test]
    fn reports_finished_ci_once_per_read_and_waits_on_running_ci() {
        let w = in_review();
        let mut part = CodeHosts::default();
        part.add(Box::new(fake()));
        let polled = work_reports(&mut part, &w, 0);
        assert_eq!(polled.problem, None);
        assert_eq!(
            polled.events,
            vec![
                Event::ChecksFinished {
                    issue: IssueId::new("ankh", "1"),
                    passed: true,
                    failing: vec![],
                    on_main: Vec::new(),
                },
                Event::ChecksFinished {
                    issue: IssueId::new("ankh", "3"),
                    passed: false,
                    failing: vec!["rust".into()],
                    on_main: Vec::new(),
                },
            ]
        );
        assert_eq!(
            work_reports(&mut part, &w, 30_000 - 1).events,
            vec![],
            "not due yet"
        );
    }

    #[test]
    fn a_conflict_is_reported_on_every_read_even_after_ci_finished() {
        let mut w = in_review();
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.checks_ok = Some(true);
        }
        let mut host = fake();
        host.pulls[0].1.conflicting = true;
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let conflict = Event::PullConflicts {
            issue: IssueId::new("ankh", "1"),
            repo: Some(ProjectId::new("ankh")),
        };
        assert!(due_here(&mut part, &w, 0).events.contains(&conflict));
        let mut clean = CodeHosts::default();
        clean.add(Box::new(fake()));
        assert!(
            !due_here(&mut clean, &w, 0)
                .events
                .iter()
                .any(|e| matches!(e, Event::PullConflicts { .. }))
        );
    }

    #[test]
    fn merges_and_reports_it_and_a_merged_pull_request_counts() {
        let w = in_review();
        let mut part = CodeHosts::default();
        part.add(Box::new(fake()));
        let merge = Effect::Merge {
            issue: IssueId::new("ankh", "1"),
        };
        let merged = Outcome::Done {
            events: vec![Event::Merged {
                snapshot: Some(Box::new(w.snapshot_merge(
                    &w.issues[&IssueId::new("ankh", "1")],
                    &ProjectId::new("ankh"),
                    "57",
                    "",
                    None,
                ))),
                commit: None,
                issue: IssueId::new("ankh", "1"),
                repo: Some(ProjectId::new("ankh")),
            }],
            effects: vec![],
        };
        assert_eq!(carry_out_here(&mut part, &merge, &w, 0), merged);
        assert_eq!(
            carry_out_here(&mut part, &merge, &w, 0),
            merged,
            "already merged"
        );
        assert!(matches!(part.observations().as_slice(),
            [temet_work_core::unheld::Observation::Pull { id, branch: None }]
            if id.repo == "city/ankh" && id.number == "57"));
    }

    /// Takes the reads the fake was asked for since the last call, as (pull
    /// request, whether its CI was asked for).
    fn reads_of(reads: &Reads) -> Vec<(String, bool)> {
        reads
            .lock()
            .expect("reads")
            .drain(..)
            .map(|(_, number, ci)| (number, ci))
            .collect()
    }

    fn asked(pairs: &[(&str, bool)]) -> Vec<(String, bool)> {
        pairs
            .iter()
            .map(|(n, ci)| ((*n).to_string(), *ci))
            .collect()
    }

    #[test]
    fn ci_is_read_until_it_is_reported_for_the_round_and_then_only_the_pull_request() {
        let mut w = in_review();
        let host = fake();
        let reads = Arc::clone(&host.reads);
        let mut part = CodeHosts::default().every(0);
        part.add(Box::new(host));
        for e in due_here(&mut part, &w, 0).events {
            w.apply(&e);
        }
        assert_eq!(
            reads_of(&reads),
            asked(&[("57", true), ("58", true), ("59", true)])
        );
        let polled = due_here(&mut part, &w, 1);
        assert_eq!(polled.events, vec![]);
        assert_eq!(reads_of(&reads), asked(&[("57", false), ("58", true)]));
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.checks_ok = None;
        }
        let polled = due_here(&mut part, &w, 2);
        assert_eq!(
            polled.events,
            vec![Event::ChecksFinished {
                issue: IssueId::new("ankh", "1"),
                passed: true,
                failing: vec![],
                on_main: Vec::new(),
            }]
        );
        assert_eq!(reads_of(&reads), asked(&[("57", true), ("58", true)]));
    }

    #[test]
    fn a_read_without_ci_reports_no_ci_result_in_a_round_that_started_meanwhile() {
        let mut w = in_review();
        let mut part = CodeHosts::default();
        part.add(Box::new(fake()));
        let one = IssueId::new("ankh", "1");
        if let Some(i) = w.issues.get_mut(&one) {
            i.checks_ok = Some(true);
        }
        let read = part
            .due(&w, 0)
            .work
            .into_iter()
            .next()
            .expect("ankh#1's read")
            .wait();
        if let Some(i) = w.issues.get_mut(&one) {
            i.checks_ok = None;
        }
        let outcome = part.settled(read, &w, 0);
        assert!(
            matches!(outcome,Outcome::Done{events,effects} if effects.is_empty() && matches!(&events[..],[Event::RepositoryObserved{project,..}] if project==&one.project))
        );
    }

    #[test]
    fn a_merge_reads_the_pull_request_without_its_ci() {
        let w = in_review();
        let host = fake();
        let reads = Arc::clone(&host.reads);
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let merge = Effect::Merge {
            issue: IssueId::new("ankh", "1"),
        };
        assert!(matches!(
            carry_out_here(&mut part, &merge, &w, 0),
            Outcome::Done {events,..} if matches!(&events[..],[Event::Merged{snapshot:Some(r),..}] if r.pull=="57" && r.files.is_none())
        ));
        assert_eq!(reads_of(&reads), asked(&[("57", false)]));
    }

    /// Waits, up to a second, until `ready` holds.
    fn until(what: &str, ready: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(1), "{what}");
            std::thread::yield_now();
        }
    }

    #[test]
    fn two_ci_asks_for_one_pull_request_at_once_make_one_call_to_the_code_host() {
        let w = in_review();
        let gate = Gate::default();
        let mut host = fake();
        host.ci_gate = Some(gate.clone());
        host.runs.push((
            "city/ankh".into(),
            "57".into(),
            vec![CheckRun {
                name: "rust".into(),
                state: RunState::Passed,
                log: None,
                summary: String::new(),
                address: None,
            }],
        ));
        let calls = Arc::clone(&host.ci_asked);
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let ci = Command::Ci {
            json: false,
            issue: IssueId::new("ankh", "1"),
        };
        let mut ask = || match part.read(&w, &ci) {
            Some(Ok(Answer::Later(work))) => work,
            _ => panic!("ci is answered by work"),
        };
        let (one, two) = (ask(), ask());
        let one = std::thread::spawn(one);
        let made = || calls.lock().expect("calls").len();
        until("the first ask reached the code host", || made() == 1);
        let two = std::thread::spawn(two);
        until("the second ask waits on the first's call", || {
            part.ci_waiting() == 1
        });
        gate.open();
        let (one, two) = (one.join().expect("one"), two.join().expect("two"));
        assert_eq!(
            one,
            Ok("ankh (city/ankh): pull request 57\n  rust: passed\n".into())
        );
        assert_eq!(two, one);
        assert_eq!(made(), 1);
        let three = match part.read(&w, &ci) {
            Some(Ok(answer)) => answer.wait(),
            _ => panic!("ci is answered"),
        };
        assert_eq!(three, one);
        assert_eq!(made(), 2);
    }

    #[test]
    fn a_conflicting_pull_request_goes_back_to_its_author() {
        let w = in_review();
        let mut host = fake();
        host.pulls[0].1.conflicting = true;
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let merge = Effect::Merge {
            issue: IssueId::new("ankh", "1"),
        };
        assert!(matches!(
            carry_out_here(&mut part, &merge, &w, 0),
            Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::MergeRefused { reason, .. }] if reason.contains("conflicts"))
        ));
    }

    #[test]
    fn a_draft_pull_request_goes_back_to_its_author_with_gh_pr_ready() {
        let mut w = in_review();
        let issue = IssueId::new("ankh", "1");
        if let Some(i) = w.issues.get_mut(&issue) {
            i.stage = Stage::Merging;
        }
        let mut host = fake();
        host.pulls[0].1.draft = true;
        let merges = host.merges.clone();
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let merge = Effect::Merge {
            issue: issue.clone(),
        };
        let refusals = [(); 2].map(|()| carry_out_here(&mut part, &merge, &w, 0));
        for outcome in &refusals {
            let Outcome::Done { events, .. } = outcome else {
                panic!("expected a refusal, got {outcome:?}");
            };
            assert!(
                matches!(events.as_slice(), [Event::MergeRefused { reason, .. }] if reason.contains("57") && reason.contains("gh pr ready")),
                "{events:?}"
            );
            for e in events {
                w.apply(e);
            }
        }
        assert!(merges.lock().expect("lock").is_empty(), "never asked");
        let i = &w.issues[&issue];
        assert!(matches!(i.stage, Stage::Fixing { .. }));
        assert!(
            i.fix[0].starts_with("the pull request cannot merge:")
                && i.fix[0].contains("gh pr ready"),
            "{:?}",
            i.fix
        );
    }

    fn watch_12() -> IssueId {
        IssueId::new("watch", "12")
    }

    /// A world where watch#12, whose code is ankh-morpork/watch, is in `stage`
    /// with pull request `number` on record.
    fn watch_12_in(stage: Stage, number: &str) -> World {
        let mut w = World::default();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "A night shift rota".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let i = w.issues.get_mut(&watch_12()).expect("issue");
        i.stage = stage;
        i.round = 1;
        i.pulls.insert(ProjectId::new("watch"), number.into());
        w
    }

    /// Pull request `number` of ankh-morpork/watch, passing, in `state`, on
    /// branch `branch`.
    fn watch_pull(number: &str, state: PullState, branch: &str) -> (String, Pull) {
        let p = Pull {
            state,
            branch: branch.into(),
            ..pull(number, Checks::Passed)
        };
        ("ankh-morpork/watch".into(), p)
    }

    #[test]
    fn after_merge_event_carries_the_merged_commit() {
        use serde_json::json;
        for (person, commands, missing) in [false, true].into_iter().flat_map(|person| {
            [
                (person, false, false),
                (person, true, false),
                (person, true, true),
            ]
        }) {
            let mut w = watch_12_in(Stage::New, "57");
            let repo = watch_12().project;
            if person {
                w.apply(&Event::SettingSet {
                    scope: Scope::Global,
                    role: None,
                    key: "merged_by".into(),
                    value: Value::Text("person".into()),
                    by: "person".into(),
                });
            }
            if !commands {
                w.apply(&Event::ProjectFileRead { project:repo.clone(),commit:"c0".into(),text:None,
                    briefs: BTreeMap::from([(temet_work_core::flow::FILE.into(), "[[stage]]\nname = 'merge'\nmerge = true\n[[stage]]\nname = 'deploy'\nrun = 'make deploy'\non = 'morpork'\n".into())]) });
            }
            w.apply(&Event::IssueFlowsEnabled);
            w.issues.get_mut(&watch_12()).unwrap().stage = Stage::Merging;
            let save = |w: &mut World, stages, at_ms| {
                let edit = w
                    .check(
                        None,
                        &temet_work_core::Command::SetWorkflow {
                            issue: watch_12(),
                            stages,
                            at_ms,
                            planned: false,
                            runs: true,
                            until: None,
                            force: true,
                            expect: None,
                        },
                    )
                    .unwrap()
                    .unwrap();
                w.apply(&edit);
            };
            let mut stages = vec![json!({"name":"land","merge":true})];
            if commands {
                stages.push(json!({"name":"ring","run":"make bell","on":"quirm"}));
            }
            save(&mut w, Some(stages), 1);
            let fake = FakeCodeHost {
                pulls: vec![watch_pull(
                    "57",
                    if person {
                        PullState::Merged
                    } else {
                        PullState::Open
                    },
                    "watch-12",
                )],
                ..Default::default()
            };
            let reads = fake.commit_reads.clone();
            let merges = fake.merges.clone();
            fake.merged_pulls.lock().unwrap().insert(
                ("ankh-morpork/watch".into(), "57".into()),
                Ok(MergedPull {
                    head: "c0ffee".into(),
                    merge: if missing {
                        String::new()
                    } else {
                        "decaf".into()
                    },
                    merged_ms: 1,
                }),
            );
            let mut part = CodeHosts::default().every(30_000);
            part.add(Box::new(fake));
            let effect = Effect::Merge { issue: watch_12() };
            let idle = |part: &mut CodeHosts, w: &World, now| {
                if person {
                    assert!(part.due(w, now).work.is_empty());
                } else {
                    assert!(!matches!(
                        part.carry_out(&effect, w, now),
                        Outcome::Later { .. }
                    ));
                }
            };
            w.claims = Some(Default::default());
            idle(&mut part, &w, 0);
            w.claims = None;
            let work = if person {
                let mut due = part.due(&w, 0);
                assert_eq!(due.work.len(), 1);
                due.work.pop().unwrap()
            } else {
                let Outcome::Later { work, .. } = part.carry_out(&effect, &w, 0) else {
                    panic!("missing merge")
                };
                work
            };
            idle(&mut part, &w, 1);
            save(&mut w, None, 2);
            let mut result = part.settled(work.wait(), &w, 2);
            while let Outcome::Later { events, work } = result {
                for e in events {
                    w.apply(&e);
                }
                result = part.settled(work.wait(), &w, 2);
            }
            assert_eq!(merges.lock().unwrap().len(), usize::from(!person));
            assert_eq!(reads.lock().unwrap().len(), usize::from(commands));
            if missing {
                assert!(
                    part.problem()
                        .is_some_and(|s| s.contains("no merge commit")),
                    "{person}: {result:?}"
                );
                assert!(w.projects[&repo].after_merge.is_empty());
                let delay = if person { 30_000 } else { merge_retry_delay(1) };
                idle(&mut part, &w, delay + 1);
                assert_eq!(reads.lock().unwrap().len(), 1);
                if person {
                    due_here(&mut part, &w, delay + 2);
                } else {
                    carry_out_here(&mut part, &effect, &w, delay + 2);
                }
                assert_eq!(reads.lock().unwrap().len(), 2);
                assert_eq!(merges.lock().unwrap().len(), usize::from(!person));
                continue;
            }
            let Outcome::Done { events, .. } = result else {
                panic!("{result:?}")
            };
            let mut merged = events.iter().filter(|e| matches!(e, Event::Merged { .. }));
            let Some(event @ Event::Merged { commit, .. }) = merged.next() else {
                panic!("{events:?}")
            };
            assert!(merged.next().is_none());
            assert_eq!(commit.as_deref(), commands.then_some("decaf"));
            for e in events
                .iter()
                .filter(|e| matches!(e, Event::MergeSettled { .. }))
            {
                w.apply(e);
            }
            let out = w.apply(event);
            assert_eq!(
                out.iter()
                    .filter(|e| matches!(e, Effect::RunAfterMerge { .. }))
                    .count(),
                usize::from(commands)
            );
            assert!(w.apply(event).is_empty());
            idle(&mut part, &w, 120_000);
            assert_eq!(merges.lock().unwrap().len(), usize::from(!person));
            assert_eq!(reads.lock().unwrap().len(), usize::from(commands));
            let queue = &w.projects[&repo].after_merge;
            assert_eq!(queue.running.is_some(), commands);
            assert!(queue.waiting.is_none());
            if let Some(run) = &queue.running {
                assert_eq!(run.commands[0].command, "make bell");
                assert_eq!(run.commands[0].on.0, "quirm");
            }
        }
    }

    #[test]
    fn a_closed_pull_request_is_reported_closed_and_not_merged() {
        let w = watch_12_in(Stage::Merging, "57");
        let host = FakeCodeHost {
            pulls: vec![watch_pull("57", PullState::Closed, "watch-12-night-shift")],
            ..Default::default()
        };
        let merges = host.merges.clone();
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let merge = Effect::Merge { issue: watch_12() };
        let closed = Outcome::Done {
            events: vec![Event::PullClosed {
                issue: watch_12(),
                repo: ProjectId::new("watch"),
                number: "57".into(),
            }],
            effects: vec![],
        };
        assert_eq!(carry_out_here(&mut part, &merge, &w, 0), closed);
        assert!(
            merges.lock().expect("lock").is_empty(),
            "no merge asked for"
        );
    }

    #[test]
    fn after_a_closed_pull_request_the_merge_follows_the_one_ready_named() {
        let mut w = watch_12_in(Stage::Merging, "57");
        let host = FakeCodeHost {
            pulls: vec![
                watch_pull("57", PullState::Closed, "watch-12-night-shift"),
                watch_pull("58", PullState::Open, "watch-12-rota"),
            ],
            ..Default::default()
        };
        let numbers = host.merged_numbers.clone();
        let mut part = CodeHosts::default().every(0);
        part.add(Box::new(host));
        let merge = Effect::Merge { issue: watch_12() };
        let apply = |w: &mut World, outcome: Outcome| -> Vec<Effect> {
            let Outcome::Done { events, .. } = outcome else {
                panic!("expected events, got {outcome:?}");
            };
            events.iter().flat_map(|e| w.apply(e)).collect()
        };
        let closed = carry_out_here(&mut part, &merge, &w, 0);
        apply(&mut w, closed);
        assert_eq!(w.issues[&watch_12()].stage, Stage::Fixing { round: 1 });

        w.apply(&Event::PullRequestReady {
            issue: watch_12(),
            pull: None,
            pulls: [(ProjectId::new("watch"), "58".to_string())].into(),
            replies: Vec::new(),
            tests: None,
        });
        let read = due_here(&mut part, &w, 0);
        assert!(
            read.events.contains(&Event::PullBranch {
                from_fork: false,
                issue: watch_12(),
                repo: ProjectId::new("watch"),
                number: "58".into(),
                branch: "watch-12-rota".into(),
            }),
            "{:?}",
            read.events
        );
        let mut effects = Vec::new();
        for e in read.events.iter().chain([&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: watch_12(),
            round: 1,
            verdict: temet_work_core::Verdict::Approve,
            failed: None,
            open: None,
        }]) {
            effects.extend(w.apply(e));
        }
        assert_eq!(effects, vec![merge.clone()]);

        let merged = carry_out_here(&mut part, &merge, &w, 0);
        assert_eq!(
            merged,
            Outcome::Done {
                events: vec![Event::Merged {
                    snapshot: Some(Box::new(w.snapshot_merge(
                        &w.issues[&watch_12()],
                        &ProjectId::new("watch"),
                        "58",
                        "",
                        None
                    ))),
                    commit: None,
                    issue: watch_12(),
                    repo: Some(ProjectId::new("watch")),
                }],
                effects: vec![],
            }
        );
        let effects = apply(&mut w, merged);
        assert!(effects.contains(&Effect::Close { issue: watch_12() }));
        assert_eq!(w.issues[&watch_12()].stage, Stage::Done);
        assert_eq!(*numbers.lock().expect("lock"), ["58"], "57 is never merged");
    }

    #[test]
    fn a_pull_requests_branch_is_reported_once() {
        let mut w = watch_12_in(Stage::InReview { round: 1 }, "57");
        let mut part = CodeHosts::default().every(0);
        let on = |part: &mut CodeHosts, branch: &str| {
            let mut host = FakeCodeHost {
                pulls: vec![watch_pull("57", PullState::Open, branch)],
                ..Default::default()
            };
            host.pulls[0].1.checks = Some(Checks::Pending);
            part.adapters = vec![Adapter::new(Arc::new(Blocked::new(host)))];
        };
        let reported = |branch: &str| {
            vec![Event::PullBranch {
                from_fork: false,
                issue: watch_12(),
                repo: ProjectId::new("watch"),
                number: "57".into(),
                branch: branch.into(),
            }]
        };
        let held = |w: &World| w.issues[&watch_12()].branches[&ProjectId::new("watch")].clone();
        on(&mut part, "watch-12-night-shift");
        let first = work_reports(&mut part, &w, 0).events;
        assert_eq!(first, reported("watch-12-night-shift"));
        for e in &first {
            w.apply(e);
        }
        assert_eq!(held(&w), "watch-12-night-shift");
        assert_eq!(
            work_reports(&mut part, &w, 1).events,
            vec![],
            "the world holds it"
        );

        on(&mut part, "watch-12-night-shift-2");
        let changed = work_reports(&mut part, &w, 2).events;
        assert_eq!(changed, reported("watch-12-night-shift-2"));
        for e in &changed {
            w.apply(e);
        }
        assert_eq!(held(&w), "watch-12-night-shift-2");
        assert_eq!(
            work_reports(&mut part, &w, 3).events,
            vec![],
            "the world holds the new one"
        );
    }

    fn closed_57() -> Event {
        Event::PullClosed {
            issue: watch_12(),
            repo: ProjectId::new("watch"),
            number: "57".into(),
        }
    }

    #[test]
    fn a_pull_request_closed_in_review_is_reported_closed_and_its_failed_checks_are_not() {
        let mut w = watch_12_in(Stage::InReview { round: 1 }, "57");
        let (repo, mut p) = watch_pull("57", PullState::Closed, "watch-12-night-shift");
        p.checks = Some(Checks::Failed {
            failing: vec!["rust".into()],
        });
        p.conflicting = true;
        let mut part = CodeHosts::default().every(0);
        part.add(Box::new(FakeCodeHost {
            pulls: vec![(repo, p)],
            ..Default::default()
        }));
        let read = work_reports(&mut part, &w, 0);
        assert_eq!(read.problem, None);
        assert_eq!(
            read.events,
            vec![
                Event::PullBranch {
                    from_fork: false,
                    issue: watch_12(),
                    repo: ProjectId::new("watch"),
                    number: "57".into(),
                    branch: "watch-12-night-shift".into(),
                },
                closed_57(),
            ]
        );
        for e in &read.events {
            w.apply(e);
        }
        let i = &w.issues[&watch_12()];
        assert_eq!(i.stage, Stage::Fixing { round: 1 });
        assert_eq!(
            i.closed[&ProjectId::new("watch")].branch.as_deref(),
            Some("watch-12-night-shift"),
            "the branch read first is kept with the closed one"
        );
    }

    #[test]
    fn a_pull_request_closed_before_any_ci_run_is_reported_closed_not_waited_on() {
        let w = watch_12_in(Stage::InReview { round: 1 }, "57");
        let host = |state| FakeCodeHost {
            pulls: vec![(
                "ankh-morpork/watch".into(),
                Pull {
                    state,
                    ..pull("57", Checks::None)
                },
            )],
            ..Default::default()
        };
        let mut part = CodeHosts::default().every(0);
        part.add(Box::new(host(PullState::Closed)));
        for now in [0, 1] {
            let read = work_reports(&mut part, &w, now);
            assert_eq!(read.events, vec![closed_57()], "read {now}");
            assert_eq!(read.problem, None, "read {now}");
        }
        let mut open = CodeHosts::default().every(0);
        open.add(Box::new(host(PullState::Open)));
        assert_eq!(work_reports(&mut open, &w, 0).events, vec![]);
        assert!(
            work_reports(&mut open, &w, 1)
                .problem
                .is_some_and(|p| p.contains("still no CI run on pull request 57"))
        );
    }

    fn set(w: &mut World, scope: Scope, key: &str, value: Value) {
        w.apply(&Event::SettingSet {
            scope,
            role: None,
            key: key.into(),
            value,
            by: "person".into(),
        });
    }

    #[test]
    fn the_merge_setting_reaches_the_code_host_for_that_issue_only() {
        let mut w = in_review();
        set(
            &mut w,
            Scope::Task(IssueId::new("ankh", "1")),
            "merge",
            Value::Text("rebase".into()),
        );
        let host = fake();
        let merges = host.merges.clone();
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        for key in ["1", "2"] {
            let merge = Effect::Merge {
                issue: IssueId::new("ankh", key),
            };
            assert!(matches!(
                carry_out_here(&mut part, &merge, &w, 0),
                Outcome::Done { .. }
            ));
        }
        assert_eq!(*merges.lock().expect("lock"), ["rebase", "squash"]);
    }

    #[test]
    fn ci_is_read_as_often_as_the_ci_every_setting_says_for_that_issue() {
        let mut w = in_review();
        set(
            &mut w,
            Scope::Task(IssueId::new("ankh", "1")),
            "ci_every",
            Value::Number(300),
        );
        let mut part = CodeHosts::default();
        part.add(Box::new(fake()));
        let finished = |events: &[Event], key: &str| {
            events
                .iter()
                .any(|e| matches!(e, Event::ChecksFinished { issue, .. } if issue.key == key))
        };
        assert!(finished(&due_here(&mut part, &w, 0).events, "1"));
        let at_31s = due_here(&mut part, &w, 31_000).events;
        assert!(finished(&at_31s, "3"));
        assert!(!finished(&at_31s, "1"));
        assert!(finished(&due_here(&mut part, &w, 300_000).events, "1"));
    }

    fn check(name: &str, state: RunState) -> CheckRun {
        CheckRun {
            name: name.into(),
            state,
            log: None,
            summary: String::new(),
            address: None,
        }
    }

    fn red(check: &str) -> MainRed {
        MainRed {
            repo: ProjectId::new("ankh"),
            check: check.into(),
            filed: None,
        }
    }

    #[test]
    fn a_check_failing_on_the_default_branch_too_is_reported_as_on_main() {
        let failing = |names: &[&str]| Checks::Failed {
            failing: names.iter().map(|n| n.to_string()).collect(),
        };
        let report = |pull: Checks, main: Option<Vec<CheckRun>>| {
            let mut host = fake();
            host.pulls[2].1.checks = Some(pull);
            if let Some(runs) = main {
                host.main_runs
                    .lock()
                    .expect("main")
                    .insert("city/ankh".into(), runs);
            }
            let mut part = CodeHosts::default();
            part.add(Box::new(host));
            due_here(&mut part, &in_review(), 0)
                .events
                .into_iter()
                .find_map(|e| match e {
                    Event::ChecksFinished {
                        issue,
                        passed: false,
                        failing,
                        on_main,
                    } if issue.key == "3" => Some((failing, on_main)),
                    _ => None,
                })
                .expect("a failed report")
        };
        let own = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let failed_main = vec![
            check("rust", RunState::Failed),
            check("lint", RunState::Passed),
        ];
        for (name, pull, main, want) in [
            (
                "also on main",
                failing(&["rust"]),
                Some(failed_main.clone()),
                (own(&[]), vec![red("rust")]),
            ),
            (
                "only on the pull request",
                failing(&["rust"]),
                Some(vec![check("rust", RunState::Passed)]),
                (own(&["rust"]), vec![]),
            ),
            (
                "running on main",
                failing(&["rust"]),
                Some(vec![check("rust", RunState::Running)]),
                (own(&["rust"]), vec![]),
            ),
            (
                "absent on main",
                failing(&["rust"]),
                Some(vec![]),
                (own(&["rust"]), vec![]),
            ),
            (
                "main not offered",
                failing(&["rust"]),
                None,
                (own(&["rust"]), vec![]),
            ),
            (
                "mixed",
                failing(&["rust", "lint"]),
                Some(failed_main),
                (own(&["lint"]), vec![red("rust")]),
            ),
        ] {
            assert_eq!(report(pull, main), want, "{name}");
        }
    }

    #[test]
    fn held_issues_cost_one_read_of_main_each_pass_and_a_passing_check_runs_their_checks_again() {
        let mut host = fake();
        host.pulls[2].1.checks = Some(Checks::Passed);
        let (main_runs, main_asked, reran) = (
            Arc::clone(&host.main_runs),
            Arc::clone(&host.main_asked),
            Arc::clone(&host.reran),
        );
        let mut w = in_review();
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let asked = || main_asked.lock().expect("asked").len();
        assert!(
            due_here(&mut part, &w, 0)
                .events
                .iter()
                .all(|e| !matches!(e, Event::MainRecovered { .. }))
        );
        assert_eq!(asked(), 0, "nothing failing and nothing held reads no main");
        for key in ["1", "2"] {
            let i = w.issues.get_mut(&IssueId::new("ankh", key)).expect("issue");
            i.checks_ok = None;
            i.main_red = vec![red("rust")];
        }
        main_runs
            .lock()
            .expect("main")
            .insert("city/ankh".into(), vec![check("rust", RunState::Failed)]);
        let mut recovered = |w: &World, at: u64| {
            due_here(&mut part, w, at)
                .events
                .into_iter()
                .filter(|e| matches!(e, Event::MainRecovered { .. }))
                .collect::<Vec<_>>()
        };
        assert!(recovered(&w, 1_000).is_empty());
        assert_eq!(asked(), 1, "two held issues, one read");
        assert!(recovered(&w, 10_000).is_empty());
        assert_eq!(asked(), 1, "not again within ci_every");
        assert!(recovered(&w, 32_000).is_empty());
        assert_eq!(asked(), 2, "one more each pass while main is red");
        assert!(reran.lock().expect("reran").is_empty());
        main_runs
            .lock()
            .expect("main")
            .insert("city/ankh".into(), vec![check("rust", RunState::Passed)]);
        let events = recovered(&w, 64_000);
        assert_eq!(asked(), 3);
        assert_eq!(
            events,
            ["1", "2"].map(|key| Event::MainRecovered {
                issue: IssueId::new("ankh", key),
                repo: ProjectId::new("ankh"),
            })
        );
        assert_eq!(
            *reran.lock().expect("reran"),
            [
                ("city/ankh".into(), "57".into()),
                ("city/ankh".into(), "58".into())
            ]
        );
        for e in &events {
            w.apply(e);
        }
        assert!(recovered(&w, 100_000).is_empty());
        assert_eq!(asked(), 3, "nothing is held any more");
    }

    #[test]
    fn no_ci_reading_waits_unless_the_project_runs_no_ci() {
        let mut w = in_review();
        let mut host = fake();
        host.pulls[0].1.checks = Some(Checks::None);
        let mut part = CodeHosts::default().every(0);
        part.add(Box::new(host));
        let first = |events: Vec<Event>| {
            events
                .into_iter()
                .find(|e| matches!(e, Event::ChecksFinished { issue, .. } if issue.key == "1"))
        };
        assert_eq!(
            first(due_here(&mut part, &w, 0).events),
            None,
            "CI may not have started"
        );
        set(
            &mut w,
            Scope::Project(ProjectId::new("ankh")),
            "ci",
            Value::Flag(false),
        );
        assert!(matches!(
            first(due_here(&mut part, &w, 1).events),
            Some(Event::ChecksFinished { passed: true, .. })
        ));
    }

    /// The problem line for ankh#`key`, whose pull request `number` has no run.
    fn no_run(key: &str, number: &str) -> String {
        format!(
            "ankh#{key}: still no CI run on pull request {number} in ankh; set ci to false for \
             ankh if it runs none there"
        )
    }

    /// A part that reads again each time it is asked what is due, and where pull
    /// request 57 has no run.
    fn watching_57() -> CodeHosts {
        let mut part = CodeHosts::default().every(0);
        set_57(&mut part, Checks::None);
        part
    }

    /// Makes pull request 57 read `checks` from now on.
    fn set_57(part: &mut CodeHosts, checks: Checks) {
        let mut host = fake();
        host.pulls[0].1.checks = Some(checks);
        part.adapters = vec![Adapter::new(Arc::new(Blocked::new(host)))];
    }

    /// Whether the checks of ankh#1 were reported, and as what.
    fn reported_for_1(events: &[Event]) -> Option<bool> {
        events.iter().find_map(|e| match e {
            Event::ChecksFinished { issue, passed, .. } if issue.key == "1" => Some(*passed),
            _ => None,
        })
    }

    #[test]
    fn a_pull_request_still_without_checks_at_a_later_read_is_a_problem_until_it_has_some() {
        let w = in_review();
        let mut part = watching_57();
        let mut read = |now, found: Checks| {
            set_57(&mut part, found);
            let polled = due_here(&mut part, &w, now);
            (polled.problem, reported_for_1(&polled.events))
        };
        let listed = (Some(no_run("1", "57")), None);
        assert_eq!(
            read(0, Checks::None),
            (None, None),
            "the run may not exist yet"
        );
        assert_eq!(read(1, Checks::None), listed);
        assert_eq!(read(2, Checks::Pending), (None, None));
        assert_eq!(read(3, Checks::None), (None, None), "a first read again");
        assert_eq!(read(4, Checks::None), listed);
        assert_eq!(read(5, Checks::Passed), (None, Some(true)));
    }

    #[test]
    fn a_pull_request_without_checks_stays_listed_between_reads() {
        let w = in_review();
        let mut host = fake();
        host.pulls[0].1.checks = Some(Checks::None);
        let mut part = CodeHosts::default().every(60_000);
        part.add(Box::new(host));
        assert_eq!(due_here(&mut part, &w, 0).problem, None);
        let listed = Some(no_run("1", "57"));
        assert_eq!(due_here(&mut part, &w, 60_000).problem, listed);
        assert_eq!(due_here(&mut part, &w, 60_001).problem, listed, "not due");
    }

    #[test]
    fn setting_ci_to_false_clears_a_pull_request_without_checks() {
        let mut w = in_review();
        let mut part = watching_57();
        due_here(&mut part, &w, 0);
        assert_eq!(due_here(&mut part, &w, 1).problem, Some(no_run("1", "57")));
        set(
            &mut w,
            Scope::Project(ProjectId::new("ankh")),
            "ci",
            Value::Flag(false),
        );
        let polled = due_here(&mut part, &w, 2);
        assert_eq!(polled.problem, None);
        assert_eq!(reported_for_1(&polled.events), Some(true));
    }

    #[test]
    fn an_issue_that_leaves_review_drops_its_no_run_problem() {
        for left in [Stage::Fixing { round: 1 }, Stage::Merging] {
            let mut w = in_review();
            let mut part = watching_57();
            let stage = |w: &mut World, stage| {
                let issue = IssueId::new("ankh", "1");
                w.issues.get_mut(&issue).expect("issue").stage = stage;
            };
            due_here(&mut part, &w, 0);
            assert_eq!(due_here(&mut part, &w, 1).problem, Some(no_run("1", "57")));
            stage(&mut w, left);
            assert_eq!(due_here(&mut part, &w, 2).problem, None);
            stage(&mut w, Stage::InReview { round: 2 });
            assert_eq!(
                due_here(&mut part, &w, 3).problem,
                None,
                "the new commit's first read"
            );
            assert_eq!(due_here(&mut part, &w, 4).problem, Some(no_run("1", "57")));
        }
    }

    #[test]
    fn a_no_run_problem_and_a_read_error_are_listed_together() {
        let mut w = in_review();
        add_in_review(&mut w, "lancre", "hills/lancre", Some("nonesuch"));
        let mut part = watching_57();
        let error = "lancre#1: no code host \"nonesuch\" in this build";
        assert_eq!(due_here(&mut part, &w, 0).problem.as_deref(), Some(error));
        let repeated = format!("{error}; read failed 2 time(s), next attempt at 3 ms");
        assert_eq!(
            due_here(&mut part, &w, 1).problem,
            Some(format!("{repeated}; {}", no_run("1", "57")))
        );
        set_57(&mut part, Checks::Pending);
        assert_eq!(
            due_here(&mut part, &w, 2).problem.as_deref(),
            Some(repeated.as_str())
        );
        set_57(&mut part, Checks::None);
        due_here(&mut part, &w, 3);
        due_here(&mut part, &w, 4);
        w.issues.remove(&IssueId::new("lancre", "1"));
        assert_eq!(due_here(&mut part, &w, 5).problem, Some(no_run("1", "57")));
    }

    #[test]
    fn an_issue_without_a_pull_request_cannot_merge() {
        let mut w = in_review();
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.pulls.clear();
        }
        let mut part = CodeHosts::default();
        part.add(Box::new(fake()));
        let merge = Effect::Merge {
            issue: IssueId::new("ankh", "1"),
        };
        assert!(matches!(
            carry_out_here(&mut part, &merge, &w, 0),
            Outcome::Failed(_)
        ));
    }

    /// Code hosts "fake" and "other", in that order. Each has pull request 1 in
    /// every one of `repos`, failing a check named after the host, so a read from
    /// the wrong one shows.
    fn two(repos: &[&str]) -> [FakeCodeHost; 2] {
        ["fake", "other"].map(|id| {
            let failing = Checks::Failed {
                failing: vec![id.into()],
            };
            FakeCodeHost {
                pulls: repos
                    .iter()
                    .map(|r| (r.to_string(), pull("1", failing.clone())))
                    .collect(),
                ..FakeCodeHost::named(id)
            }
        })
    }

    fn part_of(hosts: [FakeCodeHost; 2]) -> CodeHosts {
        let mut part = CodeHosts::default();
        for host in hosts {
            part.add(Box::new(host));
        }
        part
    }

    const REPOS: [&str; 3] = ["city/ankh", "desert/klatch", "hills/lancre"];

    /// ankh#1 in review on code host "fake", which its tracker names, and klatch#1
    /// on "other" with tracker "fake".
    fn on_two_hosts() -> World {
        let mut w = World::default();
        add_in_review(&mut w, "ankh", "city/ankh", None);
        add_in_review(&mut w, "klatch", "desert/klatch", Some("other"));
        w
    }

    #[test]
    fn two_adapters_each_projects_code_has_the_address_its_own_code_host_gives() {
        let mut w = on_two_hosts();
        add_in_review(&mut w, "lancre", "hills/lancre", Some("gitea"));
        let addresses = part_of(two(&REPOS)).addresses(&w);
        let code = |id: &str| {
            addresses
                .get(&ProjectId::new(id))
                .and_then(|a| a.code.clone())
        };
        assert_eq!(
            code("ankh").as_deref(),
            Some("https://fake.example.com/city/ankh")
        );
        assert_eq!(
            code("klatch").as_deref(),
            Some("https://other.example.com/desert/klatch")
        );
        assert_eq!(code("lancre"), None);
        assert!(addresses.values().all(|a| a.issues.is_none()));
    }

    #[test]
    fn each_projects_clone_address_is_the_one_its_own_code_host_gives() {
        let mut w = on_two_hosts();
        add_in_review(&mut w, "lancre", "hills/lancre", Some("gitea"));
        let part = part_of(two(&REPOS).map(|mut h| {
            for repo in ["city/ankh", "desert/klatch", "hills/lancre"] {
                let at = format!("/srv/{}/{repo}.git", h.id);
                h.clones.insert(repo.to_string(), at);
            }
            h
        }));
        let clones = part.clone_addresses(&w);
        let clone = |id: &str| clones.get(&ProjectId::new(id)).map(String::as_str);
        assert_eq!(clone("ankh"), Some("/srv/fake/city/ankh.git"));
        assert_eq!(clone("klatch"), Some("/srv/other/desert/klatch.git"));
        assert!(!clones.contains_key(&ProjectId::new("lancre")));
        assert_eq!(part.clone_addresses(&w), clones);
    }

    /// A project on tracker "fake" whose issue 1 is in review with pull request 1.
    fn add_in_review(w: &mut World, id: &str, name: &str, code_host: Option<&str>) {
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new(id),
            tracker: "fake".into(),
            name: name.into(),
            code_host: code_host.map(String::from),
            repo: None,
        });
        let issue = IssueId::new(id, "1");
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "t".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let i = w.issues.get_mut(&issue).expect("issue");
        i.stage = Stage::InReview { round: 1 };
        i.pulls.insert(ProjectId::new(id), "1".into());
    }

    fn failed_on(project: &str, host: &str) -> Event {
        Event::ChecksFinished {
            issue: IssueId::new(project, "1"),
            passed: false,
            failing: vec![host.into()],
            on_main: Vec::new(),
        }
    }

    #[test]
    fn two_adapters_each_project_has_its_ci_read_from_its_own() {
        let polled = work_reports(&mut part_of(two(&REPOS)), &on_two_hosts(), 0);
        assert_eq!(polled.problem, None);
        assert_eq!(
            polled.events,
            vec![failed_on("ankh", "fake"), failed_on("klatch", "other")]
        );
    }

    #[test]
    fn two_adapters_each_merge_goes_through_the_projects_own_only() {
        let w = on_two_hosts();
        for (project, repo, own) in [("ankh", "city/ankh", 0), ("klatch", "desert/klatch", 1)] {
            let hosts = two(&REPOS);
            let merges = hosts.each_ref().map(|h| h.merges.clone());
            let repos = hosts[own].merged_repos.clone();
            let merge = Effect::Merge {
                issue: IssueId::new(project, "1"),
            };
            assert!(matches!(
                carry_out_here(&mut part_of(hosts), &merge, &w, 0),
                Outcome::Done { events, .. } if matches!(events.as_slice(), [Event::Merged { .. }])
            ));
            assert_eq!(*merges[own].lock().expect("lock"), ["squash"], "{project}");
            assert!(
                merges[1 - own].lock().expect("lock").is_empty(),
                "{project}"
            );
            assert_eq!(*repos.lock().expect("lock"), [repo]);
        }
    }

    #[test]
    fn two_adapters_a_code_host_the_build_lacks_is_a_problem_and_the_others_are_still_read() {
        let mut w = on_two_hosts();
        add_in_review(&mut w, "lancre", "hills/lancre", Some("nonesuch"));
        let hosts = two(&REPOS);
        let merges = hosts.each_ref().map(|h| h.merges.clone());
        let mut part = part_of(hosts);
        let polled = work_reports(&mut part, &w, 0);
        assert_eq!(
            polled.problem.as_deref(),
            Some("lancre#1: no code host \"nonesuch\" in this build")
        );
        assert_eq!(
            polled.events,
            vec![failed_on("ankh", "fake"), failed_on("klatch", "other")]
        );
        let merge = Effect::Merge {
            issue: IssueId::new("lancre", "1"),
        };
        assert_eq!(
            carry_out_here(&mut part, &merge, &w, 0),
            Outcome::Failed("no code host \"nonesuch\" in this build".into())
        );
        for m in merges {
            assert!(m.lock().expect("lock").is_empty());
        }
    }

    #[test]
    fn keeps_adapters_in_the_order_added() {
        let mut part = CodeHosts::default();
        part.add(Box::new(FakeCodeHost::default()));
        assert_eq!(part.ids(), ["fake"]);
        assert_eq!(part.id(), "codehost");
    }

    mod two_repositories {
        use super::*;

        fn pid(s: &str) -> ProjectId {
            ProjectId::new(s)
        }

        fn gld() -> IssueId {
            IssueId::new("guild", "GLD-1")
        }

        fn world(stage: Stage) -> World {
            let mut w = World::default();
            w.apply(&Event::AreaDefined {
                area: pid("guild"),
                name: "Guild".into(),
                projects: vec![pid("ui"), pid("svc")],
                tracker: "fake".into(),
                tracker_name: "GLD".into(),
            });
            for p in ["ui", "svc"] {
                w.apply(&Event::ProjectAdded {
                    project: pid(p),
                    tracker: String::new(),
                    name: format!("group/{p}"),
                    code_host: Some("fake".into()),
                    repo: None,
                });
            }
            w.apply(&Event::IssueSynced {
                labels: None,
                issue: gld(),
                title: "t".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
            let i = w.issues.get_mut(&gld()).expect("issue");
            i.plan = Some(temet_work_core::model::Plan {
                repos: vec![pid("ui"), pid("svc")],
                ..Default::default()
            });
            i.stage = stage;
            i.pulls = [(pid("ui"), "1".to_string()), (pid("svc"), "2".to_string())].into();
            w
        }

        fn host(ui: Checks, svc: Checks) -> FakeCodeHost {
            FakeCodeHost {
                pulls: vec![
                    ("group/ui".into(), pull("1", ui)),
                    ("group/svc".into(), pull("2", svc)),
                ],
                ..Default::default()
            }
        }

        fn part(host: FakeCodeHost) -> CodeHosts {
            let mut part = CodeHosts::default().every(0);
            part.add(Box::new(host));
            part
        }

        fn failed(name: &str) -> Checks {
            Checks::Failed {
                failing: vec![name.into()],
            }
        }

        #[test]
        fn stage_checks_use_each_submitted_head_in_merge_order() {
            let mut w = world(Stage::Working);
            for repo in ["ui", "svc"] {
                let flow = format!(
                    "[[stage]]\nname='implement'\ncheckout='worktree'\ncheck='make {repo}'\n[[stage]]\nname='review'\nreviewers=['vimes']\ncheck='make {repo}'"
                );
                w.apply(&Event::ProjectFileRead {
                    project: pid(repo),
                    commit: "face".into(),
                    text: None,
                    briefs: [(temet_work_core::flow::FILE.into(), flow)].into(),
                });
            }
            let found =
                [("svc", "2", "beef"), ("ui", "1", "cafe")].map(|(repo, number, head)| Touched {
                    paths: Some(vec![]),
                    project: pid(repo),
                    number: number.into(),
                    head: head.into(),
                    main: "main".into(),
                    name: repo.into(),
                    base: "face".into(),
                    files: vec![],
                    tests: vec![],
                    size: None,
                });
            let ready = with_tests(
                &w,
                Event::PullRequestReady {
                    issue: gld(),
                    pull: None,
                    pulls: Default::default(),
                    replies: vec![],
                    tests: None,
                },
                &found,
            );
            w.apply(&ready);
            for (repo, head) in [("ui", "cafe"), ("svc", "beef")] {
                let i = &w.issues[&gld()];
                let job = i.preparing().unwrap();
                assert_eq!((&job.repo, job.head.as_str()), (&pid(repo), head));
                w.apply(&Event::ReviewWorkFinished {
                    issue: gld(),
                    repo: pid(repo),
                    sequence: i.preparation.sequence,
                    result: Box::new(temet_work_core::stage_check::ResultOf::Checked {
                        commit: head.into(),
                        passed: true,
                        tail: String::new(),
                    }),
                });
            }
            let i = &w.issues[&gld()];
            assert!(!i.preparation.pending());
            assert_eq!(i.heads[&pid("svc")], "beef");
        }

        #[test]
        fn ci_must_pass_on_every_pull_request_and_a_failure_names_its_repository() {
            let w = world(Stage::InReview { round: 1 });
            let polled = work_reports(&mut part(host(Checks::Passed, failed("rust"))), &w, 0);
            assert_eq!(
                polled.events,
                vec![Event::ChecksFinished {
                    issue: gld(),
                    passed: false,
                    failing: vec!["rust (svc)".into()],
                    on_main: Vec::new(),
                }]
            );
            let polled = work_reports(&mut part(host(Checks::Passed, Checks::Passed)), &w, 0);
            assert!(matches!(
                polled.events.as_slice(),
                [Event::ChecksFinished { passed: true, .. }]
            ));
            let polled = work_reports(&mut part(host(Checks::Passed, Checks::Pending)), &w, 0);
            assert_eq!(polled.events, vec![], "svc is still running");
            let mut w = w;
            w.issues.get_mut(&gld()).unwrap().flow = Some(Default::default());
            let mut fake = host(Checks::Passed, Checks::Pending);
            fake.pulls[0].1.head = "cafe".into();
            fake.pulls[1].1.head = "beef".into();
            fake.pulls[1].1.draft = true;
            let reads = fake.reads.clone();
            let mut hosts = part(fake).every(30_000);
            let first = work_reports(&mut hosts, &w, 0);
            assert_eq!(
                first
                    .events
                    .iter()
                    .filter(|e| matches!(e, Event::PullReadiness { .. }))
                    .count(),
                2
            );
            for e in first.events {
                w.apply(&e);
            }
            assert!(w.issues[&gld()].selection.readiness[&pid("svc")].draft);
            assert!(work_reports(&mut hosts, &w, 30_000).events.is_empty());
            assert_eq!(reads.lock().unwrap().len(), 4);
            let pending = hosts.due(&w, 60_000).work.pop().unwrap();
            w.issues
                .get_mut(&gld())
                .unwrap()
                .pulls
                .insert(pid("ui"), "3".into());
            let Outcome::Done { events, .. } = hosts.settled(pending.wait(), &w, 60_001) else {
                unreachable!()
            };
            assert!(!events.iter().any(|e| matches!(
                e,
                Event::PullReadiness { .. } | Event::ChecksFinished { .. }
            )));
        }

        #[test]
        fn the_loop_sends_the_author_back_with_the_failing_repository_named() {
            let mut w = world(Stage::InReview { round: 1 });
            let polled = due_here(&mut part(host(Checks::Passed, failed("rust"))), &w, 0);
            for e in &polled.events {
                w.apply(e);
            }
            let i = &w.issues[&gld()];
            assert_eq!(i.checks_ok, Some(false));
            assert_eq!(i.fix, vec!["CI check rust (svc) failed".to_string()]);
        }

        fn merge() -> Effect {
            Effect::Merge { issue: gld() }
        }

        fn merged(w: &World, repo: &str) -> Outcome {
            Outcome::Done {
                events: vec![Event::Merged {
                    snapshot: Some(Box::new(w.snapshot_merge(
                        &w.issues[&gld()],
                        &pid(repo),
                        &w.issues[&gld()].pulls[&pid(repo)],
                        "",
                        None,
                    ))),
                    commit: None,
                    issue: gld(),
                    repo: Some(pid(repo)),
                }],
                effects: vec![],
            }
        }

        #[test]
        fn tidy_merge_proof_only_follows_a_pinned_write() {
            use temet_work_core::tidy::{Branch, Proof, proof};
            for case in [
                "write",
                "already merged",
                "fork",
                "refused",
                "unverified",
                "no creation",
            ] {
                let mut w = world(Stage::Merging);
                let mut fake = host(Checks::Passed, Checks::Passed);
                let pull = &mut fake.pulls[0].1;
                pull.head = if case == "unverified" {
                    String::new()
                } else {
                    "a".repeat(40)
                };
                pull.branch = "rota".into();
                pull.from_fork = case == "fork";
                pull.conflicting = case == "refused";
                if case == "already merged" {
                    pull.state = PullState::Merged;
                }
                let writes = fake.merged_repos.clone();
                if case != "no creation" {
                    w.apply(&proof(
                        &gld(),
                        Proof::Created {
                            project: pid("ui"),
                            branch: Box::new(Branch {
                                issue: gld(),
                                project: pid("ui"),
                                repo: "group/ui".into(),
                                host: "fake".into(),
                                run: 1,
                                machine: temet_work_core::ids::MachineId::new("lancre"),
                                checkout: "/watch".into(),
                                origin: "d".repeat(40),
                                path: "/watch/rota".into(),
                                name: "rota".into(),
                                source: None,
                                local_done: false,
                                remote_done: false,
                            }),
                        },
                    ));
                }
                let result = carry_out_here(&mut part(fake), &merge(), &w, 0);
                let Outcome::Done { events, .. } = result else {
                    panic!("{case}: {result:?}")
                };
                assert_eq!(
                    events
                        .iter()
                        .filter(|e| matches!(e, Event::TidyProof { .. }))
                        .count(),
                    usize::from(case == "write"),
                    "{case}"
                );
                assert_eq!(
                    writes.lock().unwrap().len(),
                    usize::from(!matches!(case, "refused" | "already merged")),
                    "{case}"
                );
            }
        }

        /// GLD-1 merging with both heads reviewed, waiting for a person to start its merge.
        fn waits_to_merge() -> World {
            let mut w = world(Stage::Merging);
            w.apply(&Event::IssueFlowsEnabled);
            for (repo, number) in [("ui", "1"), ("svc", "2")] {
                w.apply(&Event::PullHead {
                    issue: gld(),
                    repo: pid(repo),
                    number: number.into(),
                    head: "feed".into(),
                });
                w.apply(&Event::PullReadiness {
                    issue: gld(),
                    repo: pid(repo),
                    observation: PullReadiness {
                        number: number.into(),
                        head: "feed".into(),
                        draft: false,
                        conflicting: false,
                        checks: PullChecks::Passed,
                    },
                    withdrawn: false,
                });
            }
            w.apply(&Event::WorkflowSet {
                workflow: temet_work_core::model::IssueWorkflow {
                    issue: gld(),
                    stages: None,
                    agents: Default::default(),
                    agents_commit: None,
                    planned: false,
                    runs: false,
                    until: None,
                    at_ms: 1,
                },
            });
            w
        }

        fn start_merge(w: &mut World) -> Vec<Effect> {
            let command = temet_work_core::Command::StartStage {
                issue: gld(),
                stage: "merge".into(),
                guard: temet_work_core::version::Guard::FORCE,
            };
            let events = w.events(None, &command).unwrap();
            assert!(w.events(None, &command).is_ok());
            let effects = w.apply(&events[0]);
            assert!(w.events(None, &command).unwrap_err().contains("pending"));
            effects
        }

        #[test]
        fn svc_merges_only_after_uis_main_pipeline_passed_and_the_close_fires_once() {
            merges_in_order(world(Stage::Merging));
            let mut w = waits_to_merge();
            assert!(w.missing().start.is_empty());
            let mut idle = part(host(Checks::Passed, Checks::Passed));
            assert_eq!(carry_out_here(&mut idle, &merge(), &w, 0), Outcome::done());
            assert_eq!(start_merge(&mut w), [merge()]);
            merges_in_order(w);
        }

        fn merges_in_order(mut w: World) {
            let fake = host(Checks::Passed, Checks::Passed);
            let repos = fake.merged_repos.clone();
            let mains = fake.mains.clone();
            let reads = fake.reads.clone();
            let mut part = part(fake);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            assert_eq!(reads.lock().unwrap().len(), 1);
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), Checks::Pending);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), Outcome::done());
            assert_eq!(*repos.lock().expect("lock"), ["group/ui"]);
            mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), Checks::Passed);
            assert_eq!(
                carry_out_here(&mut part, &merge(), &w, 0),
                merged(&w, "svc")
            );
            assert_eq!(*repos.lock().expect("lock"), ["group/ui", "group/svc"]);
            let read: Vec<_> = reads_of(&reads);
            let uis_main = [("1", false), ("1", false)];
            let merges = [&[("1", false)][..], &uis_main, &[("2", false)]].concat();
            assert_eq!(read, asked(&merges), "one read for each merge");
            let effects = w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("svc")),
            });
            let closes = effects
                .iter()
                .filter(|e| matches!(e, Effect::Close { .. }))
                .count();
            assert_eq!(closes, 1);
            assert_eq!(w.issues[&gld()].stage, Stage::Done);
            assert!(!w.missing().start.contains(&merge()));
        }

        #[test]
        fn a_review_read_that_was_lost_reports_nothing_and_is_read_again() {
            let w = world(Stage::InReview { round: 1 });
            let mut part = part(host(Checks::Passed, Checks::Passed));
            part.reading.insert(gld());
            let lost = PullsRead {
                input: ReviewInput::of(&w, &w.issues[&gld()]),
                observations: changes::Reads::default(),
                execution: 0,
                merged: Vec::new(),
                issue: gld(),
                pulls: vec![(pid("ui"), "1".into(), Err("the work panicked".into()))],
                main: BTreeMap::new(),
            };
            assert_eq!(
                part.settled(Box::new(lost), &w, 1),
                Outcome::done(),
                "no CI result"
            );
            assert!(part.reading.is_empty());
            assert!(
                part.problem()
                    .is_some_and(|p| p.contains("the work panicked"))
            );
        }

        #[test]
        fn once_every_repository_has_merged_nothing_is_due_any_more() {
            let mut w = world(Stage::Merging);
            let mut part = part(host(Checks::Passed, Checks::Passed));
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert_eq!(
                carry_out_here(&mut part, &merge(), &w, 0),
                merged(&w, "svc")
            );
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("svc")),
            });
            assert_ne!(w.issues[&gld()].stage, Stage::Merging);
            assert_eq!(
                part.due(&w, 1).next_ms,
                None,
                "no main pipeline answer keeps the loop asking"
            );
            assert!(part.main_read.is_empty());
        }

        #[test]
        fn a_failed_merge_is_due_a_minute_later_only_while_its_issue_merges_and_is_not_paused() {
            let mut w = world(Stage::Merging);
            let mut part = part(host(Checks::Passed, Checks::Passed));
            part.merge_failed
                .insert(gld(), ("Base branch was modified".into(), 1_000, 1));
            let next = part.due(&w, 1_000).next_ms.expect("a retry is due");
            assert!(next > 1_000 + 59_000 && next <= 1_000 + 60_000, "{next}");
            part.merging.insert(gld());
            assert_eq!(part.due(&w, 1_000).next_ms, None, "not while a merge runs");
            part.merging.clear();
            w.apply(&Event::Held);
            assert_eq!(
                part.due(&w, 1_000).next_ms,
                None,
                "held, the loop offers no merge, so none is due"
            );
            w.apply(&Event::Resumed);
            let mut waits = waits_to_merge();
            assert!(
                part.due(&waits, 1_000).next_ms.is_none(),
                "not while it waits"
            );
            start_merge(&mut waits);
            assert_eq!(part.due(&waits, 1_000).next_ms, Some(next));
            if let Some(i) = w.issues.get_mut(&gld()) {
                i.stage = Stage::Ready;
            }
            assert_eq!(part.due(&w, 1_000).next_ms, None);
            assert!(
                part.merge_failed.is_empty(),
                "forgotten once it left merging"
            );
        }

        #[test]
        fn repeated_merge_errors_wait_longer_and_a_success_resets_the_count() {
            merge_errors_back_off(&world(Stage::Merging));
            let mut w = waits_to_merge();
            start_merge(&mut w);
            merge_errors_back_off(&w);
        }

        fn merge_errors_back_off(w: &World) {
            let fake = host(Checks::Passed, Checks::Passed);
            let calls = fake.merged_repos.clone();
            let mut part = part(fake);
            let mut at = 0;
            for (n, delay) in [
                60_000, 120_000, 240_000, 480_000, 960_000, 1_800_000, 1_800_000,
            ]
            .into_iter()
            .enumerate()
            {
                part.merge_tried(
                    w,
                    MergeTried {
                        execution: 0,
                        issue: gld(),
                        repo: pid("ui"),
                        number: "1".into(),
                        tried: Err("the clacks are down".into()),
                    },
                    at,
                );
                let problem = part.problem().expect("merge failure is visible");
                assert!(problem.contains(&gld().to_string()), "{problem}");
                assert!(
                    problem.contains(&format!("merge failed {} time(s)", n + 1)),
                    "{problem}"
                );
                assert_eq!(part.due(w, at).next_ms, Some(at + delay));
                assert!(matches!(
                    carry_out_here(&mut part, &merge(), w, at + delay - 1),
                    Outcome::Failed(_)
                ));
                assert!(calls.lock().unwrap().is_empty(), "no early merge request");
                at += delay;
            }
            assert_eq!(carry_out_here(&mut part, &merge(), w, at), merged(w, "ui"));
            assert!(part.merge_failed.is_empty());
            part.merge_tried(
                w,
                MergeTried {
                    execution: 0,
                    issue: gld(),
                    repo: pid("svc"),
                    number: "2".into(),
                    tried: Err("another outage".into()),
                },
                at,
            );
            assert_eq!(part.merge_failed[&gld()].2, 1);
        }

        #[test]
        fn main_pipeline_read_errors_back_off_without_delaying_healthy_ci() {
            let w = world(Stage::Merging);
            let mut part = part(host(Checks::Passed, Checks::Passed));
            part.every_ms = Some(30_000);
            let issue = gld();
            let repo = pid("ui");
            let mut at = 0;
            for delay in [
                30_000, 60_000, 120_000, 240_000, 480_000, 960_000, 1_800_000, 1_800_000,
            ] {
                part.waited(
                    issue.clone(),
                    repo.clone(),
                    "1".into(),
                    Err("clacks down".into()),
                    at,
                );
                assert_eq!(part.due(&w, at).next_ms, Some(at + delay));
                assert!(matches!(
                    part.wait_for_main(&w, &issue, &repo, "1", at + delay - 1),
                    Some(Outcome::Failed(_))
                ));
                at += delay;
            }
            part.waited(
                issue.clone(),
                repo.clone(),
                "1".into(),
                Ok(Checks::Pending),
                at,
            );
            assert_eq!(part.due(&w, at).next_ms, Some(at + 30_000));
            assert_eq!(part.main_read[&(issue, repo, "1".into())].failures, 0);
        }

        #[test]
        fn a_failed_main_pipeline_merges_nothing_further_and_goes_back_to_the_author() {
            let mut w = world(Stage::Merging);
            let fake = host(Checks::Passed, Checks::Passed);
            let repos = fake.merged_repos.clone();
            fake.mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), failed("deploy-tests"));
            let mut part = part(fake);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            let Outcome::Done { events, .. } = carry_out_here(&mut part, &merge(), &w, 0) else {
                panic!("expected the loop to hear it");
            };
            assert!(
                matches!(events.as_slice(), [Event::MergeRefused { reason, .. }] if reason.contains("main pipeline of ui failed (deploy-tests)")),
                "{events:?}"
            );
            for e in &events {
                w.apply(e);
            }
            assert_eq!(*repos.lock().expect("lock"), ["group/ui"], "svc not merged");
            let i = &w.issues[&gld()];
            assert!(matches!(i.stage, Stage::Fixing { .. }));
            assert!(
                i.fix[0].starts_with("ui is merged, svc cannot merge: "),
                "{:?}",
                i.fix
            );
        }

        #[test]
        fn without_ci_it_does_not_wait_for_the_main_pipeline() {
            let mut w = world(Stage::Merging);
            set(&mut w, Scope::Area(pid("guild")), "ci", Value::Flag(false));
            let fake = host(Checks::Passed, Checks::Passed);
            fake.mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), Checks::Pending);
            let mut part = part(fake);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert_eq!(
                carry_out_here(&mut part, &merge(), &w, 0),
                merged(&w, "svc")
            );
        }

        #[test]
        fn two_adapters_each_pull_request_of_one_issue_is_read_and_merged_by_its_own() {
            let mut w = world(Stage::InReview { round: 1 });
            w.apply(&Event::ProjectAdded {
                project: pid("svc"),
                tracker: String::new(),
                name: "group/svc".into(),
                code_host: Some("other".into()),
                repo: None,
            });
            let read = work_reports(&mut part_of(two_with_pulls()), &w, 0);
            assert_eq!(read.problem, None);
            assert_eq!(
                read.events,
                vec![Event::ChecksFinished {
                    issue: gld(),
                    passed: false,
                    failing: vec!["fake (ui)".into(), "other (svc)".into()],
                    on_main: Vec::new(),
                }]
            );

            w.issues.get_mut(&gld()).expect("issue").stage = Stage::Merging;
            let hosts = two_with_pulls();
            let repos = hosts.each_ref().map(|h| h.merged_repos.clone());
            hosts[1]
                .mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), failed("other"));
            let mut part = part_of(hosts);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert_eq!(
                carry_out_here(&mut part, &merge(), &w, 0),
                merged(&w, "svc")
            );
            assert_eq!(*repos[0].lock().expect("lock"), ["group/ui"]);
            assert_eq!(*repos[1].lock().expect("lock"), ["group/svc"]);
        }

        /// The two code hosts, each with both of the issue's pull requests.
        fn two_with_pulls() -> [FakeCodeHost; 2] {
            let mut hosts = two(&[]);
            for host in &mut hosts {
                let failing = failed(host.id);
                host.pulls = vec![
                    ("group/ui".into(), pull("1", failing.clone())),
                    ("group/svc".into(), pull("2", failing)),
                ];
            }
            hosts
        }

        fn closed(repo: &str, number: &str) -> Event {
            Event::PullClosed {
                issue: gld(),
                repo: pid(repo),
                number: number.into(),
            }
        }

        #[test]
        fn a_closed_pull_request_in_either_repository_is_reported_and_no_ci_result_is() {
            use PullState::{Closed, Open};
            for (ui, svc, reported) in [
                (Closed, Open, vec![closed("ui", "1")]),
                (Open, Closed, vec![closed("svc", "2")]),
                (Closed, Closed, vec![closed("ui", "1"), closed("svc", "2")]),
            ] {
                let mut fake = host(Checks::Passed, Checks::Passed);
                fake.pulls[0].1.state = ui;
                fake.pulls[1].1.state = svc;
                let read = work_reports(&mut part(fake), &world(Stage::InReview { round: 1 }), 0);
                assert_eq!(read.events, reported, "ui {ui:?}, svc {svc:?}");
            }
            let mut w = world(Stage::InReview { round: 1 });
            for e in [closed("ui", "1"), closed("svc", "2")] {
                w.apply(&e);
            }
            let i = &w.issues[&gld()];
            assert_eq!(i.stage, Stage::Fixing { round: 1 });
            assert!(i.pulls.is_empty(), "{:?}", i.pulls);
            assert_eq!(
                i.fix,
                ["ui", "svc"].map(|r| format!(
                    "pull request {} in {r} was closed without merging: reopen it if its branch \
                     still exists, or open a new one there",
                    if r == "ui" { 1 } else { 2 }
                ))
            );
        }

        #[test]
        fn a_conflict_and_a_closed_pull_request_go_back_in_one_fix() {
            let mut w = world(Stage::InReview { round: 1 });
            let mut fake = host(Checks::Passed, Checks::Passed);
            fake.pulls[0].1.conflicting = true;
            fake.pulls[1].1.state = PullState::Closed;
            let read = work_reports(&mut part(fake), &w, 0);
            assert_eq!(
                read.events,
                vec![
                    Event::PullConflicts {
                        issue: gld(),
                        repo: Some(pid("ui")),
                    },
                    closed("svc", "2"),
                ]
            );
            let effects: Vec<Effect> = read.events.iter().flat_map(|e| w.apply(e)).collect();
            let i = &w.issues[&gld()];
            assert!(
                matches!(i.fix.as_slice(), [conflict, gone]
                    if conflict.starts_with("the pull request in ui conflicts")
                        && gone.starts_with("pull request 2 in svc was closed")),
                "{:?}",
                i.fix
            );
            let last = effects.iter().rev().find_map(|e| match e {
                Effect::RequestFix { points, .. } => Some(points),
                _ => None,
            });
            assert_eq!(last, Some(&i.fix), "the last fix message holds both");
        }

        #[test]
        fn a_conflict_in_the_second_repository_names_it() {
            let w = world(Stage::InReview { round: 1 });
            let mut fake = host(Checks::Passed, Checks::Passed);
            fake.pulls[1].1.conflicting = true;
            let events = due_here(&mut part(fake), &w, 0).events;
            let conflict = Event::PullConflicts {
                issue: gld(),
                repo: Some(pid("svc")),
            };
            assert!(events.contains(&conflict), "{events:?}");
        }

        #[test]
        fn each_repository_says_whether_it_runs_ci() {
            let mut w = world(Stage::InReview { round: 1 });
            set(&mut w, Scope::Project(pid("svc")), "ci", Value::Flag(false));
            let polled = work_reports(&mut part(host(Checks::Passed, Checks::None)), &w, 0);
            assert!(matches!(
                polled.events.as_slice(),
                [Event::ChecksFinished { passed: true, .. }]
            ));
        }

        #[test]
        fn only_a_repository_that_runs_ci_is_named_for_a_pull_request_without_checks() {
            let mut w = world(Stage::InReview { round: 1 });
            set(&mut w, Scope::Project(pid("svc")), "ci", Value::Flag(false));
            let mut part = part(host(Checks::None, Checks::None));
            assert_eq!(due_here(&mut part, &w, 0).problem, None);
            assert_eq!(
                due_here(&mut part, &w, 1).problem.as_deref(),
                Some(
                    "guild#GLD-1: still no CI run on pull request 1 in ui; set ci to false for ui \
                     if it runs none there"
                )
            );
        }

        #[test]
        fn a_main_branch_still_without_a_run_at_a_later_read_is_a_problem_until_it_has_one() {
            let mut w = world(Stage::Merging);
            let fake = host(Checks::Passed, Checks::Passed);
            let mains = fake.mains.clone();
            mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), Checks::None);
            let mut part = part(fake);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert_eq!(
                carry_out_here(&mut part, &merge(), &w, 0),
                Outcome::done(),
                "just merged: the run may not exist yet"
            );
            for _ in 0..2 {
                assert!(matches!(
                    carry_out_here(&mut part, &merge(), &w, 0),
                    Outcome::Failed(why) if why.contains("no CI run on the main branch of ui")
                ));
            }
            mains.lock().expect("lock").clear();
            assert_eq!(
                carry_out_here(&mut part, &merge(), &w, 0),
                merged(&w, "svc")
            );
        }

        #[test]
        fn within_ci_every_a_first_read_with_no_run_lists_nothing() {
            let mut w = world(Stage::Merging);
            let fake = host(Checks::Passed, Checks::Passed);
            fake.mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), Checks::None);
            let mut part = part(fake).every(60_000);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            for _ in 0..2 {
                assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), Outcome::done());
            }
        }

        #[test]
        fn an_older_issue_with_one_pull_request_merges_it_and_closes() {
            let mut w = world(Stage::Merging);
            w.issues
                .get_mut(&gld())
                .expect("issue")
                .pulls
                .remove(&pid("svc"));
            let mut part = part(host(Checks::Passed, Checks::Passed));
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged(&w, "ui"));
            let effects = w.apply(&Event::Merged {
                snapshot: None,
                commit: None,
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert!(effects.contains(&Effect::Close { issue: gld() }));
        }

        #[test]
        fn a_restart_asks_again_only_for_the_unmerged_pull_request() {
            let mut w = world(Stage::Merging);
            w.issues
                .get_mut(&gld())
                .expect("issue")
                .merged
                .insert(pid("ui"));
            let mut fake = host(Checks::Passed, Checks::Passed);
            fake.pulls[0].1.state = PullState::Merged;
            let repos = fake.merged_repos.clone();
            let mut part = part(fake);
            assert_eq!(
                carry_out_here(&mut part, &merge(), &w, 0),
                merged(&w, "svc")
            );
            assert_eq!(*repos.lock().expect("lock"), ["group/svc"]);
        }
    }

    /// An issue whose review approved and whose checks passed, with a person to
    /// merge it (`merged_by`).
    mod person_merges {
        use super::*;

        fn merging(by: &str) -> World {
            let mut w = watch_12_in(Stage::Merging, "57");
            w.apply(&Event::SettingSet {
                scope: Scope::Global,
                role: None,
                key: "merged_by".into(),
                value: Value::Text(by.into()),
                by: "person".into(),
            });
            let i = w.issues.get_mut(&watch_12()).expect("issue");
            i.review_ok = true;
            i.checks_ok = Some(true);
            i.heads.insert(ProjectId::new("watch"), "c0ffee".into());
            w
        }

        fn part_with(state: PullState, head: &str) -> CodeHosts {
            let (repo, mut p) = watch_pull("57", state, "watch-12-night-shift");
            p.head = head.into();
            let mut part = CodeHosts::default().every(0);
            part.add(Box::new(FakeCodeHost {
                pulls: vec![(repo, p)],
                ..Default::default()
            }));
            part
        }

        fn branch() -> Event {
            Event::PullBranch {
                from_fork: false,
                issue: watch_12(),
                repo: ProjectId::new("watch"),
                number: "57".into(),
                branch: "watch-12-night-shift".into(),
            }
        }

        #[test]
        fn a_pull_request_a_person_merged_is_reported_merged_and_finishes_the_issue() {
            let mut w = merging("person");
            let mut part = part_with(PullState::Merged, "c0ffee");
            let read = work_reports(&mut part, &w, 0);
            assert_eq!(read.problem, None);
            let merged = Event::Merged {
                snapshot: Some(Box::new(w.snapshot_merge(
                    &w.issues[&watch_12()],
                    &ProjectId::new("watch"),
                    "57",
                    "c0ffee",
                    None,
                ))),
                commit: None,
                issue: watch_12(),
                repo: Some(ProjectId::new("watch")),
            };
            assert_eq!(read.events, vec![branch(), merged.clone()]);
            let effects: Vec<Effect> = read.events.iter().flat_map(|e| w.apply(e)).collect();
            assert_eq!(effects, vec![Effect::Close { issue: watch_12() }]);
            assert_eq!(w.issues[&watch_12()].stage, Stage::Done);
        }

        #[test]
        fn an_issue_the_daemon_merges_is_not_read_while_it_merges() {
            let w = merging("daemon");
            let mut part = part_with(PullState::Merged, "c0ffee");
            assert_eq!(due_here(&mut part, &w, 0).events, vec![]);
        }

        #[test]
        fn a_pull_request_a_person_closed_goes_back_to_its_author() {
            let mut w = merging("person");
            let mut part = part_with(PullState::Closed, "c0ffee");
            let read = work_reports(&mut part, &w, 0);
            assert_eq!(read.events, vec![branch(), closed_57()]);
            let effects: Vec<Effect> = read.events.iter().flat_map(|e| w.apply(e)).collect();
            let i = &w.issues[&watch_12()];
            assert_eq!(i.stage, Stage::Fixing { round: 1 });
            assert!(
                i.fix[0].contains("was closed without merging"),
                "{:?}",
                i.fix
            );
            assert!(
                effects
                    .iter()
                    .any(|e| matches!(e, Effect::RequestFix { .. })),
                "{effects:?}"
            );
        }

        #[test]
        fn a_head_that_is_not_the_one_reviewed_is_reported_and_sends_it_back_to_review() {
            let mut w = merging("person");
            let mut part = part_with(PullState::Open, "deadbeef");
            let read = work_reports(&mut part, &w, 0);
            let head = Event::PullHead {
                issue: watch_12(),
                repo: ProjectId::new("watch"),
                number: "57".into(),
                head: "deadbeef".into(),
            };
            assert_eq!(read.events, vec![branch(), head]);
            let effects: Vec<Effect> = read.events.iter().flat_map(|e| w.apply(e)).collect();
            assert!(
                !effects.iter().any(|e| matches!(e, Effect::Merge { .. })),
                "{effects:?}"
            );
            assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 2 });
        }

        #[test]
        fn the_head_that_was_reviewed_is_reported_no_more() {
            let w = merging("person");
            let mut part = part_with(PullState::Open, "c0ffee");
            assert_eq!(work_reports(&mut part, &w, 0).events, vec![branch()]);
        }

        #[test]
        fn a_head_is_reported_in_review_once_and_again_when_it_changes() {
            let mut w = watch_12_in(Stage::InReview { round: 1 }, "57");
            let head = |sha: &str| Event::PullHead {
                issue: watch_12(),
                repo: ProjectId::new("watch"),
                number: "57".into(),
                head: sha.into(),
            };
            let mut part = part_with(PullState::Open, "c0ffee");
            part.adapters[0].host = Arc::new(Blocked::new(FakeCodeHost {
                pulls: vec![{
                    let (repo, mut p) = watch_pull("57", PullState::Open, "watch-12-night-shift");
                    p.head = "c0ffee".into();
                    p.checks = Some(Checks::Pending);
                    (repo, p)
                }],
                ..Default::default()
            }));
            let first = work_reports(&mut part, &w, 0).events;
            assert_eq!(first, vec![branch(), head("c0ffee")]);
            for e in &first {
                w.apply(e);
            }
            assert_eq!(
                work_reports(&mut part, &w, 1).events,
                vec![],
                "the world holds it"
            );
        }
    }
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod channel_tests;

#[cfg(test)]
#[path = "landed_tests.rs"]
mod landed_tests;

#[cfg(test)]
#[path = "cases_tests.rs"]
mod cases_tests;
