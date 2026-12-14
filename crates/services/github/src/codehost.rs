//! GitHub pull requests and their CI, through GitHub's REST API with temet-work's
//! own client ([`crate::rest`]). A project's `webhook_channel` says which pull
//! requests to read ([`Deliveries`]); in the sandbox it calls nothing.

use crate::actions::{actions_job, failed_steps};
use crate::rest::{GITHUB, Kind, web_host};
use crate::{Api, Channels};
use ::codehost::{
    Call, Channel, CheckRun, Checks, Closer, CodeHost, CodeHostError, Heard, IssueBranches,
    MergedPull, Observed, ObservedRun, Pull, PullComment, PullOfCommit, PullState, RangeRead,
    RunState, Wake, feed,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

/// The most check runs, or statuses, read for one commit.
const MOST_CHECKS: usize = 1000;

/// GitHub's REST API as the code host calls it, with its answers in the code
/// host's errors.
struct Calls(Arc<Api>);

impl Calls {
    async fn get(&self, route: &str) -> Result<Value, CodeHostError> {
        self.0.get(route).await.map_err(error)
    }

    async fn list(&self, route: &str, key: &str) -> Result<Vec<Value>, CodeHostError> {
        self.0
            .list(route, Some(key), MOST_CHECKS)
            .await
            .map_err(error)
    }

    async fn items(&self, route: &str) -> Result<Vec<Value>, CodeHostError> {
        self.0.list(route, None, MOST_CHECKS).await.map_err(error)
    }

    async fn put(&self, route: &str, body: &Value) -> Result<Value, CodeHostError> {
        self.0.put(route, body).await.map_err(error)
    }

    async fn post(&self, route: &str, body: &Value) -> Result<Value, CodeHostError> {
        self.0.post(route, body).await.map_err(error)
    }

    /// The pull requests GitHub links to commit `sha` of `repo`; none when
    /// GitHub does not have the commit, which it answers with 422.
    async fn pulls_of(&self, repo: &str, sha: &str) -> Result<Option<Value>, CodeHostError> {
        match self
            .0
            .get(&format!("/repos/{repo}/commits/{sha}/pulls?per_page=100"))
            .await
        {
            Ok(listed) => Ok(Some(listed)),
            Err(e) if e.status == Some(422) => Ok(None),
            Err(e) => Err(error(e)),
        }
    }

    async fn graphql(&self, query: &str, variables: &Value) -> Result<Value, CodeHostError> {
        self.0.graphql(query, variables).await.map_err(error)
    }

    /// The whole log of the Actions job `job` of `repo`, as text.
    async fn job_log(&self, repo: &str, job: u64) -> Result<String, CodeHostError> {
        self.0
            .text(&format!("/repos/{repo}/actions/jobs/{job}/logs"))
            .await
            .map_err(error)
    }

    /// Every check run and commit status of commit `sha` of `repo`, page by
    /// page, so a failing one past the first page is seen.
    async fn checks_at(
        &self,
        repo: &str,
        sha: &str,
    ) -> Result<(Vec<Value>, Vec<Value>), CodeHostError> {
        let runs = self
            .list(
                &format!("/repos/{repo}/commits/{sha}/check-runs?per_page=100"),
                "check_runs",
            )
            .await?;
        let statuses = self
            .list(
                &format!("/repos/{repo}/commits/{sha}/status?per_page=100"),
                "statuses",
            )
            .await?;
        Ok((runs, statuses))
    }
}

/// The most logs of failed jobs kept, and the most bytes they may hold
/// together; the oldest go first.
pub const MOST_LOGS: usize = 64;
/// See [`MOST_LOGS`].
pub const MOST_LOG_BYTES: usize = 16 * 1024 * 1024;

/// The output of the failed steps of each failed Actions job read, by repository
/// and job, the newest [`MOST_LOGS`]. A log that could not be read is not kept.
#[derive(Default)]
struct Logs {
    kept: BTreeMap<(String, u64), String>,
    order: VecDeque<(String, u64)>,
    bytes: usize,
}

impl Logs {
    fn get(&self, repo: &str, job: u64) -> Option<&String> {
        self.kept.get(&(repo.to_string(), job))
    }

    fn keep(&mut self, repo: &str, job: u64, log: String) {
        if log.len() > MOST_LOG_BYTES {
            return;
        }
        let key = (repo.to_string(), job);
        self.bytes += log.len();
        match self.kept.insert(key.clone(), log) {
            Some(was) => self.bytes -= was.len(),
            None => self.order.push_back(key),
        }
        while self.order.len() > MOST_LOGS || self.bytes > MOST_LOG_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(gone) = self.kept.remove(&oldest) {
                self.bytes -= gone.len();
            }
        }
    }
}

/// What GitHub's answer means for the code host: no such repository or pull
/// request, not allowed, or anything else, with GitHub's message and status.
fn error(e: crate::rest::Error) -> CodeHostError {
    let why = e.to_string();
    match e.kind {
        Kind::NotFound => CodeHostError::NotFound(why),
        Kind::Denied => CodeHostError::Denied(why),
        _ => CodeHostError::Other(why),
    }
}

