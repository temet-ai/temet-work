//! GitHub issues and milestones, through GitHub's REST API with octocrab, in
//! the daemon's own process. Reads go through a client that keeps each
//! answer's ETag and asks again with it, so a read of something unchanged comes
//! back 304, costs no rate limit and is answered from memory. Writes go through
//! a client that keeps nothing. The token is `GITHUB_TOKEN` (or `GH_TOKEN`).
//! Tests run against a fake of the API on a local socket; the live test reads a
//! public repository and never writes.
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, as it is in every
//! test run, the adapter that [`GitHub::default`] makes calls nothing.

use octocrab::service::middleware::cache::mem::InMemoryCache;
use octocrab::{Octocrab, Page};
use serde_json::{Value, json};
use temet_work_tracker::{
    TrackedIssue, TrackedMilestone, Tracker, TrackerError, depends_on, is_date,
};

/// The most open issues read from one repository.
const LIMIT: usize = 1000;

/// The host GitHub is on when `GH_HOST` names none.
const GITHUB: &str = "github.com";

/// GitHub's REST API at one address: a client for reads that keeps ETags, one
/// for writes, and the runtime their requests run on. A call blocks the thread
/// it is made on, which in the daemon is one of its work threads.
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
                builder = builder.cache(InMemoryCache::new());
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

    /// Every item of a list at `route`, page by page, up to `most`.
    fn all(
        &self,
        route: &str,
        query: &[(&str, &str)],
        most: usize,
    ) -> Result<Vec<Value>, TrackerError> {
        self.runtime.block_on(async {
            let mut page: Page<Value> = self.reads.get(route, Some(query)).await.map_err(error)?;
            let mut all = page.take_items();
            while all.len() < most {
                let Some(next) = self
                    .reads
                    .get_page::<Value>(&page.next)
                    .await
                    .map_err(error)?
                else {
                    break;
                };
                page = next;
                all.extend(page.take_items());
            }
            Ok(all)
        })
    }

    fn get(&self, route: &str) -> Result<Value, TrackerError> {
        self.runtime
            .block_on(self.reads.get::<Value, _, ()>(route, None))
            .map_err(error)
    }

    fn post(&self, route: &str, body: &Value) -> Result<Value, TrackerError> {
        self.runtime
            .block_on(self.writes.post::<_, Value>(route, Some(body)))
            .map_err(error)
    }

    fn patch(&self, route: &str, body: &Value) -> Result<Value, TrackerError> {
        self.runtime
            .block_on(self.writes.patch::<Value, _, _>(route, Some(body)))
            .map_err(error)
    }
}

