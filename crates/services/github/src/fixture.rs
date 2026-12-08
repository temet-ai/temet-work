//! Fakes of GitHub's REST API on a local socket, for tests: [`Issues`] for the
//! tracker and [`Pulls`] for the code host. Behind the `fixture` feature, which no
//! build of temet-work turns on.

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
pub use pulls::{
    Git, NO_COMMIT, Pulls, Reply, WATCH, WATCH_AGENTS, WATCH_BRANCH, WATCH_CLOSERS, WATCH_PROPOSED,
    WATCH_UNMERGED, closers_key, references_key,
};

#[cfg(feature = "tracker")]
mod issues {
    use super::*;
    use crate::Api;
    use serde_json::json;
    use std::collections::BTreeSet;

    /// What [`Issues`] holds: temet-ai/radar's open issues and milestones as
    /// recorded from GitHub's REST API, cut to the fields the service reads,
    /// with what writes change.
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
        /// Each issue's text and edit history as GitHub's GraphQL API gives
        /// it, by number, for the tracker's read of a text at a time; one not
        /// here is answered as GitHub answers for no such issue.
        pub edits: std::collections::BTreeMap<u64, Value>,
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
                edits: Default::default(),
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

    /// The answer to a GraphQL query for an issue's text and edit history: the
    /// issue as [`State::edits`] holds it, or none with GitHub's `NOT_FOUND`
    /// error, as GitHub answers for no such issue.
    fn edits(state: &State, body: &Value) -> (u16, Value) {
        let asked = &body["variables"];
        let number = asked["number"].as_u64().unwrap_or(0);
        let ours = asked["owner"] == "temet-ai" && asked["name"] == "radar";
        match state.edits.get(&number).filter(|_| ours) {
            Some(issue) => (200, json!({ "data": { "repository": { "issue": issue } } })),
            None => (
                200,
                json!({
                    "data": { "repository": { "issue": null } },
                    "errors": [{
                        "type": "NOT_FOUND",
                        "path": ["repository", "issue"],
                        "message": format!("Could not resolve to an Issue with the number of {number}."),
                    }],
                }),
            ),
        }
    }

