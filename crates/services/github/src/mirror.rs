//! GitHub as the mirror part's service: a repository's state as TemeT's cache file
//! holds it ([`shape`]), read through [`crate::rest`], and the writes TemeT sends,
//! each made once. [`Mirror::find`] looks for what a write without an answer made.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;

use ::mirror::{After, Call, Failure, Mirror, Write, Written};
use serde_json::{Value, json};

use crate::channel::Who;
use crate::rest::{Error, Kind, MAX_PAGES, civil, iso, now_ms};
use crate::{Api, Channels};

pub mod shape;

/// The name the service follows channels under.
const WHO: Who = "mirror";

/// How long a read is answered from memory with no channel connected.
pub const FRESH_MS: u64 = 60_000;

/// How long a read is answered from memory while the channel is connected and
/// quiet, and how long linked branches are kept when nothing changed.
pub const QUIET_MS: u64 = 600_000;

/// The most items a list is read to: every page the client reads, whole.
const MOST_ITEMS: usize = MAX_PAGES * 100;

/// How far back an issue made by an earlier try may have been made, for a
/// clock that differs from GitHub's.
const SKEW_MS: u64 = 120_000;

/// What the service keeps of one repository.
#[derive(Default)]
struct Held {
    /// The state last read, with no `pending`.
    state: Option<Value>,
    read_at_ms: u64,
    /// How many times the state has been read from GitHub.
    generation: u64,
    /// A write was made or a delivery came since the last read.
    stale: bool,
    /// The channel's connects at the last take: one more means it dropped,
    /// and a delivery may have been missed.
    connects: u64,
    linked: shape::Linked,
    linked_at_ms: u64,
    /// The open issues and the branches at the last read of linked branches.
    linked_for: (Vec<Value>, BTreeMap<String, String>),
    /// What each write made, with when, laid over the state until GitHub's
    /// lists show it ([`lay_over`]).
    made: Vec<(u64, Made)>,
}

/// How long what a write made is laid over the state while GitHub's lists
/// do not show it, such as after someone changed it back.
pub const MADE_MS: u64 = 600_000;

/// What a write made, from GitHub's answer to it. GitHub's lists can answer
/// from a cache for about a minute after a write, so a read right after it
/// can still show the old list; this is laid over what it shows.
#[derive(Clone, Debug, PartialEq)]
enum Made {
    /// A new issue, shaped as the state's issues are.
    Issue(Value),
    /// An issue's labels, each `{name, color}`.
    Labels { issue: u64, labels: Vec<Value> },
    /// An issue's milestone.
    Milestone { issue: u64, milestone: Option<u64> },
    /// A pull request merged, at this time.
    Merged { pull: u64, at: String },
}

/// Lays what writes made over `state`, and drops each that GitHub's lists
/// already show, or that is older than [`MADE_MS`] at `now`.
fn lay_over(state: &mut Value, made: &mut Vec<(u64, Made)>, now: u64) {
    let names = |labels: &Value| -> Vec<String> {
        let mut n: Vec<String> = labels
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["name"].as_str().map(str::to_string))
            .collect();
        n.sort();
        n
    };
    let issue_at = |state: &Value, n: u64| {
        state["issues"]
            .as_array()
            .and_then(|l| l.iter().position(|i| i["number"] == n))
    };
    made.retain(|(at, m)| {
        if now.saturating_sub(*at) >= MADE_MS {
            return false;
        }
        match m {
            Made::Issue(issue) => {
                let n = issue["number"].as_u64().unwrap_or(0);
                let closed = state["closed"]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|i| i["number"] == n));
                issue_at(state, n).is_none() && !closed
            }
            Made::Labels { issue, labels } => issue_at(state, *issue)
                .is_some_and(|i| names(&state["issues"][i]["labels"]) != names(&json!(labels))),
            Made::Milestone { issue, milestone } => issue_at(state, *issue)
                .is_some_and(|i| state["issues"][i]["milestone"] != json!(milestone)),
            Made::Merged { pull, .. } => state["pulls"].as_array().is_some_and(|l| {
                l.iter()
                    .any(|p| p["number"] == *pull && p["state"] != "merged")
            }),
        }
    });
    for (_, m) in made.iter() {
        match m {
            Made::Issue(issue) => {
                if let Some(list) = state["issues"].as_array_mut() {
                    list.push(issue.clone());
                    list.sort_by_key(|i| i["number"].as_u64().unwrap_or(0));
                }
            }
            Made::Labels { issue, labels } => {
                if let Some(i) = issue_at(state, *issue) {
                    state["issues"][i]["labels"] = json!(labels);
                }
            }
            Made::Milestone { issue, milestone } => {
                if let Some(i) = issue_at(state, *issue) {
                    state["issues"][i]["milestone"] = json!(milestone);
                }
            }
            Made::Merged { pull, at } => {
                if let Some(p) = state["pulls"]
                    .as_array_mut()
                    .and_then(|l| l.iter_mut().find(|p| p["number"] == *pull))
                {
                    p["state"] = json!("merged");
                    p["merged_at"] = json!(at);
                }
            }
        }
    }
}