/// What GitHub's answer means for the tracker: no such repository or issue,
/// not allowed, or anything else, with GitHub's message and status.
fn error(e: octocrab::Error) -> TrackerError {
    if let octocrab::Error::GitHub { source, .. } = &e {
        let status = source.status_code.as_u16();
        let why = format!("{} (HTTP {status})", source.message);
        return match status {
            404 | 410 => TrackerError::NotFound(why),
            401 | 403 => TrackerError::Denied(why),
            _ => TrackerError::Other(why),
        };
    }
    TrackerError::Other(e.to_string())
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
    /// The host the web addresses name.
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
    /// A GitHub tracker that calls `api`, whose web addresses are on github.com.
    pub fn with(api: Api) -> Self {
        Self {
            api: Ok(api),
            host: GITHUB.into(),
        }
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

    fn api(&self) -> Result<&Api, TrackerError> {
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

impl Tracker for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    fn issues(&mut self, project: &str) -> Result<Vec<TrackedIssue>, TrackerError> {
        let listed = self.api()?.all(
            &format!("/repos/{project}/issues"),
            &[("state", "open"), ("per_page", "100")],
            LIMIT,
        )?;
        // A list cut short at the limit would read as issues closed.
        if listed.len() >= LIMIT {
            return Err(TrackerError::Other(format!(
                "{project} has {LIMIT} or more open issues and pull requests; temet-work reads at \
                 most {LIMIT}"
            )));
        }
        Ok(listed.iter().filter_map(issue_of).collect())
    }

    fn milestones(&mut self, project: &str) -> Result<Vec<TrackedMilestone>, TrackerError> {
        let listed = self.api()?.all(
            &format!("/repos/{project}/milestones"),
            &[("state", "open"), ("per_page", "100")],
            usize::MAX,
        )?;
        Ok(listed.iter().map(milestone_of).collect())
    }

    fn address(&self, project: &str) -> Option<String> {
        Some(format!("https://{}/{project}/issues", self.host))
    }

    fn closed(&mut self, project: &str, key: &str) -> Result<bool, TrackerError> {
        // The issues API answers for a pull request's number too, closed once it
        // has merged.
        let issue = self.api()?.get(&format!("/repos/{project}/issues/{key}"))?;
        match issue.get("state").and_then(Value::as_str) {
            Some("closed") => Ok(true),
            Some(_) => Ok(false),
            None => Err(TrackerError::Other(format!(
                "GitHub gave no state for issue {key} of {project}"
            ))),
        }
    }

    fn comment(&mut self, project: &str, key: &str, text: &str) -> Result<(), TrackerError> {
        self.api()?
            .post(
                &format!("/repos/{project}/issues/{key}/comments"),
                &json!({ "body": text }),
            )
            .map(|_| ())
    }

    /// Closing an issue already closed, as a pull request that said "Closes #N"
    /// closes it on merge, is not an error.
    fn close(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        self.api()?
            .patch(
                &format!("/repos/{project}/issues/{key}"),
                &json!({ "state": "closed" }),
            )
            .map(|_| ())
    }

    /// Reopening an issue already open, as one a person reopened first, is not
    /// an error.
    fn reopen(&mut self, project: &str, key: &str) -> Result<(), TrackerError> {
        self.api()?
            .patch(
                &format!("/repos/{project}/issues/{key}"),
                &json!({ "state": "open" }),
            )
            .map(|_| ())
    }

    fn retitle(&mut self, project: &str, key: &str, title: &str) -> Result<(), TrackerError> {
        self.api()?
            .patch(
                &format!("/repos/{project}/issues/{key}"),
                &json!({ "title": title }),
            )
            .map(|_| ())
    }

    fn create(
        &mut self,
        project: &str,
        title: &str,
        body: &str,
        milestone: Option<&str>,
    ) -> Result<TrackedIssue, TrackerError> {
        let api = self.api()?;
        let mut issue = json!({ "title": title, "body": body });
        // GitHub files an issue in a milestone by its number.
        if let Some(m) = milestone {
            let listed = api.all(
                &format!("/repos/{project}/milestones"),
                &[("state", "all"), ("per_page", "100")],
                usize::MAX,
            )?;
            let number = listed
                .iter()
                .find(|l| l.get("title").and_then(Value::as_str) == Some(m))
                .and_then(|l| l.get("number").and_then(Value::as_u64))
                .ok_or_else(|| TrackerError::NotFound(format!("no milestone {m} in {project}")))?;
            issue["milestone"] = number.into();
        }
        let filed = api.post(&format!("/repos/{project}/issues"), &issue)?;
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    /// the adapter reads, with what writes change.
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

    impl temet_work_tracker::contract::Harness for ReadOnly {
        fn project(&self) -> String {
            "temet-ai/radar".into()
        }
        fn writable_issue(&self) -> Option<String> {
            None
        }
    }

    #[test]
    fn passes_the_tracker_contract_on_recorded_answers() {
        let fake = Fake::new();
        let mut gh = fake.github();
        assert_eq!(
            temet_work_tracker::contract::check(&mut gh, &ReadOnly),
            Ok(())
        );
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
        let issues = fake
            .github()
            .issues("temet-ai/radar")
            .expect("recorded issues");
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
        let issues = fake.github().issues("temet-ai/radar").expect("issues");
        assert!(issues.iter().all(|i| i.key != "46"), "{issues:?}");
        assert_eq!(issues.len(), 5);
    }

    #[test]
    fn a_second_read_of_an_unchanged_list_is_conditional_and_answered_304() {
        let fake = Fake::new();
        let mut gh = fake.github();
        let first = gh.issues("temet-ai/radar").expect("first read");
        let again = gh.issues("temet-ai/radar").expect("second read");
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

    #[test]
    fn closed_reads_the_issue_and_a_merged_pull_request_counts_as_closed() {
        let fake = Fake::new();
        fake.state.lock().expect("state").issues.push(json!({
            "number": 46, "title": "Mend the clock", "body": "", "state": "closed",
            "milestone": null, "pull_request": {},
        }));
        let mut gh = fake.github();
        assert_eq!(gh.closed("temet-ai/radar", "46"), Ok(true), "merged");
        assert_eq!(gh.closed("temet-ai/radar", "44"), Ok(false), "open");
        assert!(matches!(
            gh.closed("temet-ai/radar", "999999999"),
            Err(TrackerError::NotFound(_))
        ));
    }

    struct MayFile;

    impl temet_work_tracker::contract::Harness for MayFile {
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
        let mut gh = fake.github();
        assert_eq!(
            temet_work_tracker::contract::check(&mut gh, &MayFile),
            Ok(())
        );
        let created = gh
            .create(
                "temet-ai/radar",
                "Mend the clock",
                "Depends on #44",
                Some("Slack sign-in rework"),
            )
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
        gh.create("temet-ai/radar", "Mend the clock", "", None)
            .expect("created with no milestone");
        assert!(matches!(
            gh.create("temet-ai/radar", "Mend the clock", "", Some("Snuff")),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn reopens_by_state_and_an_issue_already_open_counts_as_reopened() {
        let fake = Fake::new();
        fake.state.lock().expect("state").denied.insert(19);
        let mut gh = fake.github();
        assert_eq!(gh.reopen("temet-ai/radar", "44"), Ok(()));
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
        assert_eq!(gh.reopen("temet-ai/radar", "12"), Ok(()), "already open");
        assert!(matches!(
            gh.reopen("temet-ai/radar", "19"),
            Err(TrackerError::Denied(_))
        ));
    }

    struct MayWrite;

    impl temet_work_tracker::contract::Harness for MayWrite {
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
        let mut gh = fake.github();
        assert_eq!(
            temet_work_tracker::contract::check(&mut gh, &MayWrite),
            Ok(())
        );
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
            gh.retitle("temet-ai/radar", "999999999", "A lamp"),
            Err(TrackerError::NotFound(_))
        ));
    }

    #[test]
    fn a_call_from_one_of_the_daemons_work_threads_is_answered() {
        let fake = Fake::new();
        let mut gh = fake.github();
        // The daemon's runtime, as temet-workd builds it.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_time()
            .build()
            .expect("runtime");
        let issues = runtime
            .block_on(async {
                tokio::task::spawn_blocking(move || gh.issues("temet-ai/radar")).await
            })
            .expect("the work ran");
        assert_eq!(issues.map(|i| i.len()), Ok(5));
    }

    #[test]
    fn calls_nothing_in_the_sandbox() {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            let mut gh = GitHub::default();
            assert!(matches!(
                gh.issues("temet-ai/radar"),
                Err(TrackerError::Other(why)) if why.contains("TEMET_WORK_SANDBOX")
            ));
        }
    }
}
