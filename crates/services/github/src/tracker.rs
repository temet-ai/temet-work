//! GitHub issues and milestones, through GitHub's REST API with temet-work's
//! own client ([`crate::rest`]), in the daemon's process. A read is sent with the
//! ETag of the last answer to it, so one of something unchanged comes back 304,
//! costs no rate limit and is answered from memory; a write is sent once. The
//! token is `GITHUB_TOKEN` (or `GH_TOKEN`). Tests run against a fake of the API
//! on a local socket; the live test reads a public repository and never writes.
//!
//! A project's `webhook_channel` is followed through [`crate::channel`]: an
//! `issues`, `milestone` or `label` delivery says to sync it ([`Deliveries`]).
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, as it is in every
//! test run, the service that [`GitHub::default`] makes calls nothing.

use std::sync::Arc;

use crate::rest::{GITHUB, Kind, web_host};
use crate::{Api, Channels};
use ::tracker::{
    Call, Channel, Heard, TrackedIssue, TrackedMilestone, Tracker, TrackerError, Wake, depends_on,
    is_date,
};
use serde_json::{Value, json};

/// The most open issues read from one repository.
const LIMIT: usize = 1000;

/// GitHub's REST API as the tracker calls it, with its answers in the
/// tracker's errors.
struct Calls(Arc<Api>);

impl Calls {
    async fn all(
        &self,
        route: &str,
        query: &[(&str, &str)],
        most: usize,
    ) -> Result<Vec<Value>, TrackerError> {
        let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let route = format!("{route}?{}", query.join("&"));
        self.0.list(&route, None, most).await.map_err(error)
    }

    async fn get(&self, route: &str) -> Result<Value, TrackerError> {
        self.0.get(route).await.map_err(error)
    }

    async fn post(&self, route: &str, body: &Value) -> Result<Value, TrackerError> {
        self.0.post(route, body).await.map_err(error)
    }

    async fn patch(&self, route: &str, body: &Value) -> Result<Value, TrackerError> {
        self.0.patch(route, body).await.map_err(error)
    }
}

/// What GitHub's answer means for the tracker: no such repository or issue,
/// not allowed, or anything else, with GitHub's message and status.
fn error(e: crate::rest::Error) -> TrackerError {
    let why = e.to_string();
    match e.kind {
        Kind::NotFound => TrackerError::NotFound(why),
        Kind::Denied => TrackerError::Denied(why),
        _ => TrackerError::Other(why),
    }
}

/// The GitHub service.
pub struct GitHub {
    /// The API, or why there is none, as in the sandbox.
    api: Result<Calls, String>,
    /// The host the web addresses name.
    host: String,
    /// Where it hears that a project changed; none follows no channel.
    deliveries: Option<Arc<Deliveries>>,
}

impl Default for GitHub {
    /// GitHub as the daemon's environment names it, with its channels
    /// ([`crate::GitHub::from_env`]). In the sandbox it calls nothing.
    fn default() -> Self {
        crate::GitHub::from_env().tracker()
    }
}

impl GitHub {
    /// A GitHub tracker that calls `api`, whose web addresses are on github.com,
    /// and that follows no channel.
    pub fn with(api: Api) -> Self {
        Self::on(Ok(Arc::new(api)), None)
    }

    /// A GitHub tracker that calls `api`, or says why it cannot, following
    /// channels on `channels` when given, with web addresses on github.com.
    pub fn on(api: Result<Arc<Api>, String>, channels: Option<Arc<Channels>>) -> Self {
        Self {
            api: api.map(Calls),
            host: GITHUB.into(),
            deliveries: channels.map(|c| Arc::new(Deliveries(c))),
        }
    }

    /// The same tracker, following each project's channel on `channels`.
    #[must_use]
    pub fn channels(mut self, channels: Arc<Channels>) -> Self {
        self.deliveries = Some(Arc::new(Deliveries(channels)));
        self
    }

