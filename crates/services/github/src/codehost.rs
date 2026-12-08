//! GitHub pull requests and their CI, through GitHub's REST API with temet-work's
//! own client ([`crate::rest`]). A project's `webhook_channel` says which pull
//! requests to read ([`Deliveries`]); in the sandbox it calls nothing.

use crate::rest::{GITHUB, Kind, web_host};
use crate::{Api, Channels};
use ::codehost::{
    Call, Channel, CheckRun, Checks, Closer, CodeHost, CodeHostError, FileText, Heard, MergedPull,
    ProposedPull, Pull, PullOfCommit, PullState, RunState, Wake,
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

    async fn put(&self, route: &str, body: &Value) -> Result<Value, CodeHostError> {
        self.0.put(route, body).await.map_err(error)
    }

    async fn post(&self, route: &str, body: &Value) -> Result<Value, CodeHostError> {
        self.0.post(route, body).await.map_err(error)
    }

    async fn patch(&self, route: &str, body: &Value) -> Result<Value, CodeHostError> {
        self.0.patch(route, body).await.map_err(error)
    }

    /// The JSON at `route`; none when GitHub has nothing there.
    async fn get_if(&self, route: &str) -> Result<Option<Value>, CodeHostError> {
        match self.0.get(route).await {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind == Kind::NotFound => Ok(None),
            Err(e) => Err(error(e)),
        }
    }

    /// The commit at the head of `branch` of `repo`; none when there is no such branch.
    async fn branch_head(&self, repo: &str, branch: &str) -> Result<Option<String>, CodeHostError> {
        let Some(found) = self
            .get_if(&format!("/repos/{repo}/git/ref/heads/{branch}"))
            .await?
        else {
            return Ok(None);
        };
        text_at(&found, "/object/sha").map(Some)
    }

    /// A commit of `tree` on `parent`, with `message`.
    async fn commit(
        &self,
        repo: &str,
        message: &str,
        tree: &str,
        parent: &str,
    ) -> Result<String, CodeHostError> {
        let made = self
            .post(
                &format!("/repos/{repo}/git/commits"),
                &json!({ "message": message, "tree": tree, "parents": [parent] }),
            )
            .await?;
        text_at(&made, "/sha")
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

/// The text at `pointer` in GitHub's answer `v`, or an error naming it.
fn text_at(v: &Value, pointer: &str) -> Result<String, CodeHostError> {
    v.pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| CodeHostError::Other(format!("GitHub gave no {pointer}")))
}

/// The SHA-256, in lowercase hex, of the file the contents answer `found` gives for `path`.
fn hash_of_contents(found: &Value, path: &str) -> Result<String, CodeHostError> {
    use sha2::Digest as _;
    if found["encoding"].as_str() != Some("base64") {
        return Err(CodeHostError::Other(format!(
            "GitHub gave {path} without its text, so it cannot be checked against the gate's record"
        )));
    }
    let bytes = unbase64(found["content"].as_str().unwrap_or_default())
        .ok_or_else(|| CodeHostError::Other(format!("GitHub gave {path} in broken base64")))?;
    Ok(sha2::Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The bytes of standard base64 `text`, line breaks and padding allowed.
pub(crate) fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
    {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = ((acc << 6) | u32::from(v)) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).ok()?);
        }
    }
    Some(out)
}