/// The merged pull request whose merge made `commit`, among the pull requests
/// GitHub links to it (`listed`): the one whose merge commit it is, else the only
/// merged one; with its description.
fn merged_by(listed: &Value, commit: &str) -> Option<PullOfCommit> {
    let merged: Vec<&Value> = listed
        .as_array()?
        .iter()
        .filter(|p| p.get("merged_at").is_some_and(Value::is_string))
        .collect();
    let made = merged.iter().copied().find(|p| {
        p.get("merge_commit_sha")
            .and_then(Value::as_str)
            .is_some_and(|sha| sha.eq_ignore_ascii_case(commit))
    });
    let pull = made.or(match merged.as_slice() {
        [only] => Some(*only),
        _ => None,
    })?;
    Some(PullOfCommit {
        number: pull.get("number").and_then(Value::as_u64)?.to_string(),
        text: pull
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

/// The GitHub service.
pub struct GitHub {
    lease: ::codehost::tidy::Lease,
    /// The API, or why there is none, as in the sandbox.
    api: Result<Calls, String>,
    /// The host the web and clone addresses name.
    host: String,
    /// The logs of the failed jobs read so far, under a lock of their own,
    /// held only while one is looked up or kept.
    logs: Mutex<Logs>,
    /// Where it hears that a pull request changed; none follows no channel.
    deliveries: Option<Arc<Deliveries>>,
}

impl Default for GitHub {
    /// GitHub as the daemon's environment names it, with its channels
    /// ([`crate::GitHub::from_env`]). In the sandbox it calls nothing.
    fn default() -> Self {
        crate::GitHub::from_env().codehost()
    }
}

impl GitHub {
    #[cfg(any(test, feature = "fixture"))]
    pub fn with_lease(mut self, lease: ::codehost::tidy::Lease) -> Self {
        self.lease = lease;
        self
    }

    /// A GitHub code host that calls `api`, whose addresses are on github.com,
    /// and that follows no channel.
    pub fn with(api: Api) -> Self {
        Self::on(Ok(Arc::new(api)), None)
    }

    /// A GitHub code host that calls `api`, or says why it cannot, following
    /// channels on `channels` when given, with addresses on github.com.
    pub fn on(api: Result<Arc<Api>, String>, channels: Option<Arc<Channels>>) -> Self {
        Self {
            lease: Default::default(),
            api: api.map(Calls),
            host: GITHUB.into(),
            logs: Mutex::default(),
            deliveries: channels.map(|c| Arc::new(Deliveries(c))),
        }
    }

    /// The same code host, following each repository's channel on `channels`.
    #[must_use]
    pub fn channels(mut self, channels: Arc<Channels>) -> Self {
        self.deliveries = Some(Arc::new(Deliveries(channels)));
        self
    }

    /// The same code host with addresses on `host`, such as a GitHub Enterprise
    /// server: a name, or an address whose scheme is dropped. An empty one
    /// leaves it as it was.
    pub fn host(mut self, host: &str) -> Self {
        if !host.trim().is_empty() {
            self.host = web_host(host);
        }
        self
    }

    fn api(&self) -> Result<&Calls, CodeHostError> {
        self.api
            .as_ref()
            .map_err(|why| CodeHostError::Other(why.clone()))
    }
}

/// What a pull request's `statusCheckRollup` says. A failure is reported as soon
/// as one check fails, so the author can start on it while others still run.
pub fn checks_of(rollup: &[Value]) -> Checks {
    if rollup.is_empty() {
        return Checks::None;
    }
    let text = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).map(str::to_string);
    let mut failing = Vec::new();
    let mut pending = false;
    for c in rollup {
        let name = text(c, "name")
            .or_else(|| text(c, "context"))
            .unwrap_or_else(|| "a check without a name".into());
        if text(c, "__typename").as_deref() == Some("StatusContext") {
            match text(c, "state").as_deref() {
                Some("SUCCESS") => {}
                Some("PENDING" | "EXPECTED") => pending = true,
                _ => failing.push(name),
            }
        } else if text(c, "status").as_deref() != Some("COMPLETED") {
            pending = true;
        } else if !matches!(
            text(c, "conclusion").as_deref(),
            Some("SUCCESS" | "NEUTRAL" | "SKIPPED")
        ) {
            failing.push(name);
        }
    }
    if !failing.is_empty() {
        Checks::Failed { failing }
    } else if pending {
        Checks::Pending
    } else {
        Checks::Passed
    }
}

/// The rollup [`checks_of`] reads, from a commit's check runs and statuses as
/// GitHub's REST API gives them, in its upper-case words.
fn rollup(runs: &[Value], statuses: &[Value]) -> Vec<Value> {
    let upper = |v: &Value, k: &str| {
        Value::from(
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_uppercase(),
        )
    };
    let runs = runs.iter().map(|r| {
        json!({
            "__typename": "CheckRun",
            "name": r.get("name").cloned().unwrap_or(Value::Null),
            "status": upper(r, "status"),
            "conclusion": upper(r, "conclusion"),
        })
    });
    let statuses = statuses.iter().map(|s| {
        json!({
            "__typename": "StatusContext",
            "context": s.get("context").cloned().unwrap_or(Value::Null),
            "state": upper(s, "state"),
        })
    });
    runs.chain(statuses).collect()
}

/// A pull request as GitHub's REST API gives it, with `checks`, what its head's
/// checks say when they were read.
fn pull_of(p: &Value, repo: &str, checks: Option<Checks>) -> Result<Pull, CodeHostError> {
    let number = p
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| CodeHostError::Other("GitHub gave no number for the pull request".into()))?;
    let state = if p.get("merged").and_then(Value::as_bool) == Some(true) {
        PullState::Merged
    } else if p.get("state").and_then(Value::as_str) == Some("closed") {
        PullState::Closed
    } else {
        PullState::Open
    };
    Ok(Pull {
        title: p["title"].as_str().map(String::from),
        base: p
            .pointer("/base/ref")
            .and_then(Value::as_str)
            .map(String::from),
        number: number.to_string(),
        state,
        checks,
        conflicting: p.get("mergeable_state").and_then(Value::as_str) == Some("dirty"),
        draft: p.get("draft").and_then(Value::as_bool) == Some(true),
        from_fork: p
            .pointer("/head/repo")
            .is_some_and(|head| !same_repo(head, repo)),
        branch: p
            .pointer("/head/ref")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        head: p
            .pointer("/head/sha")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        runs: None,
    })
}

fn same_repo(repository: &Value, repo: &str) -> bool {
    repository["nameWithOwner"]
        .as_str()
        .or_else(|| repository["full_name"].as_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(repo))
}

const ISSUE_BRANCHES_QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    issue(number: $number) {
      closedByPullRequestsReferences(first: 20, includeClosedPrs: false) {
        nodes { state headRefName isCrossRepository headRepository { nameWithOwner } }
      }
      linkedBranches(first: 10) { nodes { ref { name repository { nameWithOwner } } } }
    }
  }
}";

fn issue_branches_of(answer: &Value, repo: &str) -> Result<IssueBranches, CodeHostError> {
    let repository = &answer["data"]["repository"];
    if repository.is_null() {
        return Err(CodeHostError::Other(
            answer["errors"][0]["message"]
                .as_str()
                .unwrap_or("GitHub's answer has no repository")
                .into(),
        ));
    }
    let issue = &repository["issue"];
    let mut out = IssueBranches::default();
    if issue.is_null() {
        return Ok(out);
    }
    if let Some(error) = answer["errors"][0]["message"].as_str() {
        return Err(CodeHostError::Other(error.into()));
    }
    let add = |names: &mut Vec<String>, name: &Value| {
        if let Some(name) = name.as_str().filter(|s| !s.is_empty())
            && !names.iter().any(|n| n == name)
        {
            names.push(name.into());
        }
    };
    for pull in issue["closedByPullRequestsReferences"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if pull["state"] == "OPEN"
            && pull["isCrossRepository"] == false
            && same_repo(&pull["headRepository"], repo)
        {
            add(&mut out.pulls, &pull["headRefName"]);
        }
    }
    for link in issue["linkedBranches"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let branch = &link["ref"];
        if same_repo(&branch["repository"], repo) {
            add(&mut out.linked, &branch["name"]);
        }
    }
    Ok(out)
}

/// The most pages of closed issues [`CodeHost::merged_closers`] reads, 100
/// issues each.
const MOST_CLOSED_PAGES: usize = 100;

/// The closed issues of a repository, a page at a time, each with what closed
/// it each time it was closed, and the repository's default branch.
pub const CLOSERS_QUERY: &str = "query($owner: String!, $name: String!, $cursor: String, \
$since: DateTime) { repository(owner: $owner, name: $name) { defaultBranchRef { name } \
issues(states: CLOSED, first: 100, after: $cursor, filterBy: {since: $since}) { \
pageInfo { hasNextPage endCursor } nodes { number \
timelineItems(itemTypes: CLOSED_EVENT, first: 100) { nodes { ... on ClosedEvent { \
closer { __typename ... on PullRequest { number merged mergedAt baseRefName } \
... on Commit { associatedPullRequests(first: 5) { nodes { number merged mergedAt \
baseRefName } } } } } } } } } } }";

/// The merged pull requests of a repository, most recently changed first, a page at a
/// time, each with the issues it says it closes.
pub const REFERENCES_QUERY: &str = "query($owner: String!, $name: String!, $cursor: String) { \
repository(owner: $owner, name: $name) { nameWithOwner defaultBranchRef { name } \
pullRequests(states: MERGED, first: 100, after: $cursor, \
orderBy: {field: UPDATED_AT, direction: DESC}) { pageInfo { hasNextPage endCursor } \
nodes { number mergedAt updatedAt baseRefName \
closingIssuesReferences(first: 25) { nodes { number state repository { nameWithOwner } } } } } } }";

/// One answer to [`REFERENCES_QUERY`]: each merged pull request into the default branch
/// with each closed issue of the same repository it closes; the cursor of the next page,
/// if there is one; and when the page's last pull request last changed.
pub fn references_page(
    answer: &Value,
) -> Result<(Vec<Closer>, Option<String>, u64), CodeHostError> {
    let repo = &answer["data"]["repository"];
    if repo.is_null() {
        let why = answer["errors"][0]["message"]
            .as_str()
            .unwrap_or("GitHub's answer has no repository")
            .to_string();
        return Err(CodeHostError::Other(why));
    }
    let own = repo["nameWithOwner"].as_str().unwrap_or_default();
    let default = repo["defaultBranchRef"]["name"]
        .as_str()
        .unwrap_or_default();
    let pulls = &repo["pullRequests"];
    let mut out = Vec::new();
    let mut oldest = u64::MAX;
    for p in pulls["nodes"].as_array().into_iter().flatten() {
        oldest = oldest.min(millis_of(&p["updatedAt"]));
        let (Some(pull), true) = (
            p["number"].as_u64(),
            !default.is_empty() && p["baseRefName"].as_str() == Some(default),
        ) else {
            continue;
        };
        for issue in p["closingIssuesReferences"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let same = issue["repository"]["nameWithOwner"]
                .as_str()
                .is_none_or(|r| r.eq_ignore_ascii_case(own));
            if let (true, true, Some(n)) =
                (same, issue["state"] == "CLOSED", issue["number"].as_u64())
            {
                out.push(Closer {
                    issue: n.to_string(),
                    pull: pull.to_string(),
                    merged_ms: millis_of(&p["mergedAt"]),
                });
            }
        }
    }
    let next = (pulls["pageInfo"]["hasNextPage"] == true)
        .then(|| pulls["pageInfo"]["endCursor"].as_str().map(str::to_string))
        .flatten();
    Ok((out, next, if oldest == u64::MAX { 0 } else { oldest }))
}