/// An issue from GitHub's answer, shaped as the state's issues are, with no
/// linked branches yet.
fn made_issue(answer: &Value) -> Option<Made> {
    let mut issue = shape::issues(std::slice::from_ref(answer), &Default::default())
        .into_iter()
        .next()?;
    issue["linked_branches"] = json!([]);
    Some(Made::Issue(issue))
}

/// The most pull request pages kept, and the most bytes they may hold
/// together; the oldest go first.
pub const MOST_PAGES: usize = 64;
/// See [`MOST_PAGES`].
pub const MOST_PAGE_BYTES: usize = 64 * 1024 * 1024;

/// One pull request's page as last read, at its head commit.
#[derive(Clone, Debug)]
struct Page {
    sha: String,
    answer: Value,
    /// The check runs its `failed` part was made from ([`shape::run_keys`]).
    runs: Vec<Value>,
    /// The repository's [`Held::generation`] when its check runs were read.
    generation: u64,
    bytes: usize,
}

/// The pages of open pull requests, by repository in lower case and number,
/// at most [`MOST_PAGES`] and [`MOST_PAGE_BYTES`].
#[derive(Default)]
struct Pages {
    kept: HashMap<(String, u64), Page>,
    order: VecDeque<(String, u64)>,
    bytes: usize,
}

impl Pages {
    fn get(&self, repo: &str, number: u64) -> Option<&Page> {
        self.kept.get(&(repo.to_string(), number))
    }

    /// Keeps `page`, in place of any other of the same pull request.
    fn keep(&mut self, repo: &str, number: u64, page: Page) {
        if page.bytes > MOST_PAGE_BYTES {
            return;
        }
        let key = (repo.to_string(), number);
        self.bytes += page.bytes;
        if let Some(was) = self.kept.insert(key.clone(), page) {
            self.bytes -= was.bytes;
            self.order.retain(|k| *k != key);
        }
        self.order.push_back(key);
        while self.order.len() > MOST_PAGES || self.bytes > MOST_PAGE_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(gone) = self.kept.remove(&oldest) {
                self.bytes -= gone.bytes;
            }
        }
    }

    /// Drops each page of `repo` whose pull request is not open at the head
    /// `heads` gives it.
    fn keep_open(&mut self, repo: &str, heads: &BTreeMap<u64, String>) {
        let gone: Vec<(String, u64)> = self
            .kept
            .iter()
            .filter(|((r, n), page)| r == repo && heads.get(n) != Some(&page.sha))
            .map(|(k, _)| k.clone())
            .collect();
        for key in gone {
            if let Some(page) = self.kept.remove(&key) {
                self.bytes -= page.bytes;
            }
            self.order.retain(|k| *k != key);
        }
    }
}

/// Whether the commit `full` is the one `given` names, whole or by its start.
fn same_commit(full: &str, given: &str) -> bool {
    !given.is_empty()
        && full
            .get(..given.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(given))
}

/// The service.
pub struct GitHub {
    /// The API, or why there is none, as in the sandbox.
    api: Result<Arc<Api>, String>,
    channels: Option<Arc<Channels>>,
    held: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Held>>>>,
    pages: Mutex<Pages>,
    /// The token's user, once read.
    login: tokio::sync::OnceCell<String>,
}

