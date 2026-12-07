//! Fakes of GitHub's REST API on a local socket, for tests: this crate's own,
//! and the conformance crate's runs of the tracker and code-host contracts
//! against [`crate::tracker::GitHub`] ([`Issues`]) and
//! [`crate::codehost::GitHub`] ([`Pulls`]). Each answers with what was recorded
//! from GitHub on 29 November 2026, cut to the fields the services read. Every
//! answer gets an ETag made from its body, and a request that carries the same
//! one gets 304 and no body, as GitHub does. Behind the `fixture` feature, which
//! no build of temet-work turns on.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use serde_json::Value;

/// One request a fake was sent: its method, path and query, body, whether it
/// carried an ETag to compare, and the status it was answered with.
#[derive(Clone, Debug)]
pub struct Seen {
    /// `GET`, `PATCH`, `POST` or `PUT`.
    pub method: String,
    /// The path and query.
    pub path: String,
    /// The JSON body; null for none.
    pub body: Value,
    /// Whether it carried an ETag to compare.
    pub conditional: bool,
    /// The status it was answered with.
    pub status: u16,
}

/// One request read from `stream`: its method, path, ETag and JSON body.
fn read_request(stream: &TcpStream) -> Option<(String, String, Option<String>, Value)> {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return None;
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
    Some((method, path, etag, body))
}

/// The ETag of an answer with `text` as its body.
fn tag_of(text: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    format!("\"{:x}\"", h.finish())
}

/// Serves each connection to a new local socket on a thread of its own,
/// and returns the socket's address as `http://HOST:PORT`.
fn serve(answer: impl Fn(TcpStream) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("address"));
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = Arc::clone(&answer);
            std::thread::spawn(move || answer(stream));
        }
    });
    base
}

#[cfg(feature = "tracker")]
pub use issues::{Issues, State};

#[cfg(feature = "codehost")]
pub use pulls::{NO_COMMIT, Pulls, Reply};

#[cfg(feature = "tracker")]
mod issues {
    use super::*;
    use crate::Api;
    use serde_json::json;
    use std::collections::BTreeSet;

    /// What [`Issues`] holds: temet-ai/radar's open issues and milestones as
    /// recorded from GitHub's REST API on 29 November 2026, cut to the fields
    /// the service reads, with what writes change.
    pub struct State {
        /// The issues, open and closed, as GitHub gives them.
        pub issues: Vec<Value>,
        /// The open milestones, as GitHub gives them.
        pub milestones: Vec<Value>,
        /// The issues each issue is blocked by, as GitHub lists them, by number.
        /// An issue's `issue_dependencies_summary` counts them.
        pub blocked_by: std::collections::BTreeMap<u64, Vec<Value>>,
        /// Issues whose writes GitHub refuses.
        pub denied: BTreeSet<u64>,
        /// Every request, in order.
        pub seen: Vec<Seen>,
    }

    /// A fake of GitHub's REST API for temet-ai/radar's issues and milestones.
    #[derive(Clone)]
    pub struct Issues {
        /// What it holds, which a test may change.
        pub state: Arc<Mutex<State>>,
        base: String,
    }

    impl Default for Issues {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Issues {
        /// The fake, on a new local socket.
        pub fn new() -> Self {
            let mut issues: Vec<Value> =
                serde_json::from_str(include_str!("../tests/fixtures/radar-issues-rest.json"))
                    .expect("recorded issues");
            // GitHub gives each issue a numeric id besides its number; the
            // recording was cut to the fields the service read then.
            for i in &mut issues {
                i["id"] = id_of(i["number"].as_u64().unwrap_or(0)).into();
            }
            let milestones: Vec<Value> =
                serde_json::from_str(include_str!("../tests/fixtures/radar-milestones-rest.json"))
                    .expect("recorded milestones");
            let state = Arc::new(Mutex::new(State {
                issues,
                milestones,
                blocked_by: Default::default(),
                denied: BTreeSet::new(),
                seen: Vec::new(),
            }));
            let served = Arc::clone(&state);
            let base = serve(move |stream| answer(stream, &served));
            Self { state, base }
        }

        /// The tracker service, reaching this fake.
        pub fn github(&self) -> crate::tracker::GitHub {
            crate::tracker::GitHub::with(Api::new(&self.base, Some("a-test-token")).expect("api"))
        }

        /// Every request it was sent, in order.
        pub fn seen(&self) -> Vec<Seen> {
            self.state.lock().expect("state").seen.clone()
        }
    }

    /// The id the fake gives issue `number`, as GitHub gives each issue one of
    /// its own.
    fn id_of(number: u64) -> u64 {
        2_000_000_000 + number
    }