/// A time as GitHub writes it, in milliseconds since 1970; 0 when it is
/// missing or unreadable.
fn comment_of(c: &Value) -> PullComment {
    PullComment {
        by: c
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("someone")
            .to_string(),
        text: c
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        at_ms: millis_of(&c["created_at"]),
    }
}

fn millis_of(time: &Value) -> u64 {
    time.as_str()
        .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        .and_then(|t| u64::try_from(t.as_millisecond()).ok())
        .unwrap_or(0)
}

/// One answer to [`CLOSERS_QUERY`]: each merged pull request into the default branch
/// that closed an issue, by every close the issue had, and the cursor of the next page,
/// if there is one. An answer with no repository is an error.
pub fn closers_page(answer: &Value) -> Result<(Vec<Closer>, Option<String>), CodeHostError> {
    let repo = &answer["data"]["repository"];
    if repo.is_null() {
        let why = answer["errors"][0]["message"]
            .as_str()
            .unwrap_or("GitHub's answer has no repository")
            .to_string();
        return Err(if answer["errors"][0]["type"] == "NOT_FOUND" {
            CodeHostError::NotFound(why)
        } else {
            CodeHostError::Other(why)
        });
    }
    let default = repo["defaultBranchRef"]["name"]
        .as_str()
        .unwrap_or_default();
    let issues = &repo["issues"];
    let mut out = Vec::new();
    for issue in issues["nodes"].as_array().into_iter().flatten() {
        let Some(n) = issue["number"].as_u64() else {
            continue;
        };
        for closed in issue["timelineItems"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let closer = &closed["closer"];
            let pulls: Vec<&Value> = match closer["__typename"].as_str() {
                Some("PullRequest") => vec![closer],
                Some("Commit") => closer["associatedPullRequests"]["nodes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .collect(),
                _ => Vec::new(),
            };
            for p in pulls {
                let merged_in = p["merged"] == true
                    && !default.is_empty()
                    && p["baseRefName"].as_str() == Some(default);
                if let (true, Some(pull)) = (merged_in, p["number"].as_u64()) {
                    out.push(Closer {
                        issue: n.to_string(),
                        pull: pull.to_string(),
                        merged_ms: millis_of(&p["mergedAt"]),
                    });
                }
            }
        }
    }
    let next = (issues["pageInfo"]["hasNextPage"] == true)
        .then(|| issues["pageInfo"]["endCursor"].as_str().map(str::to_string))
        .flatten();
    Ok((out, next))
}

/// The head commit of the pull request `p`.
fn head_of(p: &Value) -> Result<&str, CodeHostError> {
    p.pointer("/head/sha")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            CodeHostError::Other("GitHub gave no head commit for the pull request".into())
        })
}

/// What the workflow runs of one commit on the default branch say, as GitHub's
/// REST API lists them (`name`, `status`, `conclusion`). Their words are lower
/// case; the rollup's are upper case.
fn main_checks(runs: &[Value]) -> Checks {
    let upper = |r: &Value, k: &str| {
        Value::from(
            r.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_uppercase(),
        )
    };
    let rollup: Vec<Value> = runs
        .iter()
        .map(|r| {
            json!({
                "name": r.get("name").cloned().unwrap_or(Value::Null),
                "status": upper(r, "status"),
                "conclusion": upper(r, "conclusion"),
            })
        })
        .collect();
    checks_of(&rollup)
}

/// The state of a check run as GitHub's REST API gives it.
fn run_state(run: &Value) -> RunState {
    let text = |k: &str| run.get(k).and_then(Value::as_str).unwrap_or_default();
    if text("status") != "completed" {
        return RunState::Running;
    }
    match text("conclusion") {
        "success" => RunState::Passed,
        "neutral" | "skipped" => RunState::Skipped,
        "cancelled" => RunState::Cancelled,
        "failure" | "timed_out" | "action_required" | "startup_failure" | "stale" => {
            RunState::Failed
        }
        _ => RunState::Running,
    }
}

/// The state of a commit status, as an outside app reports it.
fn status_state(status: &Value) -> RunState {
    match status.get("state").and_then(Value::as_str) {
        Some("success") => RunState::Passed,
        Some("failure" | "error") => RunState::Failed,
        _ => RunState::Running,
    }
}

/// A repository's webhook deliveries, as the code-host part hears them: the pull
/// requests a delivery names, or all of them when it names none or is a push to
/// the default branch.
pub struct Deliveries(Arc<Channels>);

/// The name the code host follows a channel under.
const WHO: crate::channel::Who = "codehost";

/// The events about a pull request, a review or CI.
pub const EVENTS: [&str; 6] = [
    "pull_request",
    "pull_request_review",
    "check_suite",
    "check_run",
    "workflow_run",
    "status",
];

impl Channel for Deliveries {
    fn follow(&self, repo: &str, url: &str) {
        self.0.follow(WHO, repo, url);
    }

    fn take(&self, repo: &str) -> Heard {
        let news = self.0.take(WHO, repo);
        let mut heard = Heard {
            connected: news.connected,
            connects: news.connects,
            refused: news.refused,
            ..Heard::default()
        };
        for d in news.deliveries {
            if let Some(source) = d.source {
                let state = if source.merged {
                    PullState::Merged
                } else if source.closed {
                    PullState::Closed
                } else {
                    PullState::Open
                };
                heard
                    .sources
                    .insert(source.number.to_string(), (state, source.branch));
            }
            if d.event != "issues"
                && let Some(item) = d.change
                && let Ok(detail) = serde_json::from_value(item)
            {
                heard
                    .changes
                    .push(::codehost::feed::Delivery { id: d.id, detail });
            }
            if d.to_default_branch || d.default_branch_ci {
                heard.main_ci = true;
            }
            if d.to_default_branch {
                heard.every_pull = true;
                heard.base_moved = true;
            } else if d.default_branch_ci && d.pulls.is_empty() {
            } else if EVENTS.contains(&d.event.as_str()) {
                if d.pulls.is_empty() {
                    heard.every_pull = true;
                }
                heard.pulls.extend(d.pulls.iter().map(u64::to_string));
            }
        }
        heard
    }

    fn wake_with(&self, wake: Wake) {
        self.0.wake_with(WHO, move || wake.wake());
    }

    fn reports(&self, repo: &str) -> bool {
        self.0.reports(WHO, repo)
    }
}

/// Each check of a commit, from its check runs and statuses as GitHub's REST
/// API gives them, without logs.
fn check_runs(runs: &[Value], statuses: &[Value]) -> Vec<CheckRun> {
    let text = |v: &Value, k: &str| {
        v.pointer(k)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
    };
    let mut out = Vec::new();
    for run in runs {
        out.push(CheckRun {
            name: text(run, "/name").unwrap_or_else(|| "a check without a name".into()),
            state: run_state(run),
            log: None,
            summary: text(run, "/output/title").unwrap_or_default(),
            address: text(run, "/html_url").or_else(|| text(run, "/details_url")),
        });
    }
    for status in statuses {
        out.push(CheckRun {
            name: text(status, "/context").unwrap_or_else(|| "a check without a name".into()),
            state: status_state(status),
            log: None,
            summary: text(status, "/description").unwrap_or_default(),
            address: text(status, "/target_url"),
        });
    }
    out
}

impl GitHub {
    fn logs_kept(&self) -> std::sync::MutexGuard<'_, Logs> {
        self.logs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The output of the failed steps of the Actions job `job` of `repo`: kept,
    /// or read and kept. None when it cannot be read, which leaves the check
    /// without it, not the read of every check failed.
    async fn job_failed_steps(&self, api: &Calls, repo: &str, job: u64) -> Option<String> {
        let kept = self.logs_kept().get(repo, job).cloned();
        if kept.is_some() {
            return kept;
        }
        let steps = api
            .get(&format!("/repos/{repo}/actions/jobs/{job}"))
            .await
            .ok()?;
        let log = failed_steps(&steps, &api.job_log(repo, job).await.ok()?);
        self.logs_kept().keep(repo, job, log.clone());
        Some(log)
    }