impl GitHub {
    /// The service on `api`, following channels on `channels` when given.
    pub fn on(api: Result<Arc<Api>, String>, channels: Option<Arc<Channels>>) -> Self {
        Self {
            api,
            channels,
            held: Mutex::default(),
            pages: Mutex::default(),
            login: tokio::sync::OnceCell::new(),
        }
    }

    fn pages(&self) -> MutexGuard<'_, Pages> {
        self.pages.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn api(&self) -> Result<Arc<Api>, Failure> {
        self.api
            .clone()
            .map_err(|why| Failure::new(After::Refused, why, None))
    }

    /// What the service keeps of `repo`, made empty the first time.
    fn slot(&self, repo: &str) -> Arc<tokio::sync::Mutex<Held>> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(held.entry(repo.to_lowercase()).or_default())
    }

    /// Marks `repo` to be read again at the next ask, and keeps what a write
    /// made to lay over what that read shows.
    async fn stale(&self, repo: &str, made: Option<Made>) {
        let slot = self.slot(repo);
        let mut held = slot.lock().await;
        held.stale = true;
        if let Some(m) = made {
            held.made.push((now_ms(), m));
        }
    }

    /// The token's user.
    async fn login(&self, api: &Api) -> Result<String, Error> {
        self.login
            .get_or_try_init(|| async {
                let user = api.get("/user").await?;
                user["login"]
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| Error {
                        kind: Kind::Invalid,
                        status: None,
                        message: "GitHub named no user for the token".into(),
                    })
            })
            .await
            .cloned()
    }
}

/// What a failed call leads to, from its kind.
pub fn failure(e: Error) -> Failure {
    let after = match e.kind {
        Kind::RateLimit => After::Wait(None),
        Kind::Network | Kind::Unavailable | Kind::Invalid | Kind::Changed => After::Unknown,
        Kind::NotFound | Kind::Denied | Kind::Refused | Kind::Unconfigured => After::Refused,
    };
    Failure::new(after, e.message, e.status)
}

/// A read that runs beside others.
type Read<'a, T> = Pin<Box<dyn Future<Output = Result<T, Error>> + Send + 'a>>;

/// Runs every future at once and gives their outputs in order.
async fn all<T>(futures: Vec<Pin<Box<dyn Future<Output = T> + Send + '_>>>) -> Vec<T> {
    let mut pending: Vec<Option<_>> = futures.into_iter().map(Some).collect();
    let mut done: Vec<Option<T>> = pending.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        for (slot, out) in pending.iter_mut().zip(done.iter_mut()) {
            if let Some(f) = slot
                && let Poll::Ready(value) = f.as_mut().poll(cx)
            {
                *out = Some(value);
                *slot = None;
            }
        }
        if pending.iter().all(Option::is_none) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    done.into_iter().flatten().collect()
}

/// The JSON at `route`, as a future that owns the route.
async fn get(api: &Api, route: String) -> Result<Value, Error> {
    api.get(&route).await
}

/// One answer of the reads beside the lists: none when it failed, and an error
/// when it hit a rate limit.
fn answer(got: Option<Result<Value, Error>>) -> Result<Option<Value>, Error> {
    match got {
        Some(Ok(v)) => Ok(Some(v)),
        Some(Err(e)) if e.kind == Kind::RateLimit => Err(e),
        _ => Ok(None),
    }
}

/// The branches GitHub links to each open issue of `repo`, page by page.
async fn linked_branches(api: &Api, repo: &str) -> Result<shape::Linked, String> {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let mut out = shape::Linked::new();
    let mut after: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let answer = api
            .graphql(
                shape::LINKED_QUERY,
                &json!({"owner": owner, "name": name, "after": after}),
            )
            .await
            .map_err(|e| format!("the linked branches were not read: {e}"))?;
        let (page, next) = shape::linked_branches(&answer, repo)?;
        out.extend(page);
        match next {
            Some(n) => after = Some(n),
            None => return Ok(out),
        }
    }
    Ok(out)
}

