//! The contract every code host runs: the fake, each service in this
//! repository, and a code host outside it through its bridge.

use ::codehost::{Blocked, BlockingCodeHost, CodeHost, PullState, RunState};
use temet_work_core::work::block_on;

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

    /// The commit the merge of pull request [`Harness::pull`] made on the
    /// default branch, when it has merged; none when it has not.
    fn merge_commit(&self) -> Option<String>;
}

/// A commit no repository has.
pub const NO_COMMIT: &str = "0000000000000000000000000000000000000000";

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

/// Runs the contract against a code host whose calls block, one call at a
/// time. Returns the first step that failed, in words.
pub fn check_blocking(
    host: &mut dyn BlockingCodeHost,
    harness: &dyn Harness,
) -> Result<(), String> {
    check(&Blocked::new(host), harness)
}

/// Runs the contract, each call to its end on this thread. Returns the
/// first step that failed, in words.
pub fn check(host: &dyn CodeHost, harness: &dyn Harness) -> Result<(), String> {
    let repo = harness.repo();
    let number = harness.pull();
    ensure(
        host.address(&repo)
            .is_some_and(|a| a.starts_with("https://") && a.contains(&repo)),
        "the repository's code has an https address that holds its name",
    )?;
    let pull = block_on(host.pull(&repo, &number, true)).map_err(|e| format!("pull: {e}"))?;
    ensure(
        pull.number == number,
        "a pull request reports its own number",
    )?;
    ensure(!pull.branch.is_empty(), "a pull request reports its branch")?;
    ensure(
        pull.checks.is_some(),
        "a pull request read with its CI reports its CI",
    )?;
    let alone =
        block_on(host.pull(&repo, &number, false)).map_err(|e| format!("pull without CI: {e}"))?;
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
    let runs = block_on(host.ci(&repo, &number)).map_err(|e| format!("ci: {e}"))?;
    ensure(
        alone.runs.is_none(),
        "a pull request read without its CI gives no checks",
    )?;
    if let Some(read) = pull.runs.clone() {
        ensure(
            !pull.head.is_empty(),
            "a pull request read with its checks names its head commit",
        )?;
        let logged = block_on(host.logs(&repo, read)).map_err(|e| format!("logs: {e}"))?;
        ensure(
            logged == runs,
            "the checks a read gives, with their logs, are the checks ci gives",
        )?;
    }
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
        block_on(host.ci(&repo, "999999999")).is_err(),
        "the checks of a pull request the code host does not have are an error",
    )?;
    ensure(
        block_on(host.pull(&repo, "999999999", false)).is_err(),
        "a pull request the code host does not have is an error",
    )?;
    ensure(
        block_on(host.pull("no-such/repository", &number, false)).is_err(),
        "an unknown repository is an error",
    )?;
    ensure(
        block_on(host.main_pipeline(&repo, "999999999")).is_err(),
        "the main pipeline of a pull request the code host does not have is an error",
    )?;
    if pull.state == PullState::Merged {
        block_on(host.main_pipeline(&repo, &number))
            .map_err(|e| format!("main pipeline of a merged pull request: {e}"))?;
    } else {
        ensure(
            block_on(host.main_pipeline(&repo, &number)).is_err(),
            "the main pipeline of a pull request that has not merged is an error",
        )?;
    }
    if let Some(commit) = harness.merge_commit() {
        let made = block_on(host.pull_of_commit(&repo, &commit))
            .map_err(|e| format!("pull of commit: {e}"))?;
        ensure(
            made.is_some_and(|p| p.number == number),
            "a merged pull request's merge commit gives its number",
        )?;
    }
    ensure(
        matches!(block_on(host.pull_of_commit(&repo, NO_COMMIT)), Ok(None)),
        "a commit no pull request made gives none",
    )?;
    if let Some(n) = harness.mergeable() {
        block_on(host.merge(&repo, &n, "squash", None)).map_err(|e| format!("merge: {e}"))?;
        let after =
            block_on(host.pull(&repo, &n, false)).map_err(|e| format!("pull after merge: {e}"))?;
        ensure(
            after.state == PullState::Merged,
            "a merged pull request reads as merged",
        )?;
        block_on(host.main_pipeline(&repo, &n))
            .map_err(|e| format!("main pipeline after merge: {e}"))?;
        ensure(
            block_on(host.merge(&repo, &n, "squash", None)).is_err(),
            "merging twice is an error",
        )?;
    }
    Ok(())
}
