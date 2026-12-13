use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ::mirror::contract::{self, Harness};
use ::mirror::{
    After, ImageContent, LabelAction, LinkedBranchHint, Mirror, RecentWrite, Write, WriteContext,
    Written, image_path,
};
use serde_json::{Value, json};

use super::{GitHub, iso, now_ms};
use crate::{Api, wait};

const REPO: &str = "ankh-morpork/watch";

/// One request the stand-in was sent: its method, its path with its query,
/// and the status it answered.
#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    status: u16,
}

#[derive(Clone)]
struct Lagging {
    issues: Vec<Value>,
    pulls: Vec<Value>,
    labels: Vec<Value>,
    milestones: Vec<Value>,
}

/// What the stand-in holds of ankh-morpork/watch.
struct State {
    issues: Vec<Value>,
    pulls: Vec<Value>,
    labels: Vec<Value>,
    milestones: Vec<Value>,
    branches: BTreeMap<String, String>,
    blobs: BTreeMap<String, Vec<u8>>,
    trees: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    commits: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    files: BTreeMap<(String, String), Vec<u8>>,
    next_label_id: u64,
    next_git_id: u64,
    lose: bool,
    lose_link: bool,
    refuse_link: bool,
    linked: bool,
    race_ref_once: bool,
    conflict_put_once: bool,
    contents_miss_once: bool,
    delay_upload_ms: u64,
    lagging: Option<Lagging>,
    ccc_failed: bool,
    seen: Vec<Seen>,
    graphql_bodies: Vec<Value>,
    graphql_overrides: std::collections::VecDeque<(u16, Value)>,
    pulls_next: Option<String>,
    pages: std::collections::VecDeque<(u16, Value, Option<String>)>,
}

/// The Actions job pull 10's `test` check ran as, and pull 12's once it fails.
const JOB: u64 = 77;
const LATER_JOB: u64 = 88;

/// An Actions job's address, as a check run's `html_url` gives it.
fn job_url(job: u64) -> String {
    format!("https://example.com/{REPO}/actions/runs/5/job/{job}")
}

/// A job's log: a passing step's 100 lines, then a failed step's 60, the last
/// GitHub's own error line.
fn job_log() -> String {
    let mut lines: Vec<String> = (0..100)
        .map(|n| format!("2026-11-23T13:00:{:02}.1234567Z compiled crate {n}", n % 60))
        .collect();
    lines.extend((0..59).map(|n| {
        format!(
            "2026-11-23T13:01:{:02}.1234567Z test bell_{n} failed",
            n % 60
        )
    }));
    lines
        .push("2026-11-23T13:01:59.1234567Z ##[error]Process completed with exit code 101.".into());
    lines.join("\n")
}

/// A run of a check, at `html_url`.
fn run(id: u64, name: &str, status: &str, conclusion: Option<&str>, html_url: &str) -> Value {
    json!({"id": id, "name": name, "status": status, "conclusion": conclusion,
           "started_at": "2026-11-23T13:00:00Z",
           "completed_at": conclusion.map(|_| "2026-11-23T13:02:00Z"),
           "html_url": html_url, "details_url": html_url})
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn decode_b64(encoded: &str) -> Option<Vec<u8>> {
    ImageContent::new(encoded).decode().ok()
}

/// A stand-in for GitHub's REST and GraphQL APIs on a local socket, holding
/// one repository. Every answer has an ETag made from its body, and a GET
/// that carries the same one is answered 304 with no body, as GitHub does.
#[derive(Clone)]
struct Stand {
    state: Arc<Mutex<State>>,
    base: String,
}

fn issue(number: u64, title: &str, state: &str, closed_days_ago: Option<u64>) -> Value {
    let day = 86_400_000;
    json!({
        "number": number,
        "title": title,
        "body": "Depends on #9\nRelated: #3",
        "issue_dependencies_summary": {"blocked_by": 1, "total_blocked_by": 1},
        "html_url": format!("https://example.com/{REPO}/issues/{number}"),
        "state": state,
        "milestone": {"number": 1},
        "labels": [{"id": 7, "name": "area: boots", "color": "d94fb0"}],
        "assignees": [{"login": "vimes"}],
        "user": {"login": "vimes"},
        "comments": 2,
        "created_at": iso(now_ms() - 40 * day),
        "updated_at": iso(now_ms() - day),
        "closed_at": closed_days_ago.map(|d| iso(now_ms() - d * day)),
    })
}

fn pull(number: u64, branch: &str, sha: &str, state: &str, merged: bool) -> Value {
    json!({
        "number": number,
        "title": format!("Work on {branch}"),
        "body": "",
        "html_url": format!("https://example.com/{REPO}/pull/{number}"),
        "state": state,
        "draft": false,
        "head": {"ref": branch, "sha": sha, "repo": {"full_name": REPO}},
        "base": {"ref": "main"},
        "merged_at": merged.then(|| iso(now_ms())),
        "merged": merged,
        "merge_commit_sha": merged.then_some("m3rg3d"),
        "mergeable": true,
        "mergeable_state": "behind",
        "additions": 120,
        "deletions": 7,
        "changed_files": 2,
        "commits": 3,
        "comments": 1,
        "review_comments": 4,
        "user": {"login": "carrot"},
        "labels": [],
        "created_at": iso(now_ms()),
        "updated_at": iso(now_ms()),
    })
}

impl Stand {
    fn new() -> Self {
        let mut prs = issue(
            2,
            "A pull request, as the issue list holds it",
            "open",
            None,
        );
        prs["pull_request"] = json!({});
        let mut branches = BTreeMap::new();
        branches.insert("main".into(), "mmm".into());
        branches.insert("vimes-boots".into(), "aaa".into());
        branches.insert("misc".into(), "ccc".into());
        let state = Arc::new(Mutex::new(State {
            issues: vec![
                issue(1, "Sam Vimes's boots let the rain in", "open", None),
                prs,
                issue(3, "The Watch House roof", "closed", Some(2)),
                issue(4, "The old kettle", "closed", Some(30)),
            ],
            pulls: vec![
                pull(10, "vimes-boots", "aaa", "open", false),
                pull(11, "abandoned", "bbb", "closed", false),
                pull(12, "misc", "ccc", "open", false),
            ],
            labels: vec![json!({
                "name": "area: boots",
                "color": "d94fb0",
                "description": null,
                "id": 7
            })],
            milestones: vec![json!({
                "number": 1,
                "title": "Night Watch",
                "state": "open",
                "description": null,
                "due_on": null,
                "open_issues": 1,
                "closed_issues": 1,
                "html_url": format!("https://example.com/{REPO}/milestone/1")
            })],
            branches,
            blobs: BTreeMap::new(),
            trees: BTreeMap::new(),
            commits: BTreeMap::new(),
            files: BTreeMap::new(),
            next_label_id: 7,
            next_git_id: 0,
            lose: false,
            lose_link: false,
            refuse_link: false,
            linked: false,
            race_ref_once: false,
            conflict_put_once: false,
            contents_miss_once: false,
            delay_upload_ms: 0,
            lagging: None,
            ccc_failed: false,
            seen: Vec::new(),
            graphql_bodies: Vec::new(),
            graphql_overrides: Default::default(),
            pulls_next: None,
            pages: Default::default(),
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
        self.keeping(crate::rest::KEPT)
    }

    /// The service on an API that keeps at most `most` answers.
    fn keeping(&self, most: usize) -> GitHub {
        let api = Api::new(&self.base, Some("a-test-token"))
            .expect("api")
            .keeping(most);
        GitHub::on(Ok(Arc::new(api)), None)
    }

    fn seen(&self) -> Vec<Seen> {
        self.state.lock().expect("state").seen.clone()
    }

    /// The requests sent since the first `from`.
    fn since(&self, from: usize) -> Vec<Seen> {
        self.seen().into_iter().skip(from).collect()
    }

    /// Moves pull 10's head to `sha`, as a push to its branch does.
    fn push_to_10(&self, sha: &str) {
        self.state.lock().expect("state").pulls[0]["head"]["sha"] = json!(sha);
    }

    fn add_milestone(&self, number: u64, title: &str, due_on: Option<&str>) {
        self.state.lock().expect("state").milestones.push(json!({
            "number": number,
            "title": title,
            "state": "open",
            "description": "Original duty",
            "due_on": due_on,
            "open_issues": 0,
            "closed_issues": 0,
            "html_url": format!("https://example.com/{REPO}/milestone/{number}")
        }));
    }

    fn stored_file(&self, branch: &str, path: &str) -> Option<Vec<u8>> {
        self.state
            .lock()
            .expect("state")
            .files
            .get(&(branch.to_string(), path.to_string()))
            .cloned()
    }

    fn put_file(&self, branch: &str, path: &str, bytes: Vec<u8>) {
        let mut s = self.state.lock().expect("state");
        s.branches
            .entry(branch.to_string())
            .or_insert_with(|| "ext-head".into());
        s.files
            .insert((branch.to_string(), path.to_string()), bytes);
    }

    fn writes(&self) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|s| s.method != "GET" && !s.path.starts_with("/graphql"))
            .collect()
    }

    fn graphql_queries(&self) -> Vec<Value> {
        self.state.lock().expect("state").graphql_bodies.clone()
    }

    fn push_graphql_reply(&self, status: u16, body: Value) {
        self.state
            .lock()
            .expect("state")
            .graphql_overrides
            .push_back((status, body));
    }
}

enum ReplyBody {
    Json(Value),
    Raw(Vec<u8>),
    Empty,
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
    let (mut length, mut etag, mut accept) = (0, None, String::new());
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) == 0 || header.trim().is_empty() {
            break;
        }
        let (name, value) = header.split_once(':').unwrap_or_default();
        match name.trim().to_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap_or(0),
            "if-none-match" => etag = Some(value.trim().to_string()),
            "accept" => accept = value.trim().to_lowercase(),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let delay = {
        let s = state.lock().expect("state");
        if method != "GET" && (path.contains("/contents/") || path.contains("/git/")) {
            s.delay_upload_ms
        } else {
            0
        }
    };
    if delay > 0 {
        std::thread::sleep(Duration::from_millis(delay));
    }
    let mut state = state.lock().expect("state");
    let mut header = String::new();
    let (mut status, reply) = if let Some((status, answer, next)) = state.pages.pop_front() {
        if let Some(next) = next {
            header = format!("link: <{next}>; rel=\"next\"\r\n");
        }
        (status, ReplyBody::Json(answer))
    } else {
        if method == "GET"
            && path.contains("/pulls?state=all")
            && let Some(next) = state.pulls_next.clone()
        {
            header = format!("link: <{next}>; rel=\"next\"\r\n");
        }
        route(&mut state, &method, &path, &accept, &body)
    };
    if method != "GET" && std::mem::take(&mut state.lose) {
        state.seen.push(Seen {
            method,
            path,
            status: 0,
        });
        return;
    }
    let log = path.ends_with("/logs");
    let (content_type, bytes) = match &reply {
        ReplyBody::Empty => ("application/json", Vec::new()),
        ReplyBody::Raw(raw) => ("application/octet-stream", raw.clone()),
        ReplyBody::Json(Value::String(text)) if log => ("text/plain", text.as_bytes().to_vec()),
        ReplyBody::Json(v) => ("application/json", v.to_string().into_bytes()),
    };
    let tag = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut h);
        format!("\"{:x}\"", h.finish())
    };
    let unchanged = method == "GET" && status == 200 && etag.as_deref() == Some(tag.as_str());
    if unchanged {
        status = 304;
    }
    state.seen.push(Seen {
        method,
        path,
        status,
    });
    let payload = if unchanged { Vec::new() } else { bytes };
    let mut stream = stream;
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n\
         etag: {tag}\r\n{header}connection: close\r\n\r\n",
        payload.len()
    );
    let _ = stream.write_all(&payload);
}

