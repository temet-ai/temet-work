//! Code hosts: where an issue's pull request lives, what its CI says, and where
//! it is merged. A project's tracker and its code host can differ: a Jira
//! project tracks issues and hosts no code.
//!
//! This crate holds the [`CodeHost`] contract, a [`FakeCodeHost`] and the
//! [`contract`] every code-host service runs. A service depends on the parts it
//! serves only.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::{Addresses, Channel as ChannelState, Issue, Stage};
use temet_work_core::settings::Scope;
use temet_work_core::{Answer, At, Command, Due, Effect, Event, Note, Outcome, Part, Work, World};

pub mod channel;
pub mod copy;
pub mod read;
pub mod share;

use copy::{Copies, Point};

pub use channel::{Channel, FakeChannel, Heard, Wake};

/// What a pull request's CI says about its latest commit.
#[derive(Clone, Debug, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullState {
    /// Open.
    Open,
    /// Merged.
    Merged,
    /// Closed without merging.
    Closed,
}

/// A pull request as its code host reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pull {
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
    /// The branch it merges from; empty when the code host gave none.
    pub branch: String,
}

/// What one check of a pull request's CI says now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// Why a code-host call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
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

/// One code host, added by a service. `repo` is the code host's name for
/// the repository (`owner/repo`).
pub trait CodeHost: Send {
    /// A short, stable id: the name of the service that adds it (`github`).
    fn id(&self) -> &'static str;

    /// The pull request `number`, with its CI when `ci` is true. Without it the
    /// code host is asked nothing about the pull request's checks, and
    /// [`Pull::checks`] is `None`.
    fn pull(&mut self, repo: &str, number: &str, ci: bool) -> Result<Pull, CodeHostError>;

    /// Merges the pull request `number` the way `how` says: `squash`, `merge` or
    /// `rebase`.
    fn merge(&mut self, repo: &str, number: &str, how: &str) -> Result<(), CodeHostError>;

    /// The CI of the repository's default branch at the commit the merged pull
    /// request `number` made; `None` when there is no run for it. An error when
    /// that pull request has not merged, or when its run waits for a person, who
    /// reads the error.
    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError>;

    /// The web address of the repository's code, made from its name and the
    /// service's own settings, such as the host it reaches; none when the
    /// service cannot say. It asks the code host nothing.
    fn address(&self, repo: &str) -> Option<String>;

    /// The address git clones and fetches the repository from, for the part's
    /// one shared copy of it; none when the service cannot say. It asks the code
    /// host nothing.
    fn clone_address(&self, repo: &str) -> Option<String>;

    /// The ref the code host keeps the head of pull request `number` under, which
    /// a fetch from [`CodeHost::clone_address`] reads, such as
    /// `refs/pull/57/head`.
    fn pull_ref(&self, number: &str) -> String;

    /// Every check of the latest commit of pull request `number`, with the output
    /// of each failing one's failed steps.
    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError>;

    /// Where the service hears, without asking, that a repository's pull
    /// requests or their CI changed ([`channel`]); none for a service that has
    /// no such channel. The part asks for it once, when the service is added.
    fn channel(&self) -> Option<Arc<dyn Channel>> {
        None
    }
}

/// A code host in memory, for tests.
pub struct FakeCodeHost {
    /// Its id.
    pub id: &'static str,
    /// Pull requests, as (repo, pull).
    pub pulls: Vec<(String, Pull)>,
    /// How each merge was asked for (`squash`, `merge` or `rebase`), in order.
    pub merges: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// What each repository's default-branch CI says after a merge; a repository
    /// not named here passes. Shared, so a test can change it while the part runs.
    pub mains: std::sync::Arc<std::sync::Mutex<BTreeMap<String, Checks>>>,
    /// The repository of each merge, in order.
    pub merged_repos: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// The pull request number of each merge, in order.
    pub merged_numbers: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// Where git clones each repository from, by repository; one not named
    /// here has no clone address.
    pub clones: BTreeMap<String, String>,
    /// The checks of each pull request, as (repo, number, checks); one not
    /// named here has none.
    pub runs: Vec<(String, String, Vec<CheckRun>)>,
    /// Each read of a pull request, as (repo, number, whether its CI was asked
    /// for), in order. Shared, so a test can read it while the part holds the fake.
    pub reads: Reads,
    /// Each `ci` asked of it, as (repo, number), in order.
    pub ci_asked: Arc<Mutex<Vec<(String, String)>>>,
    /// When set, each `ci` waits until the gate is opened ([`Gate::open`]).
    pub ci_gate: Option<Gate>,
    /// The channel it hears changes on, when a test gives it one.
    pub channel: Option<Arc<FakeChannel>>,
    /// What a pull request reads as from now on, by (repo, number), in place
    /// of its entry in `pulls`. Shared, so a test can change it while the part
    /// holds the fake.
    pub answers: Answers,
}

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
    /// A fake code host with the given id.
    pub fn named(id: &'static str) -> Self {
        Self {
            id,
            pulls: Vec::new(),
            merges: Default::default(),
            mains: Default::default(),
            merged_repos: Default::default(),
            merged_numbers: Default::default(),
            clones: BTreeMap::new(),
            runs: Vec::new(),
            reads: Arc::default(),
            ci_asked: Arc::default(),
            ci_gate: None,
            channel: None,
            answers: Arc::default(),
        }
    }
}

impl CodeHost for FakeCodeHost {
    fn id(&self) -> &'static str {
        self.id
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.channel.clone().map(|c| c as Arc<dyn Channel>)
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
        Ok(pull)
    }

    fn merge(&mut self, repo: &str, number: &str, how: &str) -> Result<(), CodeHostError> {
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

    fn address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}.example.com/{repo}", self.id))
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
}

/// The contract every code-host service runs.
pub mod contract {
    use super::{CodeHost, PullState, RunState};

    /// What a code host's tests supply.
    pub trait Harness {
        /// A repository with at least one pull request.
        fn repo(&self) -> String;

        /// The number of a pull request in it.
        fn pull(&self) -> String;

        /// An open pull request the contract may merge, when the harness allows
        /// writes. A live code host's harness answers `None`: the contract never
        /// changes a real repository.
        fn mergeable(&self) -> Option<String>;
    }

    fn ensure(ok: bool, what: &str) -> Result<(), String> {
        if ok { Ok(()) } else { Err(what.to_string()) }
    }