    /// `runs` with the log of each failing Actions job that has none.
    async fn with_logs(
        &self,
        repo: &str,
        mut runs: Vec<CheckRun>,
    ) -> Result<Vec<CheckRun>, CodeHostError> {
        let api = self.api()?;
        for run in &mut runs {
            let job = run
                .address
                .as_deref()
                .and_then(actions_job)
                .and_then(|j| j.parse::<u64>().ok());
            if let (RunState::Failed, None, Some(job)) = (run.state, &run.log, job) {
                run.log = self.job_failed_steps(api, repo, job).await;
            }
        }
        Ok(runs)
    }
}

fn observed_runs(runs: &[Value], branch: Option<&str>) -> Vec<ObservedRun> {
    runs.iter()
        .filter_map(|run| {
            let branch = run["check_suite"]["head_branch"].as_str().or(branch)?;
            let check = feed::Check {
                branch: branch.into(),
                head: run["head_sha"].as_str()?.into(),
                name: run["name"].as_str()?.into(),
                run: run["id"].as_u64()?.to_string(),
            };
            let passed = if run["status"] == "completed" {
                Some(crate::channel::check_change(run, Some(branch))?["kind"] == "check_passed")
            } else {
                None
            };
            Some(ObservedRun { check, passed })
        })
        .collect()
}