/// The answer to one request, with its status.
fn route(
    state: &mut State,
    method: &str,
    path: &str,
    accept: &str,
    body: &Value,
) -> (u16, ReplyBody) {
    let missing = (404, ReplyBody::Json(json!({"message": "Not Found"})));
    if path == "/user" {
        return (200, ReplyBody::Json(json!({"login": "vimes"})));
    }
    if path == "/graphql" {
        state.graphql_bodies.push(body.clone());
        if let Some((status, answer)) = state.graphql_overrides.pop_front() {
            return (status, ReplyBody::Json(answer));
        }
        let query = body["query"].as_str().unwrap_or("");
        if query.contains("issue(number:") {
            let mut repo_map = serde_json::Map::new();
            let mut errors = Vec::new();
            let mut rest = query;
            while let Some(pos) = rest.find(": issue(number:") {
                let prefix = &rest[..pos];
                let alias = prefix
                    .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("")
                    .to_string();
                rest = &rest[pos + ": issue(number:".len()..];
                let trimmed = rest.trim_start();
                let digits: String = trimmed.chars().take_while(char::is_ascii_digit).collect();
                if let Ok(num) = digits.parse::<u64>() {
                    if let Some(found) = state.issues.iter().find(|i| {
                        i.get("pull_request").is_none() && i["number"].as_u64() == Some(num)
                    }) {
                        let state_upper = found["state"]
                            .as_str()
                            .unwrap_or("open")
                            .to_ascii_uppercase();
                        let labels: Vec<Value> = found["labels"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|l| {
                                json!({
                                    "name": l["name"],
                                    "color": l["color"].as_str().unwrap_or("888888").trim_start_matches('#')
                                })
                            })
                            .collect();
                        let milestone = found["milestone"]["number"]
                            .as_u64()
                            .map(|n| json!({"number": n}))
                            .unwrap_or(Value::Null);
                        repo_map.insert(
                            alias,
                            json!({
                                "number": num,
                                "title": found["title"],
                                "state": state_upper,
                                "updatedAt": found["updated_at"],
                                "closedAt": found["closed_at"],
                                "milestone": milestone,
                                "labels": {"nodes": labels},
                            }),
                        );
                    } else {
                        repo_map.insert(alias.clone(), Value::Null);
                        errors.push(json!({
                            "type": "NOT_FOUND",
                            "path": ["repository", alias],
                            "message": format!("Could not resolve to an issue with the number of {num}.")
                        }));
                    }
                }
            }
            let mut resp = json!({"data": {"repository": repo_map}});
            if !errors.is_empty() {
                resp["errors"] = Value::Array(errors);
            }
            return (200, ReplyBody::Json(resp));
        }
        return (
            200,
            ReplyBody::Json(json!({"data": {"repository": {"issues": {
                "pageInfo": {"hasNextPage": false, "endCursor": null},
                "nodes": [{"number": 1, "linkedBranches": {"nodes": [
                    {"ref": {"name": "misc", "repository": {"nameWithOwner": REPO}}},
                    {"ref": {"name": "elsewhere", "repository": {"nameWithOwner": "klatch/watch"}}}
                ]}}]
            }}}})),
        );
    }
    let Some(rest) = path.strip_prefix(&format!("/repos/{REPO}")) else {
        return missing;
    };
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let parts: Vec<&str> = rest.trim_start_matches('/').split('/').collect();
    let number = |s: &str| s.parse::<u64>().ok();
    let at = |list: &[Value], n: u64| list.iter().position(|i| i["number"].as_u64() == Some(n));
    let label_at = |list: &[Value], name: &str| {
        list.iter().position(|l| {
            l["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
    };
    let requested_labels = |repo_labels: &[Value]| {
        body["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|name| {
                label_at(repo_labels, name).map_or_else(
                    || json!({"name": name, "color": "888888"}),
                    |i| repo_labels[i].clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let query_param = |key: &str| {
        query
            .split('&')
            .find_map(|kv| kv.strip_prefix(&format!("{key}=")))
            .map(percent_decode)
    };
    match (method, parts.as_slice()) {
        ("GET", [""]) => (
            200,
            ReplyBody::Json(
                json!({"default_branch": "main", "html_url": format!("https://example.com/{REPO}")}),
            ),
        ),
        ("POST", ["milestones"]) => {
            let n = state.milestones.len() + 1;
            let made = json!({"number":n,"title":body["title"],"description":body["description"],"due_on":body["due_on"],"state":"open","open_issues":0,"closed_issues":0,"html_url":format!("https://example.com/{REPO}/milestone/{n}")});
            state.milestones.push(made.clone());
            (201, ReplyBody::Json(made))
        }
        ("GET", ["milestones"]) => {
            let list = state
                .lagging
                .as_ref()
                .map_or(&state.milestones, |l| &l.milestones)
                .clone();
            (200, ReplyBody::Json(Value::Array(list)))
        }
        ("GET", ["milestones", n]) => match number(n).and_then(|n| at(&state.milestones, n)) {
            Some(i) => (200, ReplyBody::Json(state.milestones[i].clone())),
            None => missing,
        },
        ("PATCH", ["milestones", n]) => match number(n).and_then(|n| at(&state.milestones, n)) {
            Some(i) => {
                if let Some(t) = body.get("title") {
                    state.milestones[i]["title"] = t.clone();
                }
                if let Some(d) = body.get("description") {
                    state.milestones[i]["description"] = d.clone();
                }
                if let Some(due) = body.get("due_on") {
                    state.milestones[i]["due_on"] = due.clone();
                }
                (200, ReplyBody::Json(state.milestones[i].clone()))
            }
            None => missing,
        },
        ("GET", ["labels"]) => {
            let list = state
                .lagging
                .as_ref()
                .map_or(&state.labels, |l| &l.labels)
                .clone();
            (200, ReplyBody::Json(Value::Array(list)))
        }
        ("POST", ["labels"]) => {
            let name = body["name"].as_str().unwrap_or("");
            if label_at(&state.labels, name).is_some() {
                return (
                    422,
                    ReplyBody::Json(json!({"message": "Validation Failed"})),
                );
            }
            state.next_label_id += 1;
            let made = json!({
                "name": name,
                "color": body["color"].as_str().unwrap_or("888888"),
                "description": body.get("description").cloned().unwrap_or(Value::Null),
                "id": state.next_label_id,
            });
            state.labels.push(made.clone());
            (201, ReplyBody::Json(made))
        }
        ("GET", ["labels", raw]) => {
            let name = percent_decode(raw);
            match label_at(&state.labels, &name) {
                Some(i) => (200, ReplyBody::Json(state.labels[i].clone())),
                None => missing,
            }
        }
        ("PATCH", ["labels", raw]) => {
            let name = percent_decode(raw);
            let Some(i) = label_at(&state.labels, &name) else {
                return missing;
            };
            let id = state.labels[i]["id"].as_u64().unwrap_or(0);
            if let Some(next) = body.get("new_name").and_then(Value::as_str) {
                if state.labels.iter().any(|l| {
                    l["id"].as_u64() != Some(id)
                        && l["name"]
                            .as_str()
                            .is_some_and(|n| n.eq_ignore_ascii_case(next))
                }) {
                    return (
                        422,
                        ReplyBody::Json(json!({"message": "Validation Failed"})),
                    );
                }
                state.labels[i]["name"] = json!(next);
            }
            if let Some(color) = body.get("color").and_then(Value::as_str) {
                state.labels[i]["color"] = json!(color);
            }
            let updated_name = state.labels[i]["name"].as_str().unwrap_or("").to_string();
            let updated_color = state.labels[i]["color"]
                .as_str()
                .unwrap_or("888888")
                .to_string();
            for issue in &mut state.issues {
                if let Some(arr) = issue["labels"].as_array_mut() {
                    for l in arr.iter_mut() {
                        if l["id"] == id {
                            l["name"] = json!(updated_name);
                            l["color"] = json!(updated_color);
                        }
                    }
                }
            }
            (200, ReplyBody::Json(state.labels[i].clone()))
        }
        ("DELETE", ["labels", raw]) => {
            let name = percent_decode(raw);
            let Some(i) = label_at(&state.labels, &name) else {
                return missing;
            };
            let removed = state.labels.remove(i);
            for issue in &mut state.issues {
                if let Some(arr) = issue["labels"].as_array_mut() {
                    arr.retain(|l| l["id"] != removed["id"]);
                }
            }
            (204, ReplyBody::Empty)
        }
        ("POST", ["issues", "21", "dependencies", "blocked_by"]) => {
            if body != &json!({"issue_id":707}) {
                return missing;
            }
            if state.refuse_link {
                return (
                    422,
                    ReplyBody::Json(json!({"message":"cannot link this blocker"})),
                );
            }
            state.linked = true;
            state.lose = state.lose_link;
            (201, ReplyBody::Json(json!({"number":7})))
        }
        ("GET", ["issues", "21", "dependencies", "blocked_by"])
            if state.linked || state.refuse_link =>
        {
            let repo = if state.linked { REPO } else { "klatch/watch" };
            (
                200,
                ReplyBody::Json(
                    json!([{"number":7,"repository_url":format!("https://example.com/repos/{repo}")}]),
                ),
            )
        }
        ("GET", ["issues", _, "dependencies", "blocked_by"]) => (
            200,
            ReplyBody::Json(json!([
                {"number": 2, "repository_url": format!("https://api.github.com/repos/{REPO}")},
                {"number": 4, "repository_url": "https://api.github.com/repos/klatch/watch"},
            ])),
        ),
        ("GET", ["branches"]) => {
            let list: Vec<Value> = state
                .branches
                .iter()
                .map(|(name, sha)| json!({"name": name, "commit": {"sha": sha}}))
                .collect();
            (200, ReplyBody::Json(Value::Array(list)))
        }
        ("GET", ["issues"]) => {
            let wanted = if query.contains("state=closed") {
                "closed"
            } else if query.contains("state=all") {
                ""
            } else {
                "open"
            };
            let creator = query.split('&').find_map(|kv| kv.strip_prefix("creator="));
            let issues = state.lagging.as_ref().map_or(&state.issues, |l| &l.issues);
            let list = issues
                .iter()
                .filter(|i| wanted.is_empty() || i["state"] == wanted)
                .filter(|i| creator.is_none_or(|c| i["user"]["login"] == c))
                .cloned()
                .collect();
            (200, ReplyBody::Json(Value::Array(list)))
        }
        ("GET", ["issues", n]) => match number(n).and_then(|n| at(&state.issues, n)) {
            Some(i) => (200, ReplyBody::Json(state.issues[i].clone())),
            None => missing,
        },
        ("GET", ["pulls"]) => (
            200,
            ReplyBody::Json(Value::Array(
                state
                    .lagging
                    .as_ref()
                    .map_or(&state.pulls, |l| &l.pulls)
                    .clone(),
            )),
        ),
        ("GET", ["pulls", n]) => match number(n).and_then(|n| at(&state.pulls, n)) {
            Some(i) => (200, ReplyBody::Json(state.pulls[i].clone())),
            None => missing,
        },
        ("GET", ["commits", sha, "check-runs"]) => {
            let runs = match *sha {
                "aaa" => json!([
                    run(1, "test", "completed", Some("failure"), &job_url(JOB)),
                    run(
                        2,
                        "lint",
                        "completed",
                        Some("success"),
                        "https://example.com/runs/2"
                    ),
                    run(
                        5,
                        "docs",
                        "completed",
                        Some("failure"),
                        "https://ci.example.com/builds/9"
                    )
                ]),
                "ccc" if state.ccc_failed => json!([run(
                    6,
                    "test",
                    "completed",
                    Some("failure"),
                    &job_url(LATER_JOB)
                )]),
                "ccc" => json!([run(
                    3,
                    "test",
                    "in_progress",
                    None,
                    "https://example.com/runs/3"
                )]),
                _ => json!([run(
                    4,
                    "test",
                    "completed",
                    Some("success"),
                    "https://example.com/runs/4"
                )]),
            };
            (
                200,
                ReplyBody::Json(json!({"total_count": 1, "check_runs": runs})),
            )
        }
        ("GET", ["pulls", n, "files"]) if number(n).is_some() => (
            200,
            ReplyBody::Json(json!([
                {"filename": "src/boots.rs", "status": "modified", "additions": 110, "deletions": 7,
                 "changes": 117, "patch": "@@ -1 +1 @@\n-leak\n+dry"},
                {"filename": "assets/boot.png", "status": "added", "additions": 10, "deletions": 0,
                 "changes": 10}
            ])),
        ),
        ("GET", ["pulls", n, "commits"]) if number(n).is_some() => (
            200,
            ReplyBody::Json(json!([{"sha": "aaa", "author": {"login": "carrot"},
                    "commit": {"message": "Dry boots", "author": {"name": "Carrot", "date": "2026-11-23T12:00:00Z"}}}])),
        ),
        ("GET", ["pulls", n, "reviews"]) if number(n).is_some() => (
            200,
            ReplyBody::Json(
                json!([{"id": 31, "user": {"login": "vimes"}, "state": "CHANGES_REQUESTED",
                    "body": "Still damp.", "submitted_at": "2026-11-23T12:30:00Z", "commit_id": "aaa",
                    "html_url": format!("https://example.com/{REPO}/pull/10#review-31")}]),
            ),
        ),
        ("GET", ["pulls", n, "comments"]) if number(n).is_some() => (
            200,
            ReplyBody::Json(
                json!([{"id": 41, "user": {"login": "vimes"}, "body": "This sole.", "path": "src/boots.rs",
                    "line": 1, "original_line": 1, "side": "RIGHT", "commit_id": "aaa",
                    "created_at": "2026-11-23T12:31:00Z", "updated_at": "2026-11-23T12:31:00Z",
                    "html_url": format!("https://example.com/{REPO}/pull/10#discussion_r41")}]),
            ),
        ),
        ("GET", ["issues", n, "comments"]) if number(n).is_some() => (
            200,
            ReplyBody::Json(
                json!([{"id": 51, "user": {"login": "nobby"}, "body": "Can I have the old ones?",
                    "created_at": "2026-11-23T12:40:00Z", "updated_at": "2026-11-23T12:40:00Z",
                    "html_url": format!("https://example.com/{REPO}/pull/10#issuecomment-51")}]),
            ),
        ),
        ("GET", ["compare", range]) if range.starts_with("main...") => (
            200,
            ReplyBody::Json(
                json!({"ahead_by": 1, "behind_by": 3, "status": "diverged", "commits": []}),
            ),
        ),
        ("GET", ["actions", "jobs", j]) if number(j).is_some() => (
            200,
            ReplyBody::Json(json!({"id": number(j), "steps": [
                {"number": 1, "name": "build", "conclusion": "success",
                 "started_at": "2026-11-23T13:00:00Z", "completed_at": "2026-11-23T13:00:59Z"},
                {"number": 2, "name": "test", "conclusion": "failure",
                 "started_at": "2026-11-23T13:01:00Z", "completed_at": "2026-11-23T13:01:59Z"}]})),
        ),
        ("GET", ["actions", "jobs", j, "logs"]) if number(j).is_some() => {
            (200, ReplyBody::Json(json!(job_log())))
        }
        ("POST", ["issues"]) => {
            let n = state
                .issues
                .iter()
                .filter_map(|i| i["number"].as_u64())
                .max()
                .unwrap_or(0)
                .max(20)
                + 1;
            let mut made = issue(n, body["title"].as_str().unwrap_or(""), "open", None);
            made["body"] = body["body"].clone();
            made["created_at"] = json!(iso(now_ms()));
            made["labels"] = json!(requested_labels(&state.labels));
            made["milestone"] = body["milestone"]
                .as_u64()
                .map_or(Value::Null, |m| json!({"number": m}));
            state.issues.push(made.clone());
            (201, ReplyBody::Json(made))
        }
        ("PUT", ["issues", n, "labels"]) => match number(n).and_then(|n| at(&state.issues, n)) {
            Some(i) => {
                let labels = requested_labels(&state.labels);
                state.issues[i]["labels"] = json!(labels);
                (200, ReplyBody::Json(json!(labels)))
            }
            None => missing,
        },
        ("PATCH", ["issues", n]) => match number(n).and_then(|n| at(&state.issues, n)) {
            Some(i) => {
                if let Some(m) = body.get("milestone") {
                    state.issues[i]["milestone"] =
                        m.as_u64().map_or(Value::Null, |m| json!({"number": m}));
                }
                if let Some(t) = body.get("title") {
                    state.issues[i]["title"] = t.clone();
                }
                if let Some(b) = body.get("body") {
                    state.issues[i]["body"] = b.clone();
                }
                state.issues[i]["updated_at"] = json!(iso(now_ms()));
                (200, ReplyBody::Json(state.issues[i].clone()))
            }
            None => missing,
        },
        ("PUT", ["pulls", n, "merge"]) => match number(n).and_then(|n| at(&state.pulls, n)) {
            Some(i) if state.pulls[i]["merged"] == true || state.pulls[i]["state"] != "open" => (
                405,
                ReplyBody::Json(json!({"message": "Pull Request is not mergeable"})),
            ),
            Some(i) => {
                let p = &mut state.pulls[i];
                p["merged"] = json!(true);
                p["state"] = json!("closed");
                p["merged_at"] = json!(iso(now_ms()));
                p["merge_commit_sha"] = json!("m3rg3d");
                (
                    200,
                    ReplyBody::Json(
                        json!({"sha": "m3rg3d", "merged": true, "message": "Pull Request successfully merged"}),
                    ),
                )
            }
            None => missing,
        },
        ("GET", ["git", "ref", "heads", tail @ ..]) if !tail.is_empty() => {
            let branch = tail
                .iter()
                .map(|p| percent_decode(p))
                .collect::<Vec<_>>()
                .join("/");
            match state.branches.get(&branch) {
                Some(sha) => (
                    200,
                    ReplyBody::Json(json!({
                        "ref": format!("refs/heads/{branch}"),
                        "object": {"sha": sha}
                    })),
                ),
                None => missing,
            }
        }
        ("POST", ["git", "blobs"]) => {
            let Some(encoded) = body["content"].as_str() else {
                return (422, ReplyBody::Json(json!({"message": "missing content"})));
            };
            let Some(bytes) = decode_b64(encoded) else {
                return (422, ReplyBody::Json(json!({"message": "invalid base64"})));
            };
            state.next_git_id += 1;
            let sha = format!("blob-{:06}", state.next_git_id);
            state.blobs.insert(sha.clone(), bytes);
            (201, ReplyBody::Json(json!({"sha": sha})))
        }
        ("POST", ["git", "trees"]) => {
            let mut entries = BTreeMap::new();
            for item in body["tree"].as_array().into_iter().flatten() {
                let Some(p) = item["path"].as_str() else {
                    continue;
                };
                if let Some(blob_sha) = item["sha"].as_str()
                    && let Some(bytes) = state.blobs.get(blob_sha)
                {
                    entries.insert(p.to_string(), bytes.clone());
                }
            }
            state.next_git_id += 1;
            let sha = format!("tree-{:06}", state.next_git_id);
            state.trees.insert(sha.clone(), entries);
            (201, ReplyBody::Json(json!({"sha": sha})))
        }
        ("POST", ["git", "commits"]) => {
            let Some(tree_sha) = body["tree"].as_str() else {
                return (422, ReplyBody::Json(json!({"message": "missing tree"})));
            };
            if body["parents"].as_array().is_some_and(|p| !p.is_empty()) {
                return (
                    422,
                    ReplyBody::Json(json!({"message": "expected orphan commit"})),
                );
            }
            let Some(tree) = state.trees.get(tree_sha).cloned() else {
                return (422, ReplyBody::Json(json!({"message": "unknown tree"})));
            };
            state.next_git_id += 1;
            let sha = format!("commit-{:06}", state.next_git_id);
            state.commits.insert(sha.clone(), tree);
            (201, ReplyBody::Json(json!({"sha": sha})))
        }
        ("POST", ["git", "refs"]) => {
            let Some(branch) = body["ref"]
                .as_str()
                .and_then(|r| r.strip_prefix("refs/heads/"))
            else {
                return (422, ReplyBody::Json(json!({"message": "invalid ref"})));
            };
            if std::mem::take(&mut state.race_ref_once) {
                state
                    .branches
                    .insert(branch.to_string(), "raced-head".into());
                return (
                    422,
                    ReplyBody::Json(json!({"message": "Reference already exists"})),
                );
            }
            if state.branches.contains_key(branch) {
                return (
                    422,
                    ReplyBody::Json(json!({"message": "Reference already exists"})),
                );
            }
            let Some(commit_sha) = body["sha"].as_str() else {
                return (422, ReplyBody::Json(json!({"message": "missing sha"})));
            };
            let Some(tree) = state.commits.get(commit_sha).cloned() else {
                return (422, ReplyBody::Json(json!({"message": "unknown commit"})));
            };
            state
                .branches
                .insert(branch.to_string(), commit_sha.to_string());
            for (file_path, bytes) in tree {
                state.files.insert((branch.to_string(), file_path), bytes);
            }
            (
                201,
                ReplyBody::Json(
                    json!({"ref": format!("refs/heads/{branch}"), "object": {"sha": commit_sha}}),
                ),
            )
        }
        ("PUT", ["contents", tail @ ..]) if !tail.is_empty() => {
            let file_path = tail
                .iter()
                .map(|p| percent_decode(p))
                .collect::<Vec<_>>()
                .join("/");
            let Some(branch) = body["branch"].as_str() else {
                return (422, ReplyBody::Json(json!({"message": "missing branch"})));
            };
            if !state.branches.contains_key(branch) {
                return (404, ReplyBody::Json(json!({"message": "Branch not found"})));
            }
            if std::mem::take(&mut state.conflict_put_once) {
                return (409, ReplyBody::Json(json!({"message": "Conflict"})));
            }
            let key = (branch.to_string(), file_path.clone());
            if state.files.contains_key(&key) {
                assert!(body.get("sha").is_none(), "image PUT is create-only");
                return (
                    422,
                    ReplyBody::Json(json!({
                        "message": "Invalid request.\n\n\"sha\" wasn't supplied."
                    })),
                );
            }
            let Some(encoded) = body["content"].as_str() else {
                return (422, ReplyBody::Json(json!({"message": "missing content"})));
            };
            let Some(bytes) = decode_b64(encoded) else {
                return (422, ReplyBody::Json(json!({"message": "invalid base64"})));
            };
            state.next_git_id += 1;
            let sha = format!("put-{:06}", state.next_git_id);
            state.files.insert(key, bytes);
            state.branches.insert(branch.to_string(), sha.clone());
            (
                201,
                ReplyBody::Json(json!({"content": {"path": file_path}, "commit": {"sha": sha}})),
            )
        }
        ("GET", ["contents", tail @ ..]) if !tail.is_empty() => {
            let file_path = tail
                .iter()
                .map(|p| percent_decode(p))
                .collect::<Vec<_>>()
                .join("/");
            let branch = query_param("ref").unwrap_or_else(|| "main".into());
            if std::mem::take(&mut state.contents_miss_once) {
                return missing;
            }
            let Some(bytes) = state.files.get(&(branch, file_path)).cloned() else {
                return missing;
            };
            if accept.contains("raw") {
                (200, ReplyBody::Raw(bytes))
            } else {
                (200, ReplyBody::Json(json!({"size": bytes.len()})))
            }
        }
        _ => missing,
    }
}

impl Harness for Stand {
    fn repo(&self) -> String {
        REPO.into()
    }

    fn issue(&self) -> u64 {
        1
    }

    fn milestone(&self) -> u64 {
        1
    }

    fn pull(&self) -> u64 {
        12
    }

    fn lose_next_answer(&mut self) {
        self.state.lock().expect("state").lose = true;
    }

    fn writes(&self) -> usize {
        Stand::writes(self).len()
    }
}

#[test]
fn passes_the_mirror_contract_on_a_stand_in() {
    for (lost, refused) in [(false, false), (true, false), (false, true)] {
        let stand = Stand::new();
        {
            let mut state = stand.state.lock().unwrap();
            state.lose = lost;
            state.lose_link = lost;
            state.refuse_link = refused;
            let mut blocker = issue(7, "Mend the grate", "open", None);
            blocker["id"] = json!(707);
            state.issues.push(blocker);
        }
        contract::issue_write(Arc::new(stand.github()), REPO, lost, refused).unwrap();
        let seen = stand.seen();
        let count = |method: &str, suffix: &str| {
            seen.iter()
                .filter(|s| {
                    s.method == method && s.path.split('?').next().unwrap().ends_with(suffix)
                })
                .count()
        };
        assert_eq!(count("POST", "/issues"), 1, "{seen:?}");
        assert_eq!(count("GET", "/issues/7"), 1, "{seen:?}");
        assert_eq!(
            count("POST", "/issues/21/dependencies/blocked_by"),
            1,
            "{seen:?}"
        );
        assert_eq!(
            count("GET", "/issues/21/dependencies/blocked_by"),
            usize::from(lost || refused),
            "{seen:?}"
        );
        assert_eq!(stand.state.lock().unwrap().linked, !refused);
    }
    let mut stand = Stand::new();
    let github = Arc::new(stand.github());
    assert_eq!(contract::check(github.clone(), &mut stand), Ok(()));
    assert_eq!(
        stand
            .writes()
            .iter()
            .filter(|s| s.method == "POST" && s.path.ends_with("/milestones"))
            .count(),
        2
    );
    let ctx = WriteContext {
        id: "parade-issue".into(),
        image_branch: None,
    };
    let ask = |name: &str| Write::Issue {
        depends_on: Vec::new(),
        workflow: None,
        title: "Polish boots".into(),
        body: String::new(),
        labels: vec![],
        milestone: None,
        milestone_name: Some(name.into()),
    };
    let before = stand.seen().len();
    wait(github.write(REPO, &ask("Watch parade ok"), &ctx)).unwrap();
    let seen = stand.seen();
    assert_eq!(seen.len() - before, 2);
    assert!(seen[before].path.contains("/milestones?state=all"));
    assert_eq!(seen[before + 1].method, "POST");
    {
        let state = stand.state.lock().unwrap();
        let parade = state
            .milestones
            .iter()
            .find(|m| m["title"] == "Watch parade ok")
            .unwrap();
        assert_eq!(
            state.issues.last().unwrap()["milestone"]["number"],
            parade["number"]
        );
    }
    let failure = wait(github.write(REPO, &ask("Missing"), &ctx)).unwrap_err();
    assert_eq!(failure.after, After::Refused);
    assert_eq!(stand.seen().len(), seen.len() + 1);
}

#[test]
fn the_state_has_the_cache_files_shape() {
    let stand = Stand::new();
    let state = wait(stand.github().state(REPO)).expect("a state");
    assert_eq!(state["repo"], REPO);
    assert_eq!(state["url"], format!("https://example.com/{REPO}"));
    assert_eq!(state["default_branch"], "main");
    assert_eq!(state["following"], false);
    assert_eq!(
        state["branches"],
        json!({"main": "mmm", "misc": "ccc", "vimes-boots": "aaa"})
    );
    assert_eq!(
        state["milestones"],
        json!([{"number": 1, "title": "Night Watch", "state": "open", "description": "",
                "due_on": null, "open": 1, "closed": 1,
                "url": format!("https://example.com/{REPO}/milestone/1")}])
    );
    assert_eq!(
        state["labels"],
        json!([{"name": "area: boots", "color": "#d94fb0", "description": "", "id": 7}])
    );
    let issues = state["issues"].as_array().expect("issues");
    assert_eq!(issues.len(), 1, "{issues:?}");
    let one = &issues[0];
    assert_eq!(one["number"], 1);
    assert_eq!(one["depends"], json!([2]));
    assert_eq!(one["related"], json!([3]));
    assert_eq!(one["milestone"], 1);
    assert_eq!(
        one["labels"],
        json!([{"name": "area: boots", "color": "#d94fb0"}])
    );
    assert_eq!(one["assignees"], json!(["vimes"]));
    assert_eq!(one["linked_branches"], json!(["misc"]));
    let closed = state["closed"].as_array().expect("closed");
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(closed[0]["number"], 3);
    assert_eq!(closed[0]["state"], "closed");
    assert!(closed[0]["closed_at"].is_string());
    let pulls = state["pulls"].as_array().expect("pulls");
    let numbers: Vec<&Value> = pulls.iter().map(|p| &p["number"]).collect();
    assert_eq!(numbers, [12, 10]);
    let linked = &pulls[0];
    assert_eq!(linked["issue"], 1);
    assert_eq!(linked["merge_state"], "clean");
    assert_eq!(linked["checks"], "running");
    assert_eq!(linked["failed_checks"], json!([]));
    let unlinked = &pulls[1];
    assert_eq!(unlinked["issue"], Value::Null);
    assert_eq!(unlinked["merge_state"], "clean");
    assert_eq!(unlinked["checks"], "failed");
    for (field, value) in [
        ("additions", json!(120)),
        ("deletions", json!(7)),
        ("changed_files", json!(2)),
        ("commits", json!(3)),
        ("comments", json!(1)),
        ("review_comments", json!(4)),
        ("mergeable_state", json!("behind")),
    ] {
        assert_eq!(unlinked[field], value, "{field}");
    }
    let checks = state["checks"].as_object().expect("checks");
    assert_eq!(
        checks.keys().map(String::as_str).collect::<Vec<_>>(),
        ["aaa", "ccc", "mmm"]
    );
    assert_eq!(
        state["checks"]["ccc"],
        json!({"branch": "misc", "runs": [{"id": 3, "name": "test", "status": "in_progress",
            "conclusion": null, "started_at": "2026-11-23T13:00:00Z", "completed_at": null,
            "html_url": "https://example.com/runs/3"}]})
    );
    let test = &state["checks"]["aaa"]["runs"][0];
    assert_eq!(test["started_at"], "2026-11-23T13:00:00Z");
    assert_eq!(test["completed_at"], "2026-11-23T13:02:00Z");
    assert_eq!(test["html_url"], job_url(JOB));
}

#[test]
fn every_open_pull_request_is_read_and_a_second_read_is_all_304() {
    let stand = Stand::new();
    let github = stand.github();
    wait(github.state(REPO)).expect("a state");
    let paths: Vec<String> = stand.seen().into_iter().map(|s| s.path).collect();
    for path in [
        "pulls/10",
        "pulls/12",
        "commits/aaa/check-runs",
        "commits/ccc/check-runs",
    ] {
        assert!(
            paths
                .iter()
                .any(|p| p.starts_with(&format!("/repos/{REPO}/{path}"))),
            "{path} not read: {paths:?}"
        );
    }
    let first = stand.seen().len();
    wait(github.slot(REPO).lock()).stale = true;
    wait(github.state(REPO)).expect("a state");
    let again = stand.since(first);
    assert!(!again.is_empty());
    assert!(
        again.iter().all(|s| s.method == "GET" && s.status == 304),
        "{again:?}"
    );
}

#[test]
fn an_unchanged_repository_stays_all_304_at_the_stores_bound() {
    let stand = Stand::new();
    let measure = stand.github();
    wait(measure.state(REPO)).expect("a state");
    let rows = measure.api().expect("api").take_kept().len();
    let github = stand.keeping(rows);
    wait(github.state(REPO)).expect("a state");
    for _ in 0..2 {
        let from = stand.seen().len();
        wait(github.slot(REPO).lock()).stale = true;
        wait(github.state(REPO)).expect("a state");
        assert!(
            stand.since(from).iter().all(|s| s.status == 304),
            "{:?}",
            stand.since(from)
        );
    }
    stand.push_to_10("ddd");
    wait(github.slot(REPO).lock()).stale = true;
    wait(github.state(REPO)).expect("a state");
    let api = github.api().expect("api");
    let changed = api.take_kept();
    let row = |sha: &str| {
        changed
            .iter()
            .find(|(u, _)| u.contains(&format!("/commits/{sha}/check-runs")))
            .map(|(_, body)| body.is_some())
    };
    assert_eq!(row("ddd"), Some(true), "the new head's checks are kept");
    assert_eq!(row("aaa"), Some(false), "the old head's checks are dropped");
    let from = stand.seen().len();
    wait(github.slot(REPO).lock()).stale = true;
    wait(github.state(REPO)).expect("a state");
    assert!(
        stand.since(from).iter().all(|s| s.status == 304),
        "a row in use was pushed out: {:?}",
        stand.since(from)
    );
}

/// The paths of `seen`, without the repository's prefix.
fn paths(seen: &[Seen]) -> Vec<String> {
    seen.iter()
        .map(|s| {
            s.path
                .strip_prefix(&format!("/repos/{REPO}/"))
                .unwrap_or(&s.path)
                .to_string()
        })
        .collect()
}

#[test]
fn a_pull_request_page_is_read_once_per_head() {
    let stand = Stand::new();
    let github = stand.github();
    wait(github.state(REPO)).expect("a state");
    let from = stand.seen().len();
    let page = wait(github.pull(REPO, 10, "aaa")).expect("a page");
    let mut read = paths(&stand.since(from));
    read.sort();
    assert_eq!(
        read,
        [
            format!("actions/jobs/{JOB}"),
            format!("actions/jobs/{JOB}/logs"),
            "commits/aaa/check-runs?per_page=100".into(),
            "compare/main...aaa?per_page=1".into(),
            "issues/10/comments?per_page=100".into(),
            "pulls/10".into(),
            "pulls/10/comments?per_page=100".into(),
            "pulls/10/commits?per_page=100".into(),
            "pulls/10/files?per_page=100".into(),
            "pulls/10/reviews?per_page=100".into(),
        ]
    );
    assert_eq!(page["sha"], "aaa");
    assert_eq!(page["base"], "main");
    for key in ["title", "url", "branch", "author", "created_at", "body"] {
        assert!(
            page[key].is_string(),
            "the page carries the pull request's {key}"
        );
    }
    let runs = page["checks"].as_array().expect("every check run");
    assert!(runs.len() >= 2, "{runs:?}");
    assert!(runs.iter().all(|r| r["name"].is_string()), "{runs:?}");
    assert_eq!(page["changed_files"], 2);
    assert_eq!(page["files"][0]["patch"], "@@ -1 +1 @@\n-leak\n+dry");
    assert_eq!(
        page["files"][1]["patch"],
        Value::Null,
        "no patch for a binary"
    );
    assert_eq!(page["commits"][0]["message"], "Dry boots");
    assert_eq!(page["reviews"][0]["state"], "CHANGES_REQUESTED");
    assert_eq!(page["review_comments"][0]["path"], "src/boots.rs");
    assert_eq!(page["comments"][0]["author"], "nobby");
    assert_eq!(
        page["compare"],
        json!({"ahead_by": 1, "behind_by": 3, "status": "diverged"})
    );
    let failed = page["failed"].as_array().expect("failed");
    assert_eq!(failed.len(), 2);
    assert_eq!(failed[0]["job"], JOB);
    assert_eq!(failed[1]["name"], "docs");
    assert_eq!(failed[1]["lines"], json!([]));
    assert!(
        failed[1]["why"].is_string(),
        "a check outside Actions has no log"
    );

    let from = stand.seen().len();
    assert_eq!(wait(github.pull(REPO, 10, "aaa")), Ok(page.clone()));
    assert_eq!(stand.since(from).len(), 0, "a second ask sends nothing");

    stand.push_to_10("ddd");
    wait(github.slot(REPO).lock()).stale = true;
    wait(github.state(REPO)).expect("a state");
    assert!(
        github.pages().get(REPO, 10).is_none(),
        "the old head's page is dropped"
    );
    let from = stand.seen().len();
    let moved = wait(github.pull(REPO, 10, "ddd")).expect("a page");
    assert_eq!(moved["sha"], "ddd");
    assert!(
        paths(&stand.since(from)).contains(&"pulls/10/files?per_page=100".to_string()),
        "the new head is read again"
    );
    let refused = wait(github.pull(REPO, 10, "aaa")).expect_err("an old head");
    assert_eq!(refused.after, After::Refused);
    assert!(refused.why.contains("now ddd"), "{}", refused.why);
}

#[test]
fn a_page_reads_only_its_checks_again_when_they_change() {
    let stand = Stand::new();
    let github = stand.github();
    wait(github.state(REPO)).expect("a state");
    let first = wait(github.pull(REPO, 12, "ccc")).expect("a page");
    assert_eq!(first["failed"], json!([]));
    stand.state.lock().expect("state").ccc_failed = true;
    wait(github.slot(REPO).lock()).stale = true;
    wait(github.state(REPO)).expect("a state");
    let from = stand.seen().len();
    let again = wait(github.pull(REPO, 12, "ccc")).expect("a page");
    let mut read = paths(&stand.since(from));
    read.sort();
    assert_eq!(
        read,
        [
            format!("actions/jobs/{LATER_JOB}"),
            format!("actions/jobs/{LATER_JOB}/logs"),
            "commits/ccc/check-runs?per_page=100".into(),
        ]
    );
    assert_eq!(again["failed"][0]["job"], LATER_JOB);
    assert_eq!(
        again["failed"][0]["lines"].as_array().map(Vec::len),
        Some(40)
    );
    assert_eq!(again["files"], first["files"]);
    let from = stand.seen().len();
    wait(github.pull(REPO, 12, "ccc")).expect("a page");
    assert_eq!(stand.since(from).len(), 0, "nothing changed since");
}

#[test]
fn a_failed_check_gives_its_failing_lines() {
    let stand = Stand::new();
    let github = stand.github();
    let page = wait(github.pull(REPO, 10, "aaa")).expect("a page");
    let lines: Vec<&str> = page["failed"][0]["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(lines.len(), 40);
    assert_eq!(
        lines.last().copied(),
        Some("test bell_58 failed"),
        "the runner's closing error is passed over to the failure before it"
    );
    assert!(
        lines[..39].iter().all(|l| l.starts_with("test bell_")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains("compiled")),
        "no line of the passing step"
    );
    assert!(
        job_log().lines().count() > 150,
        "the log is longer than what is kept"
    );
}

#[test]
fn a_state_asked_again_within_a_minute_reads_nothing_and_a_write_reads_again() {
    let stand = Stand::new();
    let writer = stand.github();
    let follower = stand.github();
    wait(writer.state(REPO)).expect("writer state");
    wait(follower.state(REPO)).expect("follower primed");
    let first = stand.seen().len();
    wait(writer.state(REPO)).expect("writer warm");
    wait(follower.state(REPO)).expect("follower warm");
    assert_eq!(stand.seen().len(), first, "read again within a minute");

    let made = wait(writer.write(
        REPO,
        &Write::Labels {
            issue: 1,
            labels: vec!["area: roof".into()],
        },
        &WriteContext {
            id: "w-labels".into(),
            image_branch: None,
        },
    ))
    .expect("labels set");
    assert_eq!(
        made,
        Written::Labels {
            issue: 1,
            labels: vec!["area: roof".into()]
        }
    );
    let state = wait(writer.state(REPO)).expect("a state");
    assert_eq!(state["issues"][0]["labels"][0]["name"], "area: roof");
    let again: Vec<Seen> = stand.seen().into_iter().skip(first + 1).collect();
    assert!(again.iter().any(|s| s.status == 304), "{again:?}");

    let rename_done = wait(writer.write(
        REPO,
        &Write::Label {
            action: LabelAction::Rename,
            name: "area: boots".into(),
            label_id: Some(7),
            new_name: Some("area: soles".into()),
            color: None,
        },
        &WriteContext {
            id: "w-rename".into(),
            image_branch: None,
        },
    ))
    .expect("renamed");
    let recent = vec![RecentWrite {
        id: "w-rename".into(),
        finished_ms: now_ms(),
        done: rename_done,
    }];
    let before_writer = stand.seen().len();
    let writer_state = wait(writer.state_with(REPO, &recent)).expect("writer refreshed once");
    assert!(
        writer_state["labels"]
            .as_array()
            .expect("labels")
            .iter()
            .any(|l| l["id"] == 7 && l["name"] == "area: soles")
    );
    assert!(stand.since(before_writer).iter().any(|s| s.status == 304));
    let after_writer = stand.seen().len();
    wait(writer.state_with(REPO, &recent)).expect("writer warm again");
    assert_eq!(
        stand.seen().len(),
        after_writer,
        "writer sends nothing on next warm read"
    );

    let before_follower = stand.seen().len();
    let follower_state = wait(follower.state_with(REPO, &recent)).expect("follower refreshed");
    assert!(
        follower_state["labels"]
            .as_array()
            .expect("labels")
            .iter()
            .any(|l| l["id"] == 7 && l["name"] == "area: soles")
    );
    assert!(
        stand.since(before_follower).iter().any(|s| s.status == 304),
        "follower refreshed with ETags once after observing outcome"
    );
    let after_follower = stand.seen().len();
    wait(follower.state_with(REPO, &recent)).expect("follower warm");
    assert_eq!(
        stand.seen().len(),
        after_follower,
        "follower sends nothing on next warm read"
    );
}

#[test]
fn an_issue_made_by_another_user_or_before_the_write_is_not_found() {
    let stand = Stand::new();
    let github = stand.github();
    let ctx = WriteContext::default();
    let old = Write::Issue {
        depends_on: Vec::new(),
        workflow: None,
        milestone_name: None,
        title: "Sam Vimes's boots let the rain in".into(),
        body: "Depends on #2\nRelated: #3".into(),
        labels: Vec::new(),
        milestone: None,
    };
    assert_eq!(wait(github.find(REPO, &old, now_ms(), &ctx)), Ok(None));
    let merge = Write::Merge {
        pull: 10,
        method: None,
        sha: None,
    };
    assert_eq!(wait(github.find(REPO, &merge, 0, &ctx)), Ok(None));
}

#[test]
fn a_refused_merge_and_a_missing_issue_fail_for_good() {
    let stand = Stand::new();
    let github = stand.github();
    let ctx = WriteContext::default();
    let merge = Write::Merge {
        pull: 11,
        method: None,
        sha: None,
    };
    let refused = wait(github.write(REPO, &merge, &ctx)).expect_err("refused");
    assert_eq!(refused.after, After::Refused);
    assert_eq!(refused.status, Some(405));
    assert_eq!(refused.why, "Pull Request is not mergeable");
    let gone = Write::Move {
        issue: 99,
        milestone: Some(1),
    };
    assert_eq!(
        wait(github.write(REPO, &gone, &ctx))
            .expect_err("missing")
            .after,
        After::Refused
    );
    let pr_edit = Write::IssueEdit {
        issue: 2,
        title: Some("Not an issue".into()),
        body: None,
    };
    let pr_refused = wait(github.write(REPO, &pr_edit, &ctx)).expect_err("pr refused");
    assert_eq!(pr_refused.after, After::Refused);
    assert!(
        pr_refused.why.contains("pull request"),
        "{}",
        pr_refused.why
    );
    let wrong_id = Write::Label {
        action: LabelAction::Rename,
        name: "area: boots".into(),
        label_id: Some(999),
        new_name: Some("area: wrong".into()),
        color: None,
    };
    let id_refused = wait(github.write(REPO, &wrong_id, &ctx)).expect_err("id mismatch");
    assert_eq!(id_refused.after, After::Refused);
    assert_eq!(id_refused.status, Some(409));
}

#[test]
fn times_are_written_as_github_writes_them() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(1_796_201_009_852), "2026-12-02T08:43:29Z");
    assert_eq!(iso(951_782_400_000), "2000-02-29T00:00:00Z");
}

impl Stand {
    /// Has the lists answer with what they hold now until [`Stand::catch_up`].
    fn lag(&self) {
        let mut s = self.state.lock().expect("state");
        s.lagging = Some(Lagging {
            issues: s.issues.clone(),
            pulls: s.pulls.clone(),
            labels: s.labels.clone(),
            milestones: s.milestones.clone(),
        });
    }

    fn catch_up(&self) {
        self.state.lock().expect("state").lagging = None;
    }
}

#[test]
fn a_write_that_is_done_is_in_the_state_while_the_lists_lag() {
    #[cfg(feature = "tracker")]
    compact_writes_while_the_lists_lag();
    let stand = Stand::new();
    stand.add_milestone(2, "Day Watch", Some("2026-12-20T00:00:00Z"));
    let github = stand.github();
    let follower = stand.github();
    wait(github.state(REPO)).expect("writer primed");
    wait(follower.state(REPO)).expect("follower primed");
    stand.lag();

    let mut recent = Vec::new();
    let mut record = |id: &str, done: Written| {
        recent.push(RecentWrite {
            id: id.into(),
            finished_ms: now_ms(),
            done,
        });
    };

    let made = wait(github.write(
        REPO,
        &Write::Issue {
            depends_on: Vec::new(),
            workflow: None,
            milestone_name: None,
            title: "Nobby's ferret".into(),
            body: "It bit the Patrician.".into(),
            labels: vec!["area: boots".into()],
            milestone: Some(1),
        },
        &WriteContext {
            id: "lag-issue".into(),
            image_branch: None,
        },
    ))
    .expect("made");
    let Written::Issue { issue: n, .. } = made.clone() else {
        panic!("{made:?}")
    };
    record("lag-issue", made);

    let moved = wait(github.write(
        REPO,
        &Write::Move {
            issue: 1,
            milestone: None,
        },
        &WriteContext {
            id: "lag-move".into(),
            image_branch: None,
        },
    ))
    .expect("moved");
    record("lag-move", moved);

    let merged = wait(github.write(
        REPO,
        &Write::Merge {
            pull: 12,
            method: None,
            sha: None,
        },
        &WriteContext {
            id: "lag-merge".into(),
            image_branch: None,
        },
    ))
    .expect("merged");
    record("lag-merge", merged);

    let escaped_name = "area: mud/rain?1";
    let lbl_made = wait(github.write(
        REPO,
        &Write::Label {
            action: LabelAction::Make,
            name: escaped_name.into(),
            label_id: None,
            new_name: None,
            color: Some("#112233".into()),
        },
        &WriteContext {
            id: "lag-lbl-make".into(),
            image_branch: None,
        },
    ))
    .expect("label made");
    let Written::Label {
        label_id: new_id, ..
    } = lbl_made
    else {
        panic!("{lbl_made:?}")
    };
    record("lag-lbl-make", lbl_made);
    {
        let mut state = stand.state.lock().expect("state");
        let label = json!({"id": new_id, "name": escaped_name, "color": "112233"});
        state.issues[0]["labels"]
            .as_array_mut()
            .unwrap()
            .push(label.clone());
        state.lagging.as_mut().unwrap().issues[0]["labels"]
            .as_array_mut()
            .unwrap()
            .push(label);
    }

    let lbl_renamed = wait(github.write(
        REPO,
        &Write::Label {
            action: LabelAction::Rename,
            name: escaped_name.into(),
            label_id: Some(new_id),
            new_name: Some("area: dry/soles".into()),
            color: None,
        },
        &WriteContext {
            id: "lag-lbl-rename".into(),
            image_branch: None,
        },
    ))
    .expect("escaped label renamed");
    record("lag-lbl-rename", lbl_renamed);

    let lbl_recoloured = wait(github.write(
        REPO,
        &Write::Label {
            action: LabelAction::Recolour,
            name: "area: dry/soles".into(),
            label_id: Some(new_id),
            new_name: None,
            color: Some("445566".into()),
        },
        &WriteContext {
            id: "lag-lbl-recolour".into(),
            image_branch: None,
        },
    ))
    .expect("label recoloured");
    record("lag-lbl-recolour", lbl_recoloured);

    let boots_deleted = wait(github.write(
        REPO,
        &Write::Label {
            action: LabelAction::Delete,
            name: "area: boots".into(),
            label_id: Some(7),
            new_name: None,
            color: None,
        },
        &WriteContext {
            id: "lag-lbl-delete".into(),
            image_branch: None,
        },
    ))
    .expect("deleted id 7");
    record("lag-lbl-delete", boots_deleted);

    let reused_boots = wait(github.write(
        REPO,
        &Write::Label {
            action: LabelAction::Make,
            name: "area: boots".into(),
            label_id: None,
            new_name: None,
            color: Some("#abcdef".into()),
        },
        &WriteContext {
            id: "lag-lbl-reuse".into(),
            image_branch: None,
        },
    ))
    .expect("reused name with new id");
    let Written::Label {
        label_id: reused_id,
        ..
    } = reused_boots
    else {
        panic!("{reused_boots:?}")
    };
    assert_ne!(reused_id, 7);
    record("lag-lbl-reuse", reused_boots);
    {
        let mut state = stand.state.lock().expect("state");
        state.next_label_id += 1;
        let replacement =
            json!({"id": state.next_label_id, "name": escaped_name, "color": "123456"});
        state.labels.push(replacement.clone());
        let labels = json!([
            replacement,
            {"id": reused_id, "name": "area: boots", "color": "abcdef"}
        ]);
        let attach = |issues: &mut [Value]| {
            issues.iter_mut().find(|i| i["number"] == 3).unwrap()["labels"] = labels.clone();
        };
        attach(&mut state.issues);
        attach(&mut state.lagging.as_mut().unwrap().issues);
    }

    let ms_edit = wait(github.write(
        REPO,
        &Write::MilestoneEdit {
            milestone: 1,
            title: Some("Night Watch Updated".into()),
            description: Some(String::new()),
            due_on: Some("2026-12-10".into()),
        },
        &WriteContext {
            id: "lag-ms-1".into(),
            image_branch: None,
        },
    ))
    .expect("milestone 1 edited");
    record("lag-ms-1", ms_edit);

    let ms2_edit = wait(github.write(
        REPO,
        &Write::MilestoneEdit {
            milestone: 2,
            title: Some("Day Watch Shift".into()),
            description: None,
            due_on: None,
        },
        &WriteContext {
            id: "lag-ms-2".into(),
            image_branch: None,
        },
    ))
    .expect("milestone 2 edited");
    record("lag-ms-2", ms2_edit);

    let open_edit = wait(github.write(
        REPO,
        &Write::IssueEdit {
            issue: 1,
            title: Some("Dry boots".into()),
            body: Some(String::new()),
        },
        &WriteContext {
            id: "lag-issue-1".into(),
            image_branch: None,
        },
    ))
    .expect("open issue edited");
    record("lag-issue-1", open_edit);

    let closed_edit = wait(github.write(
        REPO,
        &Write::IssueEdit {
            issue: 3,
            title: None,
            body: Some("Roof fixed\nRelated: #1".into()),
        },
        &WriteContext {
            id: "lag-issue-3".into(),
            image_branch: None,
        },
    ))
    .expect("closed issue edited");
    record("lag-issue-3", closed_edit);

    let check_edits = |state: &Value, title: &str| {
        let labels = state["labels"].as_array().expect("labels");
        assert!(
            !labels.iter().any(|l| l["id"] == 7),
            "old deleted id 7 gone: {labels:?}"
        );
        let reused = labels
            .iter()
            .find(|l| l["id"] == reused_id)
            .expect("reused label kept");
        assert_eq!(reused["name"], "area: boots");
        assert_eq!(reused["color"], "#abcdef");
        let coalesced = labels
            .iter()
            .find(|l| l["id"] == new_id)
            .expect("coalesced label present");
        assert_eq!(coalesced["name"], "area: dry/soles");
        assert_eq!(coalesced["color"], "#445566");

        let milestones = state["milestones"].as_array().expect("milestones");
        assert_eq!(milestones[0]["number"], 1, "due 2026-12-10 sorts first");
        assert_eq!(milestones[0]["title"], title);
        assert_eq!(milestones[0]["description"], "");
        assert_eq!(milestones[0]["due_on"], "2026-12-10T00:00:00Z");
        assert_eq!(milestones[1]["number"], 2);
        assert_eq!(milestones[1]["title"], "Day Watch Shift");
        assert_eq!(
            milestones[1]["description"], "Original duty",
            "untouched description kept"
        );
        assert_eq!(
            milestones[1]["due_on"], "2026-12-20T00:00:00Z",
            "untouched due_on kept"
        );

        let one = state["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .find(|i| i["number"] == 1)
            .expect("issue 1");
        assert_eq!(one["title"], "Dry boots");
        assert_eq!(one["body"], "");
        assert_eq!(one["related"], json!([]));
        assert_eq!(one["milestone"], Value::Null);
        assert_eq!(
            one["labels"],
            json!([{"name": "area: dry/soles", "color": "#445566"}])
        );

        let three = state["closed"]
            .as_array()
            .expect("closed")
            .iter()
            .find(|i| i["number"] == 3)
            .expect("closed issue 3");
        assert_eq!(
            three["title"], "The Watch House roof",
            "untouched closed issue title kept"
        );
        assert_eq!(three["body"], "Roof fixed\nRelated: #1");
        assert_eq!(three["related"], json!([1]));
        assert_eq!(
            three["labels"],
            json!([
                {"name": escaped_name, "color": "#123456"},
                {"name": "area: boots", "color": "#abcdef"}
            ]),
            "the issue keeps both replacements"
        );
    };

    let lagging = wait(github.state(REPO)).expect("writer lagging");
    check_edits(&lagging, "Night Watch Updated");
    assert!(
        lagging["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .any(|i| i["number"] == n && i["labels"] == json!([]))
    );
    assert!(
        lagging["pulls"]
            .as_array()
            .expect("pulls")
            .iter()
            .any(|p| p["number"] == 12 && p["state"] == "merged")
    );

    let latest_title = "Night Watch Roster";
    let claimant_edit = wait(follower.write(
        REPO,
        &Write::MilestoneEdit {
            milestone: 1,
            title: Some(latest_title.into()),
            description: None,
            due_on: None,
        },
        &WriteContext {
            id: "lag-ms-1-after-takeover".into(),
            image_branch: None,
        },
    ))
    .expect("new claimant edits the same milestone before reading");
    record("lag-ms-1-after-takeover", claimant_edit);

    let before_follower = stand.seen().len();
    let follower_lagging = wait(follower.state_with(REPO, &recent)).expect("follower lagging");
    check_edits(&follower_lagging, latest_title);
    let after_follower = stand.seen().len();
    assert!(after_follower > before_follower, "follower refreshed once");
    let follower_warm = wait(follower.state_with(REPO, &recent)).expect("follower warm");
    check_edits(&follower_warm, latest_title);
    assert_eq!(
        stand.seen().len(),
        after_follower,
        "warm follower sends zero requests"
    );

    stand.catch_up();
    let slot = github.slot(REPO);
    wait(slot.lock()).stale = true;
    let caught = wait(github.state_with(REPO, &recent)).expect("caught up");
    check_edits(&caught, latest_title);
    let count = caught["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|i| i["number"] == n)
        .count();
    assert_eq!(count, 1);
    assert!(
        wait(slot.lock()).made.is_empty(),
        "the lists show every write: {:?}",
        wait(slot.lock()).made
    );
}

#[test]
fn an_image_write_uses_the_selected_branch_once() {
    let stand = Stand::new();
    let github = stand.github().host("git.example.com");
    let encoded = ImageContent::new("iVBORw0KGgoKd2F0Y2gtYm9vdC1kaWFncmFt");
    let raw_bytes = encoded.decode().expect("valid");
    assert_eq!(raw_bytes, b"\x89PNG\r\n\x1a\n\nwatch-boot-diagram");

    let write_a = Write::Image {
        content: encoded.clone(),
        extension: "png".into(),
        alt: Some("boot [sole]".into()),
    };
    let ctx_a = WriteContext {
        id: "img-missing-branch".into(),
        image_branch: None,
    };
    let from = stand.seen().len();
    let done_a = wait(github.write(REPO, &write_a, &ctx_a)).expect("orphan created");
    let path_a = image_path(&ctx_a.id, "png");
    let expected_url_a =
        format!("https://git.example.com/{REPO}/blob/temet-images/{path_a}?raw=true");
    assert_eq!(
        done_a,
        Written::Image {
            branch: "temet-images".into(),
            path: path_a.clone(),
            url: expected_url_a.clone(),
            markdown: format!("![boot \\[sole\\]]({expected_url_a})"),
        }
    );
    let reqs_a = stand.since(from);
    let summary_a: Vec<(String, String)> = reqs_a
        .iter()
        .map(|s| (s.method.clone(), s.path.clone()))
        .collect();
    assert_eq!(
        summary_a,
        [
            (
                "GET".into(),
                format!("/repos/{REPO}/git/ref/heads/temet-images")
            ),
            ("POST".into(), format!("/repos/{REPO}/git/blobs")),
            ("POST".into(), format!("/repos/{REPO}/git/trees")),
            ("POST".into(), format!("/repos/{REPO}/git/commits")),
            ("POST".into(), format!("/repos/{REPO}/git/refs")),
        ]
    );
    assert_eq!(
        stand.stored_file("temet-images", &path_a),
        Some(raw_bytes.clone())
    );
    let state = wait(github.state(REPO)).expect("state");
    assert!(state["branches"].get("temet-images").is_some());

    let ctx_b = WriteContext {
        id: "img-existing-branch".into(),
        image_branch: None,
    };
    let from = stand.seen().len();
    let done_b = wait(github.write(REPO, &write_a, &ctx_b)).expect("put on existing");
    let path_b = image_path(&ctx_b.id, "png");
    assert!(
        matches!(done_b, Written::Image { ref branch, ref path, .. } if branch == "temet-images" && path == &path_b)
    );
    let reqs_b = stand.since(from);
    assert_eq!(
        reqs_b.len(),
        2,
        "existing branch: 1 ref GET + 1 PUT: {reqs_b:?}"
    );
    assert_eq!(reqs_b[0].method, "GET");
    assert_eq!(reqs_b[1].method, "PUT");
    assert_eq!(
        stand.stored_file("temet-images", &path_b),
        Some(raw_bytes.clone())
    );

    let ctx_custom = WriteContext {
        id: "img-custom-branch".into(),
        image_branch: Some("assets/images".into()),
    };
    stand.state.lock().expect("state").race_ref_once = true;
    let from = stand.seen().len();
    let done_custom = wait(github.write(REPO, &write_a, &ctx_custom)).expect("raced ref recovered");
    let path_custom = image_path(&ctx_custom.id, "png");
    let expected_url_custom =
        format!("https://git.example.com/{REPO}/blob/assets/images/{path_custom}?raw=true");
    assert_eq!(
        done_custom,
        Written::Image {
            branch: "assets/images".into(),
            path: path_custom.clone(),
            url: expected_url_custom.clone(),
            markdown: format!("![boot \\[sole\\]]({expected_url_custom})"),
        }
    );
    let reqs_race = stand.since(from);
    assert_eq!(
        reqs_race.len(),
        7,
        "missing branch + ref race: ref GET, 4 git writes, confirm GET, PUT: {reqs_race:?}"
    );
    assert_eq!(reqs_race[5].method, "GET");
    assert_eq!(reqs_race[6].method, "PUT");
    assert_eq!(
        stand.stored_file("assets/images", &path_custom),
        Some(raw_bytes.clone())
    );

    let ctx_lost = WriteContext {
        id: "img-lost-reply".into(),
        image_branch: Some("assets/images".into()),
    };
    stand.state.lock().expect("state").lose = true;
    let lost = wait(github.write(REPO, &write_a, &ctx_lost)).expect_err("lost reply");
    assert_eq!(lost.after, After::Unknown);
    let found = wait(github.find(REPO, &write_a, 0, &ctx_lost))
        .expect("find ok")
        .expect("recovered");
    let path_lost = image_path(&ctx_lost.id, "png");
    assert!(
        matches!(&found, Written::Image { branch, path, markdown, .. }
            if branch == "assets/images" && path == &path_lost && markdown.contains("/blob/assets/images/"))
    );

    let ctx_late = WriteContext {
        id: "img-late-visibility".into(),
        image_branch: Some("assets/images".into()),
    };
    let path_late = image_path(&ctx_late.id, "png");
    stand.put_file("main", &path_late, b"different-branch".to_vec());
    let from = stand.seen().len();
    {
        let mut state = stand.state.lock().expect("state");
        state.lose = true;
        state.contents_miss_once = true;
    }
    let lost = wait(github.write(REPO, &write_a, &ctx_late)).expect_err("lost reply");
    assert_eq!(lost.after, After::Unknown);
    assert_eq!(
        wait(github.find(REPO, &write_a, 0, &ctx_late)).expect("first recovery lookup"),
        None
    );
    let recovered = wait(github.write(REPO, &write_a, &ctx_late)).expect("occupied PUT recovered");
    let url = format!("https://git.example.com/{REPO}/blob/assets/images/{path_late}?raw=true");
    assert_eq!(
        recovered,
        Written::Image {
            branch: "assets/images".into(),
            path: path_late.clone(),
            markdown: format!("![boot \\[sole\\]]({url})"),
            url,
        }
    );
    let contents = format!("/repos/{REPO}/contents/{path_late}");
    let raw = format!("{contents}?ref=assets%2Fimages");
    let requests = stand.since(from);
    let contents_calls: Vec<_> = requests
        .iter()
        .filter(|s| s.path.starts_with(&contents))
        .map(|s| (s.method.as_str(), s.path.as_str(), s.status))
        .collect();
    assert_eq!(
        contents_calls,
        [
            ("PUT", contents.as_str(), 0),
            ("GET", raw.as_str(), 404),
            ("PUT", contents.as_str(), 422),
            ("GET", raw.as_str(), 200),
        ]
    );
    assert_eq!(
        stand.stored_file("assets/images", &path_late),
        Some(raw_bytes)
    );

    let ctx_conflict = WriteContext {
        id: "img-put-conflict".into(),
        image_branch: Some("assets/images".into()),
    };
    stand.state.lock().expect("state").conflict_put_once = true;
    let conflict = wait(github.write(REPO, &write_a, &ctx_conflict)).expect_err("409 conflict");
    assert_eq!(conflict.after, After::Unknown);
    assert_eq!(conflict.status, Some(409));

    let ctx_occupant = WriteContext {
        id: "img-occupant".into(),
        image_branch: Some("assets/images".into()),
    };
    let path_occupant = image_path(&ctx_occupant.id, "png");
    stand.put_file("assets/images", &path_occupant, b"different-bytes".to_vec());
    let occupant = wait(github.find(REPO, &write_a, 0, &ctx_occupant)).expect_err("occupant");
    assert_eq!(occupant.after, After::Refused);
    assert_eq!(occupant.status, Some(409));
    assert_eq!(
        wait(github.write(REPO, &write_a, &ctx_occupant)).expect_err("occupied PUT"),
        occupant
    );
    assert_eq!(
        stand.stored_file("assets/images", &path_occupant),
        Some(b"different-bytes".to_vec())
    );

    let from = stand.seen().len();
    let invalid = wait(github.write(
        REPO,
        &Write::Image {
            content: ImageContent::new("!"),
            extension: "png".into(),
            alt: None,
        },
        &WriteContext {
            id: "img-invalid-content".into(),
            image_branch: Some("assets/images".into()),
        },
    ))
    .expect_err("ordinary validation failure");
    assert_eq!(invalid.after, After::Refused);
    assert_eq!(invalid.status, Some(422));
    assert_eq!(invalid.why, "invalid base64");
    assert_eq!(stand.since(from).len(), 2, "ref GET and refused PUT");

    let short = stand.github().image_deadline(Duration::from_millis(50));
    stand.state.lock().expect("state").delay_upload_ms = 120;
    let timed_out = wait(short.write(
        REPO,
        &write_a,
        &WriteContext {
            id: "img-timeout".into(),
            image_branch: Some("assets/images".into()),
        },
    ))
    .expect_err("timed out");
    stand.state.lock().expect("state").delay_upload_ms = 0;
    assert_eq!(timed_out.after, After::Unknown);
}

#[test]
fn a_milestones_closed_issues_take_one_complete_uncached_list() {
    let stand = Stand::new();
    let service = stand.github();
    let cutoff = 1_796_169_600_000;
    let day = 86_400_000;
    let first = format!(
        "/repos/{REPO}/issues?state=closed&milestone=1&since=2026-12-01T23:59:59Z&per_page=100"
    );
    let second = format!("{first}&page=2");
    let next = format!("{}{second}", stand.base);
    let closed = |n: u64, at: u64| {
        json!({
            "number": n, "title": "The Watch House", "body": "private notes", "state": "closed",
            "milestone":{"number": 1, "description":"private plans"}, "labels":[{"name":"watch","color":"aaaaaa","description":"private colour"}],
            "updated_at": iso(cutoff + 10*day), "closed_at": iso(at)
        })
    };
    let mut pull = closed(4, cutoff);
    pull["pull_request"] = json!({});
    let mut reopened = closed(5, cutoff);
    reopened["state"] = json!("open");
    let mut other = closed(6, cutoff);
    other["milestone"]["number"] = json!(2);
    let mut missing = closed(7, cutoff);
    missing["closed_at"] = Value::Null;
    let mut malformed = closed(8, cutoff);
    malformed["closed_at"] = json!("unknown");
    let page = json!([
        closed(1, cutoff + day),
        closed(3, cutoff - 1000),
        pull,
        reopened,
        other,
        missing,
        malformed
    ]);
    let mut at = closed(2, cutoff);
    at["closed_at"] = json!("2026-12-02T02:00:00+02:00");
    let queue = |status, data, path| {
        stand
            .state
            .lock()
            .expect("state")
            .pages
            .push_back((status, data, path))
    };
    let check = |start, paths: &[&str]| {
        let requests = stand.since(start);
        assert!(requests.iter().all(|s| s.method == "GET"));
        assert_eq!(
            requests.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(),
            paths
        );
        assert!(service.api().unwrap().take_kept().is_empty());
    };
    assert!(wait(service.open_rows(REPO)).is_err());
    assert!(stand.seen().is_empty());
    queue(200, page.clone(), Some(next.clone()));
    queue(200, json!([at]), None);
    queue(200, page.clone(), Some(next.clone()));
    let rows = wait(service.closed_rows(REPO, 1, cutoff)).expect("both pages");
    assert_eq!(rows.iter().map(|r| r.number).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(rows[0].labels[0].color, "#aaaaaa");
    assert_eq!(rows[1].milestone, Some(1));
    assert!(rows[1].closed_at.is_some());
    assert!(!format!("{rows:?}").contains("private"));
    check(0, &[&first, &second, &first]);
    let start = stand.seen().len();
    queue(200, json!([]), None);
    assert!(
        wait(service.closed_rows(REPO, 1, cutoff))
            .unwrap()
            .is_empty()
    );
    check(start, &[&first]);
    let start = stand.seen().len();
    queue(200, page.clone(), Some(next.clone()));
    queue(404, json!({"message":"page missing"}), None);
    let failed = wait(service.closed_rows(REPO, 1, cutoff)).unwrap_err();
    assert_eq!(failed.status, Some(404));
    assert!(!failed.why.is_empty());
    check(start, &[&first, &second]);
    let start = stand.seen().len();
    for _ in 0..2 {
        queue(200, page.clone(), Some(next.clone()));
        queue(200, json!([]), None);
        queue(200, json!([]), None);
    }
    let failure = wait(service.closed_rows(REPO, 1, cutoff)).unwrap_err();
    assert!(failure.why.contains("changed twice"), "{failure:?}");
    check(start, &[&first, &second, &first, &first, &second, &first]);
    let start = stand.seen().len();
    let mut paths = vec![first.clone()];
    for number in 2..=super::MAX_PAGES + 1 {
        let path = format!("{first}&page={number}");
        queue(
            200,
            json!(vec![closed(3, cutoff); 100]),
            Some(format!("{}{path}", stand.base)),
        );
        paths.push(path);
    }
    let failed = wait(service.closed_rows(REPO, 1, cutoff)).unwrap_err();
    assert!(failed.why.contains("more than"), "{failed:?}");
    paths.pop();
    check(start, &paths.iter().map(String::as_str).collect::<Vec<_>>());
}

#[cfg(feature = "tracker")]
#[test]
fn only_complete_syncs_replace_the_compact_open_rows() {
    use ::tracker::Tracker;
    let stand = Stand::new();
    let factory = crate::GitHub::with(Api::new(&stand.base, Some("a-test-token")).unwrap(), None);
    let tracker = factory.tracker();
    let service = factory.mirror();
    let open = || wait(service.open_rows(REPO)).expect("compact listing");
    let sync = || wait(tracker.issues(REPO)).expect("sync issues");
    let milestones = || wait(tracker.milestones(REPO)).expect("sync milestones");
    let unchanged = |rows| {
        let before = stand.seen().len();
        contract::check_open(&factory.mirror(), REPO, rows).expect("same compact rows");
        assert_eq!(stand.seen().len(), before);
    };
    {
        let mut state = stand.state.lock().unwrap();
        state.issues[0]["body"] = json!("private notes");
        state.issues[0]["labels"][0]["description"] = json!("private colour");
        state.milestones[0]["description"] = json!("private plans");
        state.milestones[0]["updated_at"] = json!("2026-12-02T09:00:00Z");
        state.milestones[0]["due_on"] = json!("2026-12-22T09:00:00Z");
    }
    assert!(wait(service.open_rows(REPO)).is_err());
    assert!(stand.seen().is_empty());
    assert_eq!(sync().len(), 1);
    assert!(
        wait(service.open_rows(REPO))
            .unwrap_err()
            .why
            .contains("milestone")
    );
    assert_eq!(milestones().len(), 1);
    let initial = open();
    let requests = stand.seen();
    assert!(requests.iter().all(|request| request.method == "GET"));
    let paths: Vec<_> = requests.into_iter().map(|r| r.path).collect();
    assert_eq!(
        paths,
        [
            format!("/repos/{REPO}/issues?state=open&per_page=100"),
            format!("/repos/{REPO}/issues/1/dependencies/blocked_by?per_page=100"),
            format!("/repos/{REPO}/milestones?state=open&per_page=100")
        ]
    );
    unchanged(&initial);
    assert!(wait(service.open_rows("klatch/watch")).is_err());
    assert_eq!(initial.issues.len(), 1);
    assert_eq!(initial.issues[0].number, 1);
    assert_eq!(initial.issues[0].labels[0].color, "#d94fb0");
    assert_eq!(initial.issues[0].state, "open");
    assert_eq!(initial.issues[0].milestone, Some(1));
    assert_eq!(initial.milestones.len(), 1);
    assert_eq!(initial.milestones[0].number, 1);
    assert_eq!(initial.milestones[0].title, "Night Watch");
    assert_eq!(
        initial.milestones[0].due_on.as_deref(),
        Some("2026-12-22T09:00:00Z")
    );
    assert_eq!(
        initial.milestones[0].updated_at.as_deref(),
        Some("2026-12-02T09:00:00Z")
    );
    assert_eq!(
        (initial.milestones[0].open, initial.milestones[0].closed),
        (1, 1)
    );
    assert!(!format!("{initial:?}").contains("private"));
    let full = wait(service.state(REPO)).unwrap();
    assert_eq!(
        initial.issues[0].mark,
        ::mirror::issue_mark(&full["issues"][0])
    );
    assert_eq!(
        initial.milestones[0].mark,
        ::mirror::milestone_mark(&full["milestones"][0])
    );
    sync();
    milestones();
    unchanged(&initial);
    stand.state.lock().unwrap().issues[0]["labels"][0]["color"] = json!("559900");
    sync();
    let green = open();
    assert!(green.generation > initial.generation);
    assert_eq!(green.issues[0].labels[0].color, "#559900");
    assert_eq!(green.issues[0].updated_at, initial.issues[0].updated_at);
    {
        let mut state = stand.state.lock().unwrap();
        state
            .pages
            .push_back((200, json!([issue(9, "Lanterns", "open", None)]), None));
        state
            .pages
            .push_back((404, json!({"message":"missing blockers"}), None));
        state
            .pages
            .push_back((404, json!({"message":"missing milestones"}), None));
        state
            .pages
            .push_back((200, json!(vec![json!({"number": 1}); 1000]), None));
    }
    let before = stand.seen().len();
    assert!(wait(tracker.issues(REPO)).is_err());
    assert!(
        stand.since(before)[1]
            .path
            .contains("/issues/9/dependencies/blocked_by")
    );
    assert!(wait(tracker.milestones(REPO)).is_err());
    assert!(wait(tracker.issues(REPO)).is_err());
    assert_eq!(stand.since(before).len(), 4);
    unchanged(&green);
    stand.state.lock().unwrap().issues[0]["labels"][0]["color"] = json!("999999");
    sync();
    stand.state.lock().unwrap().issues[0]["labels"][0]["color"] = json!("559900");
    sync();
    let restored = open();
    assert_eq!(restored.issues, green.issues);
    assert!(restored.generation > green.generation);
    {
        let mut state = stand.state.lock().unwrap();
        state.issues.clear();
        state.milestones.clear();
    }
    sync();
    let none = open();
    assert!(none.issues.is_empty() && none.milestones == green.milestones);
    assert!(none.generation > green.generation);
    milestones();
    let empty = open();
    assert!(empty.generation > none.generation);
    assert!(empty.issues.is_empty() && empty.milestones.is_empty());
    unchanged(&empty);
}

#[cfg(feature = "tracker")]
fn compact_writes_while_the_lists_lag() {
    use ::tracker::Tracker;
    let mut stand = Stand::new();
    let factory = crate::GitHub::with(Api::new(&stand.base, Some("a-test-token")).unwrap(), None);
    let tracker = factory.tracker();
    let service = factory.mirror();
    let sync = || wait(tracker.issues(REPO)).unwrap();
    sync();
    wait(tracker.milestones(REPO)).unwrap();
    let open = |stand: &Stand| {
        let before = stand.seen().len();
        let rows = wait(service.open_rows(REPO)).unwrap();
        assert_eq!(stand.seen().len(), before);
        rows
    };
    let original = open(&stand);
    let write =
        |change: Write| wait(service.write(REPO, &change, &WriteContext::default())).unwrap();
    let create = Write::Issue {
        depends_on: Vec::new(),
        workflow: None,
        milestone_name: None,
        title: "New kettle".into(),
        body: "private notes".into(),
        labels: vec![],
        milestone: Some(1),
    };
    let Written::Issue { issue: number, .. } = write(create) else {
        panic!("expected issue")
    };
    write(Write::Labels {
        issue: number,
        labels: vec!["area: boots".into()],
    });
    write(Write::Move {
        issue: number,
        milestone: None,
    });
    write(Write::Labels {
        issue: 1,
        labels: Vec::new(),
    });
    write(Write::Move {
        issue: 1,
        milestone: None,
    });
    let changed = open(&stand);
    assert!(changed.generation > original.generation);
    assert_eq!(changed.issues.len(), 2);
    assert_eq!(changed.issues[0].milestone, None);
    assert!(changed.issues[0].labels.is_empty());
    assert_eq!(changed.issues[1].number, number);
    assert_eq!(changed.issues[1].milestone, None);
    assert_eq!(changed.issues[1].labels[0].name, "area: boots");
    assert!(!format!("{changed:?}").contains("private"));
    let full = wait(service.state(REPO)).unwrap();
    assert_eq!(full["issues"].as_array().unwrap().len(), 2);
    assert_eq!(full["issues"][0]["labels"], json!([]));
    assert_eq!(full["issues"][1]["milestone"], Value::Null);
    assert_eq!(open(&stand), changed);
    sync();
    let caught = open(&stand);
    assert_eq!(caught.issues.len(), 2);
    for (row, record) in caught.issues.iter().zip(full["issues"].as_array().unwrap()) {
        assert_eq!(row.mark, ::mirror::issue_mark(record));
    }
    assert_eq!(
        caught,
        service.rows.open(REPO, now_ms() + super::MADE_MS).unwrap()
    );
    stand.lag();
    write(Write::Move {
        issue: 1,
        milestone: Some(1),
    });
    let lagging = wait(service.state(REPO)).unwrap();
    assert_eq!(lagging["issues"][0]["milestone"], 1);
    let recent = open(&stand);
    assert_eq!(recent.issues[0].milestone, Some(1));
    sync();
    assert_eq!(open(&stand), recent);
    stand.catch_up();
    sync();
    let synced = open(&stand);
    assert_eq!(synced.issues[0].milestone, Some(1));
    stand.state.lock().unwrap().issues[0]["milestone"] = Value::Null;
    sync();
    let reverted = open(&stand);
    assert_eq!(reverted.issues[0].milestone, None);
    assert!(reverted.generation > synced.generation);
    assert_eq!(
        wait(service.state(REPO)).unwrap()["issues"][0]["milestone"],
        1
    );
    stand.lag();
    write(Write::Move {
        issue: 1,
        milestone: Some(1),
    });
    let pending = open(&stand);
    assert!(pending.generation > reverted.generation);
    assert_eq!(pending.issues[0].milestone, Some(1));
    let expired = service.rows.open(REPO, now_ms() + super::MADE_MS).unwrap();
    assert_eq!(expired.issues, reverted.issues);
    assert!(expired.generation > pending.generation);
    assert_eq!(open(&stand), expired);
    assert_eq!(
        wait(service.state(REPO)).unwrap()["issues"][0]["milestone"],
        1
    );
    stand.catch_up();
    let recovered = Write::Issue {
        depends_on: Vec::new(),
        workflow: None,
        milestone_name: None,
        title: "Lost reply".into(),
        body: "private note".into(),
        labels: vec![],
        milestone: None,
    };
    let ctx = WriteContext::default();
    stand.lose_next_answer();
    assert!(wait(service.write(REPO, &recovered, &ctx)).is_err());
    let found = wait(service.find(REPO, &recovered, now_ms(), &ctx)).expect("find");
    assert!(matches!(found, Some(Written::Issue { .. })));
    let rows = open(&stand);
    assert_eq!(rows.issues.len(), 3);
    assert_eq!(rows.issues[2].title, "Lost reply");
    assert!(!format!("{rows:?}").contains("private"));
}

fn test_clock(
    start_ms: u64,
) -> (
    Arc<std::sync::atomic::AtomicU64>,
    Arc<dyn Fn() -> u64 + Send + Sync>,
) {
    let current = Arc::new(std::sync::atomic::AtomicU64::new(start_ms));
    let cloned = Arc::clone(&current);
    (
        current,
        Arc::new(move || cloned.load(std::sync::atomic::Ordering::SeqCst)),
    )
}

#[test]
fn cold_collection_shares_one_refresh_warm_sends_nothing_and_cutoff_expires_on_cache_hit() {
    let stand = Stand::new();
    let t0 = super::shape::parse_timestamp_ms("2026-12-12T12:00:00Z").unwrap();
    let (clock_val, clock_fn) = test_clock(t0);
    {
        let mut s = stand.state.lock().unwrap();
        let mut boundary_merged = pull(20, "issue-1", "sha20", "closed", true);
        boundary_merged["merged_at"] = json!("2026-12-05T12:00:00Z");
        boundary_merged["closed_at"] = json!("2026-12-05T12:00:00Z");
        boundary_merged["updated_at"] = json!("2026-12-12T11:59:00Z");

        let mut recent_unlinked_closed = pull(21, "dropped-experiment", "sha21", "closed", false);
        recent_unlinked_closed["merged_at"] = Value::Null;
        recent_unlinked_closed["closed_at"] = json!("2026-12-10T00:00:00Z");
        recent_unlinked_closed["updated_at"] = json!("2026-12-10T00:00:00Z");

        let mut expired_edited_today = pull(22, "ancient-closed", "sha22", "closed", false);
        expired_edited_today["merged_at"] = Value::Null;
        expired_edited_today["closed_at"] = json!("2026-12-01T00:00:00Z");
        expired_edited_today["updated_at"] = json!("2026-12-12T11:59:59Z");

        s.pulls = vec![
            pull(10, "vimes-boots", "aaa", "open", false),
            pull(12, "misc", "ccc", "open", false),
            boundary_merged,
            recent_unlinked_closed,
            expired_edited_today,
        ];
    }

    let github = stand.github().clock(clock_fn);

    let rows = wait(github.recent_pulls(REPO, &[])).expect("cold collection");
    let first_seen = stand.seen();
    assert!(
        first_seen
            .iter()
            .filter(|s| s.path.contains("/pulls?state=all"))
            .count()
            == 1,
        "one pull list read: {first_seen:?}"
    );
    assert!(
        first_seen
            .iter()
            .all(|s| !s.path.contains("/files?") && !s.path.contains("/commits?")),
        "no pull page details read for collection"
    );
    let nums: Vec<u64> = rows.iter().map(|r| r.number).collect();
    assert_eq!(
        nums,
        vec![21, 20, 12, 10],
        "includes open, exact-boundary merge, recent unlinked closure; excludes expired even if edited today"
    );
    assert_eq!(rows[0].state, "closed");
    assert_eq!(rows[0].checks, "unknown");
    assert_eq!(rows[1].state, "merged");
    assert_eq!(rows[1].checks, "unknown");
    assert_eq!(rows[2].checks, "running");
    assert_eq!(rows[2].hints.linked_branch, LinkedBranchHint::Issue(1));
    assert_eq!(rows[3].checks, "failed");

    let mark = stand.seen().len();
    let legacy = wait(github.state(REPO)).expect("warm legacy state");
    assert!(
        stand.since(mark).is_empty(),
        "warm state after cold collection sends zero requests: {:?}",
        stand.since(mark)
    );
    let legacy_nums: Vec<u64> = legacy["pulls"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["number"].as_u64())
        .collect();
    assert_eq!(legacy_nums, vec![20, 12, 10]);

    clock_val.store(t0 + 5_000, std::sync::atomic::Ordering::SeqCst);
    let warm_after_cutoff = wait(github.recent_pulls(REPO, &[])).expect("warm collection");
    assert!(
        stand.since(mark).is_empty(),
        "cache hit sent unexpected requests: {:?}",
        stand.since(mark)
    );
    let nums_after: Vec<u64> = warm_after_cutoff.iter().map(|r| r.number).collect();
    assert_eq!(nums_after, vec![21, 12, 10], "PR 20 expired on cache hit");

    clock_val.store(
        t0 + super::FRESH_MS + 1_000,
        std::sync::atomic::Ordering::SeqCst,
    );
    let before_stale = stand.seen().len();
    let refreshed = wait(github.recent_pulls(REPO, &[])).expect("stale refresh");
    let stale_calls = stand.since(before_stale);
    assert!(!stale_calls.is_empty());
    assert!(
        stale_calls
            .iter()
            .all(|s| s.method == "GET" && s.status == 304),
        "stale refresh reuses ETags: {stale_calls:?}"
    );
    assert_eq!(
        refreshed.iter().map(|r| r.number).collect::<Vec<_>>(),
        vec![21, 12, 10]
    );
}

#[test]
fn immediate_merge_overlay_is_visible_in_compact_pulls_without_consuming_shared_overlay() {
    let stand = Stand::new();
    let t0 = super::shape::parse_timestamp_ms("2026-12-12T12:00:00Z").unwrap();
    let (_clock_val, clock_fn) = test_clock(t0);
    let github = stand.github().clock(clock_fn);

    wait(github.recent_pulls(REPO, &[])).expect("seed");
    stand.lag();
    let written = wait(github.write(
        REPO,
        &Write::Merge {
            pull: 10,
            method: Some("squash".into()),
            sha: Some("aaa".into()),
        },
        &WriteContext {
            id: "merge-10".into(),
            image_branch: None,
        },
    ))
    .expect("merge");
    assert!(matches!(written, Written::Merge { pull: 10, .. }));

    let rows = wait(github.recent_pulls(REPO, &[])).expect("compact after merge");
    let pr10 = rows.iter().find(|r| r.number == 10).expect("PR 10");
    assert_eq!(pr10.state, "merged");

    let state = wait(github.state(REPO)).expect("state after merge");
    let legacy_10 = state["pulls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["number"] == 10)
        .expect("legacy PR 10");
    assert_eq!(legacy_10["state"], "merged");
}

#[test]
fn incomplete_upstream_pull_list_returns_reason_on_compact_read_while_legacy_state_works() {
    let stand = Stand::new();
    stand.state.lock().unwrap().pulls_next = Some(format!(
        "{}/repos/{REPO}/pulls?state=all&page=2",
        stand.base
    ));
    let github = stand.github().most_pulls(2);

    let err = wait(github.recent_pulls(REPO, &[])).expect_err("incomplete pull list");
    assert!(
        err.why.contains("limit") && err.why.contains("remaining"),
        "{}",
        err.why
    );

    let mark = stand.seen().len();
    let state = wait(github.state(REPO)).expect("legacy state still succeeds");
    assert!(stand.since(mark).is_empty(), "shares the refresh");
    assert!(state["pulls"].is_array());
}

#[test]
fn page_first_uses_linked_branch_fallback_without_full_refresh_and_reuses_it() {
    let stand = Stand::new();
    let github = stand.github();

    let first = wait(github.pull_page(REPO, 12, "ccc")).expect("cold page");
    assert_eq!(first.hints.linked_branch, LinkedBranchHint::Unchecked);
    assert!(
        stand
            .seen()
            .iter()
            .all(|s| !s.path.contains("/pulls?state=all") && !s.path.contains("/branches")),
        "page-first must not run a full repository refresh: {:?}",
        stand.seen()
    );

    let before_lb = stand.seen().len();
    let linked = wait(github.linked_branch_issue(REPO, "misc")).expect("linked branch");
    assert_eq!(linked, Some(1));
    assert_eq!(stand.since(before_lb).len(), 1);
    assert_eq!(stand.since(before_lb)[0].path, "/graphql");

    let before_repeat = stand.seen().len();
    let second = wait(github.pull_page(REPO, 12, "ccc")).expect("warm page");
    assert_eq!(second.hints.linked_branch, LinkedBranchHint::Issue(1));
    assert_eq!(second.page, first.page);
    assert!(
        stand.since(before_repeat).is_empty(),
        "warm repeat must send zero requests: {:?}",
        stand.since(before_repeat)
    );

    let issue_v1 = wait(github.issue_rows(REPO, &["1".into()], &[])).expect("issue v1");
    assert_eq!(
        issue_v1["1"].as_ref().map(|i| i.title.as_str()),
        Some("Sam Vimes's boots let the rain in")
    );
    stand.state.lock().unwrap().issues[0]["title"] = json!("Sam Vimes's new boots");
    wait(github.slot(REPO).lock()).issue_cache_stale = true;
    let before_v2 = stand.seen().len();
    let page_still_cached = wait(github.pull_page(REPO, 12, "ccc")).expect("cached page");
    assert_eq!(page_still_cached.page, first.page);
    assert!(
        stand.since(before_v2).is_empty(),
        "page details stayed cached"
    );
    let issue_v2 = wait(github.issue_rows(REPO, &["1".into()], &[])).expect("issue v2");
    assert_eq!(
        issue_v2["1"].as_ref().map(|i| i.title.as_str()),
        Some("Sam Vimes's new boots")
    );

    {
        let mut s = stand.state.lock().unwrap();
        let mut fork_pr = pull(30, "misc", "fff", "open", false);
        fork_pr["head"]["repo"]["full_name"] = json!("outsider/watch");
        s.pulls.push(fork_pr);
    }
    let fork_page = wait(github.pull_page(REPO, 30, "fff")).expect("fork page");
    assert_eq!(
        fork_page.hints.linked_branch,
        LinkedBranchHint::None,
        "fork PR cannot use same-repository linked branch"
    );
}

#[test]
fn compact_issue_lookups_prefer_local_batch_chunk_cache_invalidate_and_distinguish_errors() {
    let stand = Stand::new();
    let t0 = super::shape::parse_timestamp_ms("2026-12-12T12:00:00Z").unwrap();
    let (clock_val, clock_fn) = test_clock(t0);
    {
        let mut s = stand.state.lock().unwrap();
        for n in 101..=205 {
            s.issues.push(issue(
                n,
                &format!("Historical issue {n}"),
                "closed",
                Some(30),
            ));
        }
    }
    let github = stand.github().clock(clock_fn);

    wait(github.state(REPO)).expect("repo state");
    let before_local = stand.graphql_queries().len();
    let local = wait(github.issue_rows(REPO, &["1".into(), "3".into()], &[])).expect("local hits");
    assert_eq!(
        stand.graphql_queries().len(),
        before_local,
        "local hits must send zero GraphQL queries"
    );
    assert_eq!(local["1"].as_ref().unwrap().state, "open");
    assert_eq!(local["3"].as_ref().unwrap().state, "closed");

    let mut keys: Vec<String> = (101..=205).map(|n| n.to_string()).collect();
    keys.push("101".into());
    keys.push("150".into());
    let before_chunk = stand.graphql_queries().len();
    let fetched = wait(github.issue_rows(REPO, &keys, &[])).expect("chunked fetch");
    let chunk_queries = &stand.graphql_queries()[before_chunk..];
    assert_eq!(
        chunk_queries.len(),
        2,
        "105 distinct keys -> 2 GraphQL chunks"
    );
    assert_eq!(
        chunk_queries[0]["query"]
            .as_str()
            .unwrap()
            .matches(": issue(number:")
            .count(),
        100
    );
    assert_eq!(
        chunk_queries[1]["query"]
            .as_str()
            .unwrap()
            .matches(": issue(number:")
            .count(),
        5
    );
    assert_eq!(fetched.len(), 105);
    assert_eq!(
        fetched["101"].as_ref().unwrap().title,
        "Historical issue 101"
    );
    assert_eq!(
        fetched["205"].as_ref().unwrap().title,
        "Historical issue 205"
    );

    let before_warm = stand.graphql_queries().len();
    let warm = wait(github.issue_rows(REPO, &["101".into(), "205".into()], &[])).expect("warm");
    assert_eq!(stand.graphql_queries().len(), before_warm);
    assert_eq!(warm["101"], fetched["101"]);

    let before_miss = stand.graphql_queries().len();
    let miss = wait(github.issue_rows(REPO, &["9999".into()], &[])).expect("issue not found");
    assert_eq!(stand.graphql_queries().len(), before_miss + 1);
    assert_eq!(miss["9999"], None);
    let warm_miss = wait(github.issue_rows(REPO, &["9999".into()], &[])).expect("warm miss");
    assert_eq!(
        stand.graphql_queries().len(),
        before_miss + 1,
        "warm miss must not re-query GraphQL"
    );
    assert_eq!(warm_miss["9999"], None);

    stand.push_graphql_reply(
        200,
        json!({"errors": [{"type": "FORBIDDEN", "message": "Resource not accessible by integration"}]}),
    );
    let err = wait(github.issue_rows(REPO, &["8888".into()], &[])).expect_err("service error");
    assert!(err.why.contains("not accessible"), "{}", err.why);
    assert_eq!(err.after, After::Refused);
    let before_after_err = stand.graphql_queries().len();
    let after_err = wait(github.issue_rows(REPO, &["8888".into()], &[])).expect("retried");
    assert_eq!(stand.graphql_queries().len(), before_after_err + 1);
    assert_eq!(after_err["8888"], None);

    clock_val.store(
        t0 + super::FRESH_MS + 1,
        std::sync::atomic::Ordering::SeqCst,
    );
    stand
        .state
        .lock()
        .unwrap()
        .issues
        .iter_mut()
        .find(|i| i["number"] == 101)
        .unwrap()["title"] = json!("Historical issue 101 updated");
    let before_expire = stand.graphql_queries().len();
    let refreshed = wait(github.issue_rows(REPO, &["101".into()], &[])).expect("expired refresh");
    assert_eq!(stand.graphql_queries().len(), before_expire + 1);
    assert_eq!(
        refreshed["101"].as_ref().unwrap().title,
        "Historical issue 101 updated"
    );
}

#[cfg(feature = "tracker")]
#[test]
fn local_tracker_open_rows_satisfy_issue_lookup_with_zero_graphql_and_beat_cached_miss() {
    use ::tracker::Tracker;
    let stand = Stand::new();
    let factory = crate::GitHub::with(Api::new(&stand.base, Some("a-test-token")).unwrap(), None);
    let tracker = factory.tracker();
    let service = factory.mirror();

    let miss = wait(service.issue_rows(REPO, &["555".into()], &[])).expect("miss");
    assert_eq!(miss["555"], None);

    stand
        .state
        .lock()
        .unwrap()
        .issues
        .push(issue(555, "Newly synced issue 555", "open", None));
    wait(tracker.issues(REPO)).expect("sync issues");

    let before = stand.graphql_queries().len();
    let found = wait(service.issue_rows(REPO, &["1".into(), "555".into()], &[])).expect("local");
    assert_eq!(
        stand.graphql_queries().len(),
        before,
        "tracker Rows satisfies lookup with zero GraphQL calls"
    );
    assert_eq!(
        found["1"].as_ref().unwrap().title,
        "Sam Vimes's boots let the rain in"
    );
    assert_eq!(
        found["555"].as_ref().unwrap().title,
        "Newly synced issue 555"
    );
}

#[test]
fn failed_linked_branches_keeps_legacy_state_working_and_surfaces_on_compact_fallback() {
    let stand = Stand::new();
    {
        let mut s = stand.state.lock().unwrap();
        let mut branch_linked = pull(14, "issue-1", "ddd", "open", false);
        branch_linked["body"] = json!("");
        s.pulls.push(branch_linked);
    }
    let github = stand.github();
    stand.push_graphql_reply(
        200,
        json!({"errors": [{"message": "Resource not accessible by integration"}]}),
    );
    let state = wait(github.state(REPO)).expect("legacy state ignores linked-branch error");
    assert!(state["pulls"].is_array());

    let rows = wait(github.recent_pulls(REPO, &[])).expect("compact rows carry hint");
    let pr12 = rows.iter().find(|r| r.number == 12).expect("PR 12");
    assert!(
        matches!(&pr12.hints.linked_branch, LinkedBranchHint::Failed(why) if why.contains("not accessible")),
        "{:?}",
        pr12.hints.linked_branch
    );
    let pr14 = rows.iter().find(|r| r.number == 14).expect("PR 14");
    assert_eq!(pr14.hints.branch_issue, Some(1));

    let partial_reply = |why: &str| {
        json!({
            "data": {"repository": {"issues": {
                "pageInfo": {"hasNextPage": false, "endCursor": null},
                "nodes": [
                    {"number": 9, "linkedBranches": {"nodes": []}},
                    null
                ]
            }}},
            "errors": [{"type": "FORBIDDEN", "path": ["repository", "issues", "nodes", 1], "message": why}]
        })
    };

    let partial_collection = stand.github();
    stand.push_graphql_reply(
        200,
        partial_reply("partial linked-branch permission denied"),
    );
    let legacy = wait(partial_collection.state(REPO))
        .expect("legacy state remains usable on partial linked-branch error");
    assert!(legacy["pulls"].is_array());
    let rows = wait(partial_collection.recent_pulls(REPO, &[]))
        .expect("compact rows carry partial error hint");
    let pr12 = rows.iter().find(|r| r.number == 12).expect("PR 12");
    assert!(
        matches!(&pr12.hints.linked_branch, LinkedBranchHint::Failed(why) if why.contains("partial linked-branch permission denied")),
        "{:?}",
        pr12.hints.linked_branch
    );
    let pr14 = rows.iter().find(|r| r.number == 14).expect("PR 14");
    assert_eq!(pr14.hints.branch_issue, Some(1));
    assert!(!wait(partial_collection.slot(REPO).lock()).linked_loaded);

    let fresh_github = stand.github();
    stand.push_graphql_reply(200, json!({"errors": [{"message": "GraphQL unavailable"}]}));
    let err = wait(fresh_github.linked_branch_issue(REPO, "misc")).expect_err("failed");
    assert!(err.why.contains("GraphQL unavailable"), "{}", err.why);

    let partial_page = stand.github();
    let page = wait(partial_page.pull_page(REPO, 12, "ccc")).expect("cold page");
    assert_eq!(page.hints.linked_branch, LinkedBranchHint::Unchecked);
    stand.push_graphql_reply(200, partial_reply("partial page linked-branch denied"));
    let err = wait(partial_page.linked_branch_issue(REPO, "misc"))
        .expect_err("partial linked-branch response must fail page fallback");
    assert!(
        err.why.contains("partial page linked-branch denied"),
        "{}",
        err.why
    );
    assert!(!wait(partial_page.slot(REPO).lock()).linked_loaded);
    let before_retry = stand.graphql_queries().len();
    let recovered = wait(partial_page.linked_branch_issue(REPO, "misc"))
        .expect("uncached failure retries and resolves");
    assert_eq!(recovered, Some(1));
    assert_eq!(stand.graphql_queries().len(), before_retry + 1);
}