    /// Runs the contract. Returns the first step that failed, in words.
    pub fn check(host: &mut dyn CodeHost, harness: &dyn Harness) -> Result<(), String> {
        let repo = harness.repo();
        let number = harness.pull();
        ensure(
            host.address(&repo)
                .is_some_and(|a| a.starts_with("https://") && a.contains(&repo)),
            "the repository's code has an https address that holds its name",
        )?;
        let pull = host
            .pull(&repo, &number, true)
            .map_err(|e| format!("pull: {e}"))?;
        ensure(
            pull.number == number,
            "a pull request reports its own number",
        )?;
        ensure(!pull.branch.is_empty(), "a pull request reports its branch")?;
        ensure(
            pull.checks.is_some(),
            "a pull request read with its CI reports its CI",
        )?;
        let alone = host
            .pull(&repo, &number, false)
            .map_err(|e| format!("pull without CI: {e}"))?;
        ensure(
            alone.checks.is_none(),
            "a pull request read without its CI reports none",
        )?;
        ensure(
            alone.number == pull.number && alone.branch == pull.branch,
            "a pull request read without its CI reports its number and branch",
        )?;
        ensure(
            host.clone_address(&repo)
                .is_some_and(|a| !a.is_empty() && a.contains(&repo)),
            "the repository has a clone address that holds its name",
        )?;
        let head = host.pull_ref(&number);
        ensure(
            head.starts_with("refs/") && head.split('/').any(|part| part == number),
            "a pull request's head is a ref that holds its number",
        )?;
        let runs = host.ci(&repo, &number).map_err(|e| format!("ci: {e}"))?;
        ensure(
            runs.iter().all(|r| !r.name.is_empty()),
            "every check of a pull request has a name",
        )?;
        ensure(
            runs.iter()
                .filter(|r| r.state == RunState::Failed)
                .all(|r| r.log.is_some() || r.address.is_some() || !r.summary.is_empty()),
            "a failing check gives its log, or else its summary or web address",
        )?;
        ensure(
            runs.iter()
                .filter(|r| r.state != RunState::Failed)
                .all(|r| r.log.is_none()),
            "only a failing check carries a log",
        )?;
        ensure(
            host.ci(&repo, "999999999").is_err(),
            "the checks of a pull request the code host does not have are an error",
        )?;
        ensure(
            host.pull(&repo, "999999999", false).is_err(),
            "a pull request the code host does not have is an error",
        )?;
        ensure(
            host.pull("no-such/repository", &number, false).is_err(),
            "an unknown repository is an error",
        )?;
        ensure(
            host.main_pipeline(&repo, "999999999").is_err(),
            "the main pipeline of a pull request the code host does not have is an error",
        )?;
        if pull.state == PullState::Merged {
            host.main_pipeline(&repo, &number)
                .map_err(|e| format!("main pipeline of a merged pull request: {e}"))?;
        } else {
            ensure(
                host.main_pipeline(&repo, &number).is_err(),
                "the main pipeline of a pull request that has not merged is an error",
            )?;
        }
        if let Some(n) = harness.mergeable() {
            host.merge(&repo, &n, "squash")
                .map_err(|e| format!("merge: {e}"))?;
            let after = host
                .pull(&repo, &n, false)
                .map_err(|e| format!("pull after merge: {e}"))?;
            ensure(
                after.state == PullState::Merged,
                "a merged pull request reads as merged",
            )?;
            host.main_pipeline(&repo, &n)
                .map_err(|e| format!("main pipeline after merge: {e}"))?;
            ensure(
                host.merge(&repo, &n, "squash").is_err(),
                "merging twice is an error",
            )?;
        }
        Ok(())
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

/// The code-host part: the code hosts compiled into this build, in the order
/// they were added.
///
/// It reads the CI of each pull request under review, as often as its `ci_every`
/// setting says (30 seconds by default), and reports when it has finished; after
/// that, until a new round, it reads the pull request without its CI. An issue
/// that changes several repositories passes only when CI passed on every pull
/// request. A pull request that still shows no run at a later read, while its
/// repository runs CI, is a problem until it has one. One a person closed without
/// merging is reported closed at the read that finds it, in review or at the
/// merge, and its CI no longer counts. It merges an issue's pull requests when
/// the loop asks, one repository at a time in the plan's order, each after the
/// previous one's main pipeline passed.
#[derive(Default)]
pub struct CodeHosts {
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
    /// The pull requests under review that showed no run when last read, though
    /// their repository runs CI, by issue, repository and pull request: true once
    /// the read before had found none either.
    no_run: BTreeMap<(IssueId, ProjectId, String), bool>,
    merge_failed: BTreeMap<IssueId, (String, Instant)>,
    /// When the main pipeline after a merge was last read, and what it said,
    /// by issue, repository and pull request.
    main_read: BTreeMap<(IssueId, ProjectId, String), (Instant, Wait)>,
    /// The shared copies of the repositories that `change`, `show` and `search`
    /// read; none when no folder for them was given.
    copies: Option<Arc<Copies>>,
    /// The `ci` calls in flight, by code host, repository and pull request, so
    /// asks for the same one at once share a call.
    ci_asks: Arc<CiAsks>,
    /// The repositories whose channel is followed, each with what it is
    /// followed on: the code host, its name for the repository and the address.
    followed: BTreeMap<ProjectId, Followed>,
    /// The repositories whose channel is connected now, as their service says.
    connected: BTreeSet<ProjectId>,
    /// The connects of each followed channel the part has taken in.
    connects: BTreeMap<ProjectId, u64>,
    /// The issues a delivery or a connect says to read, until the read starts.
    pending: BTreeSet<IssueId>,
    /// What each issue in review was when a read of it last started: its
    /// round and its pull requests; and whether its CI had been reported when
    /// the part was last asked what is due. While its channel is connected, a
    /// change here is read at once, since no delivery may come for it: CI can
    /// finish before the issue is in review.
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
}

/// What a repository's channel is followed on: the code host, its name for
/// the repository, and the channel's address.
type Followed = (String, String, String);

/// An issue in review as a read started, its round and its pull requests, and
/// whether its CI had been reported at the last `due`.
type Reviewed = (u8, BTreeMap<ProjectId, String>, bool);

/// The `ci` calls in flight, by code host, the code host's name for the
/// repository, and pull request.
type CiAsks = share::Shared<(&'static str, String, String), Vec<CheckRun>>;

/// A code-host service, shared with the work that calls it, which holds it for
/// one call at a time.
type Held = Arc<Mutex<Box<dyn CodeHost>>>;

/// A code-host service in the part, with the addresses it gave.
struct Adapter {
    id: &'static str,
    host: Held,
    /// The address of each repository's code, as the service gave it.
    addresses: Mutex<BTreeMap<String, Option<String>>>,
    /// Where the service hears that a repository changed, if it can.
    channel: Option<Arc<dyn Channel>>,
}

impl Adapter {
    fn new(host: Box<dyn CodeHost>) -> Self {
        Self {
            id: host.id(),
            channel: host.channel(),
            host: Arc::new(Mutex::new(host)),
            addresses: Mutex::default(),
        }
    }

    /// The address of `repo`'s code. It is asked of the service once, when no
    /// work holds it, and kept: it changes only with the configuration.
    fn address(&self, repo: &str) -> Option<String> {
        let mut kept = self
            .addresses
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(a) = kept.get(repo) {
            return a.clone();
        }
        let given = self.host.try_lock().ok()?.address(repo);
        kept.insert(repo.to_string(), given.clone());
        given
    }
}

/// Calls the code host `held`, from work: a call that panics fails as an
/// error.
fn call<T>(
    held: &Held,
    f: impl FnOnce(&mut dyn CodeHost) -> Result<T, String>,
) -> Result<T, String> {
    let mut host = held.lock().unwrap_or_else(PoisonError::into_inner);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(host.as_mut())))
        .unwrap_or_else(|_| Err("the code host call panicked".into()))
}

/// Where a read goes: the service, its id and its name for the repository.
type Route = (Held, &'static str, String);

/// The repository of `project` as a read needs it, asked of the service from
/// the read's own work.
fn repo_of(route: &Route, project: &ProjectId) -> Result<read::Repo, String> {
    let (held, id, name) = route;
    let url = call(held, |h| {
        h.clone_address(name)
            .ok_or_else(|| format!("code host \"{id}\" gives no address to clone {name} from"))
    })?;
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
    fn point(self, held: &Held) -> Result<Point, String> {
        Ok(match self {
            Self::Default => Point::Default,
            Self::Commit(id) => Point::Commit(id),
            Self::Pull(number) => {
                let head = call(held, |h| Ok(h.pull_ref(&number)))?;
                Point::Pull { number, head }
            }
        })
    }
}

/// What reading an issue's pull requests found: each one's repository, number
/// and what the code host said.
struct PullsRead {
    issue: IssueId,
    pulls: Vec<(ProjectId, String, Result<Pull, String>)>,
}

/// What reading the main pipeline before a merge found.
struct MainRead {
    issue: IssueId,
    repo: ProjectId,
    number: String,
    checks: Result<Checks, String>,
}

/// What a try to merge found.
struct MergeTried {
    issue: IssueId,
    repo: ProjectId,
    number: String,
    tried: Result<Tried, String>,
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

/// What a try to merge one pull request found.
enum Tried {
    /// It merged, now or before.
    Merged,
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

impl CodeHosts {
    /// Adds a code host. The root package calls this once per compiled-in service.
    pub fn add(&mut self, adapter: Box<dyn CodeHost>) {
        let adapter = Adapter::new(adapter);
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

    /// Follows the channel each project's `webhook_channel` setting names, on
    /// its code host's service, and takes in what each brought: each issue in
    /// review whose pull request a delivery names, or whose repository a
    /// delivery or a connect concerns as a whole, is marked to read. Returns
    /// the channels' states the world does not hold yet.
    fn hear(&mut self, world: &World, waiting: &[&Issue]) -> Vec<Event> {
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
            }
        }
        let mut heard: BTreeMap<ProjectId, (Heard, bool)> = BTreeMap::new();
        for (id, (host, repo, url)) in &now {
            let Some(channel) = self.channel_of(host) else {
                continue;
            };
            channel.follow(repo, url);
            let h = channel.take(repo);
            let seen = self.connects.entry(id.clone()).or_default();
            let reconnected = h.connects > *seen;
            *seen = h.connects;
            if h.connected {
                self.connected.insert(id.clone());
            } else {
                self.connected.remove(id);
            }
            match &h.refused {
                Some(why) => self.refused.insert(id.clone(), why.clone()),
                None => self.refused.remove(id),
            };
            heard.insert(id.clone(), (h, reconnected));
        }
        self.followed = now;
        // A delivery for a pull request no longer in review, as one merged or
        // closed, names no issue here and reads nothing.
        for i in waiting {
            let open = |repo: &ProjectId| !i.merged.contains(repo);
            let named = i.pulls.iter().any(|(repo, number)| {
                open(repo)
                    && heard.get(repo).is_some_and(|(h, reconnected)| {
                        *reconnected || h.every_pull || h.pulls.contains(number)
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
        for id in world.projects.keys() {
            let state = if self.followed.contains_key(id) {
                if self.connected.contains(id) {
                    ChannelState::Connected
                } else {
                    ChannelState::Lost
                }
            } else if world.channels.contains_key(id) && channel_url(id).is_empty() {
                // Its channel was taken out of the configuration.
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
                let by_commit = *by_commit;
                Ok(Answer::Later(Box::new(move || {
                    let mut pulls = Vec::new();
                    for (route, project, number) in wanted {
                        let repo = repo_of(&route, &project)?;
                        let head = call(&route.0, |h| Ok(h.pull_ref(&number)))?;
                        pulls.push(read::Pull { head, repo, number });
                    }
                    read::change(copies, pulls, by_commit)
                })))
            }
            Command::Show { project, path, at } => {
                let route = self.host_for(world, project)?;
                let (aim, words) = Self::aim(world, project, at.as_ref())?;
                let copies = self.shared_copies()?;
                let (path, project) = (path.clone(), project.clone());
                Ok(Answer::Later(Box::new(move || {
                    let repo = repo_of(&route, &project)?;
                    let point = aim.point(&route.0)?;
                    read::show(copies, repo, path, point, words)
                })))
            }
            Command::Search {
                project,
                pattern,
                at,
            } => {
                let route = self.host_for(world, project)?;
                let (aim, words) = Self::aim(world, project, at.as_ref())?;
                let copies = self.shared_copies()?;
                let (pattern, project) = (pattern.clone(), project.clone());
                Ok(Answer::Later(Box::new(move || {
                    let repo = repo_of(&route, &project)?;
                    let point = aim.point(&route.0)?;
                    read::search(copies, repo, pattern, point, words)
                })))
            }
            Command::Ci { issue } => {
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
                    asked.push((self.host_for(world, &project)?, project, number, merged));
                }
                let asks = Arc::clone(&self.ci_asks);
                // CI is read from the code host away from the loop, and an ask
                // for a pull request whose CI is being read takes that read's answer.
                Ok(Answer::Later(Box::new(move || {
                    let (mut parts, mut failed) = (Vec::new(), Vec::new());
                    for ((held, id, name), project, number, merged) in asked {
                        let what = format!("{project} ({name})");
                        let key = (id, name.clone(), number.clone());
                        let runs = asks.ask(key, || {
                            call(&held, |h| h.ci(&name, &number).map_err(|e| e.to_string()))
                        });
                        match runs {
                            Ok(runs) => parts.push(read::ci(&what, &number, merged, &runs)),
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
                    Ok(parts.join("\n"))
                })))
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

    /// Reads every unmerged pull request of an issue, and says what to report:
    /// each branch the world does not hold yet; then a conflict in the first one
    /// that has it, and each one a person closed without merging; else, while CI
    /// has not been reported, a failure in any at once, with the repository named
    /// when the issue has several, or a pass once every one has passed. A branch
    /// is compared with the world's, so a pull request read every `ci_every`
    /// reports its branch once, and again only when it changes. `read` is what
    /// the code host said of each, in the order they were read.
    fn found(
        &mut self,
        world: &World,
        issue: &Issue,
        read: Vec<(ProjectId, String, Result<Pull, String>)>,
    ) -> Result<Vec<Event>, String> {
        let several = issue.pulls.len() > 1;
        let (mut failed, mut pending) = (Vec::new(), false);
        let mut events = Vec::new();
        let (mut conflict, mut closed) = (None, Vec::new());
        for (repo, number, pull) in read {
            // Merged or replaced since the read began: what it said is stale.
            if issue.merged.contains(&repo) || issue.pulls.get(&repo) != Some(&number) {
                continue;
            }
            let number = &number;
            let pull = pull?;
            if !pull.branch.is_empty() && issue.branches.get(&repo) != Some(&pull.branch) {
                events.push(Event::PullBranch {
                    issue: issue.id.clone(),
                    repo: repo.clone(),
                    number: number.clone(),
                    branch: pull.branch.clone(),
                });
            }
            let key = (issue.id.clone(), repo.clone(), number.clone());
            // A person closed it: no CI runs on it any more, and whatever its last
            // run said no longer counts. Its author has to replace it.
            if pull.state == PullState::Closed {
                self.no_run.remove(&key);
                closed.push(Event::PullClosed {
                    issue: issue.id.clone(),
                    repo,
                    number: number.clone(),
                });
                continue;
            }
            // After a conflict only closed ones are looked for, so the author
            // hears of every pull request to replace with it.
            if conflict.is_some() {
                continue;
            }
            // A conflict is caught on every read, even after CI finished.
            if pull.state == PullState::Open && pull.conflicting {
                conflict = Some(Event::PullConflicts {
                    issue: issue.id.clone(),
                    repo: Some(repo),
                });
                continue;
            }
            // Read without its CI, which had been reported for the round when the
            // read began: it says nothing of CI, even if a new round has started
            // since.
            let Some(checks) = pull.checks else {
                self.no_run.remove(&key);
                pending = true;
                continue;
            };
            // No checks yet usually means CI has not started on the new commit; only
            // a repository that runs no CI leaves the plan's checks to the reviewer.
            let awaited = checks == Checks::None && world.repo_flag(&issue.id, &repo, "ci");
            if awaited {
                // A second read with none may mean no run is coming.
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
                Checks::Failed { failing } => failed.extend(
                    failing
                        .into_iter()
                        .map(|c| if several { format!("{c} ({repo})") } else { c }),
                ),
            }
        }
        // The conflict first: the loop sends the issue back for it, and then adds
        // each closed one to the same fixes. Neither leaves a CI result to report,
        // since a pass would count for a set with a pull request gone.
        if conflict.is_some() || !closed.is_empty() {
            events.extend(conflict);
            events.extend(closed);
            return Ok(events);
        }
        let passed = failed.is_empty();
        events.extend(
            (issue.checks_ok.is_none() && (!passed || !pending)).then(|| Event::ChecksFinished {
                issue: issue.id.clone(),
                passed,
                failing: failed,
            }),
        );
        Ok(events)
    }

    /// Whether the main pipeline of `repo`, after its pull request `number` merged,
    /// lets the next repository merge: `None` when it does, the work that reads it
    /// when no answer is fresh, else what to do instead. It is read at most once
    /// each `ci_every`; in between the last answer stands.
    fn wait_for_main(
        &mut self,
        world: &World,
        issue: &IssueId,
        repo: &ProjectId,
        number: &str,
    ) -> Option<Outcome> {
        let every = self
            .every_ms
            .unwrap_or_else(|| world.setting_number(issue, None, "ci_every") * 1000);
        let key = (issue.clone(), repo.clone(), number.to_string());
        if let Some((at, last)) = self.main_read.get(&key)
            && at.elapsed() < Duration::from_millis(every)
        {
            return match last {
                Wait::Passed => None,
                last => Some(last.outcome(issue, repo)),
            };
        }
        let (held, _, name) = match self.host_for(world, repo) {
            Ok(route) => route,
            Err(e) => return self.waited(issue.clone(), repo.clone(), number.into(), Err(e)),
        };
        self.merging.insert(issue.clone());
        let (issue, repo, number) = (issue.clone(), repo.clone(), number.to_string());
        let lost = (issue.clone(), repo.clone(), number.clone());
        Some(Outcome::later(Work::blocking_or(
            move || {
                let checks = call(&held, |h| {
                    h.main_pipeline(&name, &number).map_err(|e| e.to_string())
                });
                MainRead {
                    issue,
                    repo,
                    number,
                    checks,
                }
            },
            move |why| MainRead {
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
    ) -> Option<Outcome> {
        let key = (issue.clone(), repo.clone(), number);
        let wait = match checks {
            Ok(Checks::Passed) => Wait::Passed,
            Ok(Checks::Pending) => Wait::Running,
            // Read just after a merge, the run may not exist yet.
            Ok(Checks::None) => Wait::NoRun {
                again: matches!(self.main_read.get(&key), Some((_, Wait::NoRun { .. }))),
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
        self.main_read.insert(key, (Instant::now(), wait));
        outcome
    }

    /// Merges the next unmerged pull request of the issue, in the plan's order,
    /// once the one before it has a passing main pipeline.
    /// `main_passed` when the main pipeline before it has just been read as
    /// passing, so it is not read again.
    fn merge_next(&mut self, world: &World, issue: &IssueId, main_passed: bool) -> Outcome {
        let Some(i) = world.issues.get(issue) else {
            return Outcome::Failed(format!("{issue} is not known"));
        };
        // An issue from an older log may name repositories it has no pull request
        // in; only those it has one in merge.
        let repos: Vec<ProjectId> = world
            .repos_of(i)
            .into_iter()
            .filter(|r| i.pulls.contains_key(r))
            .collect();
        if repos.is_empty() {
            return Outcome::Failed(format!("{issue} has no pull request on record"));
        }
        let Some(at) = repos.iter().position(|r| !i.merged.contains(r)) else {
            // Every pull request merged; the loop only needs to hear it.
            return Outcome::Done {
                events: vec![Event::Merged {
                    issue: issue.clone(),
                    repo: None,
                }],
                effects: Vec::new(),
            };
        };
        let repo = repos[at].clone();
        let Some(number) = i.pulls.get(&repo).cloned() else {
            return Outcome::Failed(format!("{issue} has no pull request on record for {repo}"));
        };
        if let Some((why, at)) = self.merge_failed.get(issue)
            && at.elapsed() < MERGE_RETRY_AFTER
        {
            return Outcome::Failed(format!("{why}; tried again a minute after it failed"));
        }
        // The repository before this one must be passing on its main branch first.
        if let Some(before) = at.checked_sub(1).map(|b| &repos[b])
            && !main_passed
            && world.repo_flag(issue, before, "ci")
            && let Some(prev) = i.pulls.get(before)
            && let Some(wait) = self.wait_for_main(world, issue, before, prev)
        {
            return wait;
        }
        let how = world
            .setting_text(issue, None, "merge")
            .unwrap_or_else(|| "squash".into());
        let (held, _, name) = match self.host_for(world, &repo) {
            Ok(found) => found,
            Err(e) => return Outcome::Failed(e),
        };
        self.merging.insert(issue.clone());
        let issue = issue.clone();
        // A merge whose work panicked is taken as failed and tried again later.
        let lost = (issue.clone(), repo.clone(), number.clone());
        Outcome::later(Work::blocking_or(
            move || {
                let tried = call(&held, |host| {
                    // Its CI has passed already: the merge needs only its state.
                    let pull = host
                        .pull(&name, &number, false)
                        .map_err(|e| e.to_string())?;
                    Ok(match pull.state {
                        // Merged already, by a person or an earlier try.
                        PullState::Merged => Ok(Tried::Merged),
                        // A person closed it: no merge is asked for, and the loop drops it.
                        PullState::Closed => Ok(Tried::Closed),
                        PullState::Open if pull.conflicting => Ok(Tried::Refused(format!(
                            "pull request {number} conflicts with the branch it merges into"
                        ))),
                        // Asking to merge it would only fail, every time. The command is
                        // `gh`'s: no other service reports drafts yet.
                        PullState::Open if pull.draft => Ok(Tried::Refused(format!(
                            "pull request {number} is a draft: mark it ready for review with \
                         `gh pr ready {number} -R {name}`"
                        ))),
                        PullState::Open => match host.merge(&name, &number, &how) {
                            Ok(()) => Ok(Tried::Merged),
                            Err(e)
                                if ["not mergeable", "merge conflict", "conflicts"]
                                    .iter()
                                    .any(|w| e.to_string().to_lowercase().contains(w)) =>
                            {
                                Ok(Tried::Refused(format!(
                                    "pull request {number} is not mergeable: {e}"
                                )))
                            }
                            Err(e) => Err(e.to_string()),
                        },
                    })
                })
                .and_then(|tried| tried);
                MergeTried {
                    issue,
                    repo,
                    number,
                    tried,
                }
            },
            move |why| MergeTried {
                issue: lost.0,
                repo: lost.1,
                number: lost.2,
                tried: Err(why),
            },
        ))
    }

    /// Takes in what a try to merge found.
    fn merge_tried(&mut self, tried: MergeTried) -> Outcome {
        let MergeTried {
            issue,
            repo,
            number,
            tried,
        } = tried;
        match tried {
            Ok(Tried::Merged) => {
                self.merge_failed.remove(&issue);
                Outcome::Done {
                    events: vec![Event::Merged {
                        issue,
                        repo: Some(repo),
                    }],
                    effects: Vec::new(),
                }
            }
            // Its author reopens it or opens another, and names that with ready.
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
            // Only its author can fix it: back to work, and no retry is due.
            Ok(Tried::Refused(reason)) => {
                self.merge_failed.remove(&issue);
                refused(&issue, reason)
            }
            Err(e) => {
                self.merge_failed.insert(issue, (e.clone(), Instant::now()));
                Outcome::Failed(e)
            }
        }
    }
}

impl Part for CodeHosts {
    fn id(&self) -> &'static str {
        "codehost"
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        let waiting: Vec<&Issue> = world
            .issues
            .values()
            .filter(|i| {
                matches!(i.stage, Stage::InReview { .. } | Stage::Arbitration { .. })
                    && !i.pulls.is_empty()
            })
            .collect();
        let still_waiting = |id: &IssueId| waiting.iter().any(|w| &w.id == id);
        self.errors.retain(|id, _| still_waiting(id));
        self.no_run.retain(|(id, ..), _| still_waiting(id));
        let events = self.hear(world, &waiting);
        self.pending.retain(|id| still_waiting(id));
        self.reviewed.retain(|id, _| still_waiting(id));
        self.base_moved.retain(|id| still_waiting(id));
        self.recheck.retain(|id, _| still_waiting(id));
        let mut work = Vec::new();
        let mut next_ms: Option<u64> = None;
        for i in waiting {
            let issue = i.id.clone();
            if self.reading.contains(&issue) {
                continue;
            }
            // An issue whose every open pull request is on a connected channel
            // is read when a delivery says so; one whose last read failed is
            // read again on the timer. So is one whose read found no CI run
            // only once: no delivery may ever come for it, as when CI skips
            // the change or the pull request conflicts, and only a second read
            // says so. Nor may one come after the person sets `ci` to false for
            // a repository that runs none, as that problem tells them to: the
            // timer reads it, and the read reports the checks.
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
                    .all(|repo| self.connected.contains(repo));
            // A new issue in review, a new round, a new pull request, or CI
            // asked for again after it was reported.
            let reported = i.checks_ok.is_some();
            let changed = match self.reviewed.get_mut(&issue) {
                None => true,
                Some((round, pulls, was)) => {
                    let again = *was && !reported;
                    *was = reported;
                    *round != i.round || *pulls != i.pulls || again
                }
            };
            let every = self
                .every_ms
                .unwrap_or_else(|| world.setting_number(&issue, None, "ci_every") * 1000);
            if !woken {
                if quiet && !changed {
                    if let Some(at) = recheck {
                        next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
                    }
                    continue;
                }
                if !quiet
                    && let Some(at) = self.read_at.get(&issue).map(|at| at + every)
                    && now_ms < at
                {
                    next_ms = Some(next_ms.map_or(at, |n| n.min(at)));
                    continue;
                }
            }
            self.reviewed
                .insert(issue.clone(), (i.round, i.pulls.clone(), reported));
            self.pending.remove(&issue);
            self.read_at.insert(issue.clone(), now_ms);
            let next = (now_ms + every).max(now_ms + 1);
            if self.base_moved.remove(&issue) {
                self.recheck.insert(issue.clone(), next);
            } else if rechecked {
                self.recheck.remove(&issue);
            }
            // CI is read only until it has been reported for this round: after
            // that only a conflict, a close or a new branch can change anything.
            let ci = i.checks_ok.is_none();
            let mut reads = Vec::new();
            let mut missing = None;
            for repo in world.repos_of(i) {
                let Some(number) = i.pulls.get(&repo).filter(|_| !i.merged.contains(&repo)) else {
                    continue;
                };
                match self.host_for(world, &repo) {
                    Ok(route) => reads.push((repo, number.clone(), route)),
                    Err(e) => {
                        missing = Some(e);
                        break;
                    }
                }
            }
            if let Some(e) = missing {
                self.errors.insert(issue.clone(), format!("{issue}: {e}"));
                next_ms = Some(next_ms.map_or(next, |n| n.min(next)));
                continue;
            }
            self.reading.insert(issue.clone());
            // A read whose work panicked reads as failed for each pull request,
            // so nothing is reported from it and the issue is read again.
            let asked: Vec<(ProjectId, String)> = reads
                .iter()
                .map(|(repo, number, _)| (repo.clone(), number.clone()))
                .collect();
            let lost_issue = issue.clone();
            work.push(Work::blocking_or(
                move || PullsRead {
                    issue,
                    pulls: reads
                        .into_iter()
                        .map(|(repo, number, (held, _, name))| {
                            let pull = call(&held, |h| {
                                h.pull(&name, &number, ci).map_err(|e| e.to_string())
                            });
                            (repo, number, pull)
                        })
                        .collect(),
                },
                move |why| PullsRead {
                    issue: lost_issue,
                    pulls: asked
                        .into_iter()
                        .map(|(repo, number)| (repo, number, Err(why.clone())))
                        .collect(),
                },
            ));
        }
        // A failed merge and a main pipeline's answer matter only while their
        // issue merges: once it has moved on they are forgotten.
        let merging = |id: &IssueId| {
            world
                .issues
                .get(id)
                .is_some_and(|i| i.stage == Stage::Merging)
        };
        self.merge_failed.retain(|id, _| merging(id));
        self.main_read
            .retain(|(id, ..), (_, wait)| merging(id) && !matches!(wait, Wait::Passed));
        // A failed merge is tried again a minute later, and a main pipeline that
        // is not through yet is read again once its last answer is `ci_every`
        // old: the loop asks for the merge again then. Not for a merge that runs
        // now, whose answer brings the next step, nor for an issue the loop
        // does not offer a merge while it is paused.
        let offered = |id: &IssueId| {
            !self.merging.contains(id) && world.issues.get(id).is_some_and(|i| !world.paused(i))
        };
        let left = |at: &Instant, wait: Duration| {
            let ms = wait.saturating_sub(at.elapsed()).as_millis();
            now_ms + u64::try_from(ms).unwrap_or(u64::MAX).max(1)
        };
        let retries = self
            .merge_failed
            .iter()
            .filter(|(id, _)| offered(id))
            .map(|(_, (_, at))| left(at, MERGE_RETRY_AFTER));
        let rereads = self
            .main_read
            .iter()
            .filter(|((id, ..), _)| offered(id))
            .map(|((issue, ..), (at, _))| {
                let every = self
                    .every_ms
                    .unwrap_or_else(|| world.setting_number(issue, None, "ci_every") * 1000);
                left(at, Duration::from_millis(every))
            });
        let next_ms = next_ms.into_iter().chain(retries).chain(rereads).min();
        Due {
            events,
            work,
            next_ms,
        }
    }

    fn wake_with(&mut self, wake: Wake) {
        for channel in self.adapters.iter().filter_map(|a| a.channel.as_ref()) {
            channel.wake_with(wake.clone());
        }
        self.wake = wake;
    }

    fn problem(&self) -> Option<String> {
        // Made from what the last reads found, so it stays listed between reads.
        let no_run = self.no_run.iter().filter(|(_, again)| **again);
        let problems: Vec<String> =
            self.errors
                .values()
                .cloned()
                .chain(no_run.map(|((issue, repo, number), _)| {
                    format!(
                        "{issue}: still no CI run on pull request {number} in {repo}; set ci to \
                     false for {repo} if it runs none there"
                    )
                }))
                .chain(self.refused.iter().map(|(repo, why)| {
                    format!("{repo}: a delivery on its channel was refused: {why}")
                }))
                .collect();
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    fn settled(&mut self, note: Note, world: &World, _now_ms: u64) -> Outcome {
        let note = match note.downcast::<PullsRead>() {
            Ok(read) => {
                let PullsRead { issue, pulls } = *read;
                self.reading.remove(&issue);
                // Read for review: an issue that has left review since takes nothing
                // from it.
                let Some(i) = world.issues.get(&issue).filter(|i| {
                    matches!(i.stage, Stage::InReview { .. } | Stage::Arbitration { .. })
                }) else {
                    return Outcome::done();
                };
                let i = i.clone();
                return match self.found(world, &i, pulls) {
                    Ok(events) => {
                        self.errors.remove(&issue);
                        Outcome::Done {
                            events,
                            effects: Vec::new(),
                        }
                    }
                    Err(e) => {
                        self.errors.insert(issue.clone(), format!("{issue}: {e}"));
                        Outcome::done()
                    }
                };
            }
            Err(note) => note,
        };
        let note = match note.downcast::<MainRead>() {
            Ok(read) => {
                let MainRead {
                    issue,
                    repo,
                    number,
                    checks,
                } = *read;
                self.merging.remove(&issue);
                return match self.waited(issue.clone(), repo, number, checks) {
                    Some(outcome) => outcome,
                    None => self.merge_next(world, &issue, true),
                };
            }
            Err(note) => note,
        };
        match note.downcast::<MergeTried>() {
            Ok(tried) => {
                self.merging.remove(&tried.issue);
                self.merge_tried(*tried)
            }
            Err(_) => Outcome::done(),
        }
    }

    fn carry_out(&mut self, effect: &Effect, world: &World) -> Outcome {
        let Effect::Merge { issue } = effect else {
            return Outcome::NotMine;
        };
        // Asked again while its merge runs: it is being done.
        if self.merging.contains(issue) {
            return Outcome::done();
        }
        self.merge_next(world, issue, false)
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
                    },
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use temet_work_core::host::{carry_out_here, due_here};
    use temet_work_core::ids::ProjectId;
    use temet_work_core::settings::{Scope, Value};

    fn pull(number: &str, checks: Checks) -> Pull {
        Pull {
            number: number.into(),
            state: PullState::Open,
            checks: Some(checks),
            conflicting: false,
            draft: false,
            // None, so that only a test about branches sees them reported.
            branch: String::new(),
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

    struct Writable;

    impl contract::Harness for Writable {
        fn repo(&self) -> String {
            "city/ankh".into()
        }
        fn pull(&self) -> String {
            "58".into()
        }
        fn mergeable(&self) -> Option<String> {
            Some("57".into())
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
                issue: issue.clone(),
                title: format!("issue {key}"),
                milestone: None,
                depends_on: vec![],
                order: 1,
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
    fn the_fake_passes_the_contract() {
        let mut host = fake();
        for (_, p) in &mut host.pulls {
            p.branch = format!("ankh-{}", p.number);
        }
        host.clones
            .insert("city/ankh".into(), "/srv/git/city/ankh.git".into());
        host.runs.push((
            "city/ankh".into(),
            "58".into(),
            vec![
                CheckRun {
                    name: "rust".into(),
                    state: RunState::Failed,
                    log: Some("test clock::strikes_thirteen ... FAILED".into()),
                    summary: String::new(),
                    address: None,
                },
                CheckRun {
                    name: "docs".into(),
                    state: RunState::Passed,
                    log: None,
                    summary: String::new(),
                    address: None,
                },
            ],
        ));
        assert_eq!(contract::check(&mut host, &Writable), Ok(()));
        // A code host that reports no branch fails it.
        assert_eq!(
            contract::check(&mut fake(), &Writable),
            Err("a pull request reports its branch".into())
        );
        // So does one with no clone address, and one whose failing check says
        // nothing of why.
        let mut no_clone = fake();
        for (_, p) in &mut no_clone.pulls {
            p.branch = format!("ankh-{}", p.number);
        }
        assert_eq!(
            contract::check(&mut no_clone, &Writable),
            Err("the repository has a clone address that holds its name".into())
        );
        host.runs[0].2[0].log = None;
        assert_eq!(
            contract::check(&mut host, &Writable),
            Err("a failing check gives its log, or else its summary or web address".into())
        );
    }

    #[test]
    fn reports_finished_ci_once_per_read_and_waits_on_running_ci() {
        let w = in_review();
        let mut part = CodeHosts::default();
        part.add(Box::new(fake()));
        let polled = due_here(&mut part, &w, 0);
        assert_eq!(polled.problem, None);
        assert_eq!(
            polled.events,
            vec![
                Event::ChecksFinished {
                    issue: IssueId::new("ankh", "1"),
                    passed: true,
                    failing: vec![],
                },
                Event::ChecksFinished {
                    issue: IssueId::new("ankh", "3"),
                    passed: false,
                    failing: vec!["rust".into()],
                },
            ]
        );
        assert_eq!(
            due_here(&mut part, &w, 30_000 - 1).events,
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
        // 57 passed and 59 failed; 58 still runs.
        for e in due_here(&mut part, &w, 0).events {
            w.apply(&e);
        }
        assert_eq!(
            reads_of(&reads),
            asked(&[("57", true), ("58", true), ("59", true)])
        );
        // ankh#1 waits on its review with its CI reported, ankh#3 went back to
        // its author, and ankh#2's CI is still read.
        let polled = due_here(&mut part, &w, 1);
        assert_eq!(polled.events, vec![]);
        assert_eq!(reads_of(&reads), asked(&[("57", false), ("58", true)]));
        // A new round, as after the author names a new change with ready.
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
        // The round started after the read without CI began.
        if let Some(i) = w.issues.get_mut(&one) {
            i.checks_ok = None;
        }
        assert_eq!(part.settled(read, &w, 0), Outcome::done());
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
            Outcome::Done { .. }
        ));
        assert_eq!(reads_of(&reads), asked(&[("57", false)]));
    }

    /// Waits, up to a second, until `ready` holds.
    fn until(what: &str, ready: impl Fn() -> bool) {
        let start = Instant::now();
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
        // An ask after the call ended makes one of its own.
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
        // The second try comes at once: a draft is not held back like a failed merge.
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
            issue: watch_12(),
            title: "A night shift rota".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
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

        // The author names 58; review approves and its checks pass.
        w.apply(&Event::PullRequestReady {
            issue: watch_12(),
            pull: None,
            pulls: [(ProjectId::new("watch"), "58".to_string())].into(),
            replies: Vec::new(),
        });
        let read = due_here(&mut part, &w, 0);
        assert!(
            read.events.contains(&Event::PullBranch {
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
        // Pull request 57 on `branch`, with CI still running so only the branch shows.
        let on = |part: &mut CodeHosts, branch: &str| {
            let mut host = FakeCodeHost {
                pulls: vec![watch_pull("57", PullState::Open, branch)],
                ..Default::default()
            };
            host.pulls[0].1.checks = Some(Checks::Pending);
            part.adapters = vec![Adapter::new(Box::new(host))];
        };
        let reported = |branch: &str| {
            vec![Event::PullBranch {
                issue: watch_12(),
                repo: ProjectId::new("watch"),
                number: "57".into(),
                branch: branch.into(),
            }]
        };
        let held = |w: &World| w.issues[&watch_12()].branches[&ProjectId::new("watch")].clone();
        on(&mut part, "watch-12-night-shift");
        let first = due_here(&mut part, &w, 0).events;
        assert_eq!(first, reported("watch-12-night-shift"));
        for e in &first {
            w.apply(e);
        }
        assert_eq!(held(&w), "watch-12-night-shift");
        assert_eq!(
            due_here(&mut part, &w, 1).events,
            vec![],
            "the world holds it"
        );

        // The branch changes: it is reported again, once.
        on(&mut part, "watch-12-night-shift-2");
        let changed = due_here(&mut part, &w, 2).events;
        assert_eq!(changed, reported("watch-12-night-shift-2"));
        for e in &changed {
            w.apply(e);
        }
        assert_eq!(held(&w), "watch-12-night-shift-2");
        assert_eq!(
            due_here(&mut part, &w, 3).events,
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
        // What a code host may still say of a closed one: no conflict follows.
        p.conflicting = true;
        let mut part = CodeHosts::default().every(0);
        part.add(Box::new(FakeCodeHost {
            pulls: vec![(repo, p)],
            ..Default::default()
        }));
        let read = due_here(&mut part, &w, 0);
        assert_eq!(read.problem, None);
        assert_eq!(
            read.events,
            vec![
                Event::PullBranch {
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
            let read = due_here(&mut part, &w, now);
            assert_eq!(read.events, vec![closed_57()], "read {now}");
            assert_eq!(read.problem, None, "read {now}");
        }
        // Open, the same pull request is waited on, and a second read lists it.
        let mut open = CodeHosts::default().every(0);
        open.add(Box::new(host(PullState::Open)));
        assert_eq!(due_here(&mut open, &w, 0).events, vec![]);
        assert!(
            due_here(&mut open, &w, 1)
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
        // ankh#3 is read again after the default 30 seconds; ankh#1 after 300.
        let at_31s = due_here(&mut part, &w, 31_000).events;
        assert!(finished(&at_31s, "3"));
        assert!(!finished(&at_31s, "1"));
        assert!(finished(&due_here(&mut part, &w, 300_000).events, "1"));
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
        part.adapters = vec![Adapter::new(Box::new(host))];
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
        assert_eq!(
            due_here(&mut part, &w, 1).problem,
            Some(format!("{error}; {}", no_run("1", "57")))
        );
        set_57(&mut part, Checks::Pending);
        assert_eq!(due_here(&mut part, &w, 2).problem.as_deref(), Some(error));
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
        // A code host this build lacks gives none.
        assert_eq!(code("lancre"), None);
        assert!(addresses.values().all(|a| a.issues.is_none()));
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
            issue: issue.clone(),
            title: "t".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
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
        }
    }

    #[test]
    fn two_adapters_each_project_has_its_ci_read_from_its_own() {
        let polled = due_here(&mut part_of(two(&REPOS)), &on_two_hosts(), 0);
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
        let polled = due_here(&mut part, &w, 0);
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

    // An issue that changes two repositories, in the order [ui, svc].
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
                issue: gld(),
                title: "t".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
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
        fn ci_must_pass_on_every_pull_request_and_a_failure_names_its_repository() {
            let w = world(Stage::InReview { round: 1 });
            let polled = due_here(&mut part(host(Checks::Passed, failed("rust"))), &w, 0);
            assert_eq!(
                polled.events,
                vec![Event::ChecksFinished {
                    issue: gld(),
                    passed: false,
                    failing: vec!["rust (svc)".into()],
                }]
            );
            let polled = due_here(&mut part(host(Checks::Passed, Checks::Passed)), &w, 0);
            assert!(matches!(
                polled.events.as_slice(),
                [Event::ChecksFinished { passed: true, .. }]
            ));
            let polled = due_here(&mut part(host(Checks::Passed, Checks::Pending)), &w, 0);
            assert_eq!(polled.events, vec![], "svc is still running");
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

        fn merged(repo: &str) -> Outcome {
            Outcome::Done {
                events: vec![Event::Merged {
                    issue: gld(),
                    repo: Some(pid(repo)),
                }],
                effects: vec![],
            }
        }

        #[test]
        fn svc_merges_only_after_uis_main_pipeline_passed_and_the_close_fires_once() {
            let mut w = world(Stage::Merging);
            let fake = host(Checks::Passed, Checks::Passed);
            let repos = fake.merged_repos.clone();
            let mains = fake.mains.clone();
            let mut part = part(fake);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            w.apply(&Event::Merged {
                issue: gld(),
                repo: Some(pid("ui")),
            });
            // ui's main pipeline is running: nothing merges, nothing is reported.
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("svc"));
            assert_eq!(*repos.lock().expect("lock"), ["group/ui", "group/svc"]);
            let effects = w.apply(&Event::Merged {
                issue: gld(),
                repo: Some(pid("svc")),
            });
            let closes = effects
                .iter()
                .filter(|e| matches!(e, Effect::Close { .. }))
                .count();
            assert_eq!(closes, 1);
            assert_eq!(w.issues[&gld()].stage, Stage::Done);
        }

        #[test]
        fn a_review_read_that_was_lost_reports_nothing_and_is_read_again() {
            let w = world(Stage::InReview { round: 1 });
            let mut part = part(host(Checks::Passed, Checks::Passed));
            part.reading.insert(gld());
            let lost = PullsRead {
                issue: gld(),
                pulls: vec![(pid("ui"), "1".into(), Err("the work panicked".into()))],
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            w.apply(&Event::Merged {
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("svc"));
            w.apply(&Event::Merged {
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
                .insert(gld(), ("Base branch was modified".into(), Instant::now()));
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
        fn a_failed_main_pipeline_merges_nothing_further_and_goes_back_to_the_author() {
            let mut w = world(Stage::Merging);
            let fake = host(Checks::Passed, Checks::Passed);
            let repos = fake.merged_repos.clone();
            fake.mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), failed("deploy-tests"));
            let mut part = part(fake);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            w.apply(&Event::Merged {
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            w.apply(&Event::Merged {
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("svc"));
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
            let read = due_here(&mut part_of(two_with_pulls()), &w, 0);
            assert_eq!(read.problem, None);
            assert_eq!(
                read.events,
                vec![Event::ChecksFinished {
                    issue: gld(),
                    passed: false,
                    failing: vec!["fake (ui)".into(), "other (svc)".into()],
                }]
            );

            w.issues.get_mut(&gld()).expect("issue").stage = Stage::Merging;
            let hosts = two_with_pulls();
            let repos = hosts.each_ref().map(|h| h.merged_repos.clone());
            // ui's main pipeline passes on its own host and fails on the other.
            hosts[1]
                .mains
                .lock()
                .expect("lock")
                .insert("group/ui".into(), failed("other"));
            let mut part = part_of(hosts);
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            w.apply(&Event::Merged {
                issue: gld(),
                repo: Some(pid("ui")),
            });
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("svc"));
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
                let read = due_here(&mut part(fake), &world(Stage::InReview { round: 1 }), 0);
                assert_eq!(read.events, reported, "ui {ui:?}, svc {svc:?}");
            }
            // Both closed: the author is told of both, in the round it had.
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
            let read = due_here(&mut part(fake), &w, 0);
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
            let polled = due_here(&mut part(host(Checks::Passed, Checks::None)), &w, 0);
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            w.apply(&Event::Merged {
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("svc"));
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            w.apply(&Event::Merged {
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("ui"));
            let effects = w.apply(&Event::Merged {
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
            assert_eq!(carry_out_here(&mut part, &merge(), &w, 0), merged("svc"));
            assert_eq!(*repos.lock().expect("lock"), ["group/svc"]);
        }
    }
}

#[cfg(test)]
#[path = "channel_tests.rs"]
mod channel_tests;
