//! GitHub pull requests and their CI, through GitHub's REST API with
//! temet-work's own client ([`crate::rest`]), in the daemon's process. A read is
//! sent with the ETag of the last answer to it, so one of something unchanged
//! comes back 304, costs no rate limit and is answered from memory; a merge is
//! sent once. A pull request's checks are read only when the read asks for its
//! CI, and the output of a failed job's failed steps is read once and kept
//! ([`MOST_LOGS`]), since a finished job never changes. The token is
//! `GITHUB_TOKEN` (or `GH_TOKEN`). Tests run against a fake of the API on a
//! local socket; the live test reads a public repository and never writes.
//!
//! A project's `webhook_channel` is followed through [`crate::channel`]: a
//! delivery about a pull request, a review or CI says which pull requests to
//! read, and a push to the default branch says to read each one, for a
//! conflict, at once and again once GitHub has worked it out ([`Deliveries`]).
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, as it is in every
//! test run, the service that [`GitHub::default`] makes calls nothing.

use crate::rest::{GITHUB, Kind, web_host};
use crate::{Api, Channels};
use ::codehost::{
    Call, Channel, CheckRun, Checks, CodeHost, CodeHostError, Heard, Pull, PullState, RunState,
    Wake,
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

/// The output of the failed steps of each failed Actions job read, by
/// repository and job, the newest [`MOST_LOGS`]. A job that has finished never
/// changes, and a run started again runs as new jobs, so a log is read once
/// however often `ci` is asked. A log that could not be read is not kept, and is
/// asked for again the next time.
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
        // Only `dirty` is a conflict; `unknown` means GitHub has not worked it out.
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

/// The lines of `log` that the failed steps of `job` wrote: from the first
/// line at or after a failed step's start to the last line in the second it
/// ended, a line with no time going with the one before. The whole log when the
/// job names no failed step with its times.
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

/// A repository's webhook deliveries, as the code-host part hears them: one
/// about a pull request, a review or CI names the pull requests to read, or,
/// when it names none (a status, or CI run from a fork), says to read each;
/// so does a push to the default branch, which can bring a conflict that
/// GitHub works out after the push, so it is also `base_moved`. Every
/// other event is the tracker's, or nobody's.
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
                // CI on the default branch itself concerns no pull request.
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
    // A status an outside app reports has no log, and says what it can instead.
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
            // Only a failing check that ran as an Actions job has a log to read,
            // once: it is kept.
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
            // With `sha`, GitHub merges only while the head is that commit, and
            // answers 409 when it moved.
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

    fn logs<'a>(&'a self, repo: &'a str, runs: Vec<CheckRun>) -> Call<'a, Vec<CheckRun>> {
        Box::pin(self.with_logs(repo, runs))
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
    use crate::wait;
    use std::collections::BTreeMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    const RADAR_HEAD: &str = "52a2b12dd7f459d74062dfec6011b22a1f4515e9";
    const RADAR_MERGE: &str = "eb7f7a2ed029b4426d58361d4b10e4d3fff86aca";
    const ASK_KIT_HEAD: &str = "33329a7eac055c08d2cb90abeb2a9cac80c85587";
    /// The failing job whose log is recorded, and the one whose log is not.
    const LOGGED: u64 = 137_710_259_021;
    const UNLOGGED: u64 = 137_710_258_908;

    /// One request the fake was sent: its method, path and query, body, and
    /// whether it carried an ETag to compare, with the status it was answered with.
    #[derive(Clone, Debug)]
    struct Seen {
        method: String,
        path: String,
        body: Value,
        conditional: bool,
        status: u16,
    }

    /// An answer: JSON, text, or a redirect to another path on the fake.
    #[derive(Clone)]
    enum Reply {
        Json(u16, Value),
        Text(String),
        Redirect(String),
    }

    /// A fake of GitHub's REST API on a local socket, answering with what was
    /// recorded from temet-ai/radar pull request 46 and temet-ai/ask-kit pull
    /// request 20 on 29 November 2026, cut to the fields the service reads, and
    /// with any answer a test puts in `replies`. Every answer gets an ETag made
    /// from its body, and a request that carries the same one gets 304 and no
    /// body, as GitHub does.
    #[derive(Clone)]
    struct Fake {
        replies: Arc<Mutex<BTreeMap<String, Reply>>>,
        seen: Arc<Mutex<Vec<Seen>>>,
        base: String,
    }

    fn recorded(text: &str) -> Value {
        serde_json::from_str(text).expect("recorded")
    }

    impl Fake {
        fn new() -> Self {
            let mut replies = BTreeMap::new();
            let mut put = |path: String, value: Value| {
                replies.insert(path, Reply::Json(200, value));
            };
            put(
                "/repos/temet-ai/radar/pulls/46".into(),
                recorded(include_str!("../tests/fixtures/radar-pull-46.json")),
            );
            put(
                format!("/repos/temet-ai/radar/commits/{RADAR_HEAD}/check-runs?per_page=100"),
                recorded(include_str!("../tests/fixtures/radar-46-check-runs.json")),
            );
            put(
                format!("/repos/temet-ai/radar/commits/{RADAR_HEAD}/status?per_page=100"),
                recorded(include_str!("../tests/fixtures/radar-46-status.json")),
            );
            put(
                format!("/repos/temet-ai/radar/actions/runs?head_sha={RADAR_MERGE}&per_page=100"),
                recorded(include_str!("../tests/fixtures/radar-main-runs-rest.json")),
            );
            put(
                "/repos/temet-ai/ask-kit/pulls/20".into(),
                recorded(include_str!("../tests/fixtures/ask-kit-pull-20.json")),
            );
            put(
                format!("/repos/temet-ai/ask-kit/commits/{ASK_KIT_HEAD}/check-runs?per_page=100"),
                recorded(include_str!("../tests/fixtures/ask-kit-20-check-runs.json")),
            );
            put(
                format!("/repos/temet-ai/ask-kit/commits/{ASK_KIT_HEAD}/status?per_page=100"),
                recorded(include_str!("../tests/fixtures/ask-kit-20-status.json")),
            );
            put(
                format!("/repos/temet-ai/ask-kit/actions/jobs/{LOGGED}"),
                recorded(include_str!(
                    "../tests/fixtures/ask-kit-job-137710259021.json"
                )),
            );
            // GitHub sends a job's log from somewhere else, by a redirect.
            replies.insert(
                format!("/repos/temet-ai/ask-kit/actions/jobs/{LOGGED}/logs"),
                Reply::Redirect(format!("/blobs/{LOGGED}.txt")),
            );
            replies.insert(
                format!("/blobs/{LOGGED}.txt"),
                Reply::Text(
                    include_str!("../tests/fixtures/ask-kit-job-137710259021-log.txt").into(),
                ),
            );
            replies.insert(
                "/repos/temet-ai/radar/pulls/46/merge".into(),
                Reply::Json(
                    200,
                    json!({ "merged": true, "message": "Pull Request successfully merged" }),
                ),
            );
            let fake = Self {
                replies: Arc::new(Mutex::new(replies)),
                seen: Arc::new(Mutex::new(Vec::new())),
                base: String::new(),
            };
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let base = format!("http://{}", listener.local_addr().expect("address"));
            let served = fake.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let fake = served.clone();
                    std::thread::spawn(move || fake.answer(stream));
                }
            });
            Self { base, ..fake }
        }

        fn reply(&self, path: &str, reply: Reply) {
            self.replies
                .lock()
                .expect("replies")
                .insert(path.into(), reply);
        }

        fn github(&self) -> GitHub {
            GitHub::with(Api::new(&self.base, Some("a-test-token")).expect("api"))
        }

        fn seen(&self) -> Vec<Seen> {
            self.seen.lock().expect("seen").clone()
        }

        /// Reads one request from `stream`, answers it, and closes the connection.
        fn answer(&self, stream: TcpStream) {
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let mut words = line.split_whitespace();
            let method = words.next().unwrap_or_default().to_string();
            let path = words.next().unwrap_or_default().to_string();
            let (mut length, mut etag) = (0, None);
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
                    break;
                }
                let (name, value) = header.split_once(':').unwrap_or_default();
                match name.trim().to_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap_or(0),
                    "if-none-match" => etag = Some(value.trim().to_string()),
                    _ => {}
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let reply = self.replies.lock().expect("replies").get(&path).cloned();
            let (mut status, kind, text, location) = match reply {
                Some(Reply::Json(status, v)) => (status, "application/json", v.to_string(), None),
                Some(Reply::Text(text)) => (200, "text/plain", text, None),
                Some(Reply::Redirect(to)) => (
                    302,
                    "text/plain",
                    String::new(),
                    Some(format!("{}{to}", self.base)),
                ),
                None => (
                    404,
                    "application/json",
                    json!({ "message": "Not Found" }).to_string(),
                    None,
                ),
            };
            let tag = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                text.hash(&mut h);
                format!("\"{:x}\"", h.finish())
            };
            let unchanged =
                method == "GET" && status == 200 && etag.as_deref() == Some(tag.as_str());
            if unchanged {
                status = 304;
            }
            self.seen.lock().expect("seen").push(Seen {
                method,
                path,
                body,
                conditional: etag.is_some(),
                status,
            });
            let text = if unchanged { String::new() } else { text };
            let location = location.map_or_else(String::new, |l| format!("location: {l}\r\n"));
            let mut stream = stream;
            let _ = write!(
                stream,
                "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\n\
                 etag: {tag}\r\n{location}connection: close\r\n\r\n{text}",
                text.len()
            );
        }
    }

    struct ReadOnly;

    impl ::codehost::contract::Harness for ReadOnly {
        fn repo(&self) -> String {
            "temet-ai/radar".into()
        }
        fn pull(&self) -> String {
            "46".into()
        }
        fn mergeable(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn passes_the_code_host_contract_on_recorded_answers() {
        let fake = Fake::new();
        let gh = fake.github();
        assert_eq!(::codehost::contract::check(&gh, &ReadOnly), Ok(()));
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
        // At a head, the merge holds GitHub to it.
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
}
