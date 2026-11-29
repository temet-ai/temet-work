//! GitHub pull requests and their CI, through GitHub's REST API with octocrab,
//! in the daemon's own process. Reads go through a client that keeps each
//! answer's ETag and asks again with it, so a read of something unchanged comes
//! back 304, costs no rate limit and is answered from memory; it keeps the last
//! [`KEPT`] answers. Merges and job logs go through a client that keeps nothing.
//! The token is `GITHUB_TOKEN` (or `GH_TOKEN`). Tests run against a fake of the
//! API on a local socket; the live test reads a public repository and never
//! writes.
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, as it is in every
//! test run, the adapter that [`GitHub::default`] makes calls nothing.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use http::{HeaderMap, Uri};
use octocrab::Octocrab;
use octocrab::service::middleware::cache::{CacheKey, CacheStorage, CacheWriter, CachedResponse};
use serde_json::{Value, json};
use temet_work_codehost::{CheckRun, Checks, CodeHost, CodeHostError, Pull, PullState, RunState};

/// The host GitHub is on when `GH_HOST` names none.
const GITHUB: &str = "github.com";

/// How many answers the read client keeps, with their ETags. A pull request's
/// checks are read at a new address for each commit, so the oldest go first.
pub const KEPT: usize = 512;

/// The read client's answers, the newest [`KEPT`] of them.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<KeptAnswers>>);

#[derive(Default)]
struct KeptAnswers {
    answers: HashMap<Uri, (CacheKey, CachedResponse)>,
    order: VecDeque<Uri>,
}

impl CacheStorage for Kept {
    fn try_hit(&self, uri: &Uri) -> Option<CacheKey> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.answers.get(uri).map(|(key, _)| key.clone())
    }

    fn load(&self, uri: &Uri) -> Option<CachedResponse> {
        let kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        kept.answers.get(uri).map(|(_, answer)| answer.clone())
    }

    fn writer(&self, uri: &Uri, key: CacheKey, headers: HeaderMap) -> Box<dyn CacheWriter> {
        Box::new(Keeping {
            kept: self.clone(),
            uri: uri.clone(),
            key: Some(key),
            answer: CachedResponse {
                body: Vec::new(),
                headers,
            },
        })
    }
}

/// An answer being read, kept once the whole of it has been.
struct Keeping {
    kept: Kept,
    uri: Uri,
    key: Option<CacheKey>,
    answer: CachedResponse,
}

impl CacheWriter for Keeping {
    fn write_body(&mut self, data: &[u8]) {
        self.answer.body.extend_from_slice(data);
    }
}

impl Drop for Keeping {
    fn drop(&mut self) {
        let Some(key) = self.key.take() else { return };
        let answer = std::mem::take(&mut self.answer);
        let mut kept = self.kept.0.lock().unwrap_or_else(PoisonError::into_inner);
        if kept
            .answers
            .insert(self.uri.clone(), (key, answer))
            .is_none()
        {
            kept.order.push_back(self.uri.clone());
        }
        while kept.order.len() > KEPT {
            if let Some(oldest) = kept.order.pop_front() {
                kept.answers.remove(&oldest);
            }
        }
    }
}

/// GitHub's REST API at one address: a client for reads that keeps ETags, one
/// for writes and logs, and the runtime their requests run on. A call blocks the
/// thread it is made on, which in the daemon is one of its work threads.
pub struct Api {
    reads: Octocrab,
    writes: Octocrab,
    runtime: tokio::runtime::Runtime,
}

