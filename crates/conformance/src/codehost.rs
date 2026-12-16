//! The contract every code host runs: the fake, each service in this
//! repository, and a code host outside it through its bridge.

use ::codehost::{Blocked, BlockingCodeHost, CodeHost, PullState, RunState};

/// What the harness of a code host that says which pull request closed an
/// issue supplies, for eval cases.
#[derive(Clone, Debug)]
pub struct Closed {
    /// A repository with closed issues.
    pub repo: String,
    /// Each issue a merged pull request into its default branch closed, as
    /// (issue, pull request): the listing gives each of them.
    pub closers: Vec<(String, String)>,
    /// A pull request that closed an issue and never merged.
    pub unmerged: String,
}
use temet_work_world::work::block_on;

pub struct Linked {
    pub repo: String,
    pub issue: String,
    pub pulls: Vec<String>,
    pub linked: Vec<String>,
}

pub enum LinkedCheck {
    Expect(Linked),
    NotOffered,
    Any,
}

/// What a code host's tests supply.
pub trait Harness {
    fn linked(&self) -> LinkedCheck {
        LinkedCheck::Any
    }

    /// A repository with at least one pull request.
    fn repo(&self) -> String;

    /// The number of a pull request in it.
    fn pull(&self) -> String;

    /// Exact normalized outcomes in a fixed fixture. A live read is unconstrained.
    fn expected_checks(&self) -> Option<Vec<::codehost::ObservedRun>> {
        None
    }

    /// An open pull request the contract may merge, when the harness allows
    /// writes. A live code host's harness answers `None`: the contract never
    /// changes a real repository.
    fn mergeable(&self) -> Option<String>;

    /// The commit the merge of pull request [`Harness::pull`] made on the
    /// default branch, when it has merged; none when it has not.
    fn merge_commit(&self) -> Option<String>;

    /// Closed issues to list, for a code host that says which pull request
    /// closed an issue; none for one that does not.
    fn closed(&self) -> Option<Closed> {
        None
    }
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
    let invalid = ::codehost::tidy::Delete {
        number: harness.pull(),
        branch: "rota".into(),
        head: String::new(),
        dry_run: true,
        retired: false,
        defer: false,
    };
    match block_on(host.delete_branch(&repo, &[invalid])) {
        Ok(result) if matches!(result.as_slice(), [item] if !item.local_safe && matches!(item.action, ::codehost::tidy::Action::Keep(_))) =>
            {}
        Err(e) if ::codehost::is_not_offered(&e) => (),
        other => return Err(format!("an unverified branch must be kept: {other:?}")),
    }
    let expected = harness.linked();
    let (at, key) = match &expected {
        LinkedCheck::Expect(case) => (case.repo.as_str(), case.issue.as_str()),
        _ => (repo.as_str(), "1"),
    };
    match (&expected, block_on(host.linked_branches(at, key))) {
        (LinkedCheck::Any, Ok(_)) => (),
        (LinkedCheck::NotOffered | LinkedCheck::Any, Err(e)) if ::codehost::is_not_offered(&e) => {}
        (LinkedCheck::Expect(case), Ok(got)) => ensure(
            got.pulls == case.pulls && got.linked == case.linked,
            "an issue lists its open pull request heads and linked branches in its repository",
        )?,
        (_, got) => return Err(format!("unexpected linked branches: {got:?}")),
    }
    let number = harness.pull();
    ensure(
        host.address(&repo)
            .is_some_and(|a| a.starts_with("https://") && a.contains(&repo)),
        "the repository's code has an https address that holds its name",
    )?;
    let read =
        block_on(host.pull_observed(&repo, &number, true)).map_err(|e| format!("pull: {e}"))?;
    for run in &read.checks {
        ensure(
            !run.check.run.is_empty()
                && !run.check.branch.is_empty()
                && ::codehost::feed::commit(&run.check.head),
            "an observed check names the run, head and branch",
        )?;
        if let Some(passed) = run.passed {
            host.changes().check(
                ::codehost::feed::Source::Read,
                if passed {
                    ::codehost::feed::Kind::CheckPassed
                } else {
                    ::codehost::feed::Kind::CheckFailed
                },
            )?;
        }
    }
    if let Some(expected) = harness.expected_checks() {
        let mut observed = read.checks;
        for wanted in expected {
            let Some(index) = observed.iter().position(|run| run == &wanted) else {
                return Err(format!(
                    "a pull read missed expected run {}",
                    wanted.check.run
                ));
            };
            observed.swap_remove(index);
        }
        ensure(
            observed.is_empty(),
            "a pull read reported unexpected checks",
        )?;
    }
    let pull = read.value;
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
    if let Some(closed) = harness.closed() {
        check_closed(host, &closed)?;
    }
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

/// Runs the steps of a comment that is edited in place on a pull request. Returns whether
/// the code host offers them, all or none.
pub fn check_comments(host: &dyn CodeHost, repo: &str, number: &str) -> Result<bool, String> {
    use ::codehost::{CodeHostError, NO_COMMENTS};
    let refused = |e: CodeHostError| e == CodeHostError::Other(NO_COMMENTS.into());
    if block_on(host.find_comments(repo, number, "", None)).is_err_and(refused) {
        ensure(
            block_on(host.edit_comment(repo, number, "999999999", "")).is_err_and(refused)
                && block_on(host.post_comment(repo, number, "")).is_err_and(refused),
            "a code host that finds no comment offers to edit and post none either",
        )?;
        return Ok(false);
    }
    crate::comments::check(&crate::comments::Thread {
        post: &|text| block_on(host.post_comment(repo, number, text)).map_err(|e| e.to_string()),
        find: &|marker, id| {
            block_on(host.find_comments(repo, number, marker, id)).map_err(|e| e.to_string())
        },
        edit: &|id, text| {
            block_on(host.edit_comment(repo, number, id, text)).map_err(|e| e.to_string())
        },
    })?;
    ensure(
        block_on(host.post_comment(repo, "999999999", "lost")).is_err(),
        "a comment on a pull request the code host does not have is an error",
    )?;
    Ok(true)
}

/// The listing of the merged pull requests that closed an issue, and the read
/// of each of them.
fn check_closed(host: &dyn CodeHost, closed: &Closed) -> Result<(), String> {
    let listed = block_on(host.merged_closers(&closed.repo, None))
        .map_err(|e| format!("merged closers: {e}"))?;
    for (issue, pull) in &closed.closers {
        ensure(
            listed.iter().any(|c| &c.issue == issue && &c.pull == pull),
            "each issue a merged pull request closed is listed with it, on every page",
        )?;
    }
    ensure(
        listed.iter().all(|c| c.pull != closed.unmerged),
        "a pull request that never merged is not listed",
    )?;
    for c in &listed {
        let merged = block_on(host.merged_pull(&closed.repo, &c.pull))
            .map_err(|e| format!("merged pull {}: {e}", c.pull))?;
        ensure(
            !merged.head.is_empty() && !merged.merge.is_empty() && merged.merged_ms > 0,
            "a listed pull request reads as merged, with its head, its merge commit and when",
        )?;
        ensure(
            merged.merged_ms == c.merged_ms,
            "a listed pull request merged when the listing says",
        )?;
    }
    ensure(
        block_on(host.merged_pull(&closed.repo, &closed.unmerged)).is_err(),
        "a pull request that has not merged is an error",
    )
}