    /// The answer to one request, with its status.
    fn route(state: &mut State, method: &str, path: &str, body: &Value) -> (u16, Value) {
        if (method, path) == ("POST", "/graphql") {
            return edits(state, body);
        }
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

    /// The repository whose closed issues the fake lists for eval cases.
    pub const WATCH: &str = "ankh-morpork/watch";

    /// The issues of [`WATCH`] a merged pull request into its default branch closed, as
    /// (issue, pull request): one reopened and closed again by a person, one closed by a
    /// commit, and one closed with no closer once its pull request merged.
    pub const WATCH_CLOSERS: [(&str, &str); 4] =
        [("12", "57"), ("13", "58"), ("21", "61"), ("24", "62")];

    /// The path [`Pulls::reply`] keys an answer to
    /// [`REFERENCES_QUERY`](crate::codehost::REFERENCES_QUERY) by.
    pub fn references_key(repo: &str, cursor: Option<&str>) -> String {
        format!("/graphql references {repo} {}", cursor.unwrap_or_default())
    }

    /// [`WATCH`]'s merged pull requests and the issues each says it closes: one whose
    /// close named no closer, one listed already, one merged into another branch,
    /// and one naming an issue that is open.
    fn watch_references() -> Value {
        let refs = |issues: &[(u64, &str)]| {
            json!({ "nodes": issues.iter().map(|(n, state)| json!({
                "number": n, "state": state,
                "repository": { "nameWithOwner": WATCH } })).collect::<Vec<_>>() })
        };
        json!({ "data": { "repository": {
            "nameWithOwner": WATCH,
            "defaultBranchRef": { "name": "main" },
            "pullRequests": {
                "pageInfo": { "hasNextPage": false, "endCursor": null },
                "nodes": [
                    { "number": 62, "mergedAt": "2026-11-26T08:00:00Z",
                      "updatedAt": "2026-11-26T08:00:05Z", "baseRefName": "main",
                      "closingIssuesReferences": refs(&[(24, "CLOSED")]) },
                    { "number": 57, "mergedAt": "2026-11-20T10:00:00Z",
                      "updatedAt": "2026-11-20T10:00:05Z", "baseRefName": "main",
                      "closingIssuesReferences": refs(&[(12, "CLOSED")]) },
                    { "number": 63, "mergedAt": "2026-11-19T10:00:00Z",
                      "updatedAt": "2026-11-19T10:00:05Z", "baseRefName": "release",
                      "closingIssuesReferences": refs(&[(25, "CLOSED")]) },
                    { "number": 64, "mergedAt": "2026-11-18T10:00:00Z",
                      "updatedAt": "2026-11-18T10:00:05Z", "baseRefName": "main",
                      "closingIssuesReferences": refs(&[(26, "OPEN")]) },
                ],
            },
        } } })
    }

    /// A pull request of [`WATCH`] that closed an issue and never merged.
    pub const WATCH_UNMERGED: &str = "60";

    /// The cursor of the second page of [`WATCH`]'s closed issues.
    const WATCH_PAGE_2: &str = "Y3Vyc29yOnYyOpHOAAAAFQ==";

    /// The path [`Pulls::reply`] keys a GraphQL answer by: the repository asked
    /// for, as `owner/name`, and the page's cursor, none for the first.
    pub fn closers_key(repo: &str, cursor: Option<&str>) -> String {
        format!("/graphql {repo} {}", cursor.unwrap_or_default())
    }

    /// A pull request as [`CLOSERS_QUERY`](crate::codehost::CLOSERS_QUERY)
    /// gives it.
    fn closing(number: u64, merged: bool, base: &str, at: &str) -> Value {
        json!({ "number": number, "merged": merged,
                "mergedAt": if merged { json!(at) } else { Value::Null },
                "baseRefName": base })
    }

    /// One close of an issue: by a pull request, by a commit and the pull
    /// requests it came in by, or by a person (no closer).
    fn closed(closer: Value) -> Value {
        json!({ "closer": closer })
    }

    /// The two pages of [`WATCH`]'s closed issues, as GitHub's GraphQL API
    /// answers [`CLOSERS_QUERY`](crate::codehost::CLOSERS_QUERY).
    fn watch_pages() -> [(Option<&'static str>, Value); 2] {
        let pull = |n, merged, base, at| {
            let mut p = closing(n, merged, base, at);
            p["__typename"] = json!("PullRequest");
            p
        };
        let first = json!({ "data": { "repository": {
            "defaultBranchRef": { "name": "main" },
            "issues": {
                "pageInfo": { "hasNextPage": true, "endCursor": WATCH_PAGE_2 },
                "nodes": [
                    { "number": 12, "timelineItems": { "nodes": [
                        closed(pull(57, true, "main", "2026-11-20T10:00:00Z")),
                    ] } },
                    { "number": 13, "timelineItems": { "nodes": [
                        closed(pull(58, true, "main", "2026-11-21T09:30:00Z")),
                        closed(Value::Null),
                    ] } },
                    { "number": 14, "timelineItems": { "nodes": [closed(Value::Null)] } },
                    { "number": 15, "timelineItems": { "nodes": [
                        closed(pull(60, false, "main", "")),
                        closed(pull(59, true, "release", "2026-11-22T12:00:00Z")),
                    ] } },
                ],
            },
        } } });
        let second = json!({ "data": { "repository": {
            "defaultBranchRef": { "name": "main" },
            "issues": {
                "pageInfo": { "hasNextPage": false, "endCursor": "Y3Vyc29yOnYyOpHOAAAAFg==" },
                "nodes": [
                    { "number": 21, "timelineItems": { "nodes": [
                        closed(json!({ "__typename": "Commit", "associatedPullRequests": { "nodes": [
                            closing(61, true, "main", "2026-11-25T16:45:00Z"),
                            closing(62, false, "main", ""),
                        ] } })),
                    ] } },
                ],
            },
        } } });
        [(None, first), (Some(WATCH_PAGE_2), second)]
    }

    /// [`WATCH`]'s pull request `number` as GitHub's REST API gives it.
    fn watch_pull(number: u64, merged: bool, at: &str) -> Value {
        json!({
            "number": number,
            "state": "closed",
            "merged": merged,
            "merged_at": if merged { json!(at) } else { Value::Null },
            "merge_commit_sha": format!("{number:a>40}"),
            "head": { "ref": format!("watch-{number}"), "sha": format!("{number:b>40}") },
        })
    }

    /// The branch of [`WATCH`] that a proposal already put files on, with an open pull
    /// request from it ([`WATCH_PROPOSED`]).
    pub const WATCH_BRANCH: &str = "temet-work/gate-3";

    /// The open pull request from [`WATCH_BRANCH`].
    pub const WATCH_PROPOSED: &str = "69";

    /// The text of `AGENTS.md` on [`WATCH`]'s default branch, `main`.
    pub const WATCH_AGENTS: &str = "Sam Vimes keeps the watch.\n";

    /// A made-up 40-digit id for `text`, the same for the same text.
    fn sha_of(text: &str) -> String {
        use std::hash::{Hash, Hasher};
        let part = |salt: u8| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (salt, text).hash(&mut h);
            h.finish()
        };
        format!("{:016x}{:016x}{:08x}", part(1), part(2), part(3) as u32)
    }

    /// [`WATCH`]'s git data and the pull requests proposals open, which GitHub's Git Data
    /// API and pull request writes change.
    pub struct Git {
        /// Each tree's files, path to text, by the tree's id.
        pub trees: BTreeMap<String, BTreeMap<String, String>>,
        /// Each commit's tree and parents, by its id.
        pub commits: BTreeMap<String, (String, Vec<String>)>,
        /// The commit at the head of each branch.
        pub refs: BTreeMap<String, String>,
        /// The pull requests from proposals, by number.
        pub pulls: BTreeMap<u64, Value>,
    }

    fn not_found() -> (u16, Value) {
        (404, json!({ "message": "Not Found" }))
    }

    /// `bytes` in standard base64, broken into lines of 60 as GitHub's contents answer is.
    fn base64(bytes: &[u8]) -> String {
        const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for (i, chunk) in bytes.chunks(3).enumerate() {
            if i > 0 && i % 15 == 0 {
                out.push('\n');
            }
            let b = [
                chunk[0],
                chunk.get(1).copied().unwrap_or(0),
                chunk.get(2).copied().unwrap_or(0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            for k in 0..4 {
                if k <= chunk.len() {
                    out.push(char::from(ABC[((n >> (18 - 6 * k)) & 63) as usize]));
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    fn invalid(message: &str) -> (u16, Value) {
        (422, json!({ "message": message }))
    }

    impl Git {
        /// `main` holding `AGENTS.md`, and [`WATCH_BRANCH`] one commit on from it with an
        /// open pull request.
        fn watch() -> Self {
            let mut git = Self {
                trees: BTreeMap::new(),
                commits: BTreeMap::new(),
                refs: BTreeMap::new(),
                pulls: BTreeMap::new(),
            };
            let main = git.tree_of(BTreeMap::from([("AGENTS.md".into(), WATCH_AGENTS.into())]));
            let first = git.commit_of(&main, Vec::new(), "The watch begins");
            git.refs.insert("main".into(), first.clone());
            let older = git.tree_of(BTreeMap::from([(
                "AGENTS.md".into(),
                "Fred Colon keeps the watch.\n".into(),
            )]));
            let proposed = git.commit_of(&older, vec![first], "An older proposal");
            git.refs.insert(WATCH_BRANCH.into(), proposed);
            let number = WATCH_PROPOSED.parse().expect("a number");
            let pull = git.pull_of(number, "An older proposal", WATCH_BRANCH, "main");
            git.pulls.insert(number, pull);
            git
        }

        fn tree_of(&mut self, files: BTreeMap<String, String>) -> String {
            let sha = sha_of(&serde_json::to_string(&files).expect("files"));
            self.trees.insert(sha.clone(), files);
            sha
        }

        fn commit_of(&mut self, tree: &str, parents: Vec<String>, message: &str) -> String {
            let sha = sha_of(&format!("{tree} {parents:?} {message}"));
            self.commits.insert(sha.clone(), (tree.into(), parents));
            sha
        }

        fn pull_of(&self, number: u64, title: &str, head: &str, base: &str) -> Value {
            json!({
                "number": number, "state": "open", "merged": false, "title": title,
                "html_url": format!("https://github.com/{WATCH}/pull/{number}"),
                "head": { "ref": head, "sha": self.refs.get(head) },
                "base": { "ref": base },
            })
        }

        /// The text of `path` at the head of `branch`.
        pub fn file_on(&self, branch: &str, path: &str) -> Option<String> {
            let (tree, _) = self.commits.get(self.refs.get(branch)?)?;
            self.trees.get(tree)?.get(path).cloned()
        }

        /// GitHub's answer to a request about [`WATCH`]'s git data or proposals; none for
        /// any other, which the recorded answers take.
        fn route(&mut self, method: &str, path: &str, body: &Value) -> Option<(u16, Value)> {
            let rest = path.strip_prefix(&format!("/repos/{WATCH}"))?;
            let text = |k: &str| body[k].as_str().unwrap_or_default().to_string();
            Some(match (method, rest) {
                ("GET", "") => (200, json!({ "full_name": WATCH, "default_branch": "main" })),
                ("GET", r) if r.starts_with("/git/ref/heads/") => {
                    let branch = &r["/git/ref/heads/".len()..];
                    match self.refs.get(branch) {
                        Some(sha) => (
                            200,
                            json!({ "ref": format!("refs/heads/{branch}"),
                                    "object": { "sha": sha, "type": "commit" } }),
                        ),
                        None => not_found(),
                    }
                }
                ("GET", r) if r.starts_with("/git/commits/") => {
                    let sha = &r["/git/commits/".len()..];
                    match self.commits.get(sha) {
                        Some((tree, parents)) => (
                            200,
                            json!({ "sha": sha, "tree": { "sha": tree },
                                    "parents": parents.iter().map(|p| json!({ "sha": p }))
                                        .collect::<Vec<_>>() }),
                        ),
                        None => not_found(),
                    }
                }
                ("GET", r) if r.starts_with("/contents/") => {
                    let (file, at) = r["/contents/".len()..].split_once("?ref=")?;
                    let held = self
                        .commits
                        .get(at)
                        .and_then(|(tree, _)| self.trees.get(tree))
                        .and_then(|files| files.get(file));
                    match held {
                        Some(text) => (
                            200,
                            json!({ "path": file, "type": "file", "encoding": "base64",
                                    "content": base64(text.as_bytes()) }),
                        ),
                        None => not_found(),
                    }
                }
                ("POST", "/git/trees") => {
                    let Some(mut files) = self.trees.get(&text("base_tree")).cloned() else {
                        return Some(invalid("base_tree is not a tree"));
                    };
                    for entry in body["tree"].as_array().into_iter().flatten() {
                        let file = entry["path"].as_str().unwrap_or_default().to_string();
                        match entry["content"].as_str() {
                            Some(content) => {
                                files.insert(file, content.into());
                            }
                            None if files.remove(&file).is_some() => {}
                            None => return Some(invalid("GitHub tree path not found")),
                        }
                    }
                    (201, json!({ "sha": self.tree_of(files) }))
                }
                ("POST", "/git/commits") => {
                    let parents = body["parents"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_str().map(str::to_string))
                        .collect();
                    let sha = self.commit_of(&text("tree"), parents, &text("message"));
                    (201, json!({ "sha": sha }))
                }
                ("POST", "/git/refs") => {
                    let name = text("ref");
                    let Some(branch) = name.strip_prefix("refs/heads/") else {
                        return Some(invalid("ref must start with refs/heads/"));
                    };
                    if self.refs.contains_key(branch) {
                        return Some(invalid("Reference already exists"));
                    }
                    self.refs.insert(branch.into(), text("sha"));
                    (
                        201,
                        json!({ "ref": name, "object": { "sha": text("sha") } }),
                    )
                }
                ("PATCH", r) if r.starts_with("/git/refs/heads/") => {
                    let branch = &r["/git/refs/heads/".len()..];
                    if !self.refs.contains_key(branch) || body["force"] != true {
                        return Some(invalid("Update is not a fast forward"));
                    }
                    self.refs.insert(branch.into(), text("sha"));
                    (200, json!({ "ref": format!("refs/heads/{branch}") }))
                }
                ("GET", r) if r.starts_with("/pulls?head=") => {
                    let query = &r["/pulls?head=".len()..];
                    let (head, _) = query.split_once("&state=open")?;
                    let branch = head.split_once(':').map_or(head, |(_, b)| b);
                    let open: Vec<&Value> = self
                        .pulls
                        .values()
                        .filter(|p| p["state"] == "open" && p["head"]["ref"] == branch)
                        .collect();
                    (200, json!(open))
                }
                ("POST", "/pulls") => {
                    let head = text("head");
                    if self
                        .pulls
                        .values()
                        .any(|p| p["state"] == "open" && p["head"]["ref"] == head.as_str())
                    {
                        return Some(invalid("A pull request already exists"));
                    }
                    let number = self.pulls.keys().max().map_or(70, |n| (*n).max(69) + 1);
                    let pull = self.pull_of(number, &text("title"), &head, &text("base"));
                    self.pulls.insert(number, pull.clone());
                    (201, pull)
                }
                (_, r) if r.starts_with("/pulls/") => {
                    let number: u64 = r["/pulls/".len()..].parse().ok()?;
                    let pull = self.pulls.get_mut(&number)?;
                    if method == "PATCH" && body["state"] == "closed" {
                        pull["state"] = "closed".into();
                    }
                    (200, pull.clone())
                }
                _ => return None,
            })
        }
    }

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

    /// A fake of GitHub's REST API for pull requests, answering with recorded answers
    /// and with any answer a test puts in with [`Pulls::reply`].
    #[derive(Clone)]
    pub struct Pulls {
        replies: Arc<Mutex<BTreeMap<String, Reply>>>,
        seen: Arc<Mutex<Vec<Seen>>>,
        base: String,
        git: Arc<Mutex<Git>>,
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
            for (cursor, page) in watch_pages() {
                replies.insert(closers_key(WATCH, cursor), Reply::Json(200, page));
            }
            replies.insert(
                references_key(WATCH, None),
                Reply::Json(200, watch_references()),
            );
            for (number, merged, at) in [
                (57, true, "2026-11-20T10:00:00Z"),
                (58, true, "2026-11-21T09:30:00Z"),
                (60, false, ""),
                (61, true, "2026-11-25T16:45:00Z"),
                (62, true, "2026-11-26T08:00:00Z"),
            ] {
                replies.insert(
                    format!("/repos/{WATCH}/pulls/{number}"),
                    Reply::Json(200, watch_pull(number, merged, at)),
                );
            }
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
                git: Arc::new(Mutex::new(Git::watch())),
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

        /// [`WATCH`]'s git data and proposals as they stand.
        pub fn git(&self) -> std::sync::MutexGuard<'_, Git> {
            self.git.lock().expect("git")
        }

        /// Reads one request from `stream`, answers it, and closes the connection.
        fn answer(&self, stream: TcpStream) {
            let Some((method, path, etag, body)) = read_request(&stream) else {
                return;
            };
            let key = if (method.as_str(), path.as_str()) == ("POST", "/graphql") {
                let asked = &body["variables"];
                let repo = format!(
                    "{}/{}",
                    asked["owner"].as_str().unwrap_or_default(),
                    asked["name"].as_str().unwrap_or_default()
                );
                let cursor = asked["cursor"].as_str();
                if body["query"]
                    .as_str()
                    .is_some_and(|q| q.contains("closingIssuesReferences"))
                {
                    references_key(&repo, cursor)
                } else {
                    closers_key(&repo, cursor)
                }
            } else {
                path.clone()
            };
            let routed = self
                .git
                .lock()
                .expect("git")
                .route(&method, &path, &body)
                .map(|(status, v)| Reply::Json(status, v));
            let reply = routed.or_else(|| self.replies.lock().expect("replies").get(&key).cloned());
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