    /// The same tracker with web addresses on `host`, such as a GitHub
    /// Enterprise server: a name, or an address whose scheme is dropped. An
    /// empty one leaves it as it was.
    pub fn host(mut self, host: &str) -> Self {
        if !host.trim().is_empty() {
            self.host = web_host(host);
        }
        self
    }

    fn api(&self) -> Result<&Calls, TrackerError> {
        self.api
            .as_ref()
            .map_err(|why| TrackerError::Other(why.clone()))
    }
}

/// An issue as GitHub's REST API lists it; `None` for a pull request, which
/// the same list holds.
fn issue_of(i: &Value) -> Option<TrackedIssue> {
    if i.get("pull_request").is_some() {
        return None;
    }
    let number = i.get("number")?.as_u64()?;
    let body = i
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    Some(TrackedIssue {
        key: number.to_string(),
        title: i
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        depends_on: depends_on(&body),
        body,
        milestone: i
            .pointer("/milestone/title")
            .and_then(Value::as_str)
            .map(String::from),
        order: number,
        closed: i.get("state").and_then(Value::as_str) == Some("closed"),
    })
}

/// A milestone as GitHub's REST API lists it.
fn milestone_of(m: &Value) -> TrackedMilestone {
    TrackedMilestone {
        title: m
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        open: m.get("open_issues").and_then(Value::as_u64).unwrap_or(0),
        // GitHub gives a time (`2026-12-12T08:00:00Z`); the date is its day.
        due: m
            .get("due_on")
            .and_then(Value::as_str)
            .and_then(|d| d.get(..10))
            .filter(|d| is_date(d))
            .map(String::from),
    }
}

/// A repository's webhook deliveries, as the tracker part hears them: an
/// `issues`, `milestone` or `label` delivery says its issues or milestones
/// changed. Every other event is the code host's, or nobody's.
pub struct Deliveries(Arc<Channels>);

/// The name the tracker follows a channel under.
const WHO: crate::channel::Who = "tracker";

/// The events that change what a sync reads.
pub const EVENTS: [&str; 3] = ["issues", "milestone", "label"];

impl Channel for Deliveries {
    fn follow(&self, project: &str, url: &str) {
        self.0.follow(WHO, project, url);
    }

    fn take(&self, project: &str) -> Heard {
        let news = self.0.take(WHO, project);
        Heard {
            connected: news.connected,
            connects: news.connects,
            changed: news
                .deliveries
                .iter()
                .any(|d| EVENTS.contains(&d.event.as_str())),
            refused: news.refused,
        }
    }

    fn wake_with(&self, wake: Wake) {
        self.0.wake_with(WHO, move || wake.wake());
    }

    fn reports(&self, project: &str) -> bool {
        self.0.reports(WHO, project)
    }
}