impl Api {
    /// The API at `base` (`https://api.github.com`, or `https://HOST/api/v3` on
    /// a GitHub Enterprise server), signed in with `token` when there is one.
    pub fn new(base: &str, token: Option<&str>) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("cannot start a runtime for GitHub: {e}"))?;
        let _in = runtime.enter();
        let client = |cached: bool| -> Result<Octocrab, String> {
            let mut builder = Octocrab::builder()
                .base_uri(base)
                .map_err(|e| format!("{base} is not an address GitHub is at: {e}"))?;
            if let Some(token) = token {
                builder = builder.personal_token(token.to_string());
            }
            if cached {
                builder = builder.cache(Kept::default());
            }
            builder
                .build()
                .map_err(|e| format!("cannot make a GitHub client: {e}"))
        };
        Ok(Self {
            reads: client(true)?,
            writes: client(false)?,
            runtime,
        })
    }

    /// The API this daemon's environment names: the host `GH_HOST` names, or
    /// github.com, with the token in `GITHUB_TOKEN` or `GH_TOKEN`.
    pub fn from_env() -> Result<Self, String> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let host = web_host(&var("GH_HOST").unwrap_or_default());
        let base = if host == GITHUB {
            "https://api.github.com".to_string()
        } else {
            format!("https://{host}/api/v3")
        };
        let token = var("GITHUB_TOKEN").or_else(|| var("GH_TOKEN"));
        Self::new(&base, token.as_deref())
    }

    fn get(&self, route: &str) -> Result<Value, CodeHostError> {
        self.runtime
            .block_on(self.reads.get::<Value, _, ()>(route, None))
            .map_err(error)
    }

    fn put(&self, route: &str, body: &Value) -> Result<Value, CodeHostError> {
        self.runtime
            .block_on(self.writes.put::<Value, _, _>(route, Some(body)))
            .map_err(error)
    }

    /// The whole log of the Actions job `job` of `repo`, as text.
    fn job_log(&self, repo: &str, job: u64) -> Result<String, CodeHostError> {
        let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
        let bytes = self
            .runtime
            .block_on(
                self.writes
                    .workflows(owner, name)
                    .download_job_logs(job.into()),
            )
            .map_err(error)?;
        let text = String::from_utf8_lossy(&bytes);
        Ok(text.trim_start_matches('\u{feff}').to_string())
    }
}

/// What GitHub's answer means for the code host: no such repository or pull
/// request, not allowed, or anything else, with GitHub's message and status.
fn error(e: octocrab::Error) -> CodeHostError {
    if let octocrab::Error::GitHub { source, .. } = &e {
        let status = source.status_code.as_u16();
        let why = format!("{} (HTTP {status})", source.message);
        return match status {
            404 | 410 => CodeHostError::NotFound(why),
            401 | 403 => CodeHostError::Denied(why),
            _ => CodeHostError::Other(why),
        };
    }
    CodeHostError::Other(e.to_string())
}

/// A host as a name, from a name or an address whose scheme and last slash are
/// dropped; github.com when it is empty.
fn web_host(host: &str) -> String {
    let host = host
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    if host.is_empty() {
        GITHUB.into()
    } else {
        host.into()
    }
}

/// The GitHub adapter.
pub struct GitHub {
    /// The API, or why there is none, as in the sandbox.
    api: Result<Api, String>,
    /// The host the web and clone addresses name.
    host: String,
}

impl Default for GitHub {
    /// GitHub as the daemon's environment names it ([`Api::from_env`]). In the
    /// sandbox it calls nothing.
    fn default() -> Self {
        let sandbox = std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty());
        let api = if sandbox {
            Err("TEMET_WORK_SANDBOX is set: GitHub is not called".into())
        } else {
            Api::from_env()
        };
        Self {
            api,
            host: web_host(&std::env::var("GH_HOST").unwrap_or_default()),
        }
    }
}

impl GitHub {
    /// A GitHub code host that calls `api`, whose addresses are on github.com.
    pub fn with(api: Api) -> Self {
        Self {
            api: Ok(api),
            host: GITHUB.into(),
        }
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

    fn api(&self) -> Result<&Api, CodeHostError> {
        self.api
            .as_ref()
            .map_err(|why| CodeHostError::Other(why.clone()))
    }

    /// The check runs and the commit statuses of commit `sha` of `repo`.
    fn checks_at(&self, repo: &str, sha: &str) -> Result<(Vec<Value>, Vec<Value>), CodeHostError> {
        let api = self.api()?;
        let runs = api.get(&format!(
            "/repos/{repo}/commits/{sha}/check-runs?per_page=100"
        ))?;
        let status = api.get(&format!("/repos/{repo}/commits/{sha}/status"))?;
        let list = |v: &Value, key: &str| {
            v.get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        Ok((list(&runs, "check_runs"), list(&status, "statuses")))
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
/// checks say.
fn pull_of(p: &Value, checks: Checks) -> Result<Pull, CodeHostError> {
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

impl CodeHost for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    fn pull(&mut self, repo: &str, number: &str) -> Result<Pull, CodeHostError> {
        let p = self.api()?.get(&format!("/repos/{repo}/pulls/{number}"))?;
        let (runs, statuses) = self.checks_at(repo, head_of(&p)?)?;
        pull_of(&p, checks_of(&rollup(&runs, &statuses)))
    }

    fn merge(&mut self, repo: &str, number: &str, how: &str) -> Result<(), CodeHostError> {
        if !["squash", "merge", "rebase"].contains(&how) {
            return Err(CodeHostError::Other(format!(
                "no way to merge called {how}; squash, merge or rebase"
            )));
        }
        self.api()?
            .put(
                &format!("/repos/{repo}/pulls/{number}/merge"),
                &json!({ "merge_method": how }),
            )
            .map(|_| ())
    }

    fn address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}/{repo}", self.host))
    }

    fn clone_address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}/{repo}.git", self.host))
    }