/// Reads `repo` from GitHub into its state, keeping what the next read needs in
/// `held`. A failed read of the linked branches, as for a token that may not ask
/// GraphQL, keeps the branches last read.
async fn read(api: &Api, repo: &str, held: &mut Held, now: u64) -> Result<Value, Error> {
    let r = format!("/repos/{repo}");
    let week_ago = now.saturating_sub(7 * 86_400_000);
    let (y, m, d) = civil(week_ago / 1000);
    let lists = [
        format!("{r}/milestones?state=all&per_page=100"),
        format!("{r}/issues?state=open&per_page=100"),
        format!("{r}/labels?per_page=100"),
        format!("{r}/pulls?state=all&sort=updated&direction=desc&per_page=100"),
        format!("{r}/branches?per_page=100"),
        format!("{r}/issues?state=closed&since={y:04}-{m:02}-{d:02}T00:00:00Z&per_page=100"),
    ];
    let mut reads: Vec<Read<'_, Vec<Value>>> = lists
        .iter()
        .map(|route| Box::pin(api.list(route, None, MOST_ITEMS)) as Read<'_, _>)
        .collect();
    reads.push(Box::pin(async { api.get(&r).await.map(|v| vec![v]) }));
    let mut got = all(reads).await.into_iter();
    let mut next = || got.next().unwrap_or_else(|| Ok(Vec::new()));
    let (milestones, issues, labels, pulls, branches, closed, repo_object) = (
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
    );
    let default_branch = repo_object
        .first()
        .and_then(|o| o["default_branch"].as_str())
        .unwrap_or("")
        .to_string();
    let heads = shape::branches(&branches);
    let mut blocked = std::collections::BTreeMap::new();
    for i in issues.iter().filter(|i| shape::links_blockers(i)) {
        let Some(n) = i["number"].as_u64() else {
            continue;
        };
        let route = format!("{r}/issues/{n}/dependencies/blocked_by?per_page=100");
        let listed = api.list(&route, None, MOST_ITEMS).await?;
        blocked.insert(n, shape::blocked_by(repo, &listed));
    }
    let mut open = shape::issues(&issues, &blocked);

    if (held.linked_for != (open.clone(), heads.clone())
        || now.saturating_sub(held.linked_at_ms) >= QUIET_MS)
        && let Ok(linked) = linked_branches(api, repo).await
    {
        held.linked = linked;
        held.linked_at_ms = now;
        held.linked_for = (open.clone(), heads.clone());
    }
    for i in &mut open {
        let names = i["number"]
            .as_u64()
            .and_then(|n| held.linked.get(&n))
            .cloned()
            .unwrap_or_default();
        i["linked_branches"] = json!(names);
    }

    let mut pulls = shape::pulls(&pulls);
    for p in pulls
        .iter_mut()
        .filter(|p| p["state"] == "open" && p["issue"].is_null())
    {
        let ours = p["head_repo"].is_null()
            || p["head_repo"]
                .as_str()
                .is_some_and(|r| r.eq_ignore_ascii_case(repo));
        let branch = p["branch"].as_str().unwrap_or("").to_string();
        if let Some((n, _)) = held
            .linked
            .iter()
            .find(|(_, names)| names.contains(&branch))
            .filter(|_| ours)
        {
            p["issue"] = json!(n);
        }
    }

    let working: Vec<(u64, String, Value)> = pulls
        .iter()
        .filter(|p| p["state"] == "open")
        .filter_map(|p| {
            Some((
                p["number"].as_u64()?,
                p["sha"].as_str()?.to_string(),
                p["branch"].clone(),
            ))
        })
        .collect();
    let head = heads.get(&default_branch).cloned();
    let reading: BTreeSet<&str> = working
        .iter()
        .map(|(_, sha, _)| sha.as_str())
        .chain(head.as_deref())
        .collect();
    if let Some(checks) = held.state.as_ref().and_then(|s| s["checks"].as_object()) {
        for old in checks.keys().filter(|sha| !reading.contains(sha.as_str())) {
            api.forget(&format!("{r}/commits/{old}/check-runs?per_page=100"));
        }
    }
    let mut asks: Vec<Read<'_, Value>> = Vec::new();
    for (n, sha, _) in &working {
        asks.push(Box::pin(get(api, format!("{r}/pulls/{n}"))));
        asks.push(Box::pin(get(
            api,
            format!("{r}/commits/{sha}/check-runs?per_page=100"),
        )));
    }
    let head_apart = head
        .as_ref()
        .filter(|sha| !working.iter().any(|(_, s, _)| s == *sha));
    if let Some(sha) = head_apart {
        asks.push(Box::pin(get(
            api,
            format!("{r}/commits/{sha}/check-runs?per_page=100"),
        )));
    }
    let mut answers = all(asks).await.into_iter();
    let mut checks_by_sha = serde_json::Map::new();
    for (n, sha, branch) in &working {
        let pull = answer(answers.next())?;
        let runs = answer(answers.next())?;
        let Some(p) = pulls.iter_mut().find(|p| p["number"] == *n) else {
            continue;
        };
        p["merge_state"] = json!(pull.as_ref().map_or("unknown", shape::merge_state));
        if let Some(fields) = p.as_object_mut() {
            fields.extend(shape::pull_counts(pull.as_ref()));
        }
        p["checks"] = json!(runs.as_ref().and_then(shape::checks));
        p["failed_checks"] = json!(runs.as_ref().map(shape::failed_checks).unwrap_or_default());
        if let Some(runs) = &runs {
            checks_by_sha.insert(
                sha.clone(),
                json!({"branch": branch, "runs": shape::check_runs(runs)}),
            );
        }
    }
    if head_apart.is_some()
        && let (Some(sha), Some(runs)) = (&head, answer(answers.next())?)
    {
        checks_by_sha.insert(
            sha.clone(),
            json!({"branch": default_branch, "runs": shape::check_runs(&runs)}),
        );
    }

    let mut closed_issues = Vec::new();
    for item in &closed {
        let recent = item["closed_at"]
            .as_str()
            .is_some_and(|at| at >= iso(week_ago).as_str());
        let reopened = open.iter().any(|i| i["number"] == item["number"]);
        if item["state"] == "closed" && recent && !reopened {
            closed_issues.extend(shape::closed_issue(item));
        }
    }

    Ok(json!({
        "repo": repo,
        "url": repo_object
            .first()
            .and_then(|o| o["html_url"].as_str())
            .map_or_else(|| format!("https://github.com/{repo}"), str::to_string),
        "read_at_ms": now,
        "following": false,
        "default_branch": default_branch,
        "branches": heads,
        "checks": checks_by_sha,
        "milestones": shape::milestones(&milestones),
        "issues": open,
        "closed": closed_issues,
        "pulls": pulls,
        "labels": shape::repo_labels(&labels),
    }))
}

/// Each failed run of `runs`, the check runs of one commit, with the lines of
/// its Actions job's log that show the failure; one in `known` whose log was
/// read is taken from there. A rate limit fails it all.
async fn failed_runs(api: &Api, r: &str, runs: &Value, known: &Value) -> Result<Vec<Value>, Error> {
    let mut out = Vec::new();
    for run in runs["check_runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|run| shape::run_failed(run))
    {
        if let Some(old) = known
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| !run["id"].is_null() && f["id"] == run["id"] && f["why"].is_null())
        {
            out.push(old.clone());
            continue;
        }
        let link = if run["html_url"].is_string() {
            &run["html_url"]
        } else {
            &run["details_url"]
        };
        let job = [&run["details_url"], &run["html_url"]]
            .into_iter()
            .find_map(|u| u.as_str().and_then(crate::actions::actions_job))
            .and_then(|j| j.parse::<u64>().ok());
        let mut entry = json!({
            "id": run["id"],
            "name": run["name"],
            "conclusion": run["conclusion"],
            "url": link,
            "job": job,
            "lines": [],
            "why": null,
        });
        match job {
            None => entry["why"] = json!("not a GitHub Actions job, so no log is read"),
            Some(j) => {
                let steps = api.get_once(&format!("{r}/actions/jobs/{j}")).await;
                let log = match steps {
                    Ok(steps) => api
                        .text(&format!("{r}/actions/jobs/{j}/logs"))
                        .await
                        .map(|log| (steps, log)),
                    Err(e) => Err(e),
                };
                match log {
                    Ok((steps, log)) => entry["lines"] = json!(shape::failing_lines(&steps, &log)),
                    Err(e) if e.kind == Kind::RateLimit => return Err(e),
                    Err(e) => entry["why"] = json!(format!("the job's log was not read: {e}")),
                }
            }
        }
        out.push(entry);
    }
    Ok(out)
}

/// Pull request `number` of `repo` at head `sha`, read whole from GitHub, with
/// the check runs it was made from.
async fn read_page(
    api: &Api,
    repo: &str,
    number: u64,
    sha: &str,
) -> Result<(Value, Vec<Value>, bool), Failure> {
    let r = format!("/repos/{repo}");
    let pr = api
        .get(&format!("{r}/pulls/{number}"))
        .await
        .map_err(failure)?;
    let head = pr["head"]["sha"].as_str().unwrap_or("").to_string();
    if !same_commit(&head, sha) {
        return Err(Failure::new(
            After::Refused,
            format!("the head of #{number} is now {head}, not {sha}"),
            None,
        ));
    }
    let base = pr["base"]["ref"].as_str().unwrap_or("").to_string();
    let base_part: Vec<String> = base.split('/').map(shape::path_part).collect();
    let p = format!("{r}/pulls/{number}");
    let lists = [
        format!("{p}/files?per_page=100"),
        format!("{p}/commits?per_page=100"),
        format!("{p}/reviews?per_page=100"),
        format!("{p}/comments?per_page=100"),
        format!("{r}/issues/{number}/comments?per_page=100"),
    ];
    let compare = format!("{r}/compare/{}...{head}?per_page=1", base_part.join("/"));
    let checks = format!("{r}/commits/{head}/check-runs?per_page=100");
    let mut reads: Vec<Read<'_, Vec<Value>>> = lists
        .iter()
        .map(|route| Box::pin(api.list_once(route, None, MOST_ITEMS)) as Read<'_, _>)
        .collect();
    reads.push(Box::pin(async {
        api.get_once(&compare).await.map(|v| vec![v])
    }));
    reads.push(Box::pin(async { api.get(&checks).await.map(|v| vec![v]) }));
    let mut got = all(reads).await.into_iter();
    let mut next = || {
        got.next()
            .unwrap_or_else(|| Ok(Vec::new()))
            .map_err(failure)
    };
    let (files, commits, reviews, review_comments, comments, compare, runs) = (
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
        next()?,
    );
    let runs = runs.into_iter().next().unwrap_or(Value::Null);
    let failed = failed_runs(api, &r, &runs, &Value::Null)
        .await
        .map_err(failure)?;
    let state = if pr["merged_at"].is_string() {
        "merged"
    } else {
        pr["state"].as_str().unwrap_or("open")
    };
    let answer = json!({
        "repo": repo,
        "number": number,
        "sha": head,
        "state": state,
        "base": base,
        "title": pr["title"],
        "url": pr["html_url"],
        "draft": pr["draft"].as_bool().unwrap_or(false),
        "branch": pr["head"]["ref"],
        "author": pr["user"]["login"],
        "created_at": pr["created_at"],
        "merged_at": pr["merged_at"],
        "closed_at": pr["closed_at"],
        "body": pr["body"].as_str().unwrap_or(""),
        "mergeable_state": pr["mergeable_state"],
        "checks": shape::check_runs(&runs),
        "read_at_ms": now_ms(),
        "changed_files": pr["changed_files"],
        "files": shape::files(&files),
        "commits": shape::commits(&commits),
        "reviews": shape::reviews(&reviews),
        "review_comments": shape::review_comments(&review_comments),
        "comments": shape::comments(&comments),
        "compare": shape::compare(compare.first().unwrap_or(&Value::Null)),
        "failed": failed,
    });
    Ok((
        answer,
        shape::run_keys(&shape::check_runs(&runs)),
        state == "open",
    ))
}

impl Mirror for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    fn pull<'a>(&'a self, repo: &'a str, number: u64, sha: &'a str) -> Call<'a, Value> {
        Box::pin(async move {
            let api = self.api()?;
            let key = repo.to_lowercase();
            let (generation, seen) = {
                let slot = self.slot(repo);
                let held = slot.lock().await;
                let seen = held.state.as_ref().and_then(|s| {
                    s["checks"]
                        .as_object()?
                        .iter()
                        .find(|(at, _)| same_commit(at, sha))
                        .and_then(|(_, c)| c["runs"].as_array().map(|r| shape::run_keys(r)))
                });
                (held.generation, seen)
            };
            let kept = self
                .pages()
                .get(&key, number)
                .filter(|p| same_commit(&p.sha, sha))
                .cloned();
            if let Some(mut page) = kept {
                if page.generation == generation || seen.is_none_or(|s| s == page.runs) {
                    return Ok(page.answer);
                }
                let r = format!("/repos/{repo}");
                let runs = api
                    .get(&format!("{r}/commits/{}/check-runs?per_page=100", page.sha))
                    .await
                    .map_err(failure)?;
                let failed = failed_runs(&api, &r, &runs, &page.answer["failed"])
                    .await
                    .map_err(failure)?;
                page.answer["failed"] = json!(failed);
                page.answer["checks"] = json!(shape::check_runs(&runs));
                page.runs = shape::run_keys(&shape::check_runs(&runs));
                page.generation = generation;
                page.bytes = page.answer.to_string().len();
                self.pages().keep(&key, number, page.clone());
                return Ok(page.answer);
            }
            let (answer, runs, open) = read_page(&api, repo, number, sha).await?;
            if open {
                let page = Page {
                    sha: answer["sha"].as_str().unwrap_or(sha).to_string(),
                    bytes: answer.to_string().len(),
                    answer: answer.clone(),
                    runs,
                    generation,
                };
                self.pages().keep(&key, number, page);
            }
            Ok(answer)
        })
    }

    fn follow(&self, repo: &str, url: &str) {
        if let Some(channels) = &self.channels {
            channels.follow(WHO, repo, url);
        }
    }

    fn state<'a>(&'a self, repo: &'a str) -> Call<'a, Value> {
        Box::pin(async move {
            let api = self.api()?;
            let slot = self.slot(repo);
            let mut held = slot.lock().await;
            let news = self
                .channels
                .as_ref()
                .map(|c| c.take(WHO, repo))
                .unwrap_or_default();
            if !news.deliveries.is_empty() || news.connects != held.connects {
                held.stale = true;
                held.connects = news.connects;
            }
            let following = news.connected;
            let fresh_for = if following { QUIET_MS } else { FRESH_MS };
            let now = now_ms();
            if let Some(state) = &held.state
                && !held.stale
                && now.saturating_sub(held.read_at_ms) < fresh_for
            {
                let mut state = state.clone();
                state["following"] = json!(following);
                lay_over(&mut state, &mut held.made, now);
                return Ok(state);
            }
            let mut state = read(&api, repo, &mut held, now).await.map_err(failure)?;
            held.state = Some(state.clone());
            held.read_at_ms = now;
            held.generation += 1;
            held.stale = false;
            let heads: BTreeMap<u64, String> = state["pulls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["state"] == "open")
                .filter_map(|p| Some((p["number"].as_u64()?, p["sha"].as_str()?.to_string())))
                .collect();
            self.pages().keep_open(&repo.to_lowercase(), &heads);
            state["following"] = json!(following);
            lay_over(&mut state, &mut held.made, now);
            Ok(state)
        })
    }

    fn write<'a>(&'a self, repo: &'a str, write: &'a Write) -> Call<'a, Written> {
        Box::pin(async move {
            let api = self.api()?;
            let r = format!("/repos/{repo}");
            let number = |v: &Value, what: &str| {
                v[what].as_u64().ok_or_else(|| {
                    Failure::new(
                        After::Unknown,
                        format!("GitHub's answer has no {what}"),
                        None,
                    )
                })
            };
            let result = match write {
                Write::Issue {
                    title,
                    body,
                    labels,
                    milestone,
                } => {
                    let mut ask = json!({"title": title, "body": body, "labels": labels});
                    if let Some(m) = milestone {
                        ask["milestone"] = json!(m);
                    }
                    let made = api
                        .post(&format!("{r}/issues"), &ask)
                        .await
                        .map_err(failure);
                    made.and_then(|v| {
                        let written = Written::Issue {
                            issue: number(&v, "number")?,
                            url: v["html_url"].as_str().unwrap_or("").to_string(),
                        };
                        Ok((written, made_issue(&v)))
                    })
                }
                Write::Labels { issue, labels } => api
                    .put(
                        &format!("{r}/issues/{issue}/labels"),
                        &json!({"labels": labels}),
                    )
                    .await
                    .map_err(failure)
                    .map(|v| {
                        let written = Written::Labels {
                            issue: *issue,
                            labels: v
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|l| l["name"].as_str().map(str::to_string))
                                .collect(),
                        };
                        let made = Made::Labels {
                            issue: *issue,
                            labels: shape::labels(&v),
                        };
                        (written, Some(made))
                    }),
                Write::Move { issue, milestone } => api
                    .patch(
                        &format!("{r}/issues/{issue}"),
                        &json!({"milestone": milestone}),
                    )
                    .await
                    .map_err(failure)
                    .map(|v| {
                        let milestone = v["milestone"]["number"].as_u64();
                        let made = Made::Milestone {
                            issue: *issue,
                            milestone,
                        };
                        (
                            Written::Move {
                                issue: *issue,
                                milestone,
                            },
                            Some(made),
                        )
                    }),
                Write::Merge { pull, method, sha } => {
                    let mut ask = json!({"merge_method": method.as_deref().unwrap_or("squash")});
                    if let Some(sha) = sha {
                        ask["sha"] = json!(sha);
                    }
                    api.put(&format!("{r}/pulls/{pull}/merge"), &ask)
                        .await
                        .map_err(failure)
                        .map(|v| {
                            let made = Made::Merged {
                                pull: *pull,
                                at: iso(now_ms()),
                            };
                            let written = Written::Merge {
                                pull: *pull,
                                sha: v["sha"].as_str().unwrap_or("").to_string(),
                            };
                            (written, Some(made))
                        })
                }
            };
            match result {
                Ok((written, made)) => {
                    self.stale(repo, made).await;
                    Ok(written)
                }
                Err(f) => {
                    if f.after == After::Unknown {
                        self.stale(repo, None).await;
                    }
                    Err(f)
                }
            }
        })
    }

    fn find<'a>(
        &'a self,
        repo: &'a str,
        write: &'a Write,
        since_ms: u64,
    ) -> Call<'a, Option<Written>> {
        Box::pin(async move {
            let api = self.api()?;
            let r = format!("/repos/{repo}");
            match write {
                Write::Issue { title, body, .. } => {
                    let login = self.login(&api).await.map_err(failure)?;
                    let since = iso(since_ms.saturating_sub(SKEW_MS));
                    let made = api
                        .list(
                            &format!(
                                "{r}/issues?creator={login}&state=all&sort=created&direction=desc&since={since}&per_page=100"
                            ),
                            None,
                            1,
                        )
                        .await
                        .map_err(failure)?;
                    let made = made
                        .iter()
                        .filter(|i| i.get("pull_request").is_none())
                        .filter(|i| {
                            i["created_at"]
                                .as_str()
                                .is_some_and(|at| at >= since.as_str())
                        })
                        .find(|i| i["title"] == *title && i["body"].as_str().unwrap_or("") == body);
                    let Some(i) = made else { return Ok(None) };
                    let Some(n) = i["number"].as_u64() else {
                        return Ok(None);
                    };
                    self.stale(repo, made_issue(i)).await;
                    Ok(Some(Written::Issue {
                        issue: n,
                        url: i["html_url"].as_str().unwrap_or("").to_string(),
                    }))
                }
                Write::Merge { pull, .. } => {
                    let p = api
                        .get(&format!("{r}/pulls/{pull}"))
                        .await
                        .map_err(failure)?;
                    if p["merged"] != true {
                        return Ok(None);
                    }
                    let at = p["merged_at"]
                        .as_str()
                        .map_or_else(|| iso(now_ms()), str::to_string);
                    self.stale(repo, Some(Made::Merged { pull: *pull, at }))
                        .await;
                    Ok(Some(Written::Merge {
                        pull: *pull,
                        sha: p["merge_commit_sha"].as_str().unwrap_or("").to_string(),
                    }))
                }
                Write::Labels { .. } | Write::Move { .. } => Ok(None),
            }
        })
    }
}

#[cfg(test)]
mod tests;