impl Tracker for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    /// The answers of GitHub's API kept with their ETags, the code host's
    /// among them, since the two share the API ([`crate::Api::take_kept`]).
    fn kept(&self) -> Vec<(String, Option<String>)> {
        self.api
            .as_ref()
            .map(|c| c.0.take_kept())
            .unwrap_or_default()
    }

    fn seed(&self, kept: &[(String, String)]) {
        if let Ok(c) = &self.api {
            c.0.seed(kept);
        }
    }

    fn channel(&self) -> Option<Arc<dyn Channel>> {
        self.deliveries.clone().map(|d| d as Arc<dyn Channel>)
    }

    fn issues<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedIssue>> {
        Box::pin(async move {
            let listed = self
                .api()?
                .all(
                    &format!("/repos/{project}/issues"),
                    &[("state", "open"), ("per_page", "100")],
                    LIMIT,
                )
                .await?;
            // A list cut short at the limit would read as issues closed.
            if listed.len() >= LIMIT {
                return Err(TrackerError::Other(format!(
                    "{project} has {LIMIT} or more open issues and pull requests; temet-work \
                     reads at most {LIMIT}"
                )));
            }
            Ok(listed.iter().filter_map(issue_of).collect())
        })
    }

    fn milestones<'a>(&'a self, project: &'a str) -> Call<'a, Vec<TrackedMilestone>> {
        Box::pin(async move {
            let listed = self
                .api()?
                .all(
                    &format!("/repos/{project}/milestones"),
                    &[("state", "open"), ("per_page", "100")],
                    usize::MAX,
                )
                .await?;
            Ok(listed.iter().map(milestone_of).collect())
        })
    }

    fn address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}/{project}/issues", self.host))
    }

    fn issue_address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}/{project}/issues/{{}}", self.host))
    }

    fn closed<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, bool> {
        Box::pin(async move {
            // The issues API answers for a pull request's number too, closed once
            // it has merged.
            let issue = self
                .api()?
                .get(&format!("/repos/{project}/issues/{key}"))
                .await?;
            match issue.get("state").and_then(Value::as_str) {
                Some("closed") => Ok(true),
                Some(_) => Ok(false),
                None => Err(TrackerError::Other(format!(
                    "GitHub gave no state for issue {key} of {project}"
                ))),
            }
        })
    }

    fn comment<'a>(&'a self, project: &'a str, key: &'a str, text: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .post(
                    &format!("/repos/{project}/issues/{key}/comments"),
                    &json!({ "body": text }),
                )
                .await
                .map(|_| ())
        })
    }

    /// Closing an issue already closed, as a pull request that said "Closes #N"
    /// closes it on merge, is not an error. A close sent while GitHub is closing
    /// the issue itself can still be refused, as it was with a 422 on 1 Dec
    /// 2026; the tracker part then asks `closed` and counts a closed issue as
    /// done.
    fn close<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .patch(
                    &format!("/repos/{project}/issues/{key}"),
                    &json!({ "state": "closed" }),
                )
                .await
                .map(|_| ())
        })
    }

    /// Reopening an issue already open, as one a person reopened first, is not
    /// an error.
    fn reopen<'a>(&'a self, project: &'a str, key: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .patch(
                    &format!("/repos/{project}/issues/{key}"),
                    &json!({ "state": "open" }),
                )
                .await
                .map(|_| ())
        })
    }

    fn retitle<'a>(&'a self, project: &'a str, key: &'a str, title: &'a str) -> Call<'a, ()> {
        Box::pin(async move {
            self.api()?
                .patch(
                    &format!("/repos/{project}/issues/{key}"),
                    &json!({ "title": title }),
                )
                .await
                .map(|_| ())
        })
    }

    fn create<'a>(
        &'a self,
        project: &'a str,
        title: &'a str,
        body: &'a str,
        milestone: Option<&'a str>,
    ) -> Call<'a, TrackedIssue> {
        Box::pin(async move {
            let api = self.api()?;
            let mut issue = json!({ "title": title, "body": body });
            // GitHub files an issue in a milestone by its number.
            if let Some(m) = milestone {
                let listed = api
                    .all(
                        &format!("/repos/{project}/milestones"),
                        &[("state", "all"), ("per_page", "100")],
                        usize::MAX,
                    )
                    .await?;
                let number = listed
                    .iter()
                    .find(|l| l.get("title").and_then(Value::as_str) == Some(m))
                    .and_then(|l| l.get("number").and_then(Value::as_u64))
                    .ok_or_else(|| {
                        TrackerError::NotFound(format!("no milestone {m} in {project}"))
                    })?;
                issue["milestone"] = number.into();
            }
            let filed = api
                .post(&format!("/repos/{project}/issues"), &issue)
                .await?;
            let number = filed.get("number").and_then(Value::as_u64).ok_or_else(|| {
                TrackerError::Other("GitHub named no number for the new issue".into())
            })?;
            Ok(TrackedIssue {
                key: number.to_string(),
                title: title.to_string(),
                body: body.to_string(),
                milestone: milestone.map(String::from),
                depends_on: depends_on(body),
                order: number,
                closed: false,
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wait;
    use std::collections::BTreeSet;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    /// One request the fake was sent: its method, path and query, body, whether
    /// it carried an ETag to compare, and the status it was answered with.
    #[derive(Clone, Debug)]
    struct Seen {
        method: String,
        path: String,
        body: Value,
        conditional: bool,
        status: u16,
    }

    /// What the fake holds: temet-ai/radar's open issues and milestones as
    /// recorded from GitHub's REST API on 29 November 2026, cut to the fields
    /// the service reads, with what writes change.
    struct State {
        issues: Vec<Value>,
        milestones: Vec<Value>,
        /// Issues whose writes GitHub refuses.
        denied: BTreeSet<u64>,
        seen: Vec<Seen>,
    }

    /// A fake of GitHub's REST API for temet-ai/radar on a local socket. It
    /// gives every answer an ETag made from its body, and answers a request
    /// that carries the same one with 304 and no body, as GitHub does.
    #[derive(Clone)]
    struct Fake {
        state: Arc<Mutex<State>>,
        base: String,
    }

    impl Fake {
        fn new() -> Self {
            let issues: Vec<Value> =
                serde_json::from_str(include_str!("../tests/fixtures/radar-issues-rest.json"))
                    .expect("recorded issues");
            let milestones: Vec<Value> =
                serde_json::from_str(include_str!("../tests/fixtures/radar-milestones-rest.json"))
                    .expect("recorded milestones");
            let state = Arc::new(Mutex::new(State {
                issues,
                milestones,
                denied: BTreeSet::new(),
                seen: Vec::new(),
            }));
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let base = format!("http://{}", listener.local_addr().expect("address"));
            let served = Arc::clone(&state);
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let state = Arc::clone(&served);
                    std::thread::spawn(move || answer(stream, &state));
                }
            });
            Self { state, base }
        }

        fn github(&self) -> GitHub {
            GitHub::with(Api::new(&self.base, Some("a-test-token")).expect("api"))
        }

        fn seen(&self) -> Vec<Seen> {
            self.state.lock().expect("state").seen.clone()
        }
    }

    /// Reads one request from `stream`, answers it, and closes the connection.
    fn answer(stream: TcpStream, state: &Mutex<State>) {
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
        let mut state = state.lock().expect("state");
        let (mut status, reply) = route(&mut state, &method, &path, &body);
        let tag = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            reply.to_string().hash(&mut h);
            format!("\"{:x}\"", h.finish())
        };
        let unchanged = method == "GET" && status == 200 && etag.as_deref() == Some(tag.as_str());
        if unchanged {
            status = 304;
        }
        state.seen.push(Seen {
            method,
            path,
            body,
            conditional: etag.is_some(),
            status,
        });
        let text = if unchanged {
            String::new()
        } else {
            reply.to_string()
        };
        let mut stream = stream;
        let _ = write!(
            stream,
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
             etag: {tag}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        );
    }

    /// The answer to one request, with its status.
    fn route(state: &mut State, method: &str, path: &str, body: &Value) -> (u16, Value) {
        let missing = (404, json!({ "message": "Not Found" }));
        let Some(rest) = path.strip_prefix("/repos/temet-ai/radar/") else {
            return missing;
        };
        let (rest, _query) = rest.split_once('?').unwrap_or((rest, ""));
        let parts: Vec<&str> = rest.split('/').collect();
        let number = |s: &str| s.parse::<u64>().ok();
        let find = |state: &State, n: u64| {
            state
                .issues
                .iter()
                .position(|i| i["number"].as_u64() == Some(n))
        };
        match (method, parts.as_slice()) {
            ("GET", ["issues"]) => (
                200,
                Value::Array(
                    state
                        .issues
                        .iter()
                        .filter(|i| i["state"] == "open")
                        .cloned()
                        .collect(),
                ),
            ),
            ("GET", ["milestones"]) => (200, Value::Array(state.milestones.clone())),
            ("GET", ["issues", n]) => match number(n).and_then(|n| find(state, n)) {
                Some(at) => (200, state.issues[at].clone()),
                None => missing,
            },
            ("PATCH", ["issues", n]) => {
                let Some(n) = number(n) else { return missing };
                if state.denied.contains(&n) {
                    return (
                        403,
                        json!({ "message": "Resource not accessible by integration" }),
                    );
                }
                let Some(at) = find(state, n) else {
                    return missing;
                };
                for key in ["state", "title"] {
                    if let Some(v) = body.get(key) {
                        state.issues[at][key] = v.clone();
                    }
                }
                (200, state.issues[at].clone())
            }
            ("POST", ["issues"]) => {
                let next = state
                    .issues
                    .iter()
                    .filter_map(|i| i["number"].as_u64())
                    .max()
                    .unwrap_or(0)
                    + 1;
                let milestone = body.get("milestone").and_then(Value::as_u64).and_then(|m| {
                    state
                        .milestones
                        .iter()
                        .find(|x| x["number"].as_u64() == Some(m))
                        .map(|x| json!({ "title": x["title"], "number": m }))
                });
                let issue = json!({
                    "number": next,
                    "title": body["title"],
                    "body": body["body"],
                    "state": "open",
                    "milestone": milestone,
                });
                state.issues.push(issue.clone());
                (201, issue)
            }
            ("POST", ["issues", n, "comments"]) => match number(n).and_then(|n| find(state, n)) {
                Some(_) => (201, json!({ "body": body["body"] })),
                None => missing,
            },
            _ => missing,
        }
    }

    struct ReadOnly;

    impl ::tracker::contract::Harness for ReadOnly {
        fn project(&self) -> String {
            "temet-ai/radar".into()
        }
        fn writable_issue(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn an_issue_is_on_github_by_its_number() {
        let fake = Fake::new();
        let gh = fake.github().host("git.example.com");
        let template = gh.issue_address("ankh-morpork/watch").expect("a template");
        assert_eq!(
            template,
            "https://git.example.com/ankh-morpork/watch/issues/{}"
        );
        assert_eq!(
            template.replace("{}", "12"),
            "https://git.example.com/ankh-morpork/watch/issues/12"
        );
    }

    #[test]
    fn passes_the_tracker_contract_on_recorded_answers() {
        let fake = Fake::new();
        let gh = fake.github();
        assert_eq!(::tracker::contract::check(&gh, &ReadOnly), Ok(()));
    }

    #[test]
    fn a_milestones_due_date_is_the_day_of_github_due_on_and_none_without_one() {
        let due = |listed: Value| -> Vec<(String, Option<String>)> {
            listed
                .as_array()
                .expect("a list")
                .iter()
                .map(milestone_of)
                .map(|m| (m.title, m.due))
                .collect()
        };
        assert_eq!(
            due(
                serde_json::from_str(include_str!("../tests/fixtures/radar-milestones-rest.json"))
                    .expect("recorded")
            ),
            [("Slack sign-in rework".to_string(), None)]
        );
        assert_eq!(
            due(json!([
                { "title": "The Clacks", "open_issues": 3, "due_on": "2026-12-12T08:00:00Z" },
                { "title": "Snuff", "open_issues": 1, "due_on": null },
            ])),
            [
                ("The Clacks".to_string(), Some("2026-12-12".to_string())),
                ("Snuff".to_string(), None)
            ]
        );
    }

    #[test]
    fn the_issues_address_is_on_github_or_the_host_gh_host_names() {
        let fake = Fake::new();
        assert_eq!(
            fake.github().address("ankh-morpork/watch").as_deref(),
            Some("https://github.com/ankh-morpork/watch/issues")
        );
        for host in ["git.example.com", "https://git.example.com/"] {
            assert_eq!(
                fake.github()
                    .host(host)
                    .address("ankh-morpork/watch")
                    .as_deref(),
                Some("https://git.example.com/ankh-morpork/watch/issues")
            );
        }
        assert_eq!(
            fake.github()
                .host("")
                .address("ankh-morpork/watch")
                .as_deref(),
            Some("https://github.com/ankh-morpork/watch/issues")
        );
    }

    #[test]
    fn reads_number_title_milestone_and_order() {
        let fake = Fake::new();
        let issues = wait(fake.github().issues("temet-ai/radar")).expect("recorded issues");
        let first = issues.iter().find(|i| i.key == "44").expect("issue 44");
        assert_eq!(first.milestone.as_deref(), Some("Slack sign-in rework"));
        assert_eq!(first.order, 44);
        assert!(issues.iter().any(|i| i.milestone.is_none()));
    }

    #[test]
    fn a_pull_request_in_the_issues_list_is_not_an_issue() {
        let fake = Fake::new();
        fake.state.lock().expect("state").issues.push(json!({
            "number": 46, "title": "Mend the clock", "body": "", "state": "open",
            "milestone": null, "pull_request": {},
        }));
        let issues = wait(fake.github().issues("temet-ai/radar")).expect("issues");
        assert!(issues.iter().all(|i| i.key != "46"), "{issues:?}");
        assert_eq!(issues.len(), 5);
    }

    #[test]
    fn a_second_read_of_an_unchanged_list_is_conditional_and_answered_304() {
        let fake = Fake::new();
        let gh = fake.github();
        let first = wait(gh.issues("temet-ai/radar")).expect("first read");
        let again = wait(gh.issues("temet-ai/radar")).expect("second read");
        assert_eq!(
            first, again,
            "the same issues, from what the first read kept"
        );
        let reads: Vec<(bool, u16)> = fake
            .seen()
            .iter()
            .filter(|s| s.method == "GET")
            .map(|s| (s.conditional, s.status))
            .collect();
        assert_eq!(reads, [(false, 200), (true, 304)]);
    }

    /// What one daemon's API kept, given to another's, makes the other's first
    /// read conditional, and the answer it kept stands for a 304.
    #[test]
    fn an_api_seeded_with_what_another_kept_reads_with_its_etag() {
        let fake = Fake::new();
        let first = fake.github();
        let issues = wait(first.issues("temet-ai/radar")).expect("first read");
        let kept: Vec<(String, String)> = Tracker::kept(&first)
            .into_iter()
            .filter_map(|(url, body)| Some((url, body?)))
            .collect();
        assert!(!kept.is_empty());
        assert!(Tracker::kept(&first).is_empty(), "each is given once");
        let taking = fake.github();
        Tracker::seed(&taking, &kept);
        assert_eq!(wait(taking.issues("temet-ai/radar")).expect("read"), issues);
        let reads: Vec<(bool, u16)> = fake
            .seen()
            .iter()
            .filter(|s| s.method == "GET")
            .map(|s| (s.conditional, s.status))
            .collect();
        assert_eq!(reads, [(false, 200), (true, 304)]);
    }

    #[test]
    fn closed_reads_the_issue_and_a_merged_pull_request_counts_as_closed() {
        let fake = Fake::new();
        fake.state.lock().expect("state").issues.push(json!({
            "number": 46, "title": "Mend the clock", "body": "", "state": "closed",
            "milestone": null, "pull_request": {},
        }));
        let gh = fake.github();
        assert_eq!(wait(gh.closed("temet-ai/radar", "46")), Ok(true), "merged");
        assert_eq!(wait(gh.closed("temet-ai/radar", "44")), Ok(false), "open");
        assert!(matches!(
            wait(gh.closed("temet-ai/radar", "999999999")),
            Err(TrackerError::NotFound(_))
        ));
    }

    struct MayFile;

    impl ::tracker::contract::Harness for MayFile {
        fn project(&self) -> String {
            "temet-ai/radar".into()
        }
        fn writable_issue(&self) -> Option<String> {
            None
        }
        fn may_create(&self) -> bool {
            true
        }
    }

    #[test]
    fn creates_an_issue_in_its_milestone_by_number_on_recorded_answers() {
        let fake = Fake::new();
        let gh = fake.github();
        assert_eq!(::tracker::contract::check(&gh, &MayFile), Ok(()));
        let created = wait(gh.create(
            "temet-ai/radar",
            "Mend the clock",
            "Depends on #44",
            Some("Slack sign-in rework"),
        ))
        .expect("created");
        assert_eq!(
            (
                created.key.as_str(),
                created.order,
                created.depends_on.as_slice()
            ),
            ("46", 46, ["44".to_string()].as_slice()),
            "the contract filed 45"
        );
        let milestone = fake.state.lock().expect("state").milestones[0]["number"].clone();
        let filed = fake
            .seen()
            .into_iter()
            .rfind(|s| s.method == "POST")
            .expect("filed");
        assert_eq!(filed.path, "/repos/temet-ai/radar/issues");
        assert_eq!(
            filed.body,
            json!({ "title": "Mend the clock", "body": "Depends on #44", "milestone": milestone })
        );
        wait(gh.create("temet-ai/radar", "Mend the clock", "", None))
            .expect("created with no milestone");
        assert!(matches!(
            wait(gh.create("temet-ai/radar", "Mend the clock", "", Some("Snuff"))),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn reopens_by_state_and_an_issue_already_open_counts_as_reopened() {
        let fake = Fake::new();
        fake.state.lock().expect("state").denied.insert(19);
        let gh = fake.github();
        assert_eq!(wait(gh.reopen("temet-ai/radar", "44")), Ok(()));
        let sent = fake
            .seen()
            .into_iter()
            .rfind(|s| s.method == "PATCH")
            .expect("sent");
        assert_eq!(
            (sent.path.as_str(), sent.body),
            (
                "/repos/temet-ai/radar/issues/44",
                json!({ "state": "open" })
            )
        );
        assert_eq!(
            wait(gh.reopen("temet-ai/radar", "12")),
            Ok(()),
            "already open"
        );
        assert!(matches!(
            wait(gh.reopen("temet-ai/radar", "19")),
            Err(TrackerError::Denied(_))
        ));
    }

    struct MayWrite;

    impl ::tracker::contract::Harness for MayWrite {
        fn project(&self) -> String {
            "temet-ai/radar".into()
        }
        fn writable_issue(&self) -> Option<String> {
            Some("44".into())
        }
        fn may_create(&self) -> bool {
            false
        }
    }

    #[test]
    fn retitles_and_passes_the_contracts_writes_on_recorded_answers() {
        let fake = Fake::new();
        let gh = fake.github();
        assert_eq!(::tracker::contract::check(&gh, &MayWrite), Ok(()));
        let first = fake
            .seen()
            .into_iter()
            .find(|s| s.method == "PATCH")
            .expect("sent");
        assert_eq!(
            (first.path.as_str(), first.body),
            (
                "/repos/temet-ai/radar/issues/44",
                json!({ "title": "Contract check: a new title" })
            )
        );
        assert!(
            fake.seen()
                .iter()
                .filter(|s| s.method != "GET")
                .all(|s| !s.conditional),
            "a write carries no ETag"
        );
        assert!(matches!(
            wait(gh.retitle("temet-ai/radar", "999999999", "A lamp")),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn a_call_from_one_of_the_daemons_work_threads_is_answered() {
        let fake = Fake::new();
        let gh = fake.github();
        // The daemon's runtime, as temet-workd builds it.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let issues = runtime
            .block_on(async {
                tokio::task::spawn_blocking(move || wait(gh.issues("temet-ai/radar"))).await
            })
            .expect("the work ran");
        assert_eq!(issues.map(|i| i.len()), Ok(5));
    }

    #[test]
    fn calls_nothing_in_the_sandbox() {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            let gh = GitHub::default();
            assert!(matches!(
                wait(gh.issues("temet-ai/radar")),
                Err(TrackerError::Other(why)) if why.contains("TEMET_WORK_SANDBOX")
            ));
        }
    }
}
