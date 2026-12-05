use std::io::{BufRead, BufReader, Read, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use ::mirror::contract::{self, Harness};
use ::mirror::{After, Mirror, Write, Written};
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

/// What the stand-in holds of ankh-morpork/watch.
struct State {
    /// Open and closed issues, and the issue-list item of a pull request.
    issues: Vec<Value>,
    pulls: Vec<Value>,
    /// The next write is made and its connection closed with no answer.
    lose: bool,
    /// The issues and pull requests the lists answer with while they lag
    /// behind the writes, as GitHub's cached lists do after a write.
    lagging: Option<(Vec<Value>, Vec<Value>)>,
    seen: Vec<Seen>,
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
        // GitHub links it as blocked by #2; its text's line names #9, which
        // does not count.
        "body": "Depends on #9\nRelated: #3",
        "issue_dependencies_summary": {"blocked_by": 1, "total_blocked_by": 1},
        "html_url": format!("https://example.com/{REPO}/issues/{number}"),
        "state": state,
        "milestone": {"number": 1},
        "labels": [{"name": "area: boots", "color": "d94fb0"}],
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
            lose: false,
            lagging: None,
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
        let api = Api::new(&self.base, Some("a-test-token")).expect("api");
        GitHub::on(Ok(Arc::new(api)), None)
    }

    fn seen(&self) -> Vec<Seen> {
        self.state.lock().expect("state").seen.clone()
    }

    fn writes(&self) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|s| s.method != "GET" && !s.path.starts_with("/graphql"))
            .collect()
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
    if method != "GET" && std::mem::take(&mut state.lose) {
        // Made, and the answer never comes.
        state.seen.push(Seen {
            method,
            path,
            status: 0,
        });
        return;
    }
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
    let missing = (404, json!({"message": "Not Found"}));
    if path == "/user" {
        return (200, json!({"login": "vimes"}));
    }
    if path == "/graphql" {
        // Issue 1 is linked to the branch of pull request 12, which names no
        // issue, and to one on a fork, which is left out.
        return (
            200,
            json!({"data": {"repository": {"issues": {
                "pageInfo": {"hasNextPage": false, "endCursor": null},
                "nodes": [{"number": 1, "linkedBranches": {"nodes": [
                    {"ref": {"name": "misc", "repository": {"nameWithOwner": REPO}}},
                    {"ref": {"name": "elsewhere", "repository": {"nameWithOwner": "klatch/watch"}}}
                ]}}]
            }}}}),
        );
    }
    let Some(rest) = path.strip_prefix(&format!("/repos/{REPO}")) else {
        return missing;
    };
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let parts: Vec<&str> = rest.trim_start_matches('/').split('/').collect();
    let number = |s: &str| s.parse::<u64>().ok();
    let at = |list: &[Value], n: u64| list.iter().position(|i| i["number"].as_u64() == Some(n));
    match (method, parts.as_slice()) {
        ("GET", [""]) => (
            200,
            json!({"default_branch": "main", "html_url": format!("https://example.com/{REPO}")}),
        ),
        ("GET", ["milestones"]) => (
            200,
            json!([{"number": 1, "title": "Night Watch", "state": "open", "description": null,
                    "due_on": null, "open_issues": 1, "closed_issues": 1,
                    "html_url": format!("https://example.com/{REPO}/milestone/1")}]),
        ),
        ("GET", ["labels"]) => (
            200,
            json!([{"name": "area: boots", "color": "d94fb0", "description": null, "id": 7}]),
        ),
        // Every issue is blocked by #2 here, and by an issue of another
        // repository, which is not one of this one's.
        ("GET", ["issues", _, "dependencies", "blocked_by"]) => (
            200,
            json!([
                {"number": 2, "repository_url": format!("https://api.github.com/repos/{REPO}")},
                {"number": 4, "repository_url": "https://api.github.com/repos/klatch/watch"},
            ]),
        ),
        ("GET", ["branches"]) => (
            200,
            json!([{"name": "main", "commit": {"sha": "mmm"}},
                   {"name": "vimes-boots", "commit": {"sha": "aaa"}},
                   {"name": "misc", "commit": {"sha": "ccc"}}]),
        ),
        ("GET", ["issues"]) => {
            let wanted = if query.contains("state=closed") {
                "closed"
            } else if query.contains("state=all") {
                ""
            } else {
                "open"
            };
            let creator = query.split('&').find_map(|kv| kv.strip_prefix("creator="));
            let issues = state.lagging.as_ref().map_or(&state.issues, |l| &l.0);
            let list = issues
                .iter()
                .filter(|i| wanted.is_empty() || i["state"] == wanted)
                .filter(|i| creator.is_none_or(|c| i["user"]["login"] == c))
                .cloned()
                .collect();
            (200, Value::Array(list))
        }
        ("GET", ["pulls"]) => (
            200,
            Value::Array(
                state
                    .lagging
                    .as_ref()
                    .map_or(&state.pulls, |l| &l.1)
                    .clone(),
            ),
        ),
        ("GET", ["pulls", n]) => match number(n).and_then(|n| at(&state.pulls, n)) {
            Some(i) => (200, state.pulls[i].clone()),
            None => missing,
        },
        ("GET", ["commits", sha, "check-runs"]) => {
            let runs = match *sha {
                "aaa" => json!([
                    {"id": 1, "name": "test", "status": "completed", "conclusion": "failure",
                     "html_url": "https://example.com/runs/1"},
                    {"id": 2, "name": "lint", "status": "completed", "conclusion": "success",
                     "html_url": "https://example.com/runs/2"}]),
                "ccc" => json!([{"id": 3, "name": "test", "status": "in_progress",
                     "conclusion": null, "html_url": "https://example.com/runs/3"}]),
                _ => json!([{"id": 4, "name": "test", "status": "completed",
                     "conclusion": "success", "html_url": "https://example.com/runs/4"}]),
            };
            (200, json!({"total_count": 1, "check_runs": runs}))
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
            made["labels"] = json!(
                body["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| json!({"name": l, "color": "888888"}))
                    .collect::<Vec<_>>()
            );
            made["milestone"] = body["milestone"]
                .as_u64()
                .map_or(Value::Null, |m| json!({"number": m}));
            state.issues.push(made.clone());
            (201, made)
        }
        ("PUT", ["issues", n, "labels"]) => match number(n).and_then(|n| at(&state.issues, n)) {
            Some(i) => {
                let labels: Vec<Value> = body["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| json!({"name": l, "color": "888888"}))
                    .collect();
                state.issues[i]["labels"] = json!(labels);
                (200, json!(labels))
            }
            None => missing,
        },
        ("PATCH", ["issues", n]) => match number(n).and_then(|n| at(&state.issues, n)) {
            Some(i) => {
                state.issues[i]["milestone"] = body["milestone"]
                    .as_u64()
                    .map_or(Value::Null, |m| json!({"number": m}));
                (200, state.issues[i].clone())
            }
            None => missing,
        },
        ("PUT", ["pulls", n, "merge"]) => match number(n).and_then(|n| at(&state.pulls, n)) {
            Some(i) if state.pulls[i]["merged"] == true || state.pulls[i]["state"] != "open" => {
                (405, json!({"message": "Pull Request is not mergeable"}))
            }
            Some(i) => {
                let p = &mut state.pulls[i];
                p["merged"] = json!(true);
                p["state"] = json!("closed");
                p["merged_at"] = json!(iso(now_ms()));
                p["merge_commit_sha"] = json!("m3rg3d");
                (
                    200,
                    json!({"sha": "m3rg3d", "merged": true, "message": "Pull Request successfully merged"}),
                )
            }
            None => missing,
        },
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
    let mut stand = Stand::new();
    let github = stand.github();
    assert_eq!(contract::check(&github, &mut stand), Ok(()));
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
    // The open issue, with what GitHub links it as blocked by in this
    // repository, what its description relates and its linked branch on this
    // repository; the pull request the list also holds is left out.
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
    // Closed in the last week only, with when.
    let closed = state["closed"].as_array().expect("closed");
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(closed[0]["number"], 3);
    assert_eq!(closed[0]["state"], "closed");
    assert!(closed[0]["closed_at"].is_string());
    // The open pull requests; the closed one on no issue is left out. The one
    // on a linked branch works on that issue, with whether it merges and its
    // checks; the other has none.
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
    assert!(unlinked.get("merge_state").is_none());
    // Check runs by commit: the working pull request's head and main's head.
    assert_eq!(
        state["checks"],
        json!({
            "ccc": {"branch": "misc", "runs": [{"id": 3, "name": "test", "status": "in_progress", "conclusion": null}]},
            "mmm": {"branch": "main", "runs": [{"id": 4, "name": "test", "status": "completed", "conclusion": "success"}]},
        })
    );
}

#[test]
fn a_state_asked_again_within_a_minute_reads_nothing_and_a_write_reads_again() {
    let stand = Stand::new();
    let github = stand.github();
    wait(github.state(REPO)).expect("a state");
    let first = stand.seen().len();
    wait(github.state(REPO)).expect("a state");
    assert_eq!(stand.seen().len(), first, "read again within a minute");
    let made = wait(github.write(
        REPO,
        &Write::Labels {
            issue: 1,
            labels: vec!["area: roof".into()],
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
    let state = wait(github.state(REPO)).expect("a state");
    assert_eq!(state["issues"][0]["labels"][0]["name"], "area: roof");
    // The lists that did not change came back 304, and GraphQL was not asked
    // again: the open issues changed, but only in their labels.
    let again: Vec<Seen> = stand.seen().into_iter().skip(first + 1).collect();
    assert!(again.iter().any(|s| s.status == 304), "{again:?}");
}

#[test]
fn an_issue_made_by_another_user_or_before_the_write_is_not_found() {
    let stand = Stand::new();
    let github = stand.github();
    // Issue 1's title, but made forty days ago: not this write's.
    let old = Write::Issue {
        title: "Sam Vimes's boots let the rain in".into(),
        body: "Depends on #2\nRelated: #3".into(),
        labels: Vec::new(),
        milestone: None,
    };
    assert_eq!(wait(github.find(REPO, &old, now_ms())), Ok(None));
    // A merge not made is not found.
    let merge = Write::Merge {
        pull: 10,
        method: None,
        sha: None,
    };
    assert_eq!(wait(github.find(REPO, &merge, 0)), Ok(None));
}

#[test]
fn a_refused_merge_and_a_missing_issue_fail_for_good() {
    let stand = Stand::new();
    let github = stand.github();
    let merge = Write::Merge {
        pull: 11,
        method: None,
        sha: None,
    };
    let refused = wait(github.write(REPO, &merge)).expect_err("refused");
    assert_eq!(refused.after, After::Refused);
    assert_eq!(refused.status, Some(405));
    assert_eq!(refused.why, "Pull Request is not mergeable");
    let gone = Write::Move {
        issue: 99,
        milestone: Some(1),
    };
    assert_eq!(
        wait(github.write(REPO, &gone)).expect_err("missing").after,
        After::Refused
    );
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
        s.lagging = Some((s.issues.clone(), s.pulls.clone()));
    }

    fn catch_up(&self) {
        self.state.lock().expect("state").lagging = None;
    }
}

#[test]
fn a_write_that_is_done_is_in_the_state_while_the_lists_lag() {
    let stand = Stand::new();
    let github = stand.github();
    wait(github.state(REPO)).expect("a state");
    stand.lag();
    let made = wait(github.write(
        REPO,
        &Write::Issue {
            title: "Nobby's ferret".into(),
            body: "It bit the Patrician.".into(),
            labels: vec!["area: boots".into()],
            milestone: Some(1),
        },
    ))
    .expect("made");
    let Written::Issue { issue: n, .. } = made else {
        panic!("{made:?}")
    };
    wait(github.write(
        REPO,
        &Write::Labels {
            issue: 1,
            labels: vec!["area: roof".into()],
        },
    ))
    .expect("labels");
    wait(github.write(
        REPO,
        &Write::Move {
            issue: 1,
            milestone: None,
        },
    ))
    .expect("moved");
    wait(github.write(
        REPO,
        &Write::Merge {
            pull: 12,
            method: None,
            sha: None,
        },
    ))
    .expect("merged");
    let check = |state: &Value| {
        let issues = state["issues"].as_array().expect("issues");
        let new = issues
            .iter()
            .find(|i| i["number"] == n)
            .expect("the new issue");
        assert_eq!(new["title"], "Nobby's ferret");
        assert_eq!(new["milestone"], 1);
        assert_eq!(new["labels"][0]["name"], "area: boots");
        assert_eq!(new["linked_branches"], json!([]));
        let one = issues.iter().find(|i| i["number"] == 1).expect("issue 1");
        assert_eq!(
            one["labels"],
            json!([{"name": "area: roof", "color": "#888888"}])
        );
        assert_eq!(one["milestone"], Value::Null);
        // Merged, or, once the lists show it, gone: a merged pull request
        // on no issue is not listed, as in TemeT's own sync.
        if let Some(pull) = state["pulls"]
            .as_array()
            .expect("pulls")
            .iter()
            .find(|p| p["number"] == 12)
        {
            assert_eq!(pull["state"], "merged");
            assert!(pull["merged_at"].is_string());
        }
    };
    // The lists still answer as before the writes.
    let lagging = wait(github.state(REPO)).expect("a state");
    check(&lagging);
    let merged_listed = |state: &Value| {
        state["pulls"]
            .as_array()
            .expect("pulls")
            .iter()
            .any(|p| p["number"] == 12 && p["state"] == "merged")
    };
    assert!(
        merged_listed(&lagging),
        "the lagging list still lists pull 12, as merged"
    );
    // From memory, the same.
    check(&wait(github.state(REPO)).expect("a state"));
    // Once the lists show the writes, what they show is given, and nothing
    // is laid over it twice.
    stand.catch_up();
    let slot = github.slot(REPO);
    wait(slot.lock()).stale = true;
    let caught = wait(github.state(REPO)).expect("a state");
    check(&caught);
    let count = caught["issues"]
        .as_array()
        .expect("issues")
        .iter()
        .filter(|i| i["number"] == n)
        .count();
    assert_eq!(count, 1);
    assert!(
        wait(slot.lock()).made.is_empty(),
        "the lists show every write"
    );
}