    fn pull_ref(&self, number: &str) -> String {
        format!("refs/pull/{number}/head")
    }

    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        let api = self.api()?;
        let p = api.get(&format!("/repos/{repo}/pulls/{number}"))?;
        let (runs, statuses) = self.checks_at(repo, head_of(&p)?)?;
        let text = |v: &Value, k: &str| {
            v.pointer(k)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        };
        let mut out = Vec::new();
        for run in &runs {
            let state = run_state(run);
            let link = text(run, "/html_url").or_else(|| text(run, "/details_url"));
            // Only a failing check that ran as an Actions job has a log to read.
            // A log that cannot be read leaves the check without it, not the read
            // of every check failed.
            let log = match (state, link.as_deref().and_then(actions_job)) {
                (RunState::Failed, Some(job)) => job.parse::<u64>().ok().and_then(|job| {
                    let steps = api.get(&format!("/repos/{repo}/actions/jobs/{job}")).ok()?;
                    let log = api.job_log(repo, job).ok()?;
                    Some(failed_steps(&steps, &log))
                }),
                _ => None,
            };
            out.push(CheckRun {
                name: text(run, "/name").unwrap_or_else(|| "a check without a name".into()),
                state,
                log,
                summary: text(run, "/output/title").unwrap_or_default(),
                address: link,
            });
        }
        // A status an outside app reports has no log, and says what it can instead.
        for status in &statuses {
            out.push(CheckRun {
                name: text(status, "/context").unwrap_or_else(|| "a check without a name".into()),
                state: status_state(status),
                log: None,
                summary: text(status, "/description").unwrap_or_default(),
                address: text(status, "/target_url"),
            });
        }
        Ok(out)
    }

    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError> {
        let api = self.api()?;
        let p = api.get(&format!("/repos/{repo}/pulls/{number}"))?;
        let merged = p.get("merged").and_then(Value::as_bool) == Some(true);
        let sha = p
            .get("merge_commit_sha")
            .and_then(Value::as_str)
            .filter(|_| merged)
            .ok_or_else(|| CodeHostError::Other(format!("pull request {number} has not merged")))?;
        let listed = api.get(&format!(
            "/repos/{repo}/actions/runs?head_sha={sha}&per_page=100"
        ))?;
        let runs = listed
            .get("workflow_runs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(main_checks(&runs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};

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
    /// request 20 on 29 November 2026, cut to the fields the adapter reads, and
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
                format!("/repos/temet-ai/radar/commits/{RADAR_HEAD}/status"),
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
                format!("/repos/temet-ai/ask-kit/commits/{ASK_KIT_HEAD}/status"),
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

    impl temet_work_codehost::contract::Harness for ReadOnly {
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
        let mut gh = fake.github();
        assert_eq!(
            temet_work_codehost::contract::check(&mut gh, &ReadOnly),
            Ok(())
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
                pull_of(&p, Checks::None).expect("reads").conflicting,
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
                pull_of(&p, Checks::None).expect("reads").draft,
                want,
                "{draft:?}"
            );
        }
        let p = json!({ "number": 1, "state": "open", "head": { "ref": "watch-12-night-shift" } });
        assert_eq!(
            pull_of(&p, Checks::None).expect("reads").branch,
            "watch-12-night-shift"
        );
        let none = json!({ "number": 1, "state": "open" });
        assert_eq!(pull_of(&none, Checks::None).expect("reads").branch, "");
        let fake = Fake::new();
        let pull = fake
            .github()
            .pull("temet-ai/radar", "46")
            .expect("recorded");
        assert_eq!(pull.branch, "docs/installation-and-guide-audit");
    }

    #[test]
    fn reads_a_merged_pull_request_whose_checks_passed() {
        let fake = Fake::new();
        let pull = fake
            .github()
            .pull("temet-ai/radar", "46")
            .expect("recorded");
        assert_eq!(pull.state, PullState::Merged);
        assert_eq!(pull.checks, Checks::Passed);
        let closed = json!({ "number": 1, "state": "closed", "merged": false });
        assert_eq!(
            pull_of(&closed, Checks::None).expect("reads").state,
            PullState::Closed
        );
    }

    #[test]
    fn a_second_read_of_an_unchanged_pull_request_is_conditional_and_answered_304() {
        let fake = Fake::new();
        let mut gh = fake.github();
        let first = gh.pull("temet-ai/radar", "46").expect("first");
        let again = gh.pull("temet-ai/radar", "46").expect("second");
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
    fn reads_the_main_pipeline_of_the_commit_a_pull_request_merged_as() {
        let fake = Fake::new();
        let mut gh = fake.github();
        assert_eq!(gh.main_pipeline("temet-ai/radar", "46"), Ok(Checks::Passed));
        assert!(gh.main_pipeline("temet-ai/radar", "999999999").is_err());
        fake.reply(
            "/repos/temet-ai/radar/pulls/47",
            Reply::Json(200, json!({ "number": 47, "state": "open", "merged": false, "merge_commit_sha": "abc" })),
        );
        assert!(
            gh.main_pipeline("temet-ai/radar", "47")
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
        let mut gh = fake.github();
        for how in ["squash", "merge", "rebase"] {
            gh.merge("temet-ai/radar", "46", how).expect("merges");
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
        assert!(
            gh.merge("temet-ai/radar", "46", "fast-forward")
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
        let refused = fake.github().merge("temet-ai/radar", "46", "squash");
        assert!(
            refused
                .as_ref()
                .is_err_and(|e| e.to_string().contains("not mergeable")),
            "{refused:?}"
        );
    }

    fn ask_kit_runs(fake: &Fake) -> Vec<CheckRun> {
        fake.github()
            .ci("temet-ai/ask-kit", "20")
            .expect("recorded")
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
        let radar = fake.github().ci("temet-ai/radar", "46").expect("recorded");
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
            "/repos/temet-ai/radar/commits/c0ffee/status",
            Reply::Json(200, json!({ "state": "failure", "statuses": [{
                "context": "deploy/preview", "state": "failure",
                "description": "Preview build broke", "target_url": "https://ci.example.com/builds/12",
            }]})),
        );
        let runs = fake.github().ci("temet-ai/radar", "12").expect("reads");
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
            "/repos/temet-ai/radar/commits/c0ffee/status",
            Reply::Json(200, json!({ "state": "pending", "statuses": [] })),
        );
        let mut gh = fake.github();
        assert_eq!(gh.ci("temet-ai/radar", "12"), Ok(Vec::new()));
        assert!(gh.ci("temet-ai/radar", "999999999").is_err());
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
    fn the_read_client_keeps_the_newest_answers_and_lets_the_oldest_go() {
        let kept = Kept::default();
        let uri = |n: usize| -> Uri {
            format!("https://api.github.com/x/{n}")
                .parse()
                .expect("uri")
        };
        for n in 0..=KEPT {
            let mut writer = kept.writer(
                &uri(n),
                CacheKey::ETag(format!("\"{n}\"")),
                HeaderMap::new(),
            );
            writer.write_body(b"{}");
        }
        assert!(kept.try_hit(&uri(0)).is_none(), "the oldest went");
        assert!(kept.try_hit(&uri(1)).is_some());
        assert!(kept.load(&uri(KEPT)).is_some_and(|a| a.body == b"{}"));
        assert_eq!(kept.0.lock().expect("kept").answers.len(), KEPT);
    }

    #[test]
    fn calls_nothing_in_the_sandbox() {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            let mut gh = GitHub::default();
            assert!(
                gh.pull("temet-ai/radar", "46")
                    .is_err_and(|e| e.to_string().contains("TEMET_WORK_SANDBOX"))
            );
        }
    }
}