    /// Reads one request from `stream`, answers it, and closes the connection.
    fn answer(stream: TcpStream, state: &Mutex<State>) {
        let Some((method, path, etag, body)) = read_request(&stream) else {
            return;
        };
        let mut state = state.lock().expect("state");
        let (mut status, reply) = route(&mut state, &method, &path, &body);
        let tag = tag_of(&reply.to_string());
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
        // An issue as GitHub gives it, with its blocked-by links counted.
        let summed = |state: &State, issue: &Value| {
            let mut issue = issue.clone();
            let n = issue["number"].as_u64().unwrap_or(0);
            let count = state.blocked_by.get(&n).map_or(0, Vec::len);
            issue["issue_dependencies_summary"] =
                json!({ "blocked_by": count, "total_blocked_by": count });
            issue
        };
        match (method, parts.as_slice()) {
            ("GET", ["issues"]) => (
                200,
                Value::Array(
                    state
                        .issues
                        .iter()
                        .filter(|i| i["state"] == "open")
                        .map(|i| summed(state, i))
                        .collect(),
                ),
            ),
            ("GET", ["milestones"]) => (200, Value::Array(state.milestones.clone())),
            ("GET", ["issues", n]) => match number(n).and_then(|n| find(state, n)) {
                Some(at) => (200, summed(state, &state.issues[at])),
                None => missing,
            },
            ("GET", ["issues", n, "dependencies", "blocked_by"]) => match number(n) {
                Some(n) if find(state, n).is_some() => (
                    200,
                    Value::Array(state.blocked_by.get(&n).cloned().unwrap_or_default()),
                ),
                _ => missing,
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
                    "id": id_of(next),
                    "title": body["title"],
                    "body": body["body"],
                    "state": "open",
                    "milestone": milestone,
                });
                state.issues.push(issue.clone());
                (201, issue)
            }
            // Links issue `n` as blocked by the issue whose id the body
            // names; a link already made is refused, as GitHub refuses it.
            ("POST", ["issues", n, "dependencies", "blocked_by"]) => {
                let Some(n) = number(n) else { return missing };
                if state.denied.contains(&n) {
                    return (
                        403,
                        json!({ "message": "Resource not accessible by integration" }),
                    );
                }
                let id = body.get("issue_id").and_then(Value::as_u64);
                let blocking = state
                    .issues
                    .iter()
                    .find(|i| id.is_some() && i["id"].as_u64() == id)
                    .cloned();
                let (Some(_), Some(blocking)) = (find(state, n), blocking) else {
                    return missing;
                };
                let listed = state.blocked_by.entry(n).or_default();
                if listed.iter().any(|b| b["id"] == blocking["id"]) {
                    return (422, json!({ "message": "Validation Failed" }));
                }
                let blocker = json!({
                    "id": blocking["id"],
                    "number": blocking["number"],
                    "repository_url": "https://api.github.com/repos/temet-ai/radar",
                });
                listed.push(blocker.clone());
                (201, blocker)
            }
            ("POST", ["issues", n, "comments"]) => match number(n).and_then(|n| find(state, n)) {
                Some(_) => (201, json!({ "body": body["body"] })),
                None => missing,
            },
            _ => missing,
        }
    }
}

#[cfg(feature = "codehost")]
mod pulls {
    use super::*;
    use crate::Api;
    use serde_json::json;
    use std::collections::BTreeMap;

    const RADAR_HEAD: &str = "52a2b12dd7f459d74062dfec6011b22a1f4515e9";
    const RADAR_MERGE: &str = "eb7f7a2ed029b4426d58361d4b10e4d3fff86aca";
    const ASK_KIT_HEAD: &str = "33329a7eac055c08d2cb90abeb2a9cac80c85587";
    /// A commit no repository has, which GitHub answers 422 for.
    pub const NO_COMMIT: &str = "0000000000000000000000000000000000000000";
    /// The failing job whose log is recorded.
    const LOGGED: u64 = 137_710_259_021;

    /// An answer: JSON, text, or a redirect to another path on the fake.
    #[derive(Clone)]
    pub enum Reply {
        /// JSON, with its status.
        Json(u16, Value),
        /// Text, with status 200.
        Text(String),
        /// A redirect to this path on the fake.
        Redirect(String),
    }

    /// A fake of GitHub's REST API, answering with what was recorded from
    /// temet-ai/radar pull request 46 and temet-ai/ask-kit pull request 20 on
    /// 29 November 2026, the pull requests of radar's merge commit of 46 on
    /// 7 December 2026, and with any answer a test puts in with
    /// [`Pulls::reply`].
    #[derive(Clone)]
    pub struct Pulls {
        replies: Arc<Mutex<BTreeMap<String, Reply>>>,
        seen: Arc<Mutex<Vec<Seen>>>,
        base: String,
    }

    fn recorded(text: &str) -> Value {
        serde_json::from_str(text).expect("recorded")
    }

    impl Default for Pulls {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Pulls {
        /// The fake, on a new local socket.
        pub fn new() -> Self {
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
                format!("/repos/temet-ai/radar/commits/{RADAR_MERGE}/pulls?per_page=100"),
                recorded(include_str!("../tests/fixtures/radar-commit-pulls.json")),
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
            // GitHub answers 422 for a commit it does not have.
            replies.insert(
                format!("/repos/temet-ai/radar/commits/{NO_COMMIT}/pulls?per_page=100"),
                Reply::Json(
                    422,
                    json!({
                        "message": format!("No commit found for SHA: {NO_COMMIT}"),
                        "documentation_url": "https://docs.github.com/rest/commits/commits#list-pull-requests-associated-with-a-commit",
                        "status": "422"
                    }),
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
            let served = fake.clone();
            let base = serve(move |stream| served.answer(stream));
            Self { base, ..fake }
        }

        /// Answers `path` with `reply` from now on.
        pub fn reply(&self, path: &str, reply: Reply) {
            self.replies
                .lock()
                .expect("replies")
                .insert(path.into(), reply);
        }

        /// The code-host service, reaching this fake.
        pub fn github(&self) -> crate::codehost::GitHub {
            crate::codehost::GitHub::with(Api::new(&self.base, Some("a-test-token")).expect("api"))
        }

        /// Every request it was sent, in order.
        pub fn seen(&self) -> Vec<Seen> {
            self.seen.lock().expect("seen").clone()
        }

        /// Reads one request from `stream`, answers it, and closes the connection.
        fn answer(&self, stream: TcpStream) {
            let Some((method, path, etag, body)) = read_request(&stream) else {
                return;
            };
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
            let tag = tag_of(&text);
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
}