mod tidy;
impl CodeHost for GitHub {
    fn delete_branch<'a>(
        &'a self,
        repo: &'a str,
        targets: &'a [::codehost::tidy::Delete],
    ) -> Call<'a, Vec<::codehost::tidy::Checked>> {
        Box::pin(self.delete_sources(repo, targets))
    }
    fn changes(&self) -> feed::Offers {
        feed::Offers {
            reads: feed::CODE,
            channel: feed::CODE,
        }
    }

    fn compare_push<'a>(
        &'a self,
        repo: &'a str,
        before: &'a str,
        after: &'a str,
    ) -> Call<'a, RangeRead> {
        Box::pin(async move {
            if !feed::commit(before)
                || !feed::commit(after)
                || before == after
                || [before, after]
                    .iter()
                    .any(|id| id.bytes().all(|b| b == b'0'))
            {
                return Err(CodeHostError::Other(
                    "two distinct commit ids are required for a push".into(),
                ));
            }
            let data = self
                .api()?
                .get(&format!(
                    "/repos/{repo}/compare/{before}...{after}?per_page={}",
                    feed::COMMITS
                ))
                .await?;
            let values = data["commits"]
                .as_array()
                .ok_or_else(|| CodeHostError::Other("missing push commits".into()))?;
            let commits: Vec<_> = values
                .iter()
                .take(feed::COMMITS)
                .filter_map(|c| {
                    c["sha"]
                        .as_str()
                        .filter(|id| feed::commit(id))
                        .map(str::to_owned)
                })
                .collect();
            let complete = data["total_commits"].as_u64() == Some(commits.len() as u64)
                && commits.len() == values.len();
            Ok(RangeRead { commits, complete })
        })
    }
    fn id(&self) -> &'static str {
        "github"
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.deliveries.clone().map(|d| d as Arc<dyn Channel>)
    }

    fn pull<'a>(&'a self, repo: &'a str, number: &'a str, ci: bool) -> Call<'a, Pull> {
        Box::pin(async move { self.pull_observed(repo, number, ci).await.map(|r| r.value) })
    }

    fn pull_observed<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        ci: bool,
    ) -> Call<'a, Observed<Pull>> {
        Box::pin(async move {
            let api = self.api()?;
            let p = api.get(&format!("/repos/{repo}/pulls/{number}")).await?;
            if !ci {
                return pull_of(&p, repo, None).map(Observed::from);
            }
            let (runs, statuses) = api.checks_at(repo, head_of(&p)?).await?;
            let mut pull = pull_of(&p, repo, Some(checks_of(&rollup(&runs, &statuses))))?;
            pull.runs = Some(check_runs(&runs, &statuses));
            Ok(Observed {
                checks: observed_runs(&runs, Some(&pull.branch)),
                value: pull,
            })
        })
    }

    fn merge<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        how: &'a str,
        head: Option<&'a str>,
    ) -> Call<'a, ()> {
        Box::pin(async move {
            if !["squash", "merge", "rebase"].contains(&how) {
                return Err(CodeHostError::Other(format!(
                    "no way to merge called {how}; squash, merge or rebase"
                )));
            }
            let mut body = json!({ "merge_method": how });
            if let Some(head) = head {
                body["sha"] = json!(head);
            }
            self.api()?
                .put(&format!("/repos/{repo}/pulls/{number}/merge"), &body)
                .await
                .and_then(|result| {
                    if result["merged"] == true {
                        Ok(())
                    } else {
                        Err(CodeHostError::Other("merge was not confirmed".into()))
                    }
                })
        })
    }

    fn pull_of_commit<'a>(
        &'a self,
        repo: &'a str,
        commit: &'a str,
    ) -> Call<'a, Option<PullOfCommit>> {
        Box::pin(async move {
            let listed = self.api()?.pulls_of(repo, commit).await?;
            Ok(listed.and_then(|l| merged_by(&l, commit)))
        })
    }

    fn address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}/{repo}", self.host))
    }

    fn pull_address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}/{repo}/pull/{{}}", self.host))
    }

    fn clone_address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}/{repo}.git", self.host))
    }

    fn pull_ref(&self, number: &str) -> String {
        format!("refs/pull/{number}/head")
    }

    fn ci<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, Vec<CheckRun>> {
        Box::pin(async move {
            let api = self.api()?;
            let p = api.get(&format!("/repos/{repo}/pulls/{number}")).await?;
            let (runs, statuses) = api.checks_at(repo, head_of(&p)?).await?;
            self.with_logs(repo, check_runs(&runs, &statuses)).await
        })
    }

    fn main_ci<'a>(&'a self, repo: &'a str) -> Call<'a, Vec<CheckRun>> {
        Box::pin(async move { self.main_observed(repo).await.map(|r| r.value) })
    }

    fn main_observed<'a>(&'a self, repo: &'a str) -> Call<'a, Observed<Vec<CheckRun>>> {
        Box::pin(async move {
            let api = self.api()?;
            let (runs, statuses) = api.checks_at(repo, "HEAD").await?;
            Ok(Observed {
                value: check_runs(&runs, &statuses),
                checks: observed_runs(&runs, None),
            })
        })
    }

    fn rerun<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            let api = self.api()?;
            let p = api.get(&format!("/repos/{repo}/pulls/{number}")).await?;
            let sha = head_of(&p)?;
            let listed = api
                .get(&format!(
                    "/repos/{repo}/actions/runs?head_sha={sha}&per_page=100"
                ))
                .await?;
            let failed = listed
                .get("workflow_runs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|r| r.get("conclusion").and_then(Value::as_str) == Some("failure"))
                .filter_map(|r| r.get("id").and_then(Value::as_u64));
            for id in failed {
                api.post(
                    &format!("/repos/{repo}/actions/runs/{id}/rerun-failed-jobs"),
                    &json!({}),
                )
                .await?;
            }
            Ok(())
        })
    }

    fn logs<'a>(&'a self, repo: &'a str, runs: Vec<CheckRun>) -> Call<'a, Vec<CheckRun>> {
        Box::pin(self.with_logs(repo, runs))
    }

    fn linked_branches<'a>(&'a self, repo: &'a str, issue: &'a str) -> Call<'a, IssueBranches> {
        Box::pin(async move {
            let Some((owner, name)) = repo.split_once('/').filter(|(owner, name)| {
                !owner.is_empty() && !name.is_empty() && !name.contains('/')
            }) else {
                return Err(CodeHostError::NotFound(format!(
                    "{repo} is not a repository as owner/name"
                )));
            };
            let Ok(number) = issue.parse::<u64>() else {
                return Ok(IssueBranches::default());
            };
            let answer = self
                .api()?
                .graphql(
                    ISSUE_BRANCHES_QUERY,
                    &json!({"owner": owner, "name": name, "number": number}),
                )
                .await?;
            issue_branches_of(&answer, repo)
        })
    }

    fn merged_closers<'a>(&'a self, repo: &'a str, since_ms: Option<u64>) -> Call<'a, Vec<Closer>> {
        Box::pin(async move {
            let api = self.api()?;
            let (owner, name) = repo.split_once('/').ok_or_else(|| {
                CodeHostError::NotFound(format!("{repo} is not a repository as owner/name"))
            })?;
            let since = since_ms.map(crate::rest::iso);
            let mut seen = std::collections::BTreeSet::new();
            let mut out = Vec::new();
            let mut cursor: Option<String> = None;
            for _ in 0..MOST_CLOSED_PAGES {
                let answer = api
                    .graphql(
                        CLOSERS_QUERY,
                        &json!({"owner": owner, "name": name, "cursor": cursor, "since": since}),
                    )
                    .await?;
                let (page, next) = closers_page(&answer)?;
                for c in page {
                    if seen.insert((c.issue.clone(), c.pull.clone())) {
                        out.push(c);
                    }
                }
                match next {
                    Some(n) => cursor = Some(n),
                    None => break,
                }
            }
            let mut cursor: Option<String> = None;
            for _ in 0..MOST_CLOSED_PAGES {
                let answer = api
                    .graphql(
                        REFERENCES_QUERY,
                        &json!({"owner": owner, "name": name, "cursor": cursor}),
                    )
                    .await?;
                let (page, next, oldest) = references_page(&answer)?;
                for c in page {
                    if seen.insert((c.issue.clone(), c.pull.clone())) {
                        out.push(c);
                    }
                }
                match next {
                    Some(n) if since_ms.is_none_or(|s| oldest >= s) => cursor = Some(n),
                    _ => break,
                }
            }
            Ok(out)
        })
    }

    fn merged_pull<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, MergedPull> {
        Box::pin(async move {
            let p = self
                .api()?
                .get(&format!("/repos/{repo}/pulls/{number}"))
                .await?;
            let merge = p
                .get("merge_commit_sha")
                .and_then(Value::as_str)
                .filter(|_| p.get("merged").and_then(Value::as_bool) == Some(true))
                .ok_or_else(|| {
                    CodeHostError::Other(format!("pull request {number} has not merged"))
                })?;
            Ok(MergedPull {
                head: head_of(&p)?.to_string(),
                merge: merge.to_string(),
                merged_ms: millis_of(&p["merged_at"]),
            })
        })
    }

    fn comments<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        since_ms: u64,
    ) -> Call<'a, Vec<PullComment>> {
        Box::pin(async move {
            let api = self.api()?;
            let since = i64::try_from(since_ms)
                .ok()
                .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
                .map_or_else(String::new, |t| format!("&since={t}"));
            let mut out = Vec::new();
            for kind in ["issues", "pulls"] {
                let listed = api
                    .items(&format!(
                        "/repos/{repo}/{kind}/{number}/comments?per_page=100{since}"
                    ))
                    .await?;
                out.extend(listed.iter().map(comment_of));
            }
            out.retain(|c| c.at_ms >= since_ms);
            out.sort_by_key(|c| c.at_ms);
            Ok(out)
        })
    }

    fn post_comment<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        text: &'a str,
    ) -> Call<'a, String> {
        Box::pin(async move {
            crate::conversation::post(&self.api()?.0, repo, number, true, text)
                .await
                .map_err(error)
        })
    }

    fn find_comments<'a>(
        &'a self,
        repo: &'a str,
        number: &'a str,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<::codehost::Comment>> {
        Box::pin(async move {
            crate::conversation::find(&self.api()?.0, repo, number, marker, id)
                .await
                .map_err(error)
        })
    }

    fn edit_comment<'a>(
        &'a self,
        repo: &'a str,
        _number: &'a str,
        id: &'a str,
        text: &'a str,
    ) -> Call<'a, ()> {
        Box::pin(async move {
            crate::conversation::edit(&self.api()?.0, repo, id, text)
                .await
                .map_err(error)
        })
    }

    fn recent_pulls<'a>(&'a self, repo: &'a str, since_ms: u64) -> Call<'a, ::codehost::Recent> {
        Box::pin(async move {
            crate::conversation::recent(&self.api()?.0, repo, true, since_ms)
                .await
                .map_err(error)
        })
    }

    fn main_pipeline<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, Checks> {
        Box::pin(async move {
            let api = self.api()?;
            let p = api.get(&format!("/repos/{repo}/pulls/{number}")).await?;
            let merged = p.get("merged").and_then(Value::as_bool) == Some(true);
            let sha = p
                .get("merge_commit_sha")
                .and_then(Value::as_str)
                .filter(|_| merged)
                .ok_or_else(|| {
                    CodeHostError::Other(format!("pull request {number} has not merged"))
                })?;
            let listed = api
                .get(&format!(
                    "/repos/{repo}/actions/runs?head_sha={sha}&per_page=100"
                ))
                .await?;
            let runs = listed
                .get("workflow_runs")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(main_checks(&runs))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Pulls as Fake, Reply};
    use crate::wait;

    /// The failing job whose log is not recorded.
    const UNLOGGED: u64 = 137_710_258_908;

    #[test]
    fn compares_one_page_of_a_push_and_keeps_only_commit_ids() {
        let fake = Fake::new();
        let gh = fake.github();
        let repo = "ankh-morpork/watch";
        let before = "a".repeat(40);
        let after = "d".repeat(40);
        let path = format!("/repos/{repo}/compare/{before}...{after}?per_page=100");
        fake.reply(&path,Reply::Json(200,json!({"total_commits":3,"commits":[{"sha":"b".repeat(40),"message":"private"},{"sha":"c".repeat(40)}]})));
        let range = wait(gh.compare_push(repo, &before, &after)).expect("compared");
        assert_eq!(range.commits, ["b".repeat(40), "c".repeat(40)]);
        assert!(!range.complete);
        assert!(wait(gh.compare_push(repo, "main", &after)).is_err());
        assert!(wait(gh.compare_push(repo, &"0".repeat(40), &after)).is_err());
        assert!(matches!(&fake.seen()[..],[get] if get.method=="GET" && get.path==path));
        let case = |id: u64, status: &str, conclusion: &str| json!({"id":id,"name":"test","head_sha":after,"status":status,"conclusion":conclusion});
        let checks = observed_runs(
            &[
                case(1, "completed", "success"),
                case(2, "completed", "failure"),
                case(3, "in_progress", ""),
                case(4, "completed", "skipped"),
            ],
            Some("main"),
        );
        assert_eq!(
            checks.iter().map(|c| c.passed).collect::<Vec<_>>(),
            [Some(true), Some(false), None]
        );
        assert!(observed_runs(&[case(1, "completed", "success")], None).is_empty());
    }

    #[test]
    fn a_pull_request_is_on_github_by_its_number() {
        let fake = Fake::new();
        let gh = fake.github().host("git.example.com");
        assert_eq!(
            gh.pull_address("ankh-morpork/watch").as_deref(),
            Some("https://git.example.com/ankh-morpork/watch/pull/{}")
        );
    }

    #[test]
    fn the_code_is_on_github_or_the_host_gh_host_names() {
        let fake = Fake::new();
        let at = |gh: GitHub| gh.address("ankh-morpork/watch");
        assert_eq!(
            at(fake.github()).as_deref(),
            Some("https://github.com/ankh-morpork/watch")
        );
        for host in ["git.example.com", "https://git.example.com/"] {
            assert_eq!(
                at(fake.github().host(host)).as_deref(),
                Some("https://git.example.com/ankh-morpork/watch")
            );
        }
        assert_eq!(
            at(fake.github().host("")).as_deref(),
            Some("https://github.com/ankh-morpork/watch")
        );
    }

    #[test]
    fn only_a_dirty_merge_state_counts_as_a_conflict_and_unknown_does_not() {
        for (state, want) in [
            ("dirty", true),
            ("clean", false),
            ("unknown", false),
            ("blocked", false),
        ] {
            let p = json!({ "number": 1, "state": "open", "mergeable_state": state });
            assert_eq!(
                pull_of(&p, WATCH, None).expect("reads").conflicting,
                want,
                "{state}"
            );
        }
    }

    #[test]
    fn reads_whether_a_pull_request_is_a_draft_and_its_branch() {
        for (draft, want) in [(Some(true), true), (Some(false), false), (None, false)] {
            let mut p = json!({ "number": 1, "state": "open" });
            if let Some(draft) = draft {
                p["draft"] = draft.into();
            }
            assert_eq!(
                pull_of(&p, WATCH, None).expect("reads").draft,
                want,
                "{draft:?}"
            );
        }
        let p = json!({ "number": 1, "state": "open", "head": { "ref": "watch-12-night-shift" } });
        assert_eq!(
            pull_of(&p, WATCH, None).expect("reads").branch,
            "watch-12-night-shift"
        );
        for (head, fork) in [
            (Value::Null, true),
            (json!({"full_name":"Ankh-Morpork/Watch"}), false),
            (json!({"full_name":"vimes/watch"}), true),
        ] {
            let mut pull = p.clone();
            pull["head"]["repo"] = head;
            assert_eq!(
                pull_of(&pull, WATCH, None).unwrap().from_fork,
                fork,
                "{pull}"
            );
        }
        let none = json!({ "number": 1, "state": "open" });
        assert_eq!(pull_of(&none, WATCH, None).expect("reads").branch, "");
        let fake = Fake::new();
        let pull = wait(fake.github().pull("temet-ai/radar", "46", true)).expect("recorded");
        assert_eq!(pull.branch, "docs/installation-and-guide-audit");
    }

    #[test]
    fn reads_a_merged_pull_request_whose_checks_passed() {
        let fake = Fake::new();
        let pull = wait(fake.github().pull("temet-ai/radar", "46", true)).expect("recorded");
        assert_eq!(pull.state, PullState::Merged);
        assert_eq!(pull.checks, Some(Checks::Passed));
        let closed = json!({ "number": 1, "state": "closed", "merged": false });
        assert_eq!(
            pull_of(&closed, WATCH, None).expect("reads").state,
            PullState::Closed
        );
    }

    #[test]
    fn a_merge_commit_gives_the_merged_pull_request_that_made_it() {
        let fake = Fake::new();
        let gh = fake.github();
        let merge = "eb7f7a2ed029b4426d58361d4b10e4d3fff86aca";
        let found = wait(gh.pull_of_commit("temet-ai/radar", merge))
            .expect("recorded")
            .expect("a pull request");
        assert_eq!(found.number, "46");
        assert!(found.text.starts_with("## Summary"), "{}", found.text);
        assert_eq!(
            wait(gh.pull_of_commit("temet-ai/radar", crate::fixture::NO_COMMIT)),
            Ok(None)
        );
        assert!(matches!(
            wait(gh.pull_of_commit("no-such/repository", merge)),
            Err(CodeHostError::NotFound(_))
        ));
        let item = |number: u64, merged: bool, sha: &str| {
            json!({
                "number": number,
                "merged_at": merged.then_some("2026-11-20T10:02:11Z"),
                "merge_commit_sha": sha,
                "body": format!("Closes #{number}"),
            })
        };
        let of = |items: Vec<Value>| merged_by(&Value::Array(items), "c0ffee").map(|p| p.number);
        assert_eq!(
            of(vec![item(7, true, "beef"), item(8, true, "c0ffee")]).as_deref(),
            Some("8")
        );
        assert_eq!(
            of(vec![item(7, false, "c0ffee"), item(8, true, "beef")]).as_deref(),
            Some("8")
        );
        assert_eq!(of(vec![item(7, true, "beef"), item(8, true, "f00d")]), None);
        assert_eq!(of(vec![item(7, false, "c0ffee")]), None);
        assert_eq!(of(Vec::new()), None);
    }

    #[test]
    fn a_second_read_of_an_unchanged_pull_request_is_conditional_and_answered_304() {
        let fake = Fake::new();
        let gh = fake.github();
        let first = wait(gh.pull("temet-ai/radar", "46", true)).expect("first");
        let again = wait(gh.pull("temet-ai/radar", "46", true)).expect("second");
        assert_eq!(first, again);
        let reads: Vec<(bool, u16)> = fake
            .seen()
            .iter()
            .map(|s| (s.conditional, s.status))
            .collect();
        assert_eq!(
            reads,
            [
                (false, 200),
                (false, 200),
                (false, 200),
                (true, 304),
                (true, 304),
                (true, 304)
            ],
            "the pull request, its check runs and its statuses, then each again"
        );
    }

    #[test]
    fn a_read_without_ci_asks_for_the_pull_request_alone() {
        let fake = Fake::new();
        let gh = fake.github();
        let alone = wait(gh.pull("temet-ai/radar", "46", false)).expect("read");
        assert_eq!((alone.checks.as_ref(), alone.runs.as_ref()), (None, None));
        let with_ci = wait(gh.pull("temet-ai/radar", "46", true)).expect("read with CI");
        assert!(
            with_ci.runs.as_ref().is_some_and(|r| !r.is_empty()),
            "a read with CI gives each check"
        );
        assert_eq!(
            Pull {
                checks: Some(Checks::Passed),
                runs: with_ci.runs.clone(),
                ..alone
            },
            with_ci
        );
        let paths: Vec<String> = fake.seen().into_iter().map(|s| s.path).collect();
        assert_eq!(
            paths[0], "/repos/temet-ai/radar/pulls/46",
            "the pull request alone"
        );
        assert_eq!(
            paths.len(),
            4,
            "then the pull request and its CI: {paths:?}"
        );
    }

    #[test]
    fn reads_the_main_pipeline_of_the_commit_a_pull_request_merged_as() {
        let fake = Fake::new();
        let gh = fake.github();
        assert_eq!(
            wait(gh.main_pipeline("temet-ai/radar", "46")),
            Ok(Checks::Passed)
        );
        assert!(wait(gh.main_pipeline("temet-ai/radar", "999999999")).is_err());
        fake.reply(
            "/repos/temet-ai/radar/pulls/47",
            Reply::Json(200, json!({ "number": 47, "state": "open", "merged": false, "merge_commit_sha": "abc" })),
        );
        assert!(
            wait(gh.main_pipeline("temet-ai/radar", "47"))
                .is_err_and(|e| e.to_string().contains("has not merged"))
        );
    }

    #[test]
    fn reads_the_checks_of_the_default_branchs_head_and_runs_the_failed_jobs_of_a_pull_requests_failed_runs_again()
     {
        let fake = Fake::new();
        let gh = fake.github();
        let at = |p: &str| format!("/repos/temet-ai/radar{p}");
        fake.reply(
            &at("/commits/HEAD/check-runs?per_page=100"),
            Reply::Json(
                200,
                json!({ "total_count": 2, "check_runs": [
                    { "name": "test", "status": "completed", "conclusion": "failure" },
                    { "name": "lint", "status": "completed", "conclusion": "success" },
                ]}),
            ),
        );
        fake.reply(
            &at("/commits/HEAD/status?per_page=100"),
            Reply::Json(
                200,
                json!({ "statuses": [{ "context": "deploy", "state": "pending" }] }),
            ),
        );
        let main = wait(gh.main_ci("temet-ai/radar")).expect("main");
        let states: Vec<(&str, RunState)> =
            main.iter().map(|r| (r.name.as_str(), r.state)).collect();
        assert_eq!(
            states,
            [
                ("test", RunState::Failed),
                ("lint", RunState::Passed),
                ("deploy", RunState::Running)
            ]
        );
        let head = "52a2b12dd7f459d74062dfec6011b22a1f4515e9";
        fake.reply(
            &at(&format!("/actions/runs?head_sha={head}&per_page=100")),
            Reply::Json(
                200,
                json!({ "workflow_runs": [
                    { "id": 11, "conclusion": "failure" },
                    { "id": 12, "conclusion": "success" },
                    { "id": 13, "conclusion": "failure" },
                ]}),
            ),
        );
        for id in [11, 13] {
            fake.reply(
                &at(&format!("/actions/runs/{id}/rerun-failed-jobs")),
                Reply::Json(201, json!({})),
            );
        }
        assert_eq!(wait(gh.rerun("temet-ai/radar", "46")), Ok(()));
        let posted: Vec<String> = fake
            .seen()
            .into_iter()
            .filter(|s| s.method == "POST")
            .map(|s| s.path)
            .collect();
        assert_eq!(
            posted,
            [
                at("/actions/runs/11/rerun-failed-jobs"),
                at("/actions/runs/13/rerun-failed-jobs")
            ]
        );
    }

    #[test]
    fn a_running_or_failed_main_run_is_pending_or_failed() {
        let runs = |status: &str, conclusion: &str| {
            [json!({"name": "CI", "status": status, "conclusion": conclusion})]
        };
        assert_eq!(main_checks(&runs("in_progress", "")), Checks::Pending);
        assert_eq!(
            main_checks(&runs("completed", "failure")),
            Checks::Failed {
                failing: vec!["CI".into()]
            }
        );
        assert_eq!(main_checks(&[]), Checks::None);
    }

    #[test]
    fn reads_ci_states_from_check_runs_and_statuses() {
        let run = |name: &str, status: &str, conclusion: &str| json!({"name": name, "status": status, "conclusion": conclusion});
        let status = |name: &str, state: &str| json!({"context": name, "state": state});
        assert_eq!(checks_of(&rollup(&[], &[])), Checks::None);
        assert_eq!(
            checks_of(&rollup(
                &[
                    run("rust", "completed", "success"),
                    run("docs", "completed", "skipped")
                ],
                &[]
            )),
            Checks::Passed
        );
        assert_eq!(
            checks_of(&rollup(
                &[run("rust", "in_progress", "")],
                &[status("deploy", "success")]
            )),
            Checks::Pending
        );
        assert_eq!(
            checks_of(&rollup(
                &[
                    run("rust", "in_progress", ""),
                    run("docs", "completed", "failure")
                ],
                &[status("deploy", "error")]
            )),
            Checks::Failed {
                failing: vec!["docs".into(), "deploy".into()]
            }
        );
    }

    #[test]
    fn the_merge_setting_picks_the_method_github_gets() {
        let fake = Fake::new();
        let gh = fake.github();
        for how in ["squash", "merge", "rebase"] {
            wait(gh.merge("temet-ai/radar", "46", how, None)).expect("merges");
            let sent = fake
                .seen()
                .into_iter()
                .rfind(|s| s.method == "PUT")
                .expect("sent");
            assert_eq!(
                (sent.path.as_str(), sent.body, sent.conditional),
                (
                    "/repos/temet-ai/radar/pulls/46/merge",
                    json!({ "merge_method": how }),
                    false
                )
            );
        }
        let head = "c".repeat(40);
        wait(gh.merge("temet-ai/radar", "46", "squash", Some(&head))).expect("merges");
        let sent = fake
            .seen()
            .into_iter()
            .rfind(|s| s.method == "PUT")
            .expect("sent");
        assert_eq!(sent.body, json!({ "merge_method": "squash", "sha": head }));
        assert!(
            wait(gh.merge("temet-ai/radar", "46", "fast-forward", None))
                .is_err_and(|e| e.to_string().contains("squash, merge or rebase"))
        );
    }

    #[test]
    fn a_pull_request_github_will_not_merge_says_why() {
        let fake = Fake::new();
        fake.reply(
            "/repos/temet-ai/radar/pulls/46/merge",
            Reply::Json(405, json!({ "message": "Pull Request is not mergeable" })),
        );
        let refused = wait(fake.github().merge("temet-ai/radar", "46", "squash", None));
        assert!(
            refused
                .as_ref()
                .is_err_and(|e| e.to_string().contains("not mergeable")),
            "{refused:?}"
        );
    }

    fn ask_kit_runs(fake: &Fake) -> Vec<CheckRun> {
        wait(fake.github().ci("temet-ai/ask-kit", "20")).expect("recorded")
    }

    #[test]
    fn the_recorded_checks_read_as_their_states() {
        let fake = Fake::new();
        let runs = ask_kit_runs(&fake);
        assert_eq!(runs.len(), 8);
        let failed: Vec<&str> = runs
            .iter()
            .filter(|r| r.state == RunState::Failed)
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(
            failed,
            ["test (macos-latest, 22.x)", "test (macos-latest, 24.x)"]
        );
        assert_eq!(
            runs.iter().filter(|r| r.state == RunState::Passed).count(),
            6
        );
        assert_eq!(
            runs[4].address.as_deref(),
            Some("https://github.com/temet-ai/ask-kit/actions/runs/45179774991/job/137710259021")
        );
        let radar = wait(fake.github().ci("temet-ai/radar", "46")).expect("recorded");
        assert_eq!(radar.len(), 5);
        assert!(
            radar
                .iter()
                .all(|r| r.state == RunState::Passed && r.log.is_none())
        );
    }

    #[test]
    fn a_failing_job_carries_the_log_of_its_failed_steps_and_a_passing_one_none() {
        let fake = Fake::new();
        let runs = ask_kit_runs(&fake);
        let log = runs[4].log.as_deref().expect("a log");
        assert!(
            log.starts_with("2026-11-23T13:01:27"),
            "from the failed step's start"
        );
        assert!(log.contains("##[group]Run npm test"), "{log}");
        assert!(log.contains("AssertionError"), "{log}");
        assert!(log.contains("##[error]Process completed with exit code 1."));
        assert!(
            !log.contains("Current runner version"),
            "not the job's setup"
        );
        assert!(
            !log.contains("Post Run actions/checkout"),
            "not the steps after it"
        );
        assert_eq!(runs.iter().filter(|r| r.log.is_some()).count(), 1);
        let job_reads = fake
            .seen()
            .iter()
            .filter(|s| s.path.contains("/actions/jobs/") || s.path.starts_with("/blobs/"))
            .count();
        assert_eq!(
            job_reads, 4,
            "both failing jobs' steps (one not found), and one log through its redirect"
        );
    }

    #[test]
    fn a_failed_jobs_log_is_read_once_however_often_ci_is_asked() {
        let fake = Fake::new();
        let gh = fake.github();
        let jobs = || {
            fake.seen()
                .iter()
                .filter(|s| s.path.contains("/actions/jobs/") || s.path.starts_with("/blobs/"))
                .map(|s| s.path.clone())
                .collect::<Vec<_>>()
        };
        let first = wait(gh.ci("temet-ai/ask-kit", "20")).expect("first");
        let read = jobs();
        assert_eq!(read.len(), 4, "{read:?}");
        for _ in 0..3 {
            assert_eq!(wait(gh.ci("temet-ai/ask-kit", "20")).expect("again"), first);
        }
        let again: Vec<String> = jobs().split_off(read.len());
        assert_eq!(
            again,
            vec![format!("/repos/temet-ai/ask-kit/actions/jobs/{UNLOGGED}"); 3],
            "only the job whose steps could not be read is asked for again"
        );
    }

    #[test]
    fn the_kept_logs_are_the_newest_within_their_count_and_size() {
        let mut logs = Logs::default();
        for job in 0..(MOST_LOGS as u64 + 2) {
            logs.keep("ankh-morpork/watch", job, format!("job {job} failed"));
        }
        assert_eq!(logs.get("ankh-morpork/watch", 0), None);
        assert_eq!(logs.get("ankh-morpork/watch", 1), None);
        assert_eq!(
            logs.get("ankh-morpork/watch", 2).map(String::as_str),
            Some("job 2 failed")
        );
        assert_eq!(logs.get("ankh-morpork/thieves", 2), None, "by repository");
        let half = "x".repeat(MOST_LOG_BYTES / 2 + 1);
        logs.keep("ankh-morpork/watch", 100, half.clone());
        logs.keep("ankh-morpork/watch", 101, half);
        assert_eq!(logs.get("ankh-morpork/watch", 100), None, "over the size");
        assert!(logs.get("ankh-morpork/watch", 101).is_some());
        assert!(logs.bytes <= MOST_LOG_BYTES);
        logs.keep("ankh-morpork/watch", 102, "x".repeat(MOST_LOG_BYTES + 1));
        assert_eq!(
            logs.get("ankh-morpork/watch", 102),
            None,
            "too large to keep"
        );
        assert!(
            logs.get("ankh-morpork/watch", 101).is_some(),
            "and lets nothing go"
        );
    }

    #[test]
    fn a_log_that_cannot_be_read_keeps_the_check_with_its_address() {
        let fake = Fake::new();
        let runs = ask_kit_runs(&fake);
        assert_eq!(runs[5].state, RunState::Failed);
        assert_eq!(runs[5].log, None);
        assert!(
            runs[5]
                .address
                .as_deref()
                .is_some_and(|a| a.ends_with(&format!("/job/{UNLOGGED}")))
        );
    }

    #[test]
    fn a_failing_status_an_outside_app_reports_has_no_log_but_its_summary_and_address() {
        let fake = Fake::new();
        fake.reply(
            "/repos/temet-ai/radar/pulls/12",
            Reply::Json(200, json!({ "number": 12, "state": "open", "head": { "sha": "c0ffee", "ref": "watch-12" } })),
        );
        fake.reply(
            "/repos/temet-ai/radar/commits/c0ffee/check-runs?per_page=100",
            Reply::Json(200, json!({ "total_count": 0, "check_runs": [] })),
        );
        fake.reply(
            "/repos/temet-ai/radar/commits/c0ffee/status?per_page=100",
            Reply::Json(200, json!({ "state": "failure", "statuses": [{
                "context": "deploy/preview", "state": "failure",
                "description": "Preview build broke", "target_url": "https://ci.example.com/builds/12",
            }]})),
        );
        let runs = wait(fake.github().ci("temet-ai/radar", "12")).expect("reads");
        assert_eq!(
            runs,
            vec![CheckRun {
                name: "deploy/preview".into(),
                state: RunState::Failed,
                log: None,
                summary: "Preview build broke".into(),
                address: Some("https://ci.example.com/builds/12".into()),
            }]
        );
        assert!(
            !fake.seen().iter().any(|s| s.path.contains("/actions/")),
            "no log asked for"
        );
    }

    #[test]
    fn every_conclusion_has_a_state() {
        let one = |status: &str, conclusion: &str| {
            run_state(&json!({ "status": status, "conclusion": conclusion }))
        };
        assert_eq!(one("completed", "success"), RunState::Passed);
        assert_eq!(one("completed", "failure"), RunState::Failed);
        assert_eq!(one("completed", "timed_out"), RunState::Failed);
        assert_eq!(one("completed", "skipped"), RunState::Skipped);
        assert_eq!(one("completed", "neutral"), RunState::Skipped);
        assert_eq!(one("completed", "cancelled"), RunState::Cancelled);
        assert_eq!(one("in_progress", ""), RunState::Running);
        assert_eq!(one("completed", "something new"), RunState::Running);
        assert_eq!(
            status_state(&json!({ "state": "pending" })),
            RunState::Running
        );
        assert_eq!(status_state(&json!({ "state": "error" })), RunState::Failed);
    }

    #[test]
    fn no_checks_is_an_empty_list_and_a_missing_pull_request_an_error() {
        let fake = Fake::new();
        fake.reply(
            "/repos/temet-ai/radar/pulls/12",
            Reply::Json(200, json!({ "number": 12, "state": "open", "head": { "sha": "c0ffee", "ref": "watch-12" } })),
        );
        fake.reply(
            "/repos/temet-ai/radar/commits/c0ffee/check-runs?per_page=100",
            Reply::Json(200, json!({ "total_count": 0, "check_runs": [] })),
        );
        fake.reply(
            "/repos/temet-ai/radar/commits/c0ffee/status?per_page=100",
            Reply::Json(200, json!({ "state": "pending", "statuses": [] })),
        );
        let gh = fake.github();
        assert_eq!(wait(gh.ci("temet-ai/radar", "12")), Ok(Vec::new()));
        assert!(wait(gh.ci("temet-ai/radar", "999999999")).is_err());
    }

    #[test]
    fn calls_nothing_in_the_sandbox() {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            let gh = GitHub::default();
            assert!(
                wait(gh.pull("temet-ai/radar", "46", false))
                    .is_err_and(|e| e.to_string().contains("TEMET_WORK_SANDBOX"))
            );
        }
    }

    use crate::fixture::{WATCH, WATCH_CLOSERS, WATCH_UNMERGED, closers_key};

    #[test]
    fn lists_every_merged_pull_request_that_closed_an_issue_on_every_page() {
        let fake = Fake::new();
        let closers = wait(fake.github().merged_closers(WATCH, None)).expect("listed");
        let pairs: Vec<(&str, &str)> = closers
            .iter()
            .map(|c| (c.issue.as_str(), c.pull.as_str()))
            .collect();
        assert_eq!(pairs, WATCH_CLOSERS);
        assert_eq!(
            closers[0].merged_ms, 1_795_168_800_000,
            "2026-11-20T10:00:00Z"
        );
        let asked: Vec<Value> = fake
            .seen()
            .into_iter()
            .filter(|s| s.path == "/graphql")
            .map(|s| s.body["variables"].clone())
            .collect();
        assert_eq!(
            asked.len(),
            3,
            "one query per page of closed issues, then of merged pull requests: {asked:?}"
        );
        assert_eq!(asked[0]["cursor"], Value::Null);
        assert_eq!(asked[1]["cursor"], "Y3Vyc29yOnYyOpHOAAAAFQ==");
        assert_eq!(asked[0]["since"], Value::Null);
    }

    #[test]
    fn a_listing_since_a_time_asks_for_issues_changed_since_then() {
        let fake = Fake::new();
        wait(fake.github().merged_closers(WATCH, Some(1_795_168_800_000))).expect("listed");
        let since = fake
            .seen()
            .into_iter()
            .find(|s| s.path == "/graphql")
            .map(|s| s.body["variables"]["since"].clone());
        assert_eq!(since, Some(json!("2026-11-20T10:00:00Z")));
    }

    #[test]
    fn a_listing_of_a_repository_github_does_not_resolve_is_not_found() {
        let fake = Fake::new();
        fake.reply(
            &closers_key("ankh-morpork/guild", None),
            Reply::Json(
                200,
                json!({ "data": { "repository": null }, "errors": [{
                    "type": "NOT_FOUND",
                    "message": "Could not resolve to a Repository with the name 'ankh-morpork/guild'.",
                }] }),
            ),
        );
        assert!(matches!(
            wait(fake.github().merged_closers("ankh-morpork/guild", None)),
            Err(CodeHostError::NotFound(why)) if why.contains("Could not resolve")
        ));
    }

    #[test]
    fn a_merged_pull_request_gives_its_head_merge_and_time_and_an_unmerged_one_an_error() {
        let fake = Fake::new();
        let gh = fake.github();
        let merged = wait(gh.merged_pull(WATCH, "61")).expect("merged");
        assert_eq!(merged.head, format!("{:b>40}", 61));
        assert_eq!(merged.merge, format!("{:a>40}", 61));
        assert_eq!(merged.merged_ms, 1_795_625_100_000, "2026-11-25T16:45:00Z");
        assert!(
            wait(gh.merged_pull(WATCH, WATCH_UNMERGED))
                .is_err_and(|e| e.to_string().contains("has not merged"))
        );
        assert!(wait(gh.merged_pull(WATCH, "999999999")).is_err());
        let since = "&since=2026-12-10T10:00:00Z";
        let at =
            |n: &str, kind: &str| format!("/repos/{WATCH}/{kind}/{n}/comments?per_page=100{since}");
        let posted = |by: &str, body: &str, at: &str| json!({"user": {"login": by}, "body": body, "created_at": at});
        fake.reply(
            &at("61", "issues"),
            Reply::Json(
                200,
                json!([
                    posted("vimes", "Mind the rota.", "2026-12-10T11:00:00Z"),
                    posted(
                        "carrot",
                        "Updated, not posted since.",
                        "2026-12-09T11:00:00Z"
                    ),
                ]),
            ),
        );
        fake.reply(
            &at("61", "pulls"),
            Reply::Json(
                200,
                json!([posted("colon", "On line 3.", "2026-12-10T10:30:00Z")]),
            ),
        );
        let posted = wait(gh.comments(WATCH, "61", 1_796_896_800_000)).expect("comments");
        assert_eq!(
            posted
                .iter()
                .map(|c| (c.by.as_str(), c.text.as_str()))
                .collect::<Vec<_>>(),
            [("colon", "On line 3."), ("vimes", "Mind the rota.")],
            "the conversation and the review lines, oldest first, none before the time"
        );
    }
}