/// The pull request a proposal opened or found, from GitHub's answer.
fn proposed_of(p: &Value) -> Result<ProposedPull, CodeHostError> {
    let number = p
        .get("number")
        .and_then(Value::as_u64)
        .ok_or_else(|| CodeHostError::Other("GitHub gave no number for the pull request".into()))?;
    Ok(ProposedPull {
        number: number.to_string(),
        address: text_at(p, "/html_url")?,
    })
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
    /// A GitHub code host that calls `api`, whose addresses are on github.com,
    /// and that follows no channel.
    pub fn with(api: Api) -> Self {
        Self::on(Ok(Arc::new(api)), None)
    }

    /// A GitHub code host that calls `api`, or says why it cannot, following
    /// channels on `channels` when given, with addresses on github.com.
    pub fn on(api: Result<Arc<Api>, String>, channels: Option<Arc<Channels>>) -> Self {
        Self {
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

/// The job number in the address of a GitHub Actions job,
/// `https://HOST/OWNER/REPO/actions/runs/RUN/job/JOB`; none for any other.
fn actions_job(link: &str) -> Option<&str> {
    let (_, tail) = link.split_once("/actions/runs/")?;
    let (run, job) = tail.split_once("/job/")?;
    let job = job.split(['/', '?', '#']).next()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(run) && digits(job)).then_some(job)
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
fn pull_of(p: &Value, checks: Option<Checks>) -> Result<Pull, CodeHostError> {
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
        number: number.to_string(),
        state,
        checks,
        conflicting: p.get("mergeable_state").and_then(Value::as_str) == Some("dirty"),
        draft: p.get("draft").and_then(Value::as_bool) == Some(true),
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

/// The time at the start of a line of an Actions log, which GitHub writes as
/// `2026-11-23T13:01:27.1234567Z `.
fn line_time(line: &str) -> Option<jiff::Timestamp> {
    line.split_once(' ')?.0.parse().ok()
}

/// The lines of `log` that the failed steps of `job` wrote, a line with no time
/// going with the one before. The whole log when the job names no failed step with
/// its times.
fn failed_steps(job: &Value, log: &str) -> String {
    let time = |s: &Value, k: &str| -> Option<jiff::Timestamp> { s.get(k)?.as_str()?.parse().ok() };
    let windows: Vec<(jiff::Timestamp, jiff::Timestamp)> = job
        .get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|s| s.get("conclusion").and_then(Value::as_str) == Some("failure"))
        .filter_map(|s| {
            let end = time(s, "completed_at")?
                .checked_add(jiff::SignedDuration::from_secs(1))
                .ok()?;
            Some((time(s, "started_at")?, end))
        })
        .collect();
    if windows.is_empty() {
        return log.to_string();
    }
    let mut out = String::new();
    let mut taking = false;
    for line in log.lines() {
        if let Some(at) = line_time(line) {
            taking = windows.iter().any(|(from, to)| at >= *from && at < *to);
        }
        if taking {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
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

impl CodeHost for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.deliveries.clone().map(|d| d as Arc<dyn Channel>)
    }

    fn pull<'a>(&'a self, repo: &'a str, number: &'a str, ci: bool) -> Call<'a, Pull> {
        Box::pin(async move {
            let api = self.api()?;
            let p = api.get(&format!("/repos/{repo}/pulls/{number}")).await?;
            if !ci {
                return pull_of(&p, None);
            }
            let (runs, statuses) = api.checks_at(repo, head_of(&p)?).await?;
            let mut pull = pull_of(&p, Some(checks_of(&rollup(&runs, &statuses))))?;
            pull.runs = Some(check_runs(&runs, &statuses));
            Ok(pull)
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
                .map(|_| ())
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

    /// Through the Git Data API: a tree on the base head's tree, a commit of it on the base
    /// head, and the branch made or moved to it with force, unless it already holds that tree
    /// on that head. An open pull request from the branch is given before one is opened.
    fn propose_files<'a>(
        &'a self,
        repo: &'a str,
        base: Option<&'a str>,
        branch: &'a str,
        files: Vec<FileText>,
        title: &'a str,
        body: &'a str,
    ) -> Call<'a, ProposedPull> {
        Box::pin(async move {
            let api = self.api()?;
            let base = match base {
                Some(b) => b.to_string(),
                None => text_at(
                    &api.get(&format!("/repos/{repo}")).await?,
                    "/default_branch",
                )?,
            };
            let start = api
                .branch_head(repo, &base)
                .await?
                .ok_or_else(|| CodeHostError::NotFound(format!("{repo} has no branch {base}")))?;
            let start_tree = text_at(
                &api.get(&format!("/repos/{repo}/git/commits/{start}"))
                    .await?,
                "/tree/sha",
            )?;
            let mut entries = Vec::new();
            for f in files {
                let at = format!("/repos/{repo}/contents/{}?ref={start}", f.path);
                let held = match api.get_if(&at).await? {
                    Some(found) => Some(hash_of_contents(&found, &f.path)?),
                    None => None,
                };
                if !codehost::still_to_write(&f, held.as_deref())? {
                    continue;
                }
                entries.push(match f.text {
                    Some(text) => json!({
                        "path": f.path, "mode": "100644", "type": "blob", "content": text
                    }),
                    None => json!({
                        "path": f.path, "mode": "100644", "type": "blob", "sha": null
                    }),
                });
            }
            if entries.is_empty() {
                return Err(CodeHostError::Other(format!(
                    "nothing to propose: {base} already holds the files as proposed"
                )));
            }
            let tree = text_at(
                &api.post(
                    &format!("/repos/{repo}/git/trees"),
                    &json!({ "base_tree": start_tree, "tree": entries }),
                )
                .await?,
                "/sha",
            )?;
            if tree == start_tree {
                return Err(CodeHostError::Other(format!(
                    "nothing to propose: {base} already holds the files as proposed"
                )));
            }
            match api.branch_head(repo, branch).await? {
                Some(old) => {
                    let held = api.get(&format!("/repos/{repo}/git/commits/{old}")).await?;
                    let parents: Vec<&str> = held["parents"]
                        .as_array()
                        .map(|ps| ps.iter().filter_map(|p| p["sha"].as_str()).collect())
                        .unwrap_or_default();
                    if text_at(&held, "/tree/sha")? != tree || parents != [start.as_str()] {
                        let sha = api.commit(repo, title, &tree, &start).await?;
                        api.patch(
                            &format!("/repos/{repo}/git/refs/heads/{branch}"),
                            &json!({ "sha": sha, "force": true }),
                        )
                        .await?;
                    }
                }
                None => {
                    let sha = api.commit(repo, title, &tree, &start).await?;
                    api.post(
                        &format!("/repos/{repo}/git/refs"),
                        &json!({ "ref": format!("refs/heads/{branch}"), "sha": sha }),
                    )
                    .await?;
                }
            }
            let owner = repo.split('/').next().unwrap_or_default();
            let open = api
                .get(&format!(
                    "/repos/{repo}/pulls?head={owner}:{branch}&state=open"
                ))
                .await?;
            if let Some(p) = open.as_array().and_then(|ps| ps.first()) {
                return proposed_of(p);
            }
            let made = api
                .post(
                    &format!("/repos/{repo}/pulls"),
                    &json!({ "title": title, "head": branch, "base": base, "body": body }),
                )
                .await?;
            proposed_of(&made)
        })
    }

    fn close_pull<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            let api = self.api()?;
            let route = format!("/repos/{repo}/pulls/{number}");
            match pull_of(&api.get(&route).await?, None)?.state {
                PullState::Merged => Err(CodeHostError::Other(format!(
                    "pull request {number} has merged"
                ))),
                PullState::Closed => Ok(()),
                PullState::Open => api
                    .patch(&route, &json!({ "state": "closed" }))
                    .await
                    .map(|_| ()),
            }
        })
    }

    fn ci<'a>(&'a self, repo: &'a str, number: &'a str) -> Call<'a, Vec<CheckRun>> {
        Box::pin(async move {
            let api = self.api()?;
            let p = api.get(&format!("/repos/{repo}/pulls/{number}")).await?;
            let (runs, statuses) = api.checks_at(repo, head_of(&p)?).await?;
            self.with_logs(repo, check_runs(&runs, &statuses)).await
        })
    }

    fn logs<'a>(&'a self, repo: &'a str, runs: Vec<CheckRun>) -> Call<'a, Vec<CheckRun>> {
        Box::pin(self.with_logs(repo, runs))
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
                pull_of(&p, None).expect("reads").conflicting,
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
            assert_eq!(pull_of(&p, None).expect("reads").draft, want, "{draft:?}");
        }
        let p = json!({ "number": 1, "state": "open", "head": { "ref": "watch-12-night-shift" } });
        assert_eq!(
            pull_of(&p, None).expect("reads").branch,
            "watch-12-night-shift"
        );
        let none = json!({ "number": 1, "state": "open" });
        assert_eq!(pull_of(&none, None).expect("reads").branch, "");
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
            pull_of(&closed, None).expect("reads").state,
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
    fn a_job_that_names_no_failed_step_gives_its_whole_log() {
        let log = "2026-11-23T13:01:19.1Z one\n2026-11-23T13:01:20.1Z two\n";
        assert_eq!(failed_steps(&json!({ "steps": [] }), log), log);
        let steps = json!({ "steps": [
            { "number": 1, "conclusion": "success", "started_at": "2026-11-23T13:01:19Z", "completed_at": "2026-11-23T13:01:19Z" },
            { "number": 2, "conclusion": "failure", "started_at": "2026-11-23T13:01:20Z", "completed_at": "2026-11-23T13:01:20Z" },
        ]});
        assert_eq!(failed_steps(&steps, log), "2026-11-23T13:01:20.1Z two\n");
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
    fn only_an_actions_job_address_names_a_job() {
        let job = "https://github.com/temet-ai/radar/actions/runs/39757830147/job/119754241492";
        assert_eq!(actions_job(job), Some("119754241492"));
        assert_eq!(actions_job(&format!("{job}?pr=46")), Some("119754241492"));
        for other in [
            "https://ci.example.com/builds/12",
            "https://github.com/temet-ai/radar/actions/runs/39757830147",
            "",
        ] {
            assert_eq!(actions_job(other), None, "{other}");
        }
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
    }

    fn file(path: &str, text: Option<&str>, replaces: Option<&str>) -> FileText {
        FileText {
            path: path.into(),
            text: text.map(str::to_string),
            replaces: replaces.map(codehost::hash_of),
        }
    }

    #[test]
    fn a_proposal_over_a_file_that_changed_since_the_gates_record_writes_nothing() {
        use crate::fixture::WATCH_AGENTS;
        let fake = Fake::new();
        let gh = fake.github();
        let refused = wait(gh.propose_files(
            WATCH,
            None,
            "temet-work/gate-7",
            vec![file(
                "AGENTS.md",
                Some("Sam Vimes keeps the watch with Nobby.\n"),
                Some("Carrot keeps the watch.\n"),
            )],
            "gate-7: change AGENTS.md",
            "",
        ));
        assert!(
            refused.as_ref().is_err_and(|e| e
                .to_string()
                .contains("AGENTS.md changed since the gate's record")),
            "{refused:?}"
        );
        assert_eq!(writes(&fake), []);
        let absent = wait(gh.propose_files(
            WATCH,
            None,
            "temet-work/gate-7",
            vec![file(
                "docs/ORDERS.md",
                Some("Report at dawn.\n"),
                Some(WATCH_AGENTS),
            )],
            "gate-7: change docs/ORDERS.md",
            "",
        ));
        assert!(
            absent
                .as_ref()
                .is_err_and(|e| e.to_string().contains("docs/ORDERS.md changed")),
            "a file the record says is there and main does not hold is refused: {absent:?}"
        );
    }

    #[test]
    fn base64_with_padding_and_line_breaks_decodes() {
        assert_eq!(
            super::unbase64("TWFu\nTWE=").as_deref(),
            Some(&b"ManMa"[..])
        );
        assert_eq!(super::unbase64("TQ==").as_deref(), Some(&b"M"[..]));
        assert_eq!(super::unbase64("T!=="), None);
    }

    /// The writes `fake` was sent, as (method, path), leaving reads out.
    fn writes(fake: &Fake) -> Vec<(String, String)> {
        fake.seen()
            .into_iter()
            .filter(|s| s.method != "GET")
            .map(|s| (s.method, s.path))
            .collect()
    }

    #[test]
    fn a_proposal_commits_on_the_default_branchs_head_and_opens_one_pull_request() {
        use crate::fixture::WATCH_AGENTS;
        let fake = Fake::new();
        let gh = fake.github();
        let files = vec![
            file(
                "AGENTS.md",
                Some("Sam Vimes keeps the watch with Nobby.\n"),
                Some(WATCH_AGENTS),
            ),
            file("docs/ORDERS.md", None, None),
        ];
        let call = || {
            wait(gh.propose_files(
                WATCH,
                None,
                "temet-work/gate-7",
                files.clone(),
                "gate-7: change AGENTS.md",
                "The watch grows.",
            ))
        };
        let first = call().expect("proposed");
        assert_eq!(first.number, "70");
        assert_eq!(first.address, format!("https://github.com/{WATCH}/pull/70"));
        let repo = format!("/repos/{WATCH}");
        assert_eq!(
            writes(&fake),
            [
                ("POST".to_string(), format!("{repo}/git/trees")),
                ("POST".to_string(), format!("{repo}/git/commits")),
                ("POST".to_string(), format!("{repo}/git/refs")),
                ("POST".to_string(), format!("{repo}/pulls")),
            ]
        );
        let tree = fake
            .seen()
            .into_iter()
            .find(|s| s.method == "POST")
            .expect("a tree")
            .body;
        assert_eq!(
            tree["tree"].as_array().map(Vec::len),
            Some(1),
            "a file main does not have is not deleted: {tree}"
        );
        assert_eq!(
            fake.git()
                .file_on("temet-work/gate-7", "AGENTS.md")
                .as_deref(),
            Some("Sam Vimes keeps the watch with Nobby.\n")
        );
        assert_eq!(
            fake.git().file_on("main", "AGENTS.md").as_deref(),
            Some(WATCH_AGENTS)
        );
        assert_eq!(call().expect("proposed again"), first);
        assert_eq!(
            writes(&fake).len(),
            5,
            "the same files again make a tree and no commit, branch or pull request"
        );
    }

    #[test]
    fn a_proposal_on_a_branch_that_exists_moves_it_with_force_and_gives_its_open_pull_request() {
        use crate::fixture::{WATCH_AGENTS, WATCH_BRANCH, WATCH_PROPOSED};
        let fake = Fake::new();
        let gh = fake.github();
        let proposed = wait(gh.propose_files(
            WATCH,
            Some("main"),
            WATCH_BRANCH,
            vec![file(
                "AGENTS.md",
                Some("Carrot keeps the watch.\n"),
                Some(WATCH_AGENTS),
            )],
            "gate-3: change AGENTS.md",
            "",
        ))
        .expect("proposed");
        assert_eq!(proposed.number, WATCH_PROPOSED);
        let moved = fake
            .seen()
            .into_iter()
            .find(|s| s.method == "PATCH")
            .expect("the branch moved");
        assert_eq!(
            moved.path,
            format!("/repos/{WATCH}/git/refs/heads/{WATCH_BRANCH}")
        );
        assert_eq!(moved.body["force"], true);
        assert!(!writes(&fake).iter().any(|(_, p)| p.ends_with("/pulls")));
        assert_eq!(
            fake.git().file_on(WATCH_BRANCH, "AGENTS.md").as_deref(),
            Some("Carrot keeps the watch.\n")
        );
    }

    #[test]
    fn closing_a_pull_request_closes_an_open_one_once_and_refuses_a_merged_one() {
        use crate::fixture::WATCH_PROPOSED;
        let fake = Fake::new();
        let gh = fake.github();
        wait(gh.close_pull(WATCH, WATCH_PROPOSED)).expect("closed");
        let read = wait(gh.pull(WATCH, WATCH_PROPOSED, false)).expect("read");
        assert_eq!(read.state, PullState::Closed);
        wait(gh.close_pull(WATCH, WATCH_PROPOSED)).expect("closed again");
        assert_eq!(writes(&fake).len(), 1);
        assert!(
            wait(gh.close_pull(WATCH, "57")).is_err_and(|e| e.to_string().contains("has merged"))
        );
    }
}
