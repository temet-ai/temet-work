//! GitHub as the mirror part's service: a repository's state as TemeT's cache
//! file holds it ([`shape`]), read through temet-work's own client
//! ([`crate::rest`]) in the daemon's process, and the writes TemeT sends, each
//! made once.
//!
//! - A repository is read when a client asks for it and what was read last is
//!   older than a minute, or, while its webhook channel is connected, when a
//!   delivery or a reconnect came since, or ten minutes passed. Every read goes
//!   with its ETag, so an unchanged list costs no rate limit. Reads of one
//!   repository take turns, so clients that ask at once share one read.
//! - The branches GitHub links to each open issue come from GraphQL, which
//!   has no ETag: they are read again only when the open issues or the
//!   branches changed, or ten minutes passed.
//! - A write is sent once ([`crate::rest`] never sends one again), and marks
//!   its repository to be read again. What GitHub's answer says it made is
//!   laid over every state given after it until GitHub's lists show it, so a
//!   write that is done is in the lists: those lists can answer from GitHub's
//!   cache for about a minute after the write. After an answer that never came,
//!   [`Mirror::find`] looks for what the write made: an issue with its title
//!   and body made by the token's user since the write was asked for, or the
//!   pull request merged.
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, the service that
//! the daemon's [`crate::GitHub::from_env`] makes calls nothing.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use ::mirror::{After, Call, Failure, Mirror, Write, Written};
use serde_json::{Value, json};

use crate::channel::Who;
use crate::rest::{Error, Kind, MAX_PAGES};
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
    // A new issue is blocked by nothing until a link is added.
    let mut issue = shape::issues(std::slice::from_ref(answer), &Default::default())
        .into_iter()
        .next()?;
    issue["linked_branches"] = json!([]);
    Some(Made::Issue(issue))
}

/// The service.
pub struct GitHub {
    /// The API, or why there is none, as in the sandbox.
    api: Result<Arc<Api>, String>,
    channels: Option<Arc<Channels>>,
    held: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Held>>>>,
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
            login: tokio::sync::OnceCell::new(),
        }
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

/// Milliseconds since 1970, by this machine's clock.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The day `secs` after 1970 falls on, as `(year, month, day)`, in UTC.
fn civil(secs: u64) -> (i64, u64, u64) {
    // Howard Hinnant's days-to-civil, for days since 1970-01-01.
    let z = i64::try_from(secs / 86_400).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = u64::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let m = u64::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// `ms` after 1970 as GitHub writes a time: `2026-12-02T08:41:31Z`.
pub fn iso(ms: u64) -> String {
    let secs = ms / 1000;
    let (y, m, d) = civil(secs);
    let t = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        t / 3600,
        t / 60 % 60,
        t % 60
    )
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

/// One answer of the reads beside the lists: none when it failed, which
/// leaves what it is for unknown, as a sync does; a rate limit fails the read,
/// since what it read would be missing checks, and a merge would take that
/// for no CI.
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

/// Reads `repo` from GitHub into its state, keeping what the next read needs
/// in `held`.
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
    // What each open issue is blocked by, as GitHub links it, asked only for one
    // whose summary counts any.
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

    // The linked branches, read again only when they can have changed.
    if held.linked_for != (open.clone(), heads.clone())
        || now.saturating_sub(held.linked_at_ms) >= QUIET_MS
    {
        // A token that may not ask GraphQL keeps the branches last read.
        if let Ok(linked) = linked_branches(api, repo).await {
            held.linked = linked;
            held.linked_at_ms = now;
            held.linked_for = (open.clone(), heads.clone());
        }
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
    // An open pull request on a branch linked to an issue works on that
    // issue, whatever its description says.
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

    // Each open pull request on an issue on its own, for whether it can
    // merge, and its head's check runs; and the default branch's head's.
    let working: Vec<(u64, String, Value)> = pulls
        .iter()
        .filter(|p| p["state"] == "open" && !p["issue"].is_null())
        .filter_map(|p| {
            Some((
                p["number"].as_u64()?,
                p["sha"].as_str()?.to_string(),
                p["branch"].clone(),
            ))
        })
        .collect();
    let mut asks: Vec<Read<'_, Value>> = Vec::new();
    for (n, sha, _) in &working {
        asks.push(Box::pin(get(api, format!("{r}/pulls/{n}"))));
        asks.push(Box::pin(get(
            api,
            format!("{r}/commits/{sha}/check-runs?per_page=100"),
        )));
    }
    let head = heads.get(&default_branch).cloned();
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

    // The issues closed since the start of the day a week ago.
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

impl Mirror for GitHub {
    fn id(&self) -> &'static str {
        "github"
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
            held.stale = false;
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
            // A write made, or perhaps made, changes what the next read finds.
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
                // The same change made twice is made once.
                Write::Labels { .. } | Write::Move { .. } => Ok(None),
            }
        })
    }
}

#[cfg(test)]
mod tests;
