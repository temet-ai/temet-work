//! Recorded `glab` output for tests of [`crate::codehost::GitLab`] and
//! [`crate::tracker::GitLab`]. Behind the `fixture` feature, which no build of
//! temet-work turns on.

#[cfg(feature = "codehost")]
pub use code::{NO_COMMIT, REPO, Recorded, Tidy};
#[cfg(feature = "tracker")]
pub use issues::{BASE, Issues, LIST, MILESTONES, PROJECT};

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The account `glab` is signed in as.
pub const ME: &str = "carrot";
const NOT_FOUND: &str = "glab: 404 Not found (HTTP 404)";

/// A `glab api` call, read back from its arguments.
struct Call {
    method: String,
    path: String,
    fields: BTreeMap<String, String>,
}

fn read(args: &[&str]) -> Call {
    assert_eq!(args.first(), Some(&"api"), "{args:?}");
    let mut call = Call {
        method: "GET".into(),
        path: String::new(),
        fields: BTreeMap::new(),
    };
    let mut rest = args[1..].iter();
    while let Some(a) = rest.next() {
        match *a {
            "-X" => call.method = rest.next().expect("a method").to_string(),
            "--raw-field" | "--field" => {
                let (k, v) = rest
                    .next()
                    .and_then(|f| f.split_once('='))
                    .expect("key=value");
                call.fields.insert(k.into(), v.into());
            }
            path => call.path = path.into(),
        }
    }
    call
}

/// The notes of a project's issues or merge requests, and what a list of all of them, open
/// and closed, gives. Every run is noted.
#[derive(Clone)]
pub struct Notes {
    seen: Arc<Mutex<Vec<Vec<String>>>>,
    /// Each note, with the path of what it is on.
    pub kept: Arc<Mutex<Vec<(String, Value)>>>,
    /// The issues or merge requests there are, newest first.
    pub all: Arc<Mutex<Vec<Value>>>,
}

impl Notes {
    /// No notes on `all`.
    pub fn on(all: Vec<Value>) -> Self {
        Self {
            seen: Arc::default(),
            kept: Arc::default(),
            all: Arc::new(Mutex::new(all)),
        }
    }

    /// Every `glab` run so far, each as its arguments.
    pub fn seen(&self) -> Vec<Vec<String>> {
        self.seen.lock().expect("lock").clone()
    }

    /// Keeps a note that `author` wrote on `at`, such as `projects/P/issues/3`.
    pub fn add(&self, at: &str, author: &str, body: &str) -> Value {
        let mut kept = self.kept.lock().expect("lock");
        let note = json!({"id": 9001 + kept.len(), "body": body, "author": {"username": author}});
        kept.push((at.into(), note.clone()));
        note
    }

    /// The answer to a call for notes or for a list of all; none for another call.
    fn answer(&self, call: &Call) -> Option<Result<String, String>> {
        if call.path == "user" {
            return Some(Ok(json!({ "username": ME }).to_string()));
        }
        let (path, query) = call.path.split_once('?').unwrap_or((&call.path, ""));
        let page = |items: Vec<Value>| {
            let of = |name: &str| {
                query
                    .split('&')
                    .find_map(|q| q.strip_prefix(name)?.parse::<usize>().ok())
                    .unwrap_or(1)
            };
            let size = of("per_page=");
            let from = (of("page=") - 1) * size;
            Value::from_iter(items.into_iter().skip(from).take(size)).to_string()
        };
        if query.contains("created_after=") {
            return Some(Ok(page(self.all.lock().expect("lock").clone())));
        }
        let (at, id) = path.split_once("/notes")?;
        let has = |v: &Value| at.ends_with(&format!("/{}", v["iid"]));
        if !self.all.lock().expect("lock").iter().any(has) {
            return Some(Err(NOT_FOUND.into()));
        }
        if call.method == "POST" {
            return Some(Ok(self.add(at, ME, &call.fields["body"]).to_string()));
        }
        let mut kept = self.kept.lock().expect("lock");
        let mut here = kept.iter_mut().filter(|(on, _)| on == at).map(|(_, n)| n);
        let Some(id) = id.strip_prefix('/') else {
            return Some(Ok(page(here.map(|n| n.clone()).collect())));
        };
        let id: Option<u64> = id.parse().ok();
        let Some(note) = here.find(|n| id.is_some() && n["id"].as_u64() == id) else {
            return Some(Err(NOT_FOUND.into()));
        };
        if call.method == "PUT" {
            note["body"] = call.fields["body"].clone().into();
        }
        Some(Ok(note.to_string()))
    }
}

impl crate::glab::Transport for Notes {
    fn glab(&mut self, args: &[&str]) -> Result<String, String> {
        self.seen
            .lock()
            .expect("lock")
            .push(args.iter().map(ToString::to_string).collect());
        self.answer(&read(args))
            .unwrap_or_else(|| Err(NOT_FOUND.into()))
    }
}

#[cfg(feature = "codehost")]
mod code {
    use crate::glab::Transport;

    /// The project the recordings are of.
    pub const REPO: &str = "example-group/example-project";

    /// A commit the project does not have.
    pub const NO_COMMIT: &str = "0000000000000000000000000000000000000000";

    /// Replays `glab` output made up in the shape `glab api` prints, for
    /// [`REPO`]: merge request 7, merged with a passing pipeline, with the merge
    /// requests of its merge commit, and 8, open with a failed job.
    pub struct Recorded;

    pub struct Tidy(
        pub &'static str,
        pub std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    );

    impl Transport for Tidy {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            use serde_json::json;
            let ["api", path] = args else {
                panic!("unexpected write")
            };
            self.1.lock().unwrap().push(path.to_string());
            let head = "a".repeat(40);
            let reply = match path.strip_prefix("projects/ankh-morpork%2Fwatch").unwrap() {
                "" => {
                    json!({"path_with_namespace":"ankh-morpork/watch","http_url_to_repo":"https://example.com/ankh-morpork/watch.git",
                    "id":23,"default_branch":if self.0=="default"{"rota"}else{"main"},"remove_source_branch_after_merge":self.0=="auto"})
                }
                "/merge_requests/12" => {
                    json!({"iid":12,"source_project_id":if self.0=="fork"{45}else{23},
                    "target_project_id":23,"state":"merged","source_branch":"rota","sha":head,"merge_commit_sha":"c".repeat(40),
                    "should_remove_source_branch":self.0=="request","force_remove_source_branch":self.0=="force"})
                }
                "/merge_requests?state=opened&source_branch=rota&per_page=1" => {
                    if self.0 == "open" {
                        json!([{}])
                    } else {
                        json!([])
                    }
                }
                "/merge_requests?state=opened&target_branch=rota&per_page=1" => {
                    if self.0 == "destination" {
                        json!([{"target_branch":"rota"}])
                    } else {
                        json!([])
                    }
                }
                "/repository/branches/rota" if self.0 == "absent" => {
                    return Err("glab: 404 Branch Not Found (HTTP 404)".into());
                }
                "/repository/branches/rota" => {
                    json!({"name":"rota","default":false,"commit":{"id":head}})
                }
                _ => panic!("unexpected read {path}"),
            };
            Ok(reply.to_string())
        }
    }

    impl Transport for Recorded {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            let base = "projects/example-group%2Fexample-project";
            if args == ["api", &format!("{base}/merge_requests/7")] {
                return Ok(include_str!("../tests/fixtures/mr-7-merged.json").into());
            }
            if args == ["api", &format!("{base}/merge_requests/8")] {
                return Ok(include_str!("../tests/fixtures/mr-8-failed.json").into());
            }
            if args
                == [
                    "api",
                    &format!("{base}/pipelines/9002/jobs?scope[]=failed&per_page=100"),
                ]
            {
                return Ok(include_str!("../tests/fixtures/pipeline-9002-jobs.json").into());
            }
            if args
                == [
                    "api",
                    &format!("{base}/repository/commits/4b1d0c7e/merge_requests"),
                ]
            {
                return Ok(
                    include_str!("../tests/fixtures/commit-4b1d0c7e-merge-requests.json").into(),
                );
            }
            if args
                == [
                    "api",
                    &format!("{base}/repository/commits/{NO_COMMIT}/merge_requests"),
                ]
            {
                return Err("glab: 404 Commit Not Found (HTTP 404)".into());
            }
            if args == ["api", &format!("{base}/pipelines?sha=4b1d0c7e&ref=main")] {
                return Ok(include_str!("../tests/fixtures/main-pipelines.json").into());
            }
            if args == ["api", &format!("{base}/pipelines/9002/jobs?per_page=100")] {
                return Ok(include_str!("../tests/fixtures/pipeline-9002-all-jobs.json").into());
            }
            if args == ["api", &format!("{base}/pipelines/9001/jobs?per_page=100")] {
                return Ok(include_str!("../tests/fixtures/pipeline-9001-jobs.json").into());
            }
            if args == ["api", &format!("{base}/jobs/70002/trace")] {
                return Ok(include_str!("../tests/fixtures/job-70002-trace.txt").into());
            }
            Err("glab: 404 Not Found".into())
        }
    }
}

#[cfg(feature = "tracker")]
mod issues {
    use super::{NOT_FOUND, Notes, read};
    use crate::glab::Transport;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    pub const PROJECT: &str = "ankh-morpork/watch";
    pub const BASE: &str = "projects/ankh-morpork%2Fwatch";
    pub const LIST: &str = "issues?state=opened&issue_type=issue&order_by=created_at&sort=asc\
                    &per_page=100&page=";
    pub const MILESTONES: &str = "milestones?state=active&include_ancestors=true&per_page=100";
    const ISSUES_PAGE_1: &str = include_str!("../tests/fixtures/tracker-issues-page-1.json");
    const MILESTONES_FIXTURE: &str = include_str!("../tests/fixtures/tracker-milestones.json");

    /// GitLab issues replayed for the made-up project `ankh-morpork/watch`: open
    /// issues 3, 5 and 8, a closed issue 1, and its milestones and its group's. A write
    /// changes what later reads give, and every run is noted.
    #[derive(Clone)]
    pub struct Issues {
        issues: Arc<Mutex<Vec<Value>>>,
        /// The notes on its issues.
        pub notes: Notes,
    }

    impl Issues {
        /// The project as recorded, with no run noted yet.
        pub fn new() -> Self {
            let mut issues: Vec<Value> = serde_json::from_str(ISSUES_PAGE_1).expect("json");
            issues.push(
                json!({"iid": 1, "title": "Find the dragon", "description": "",
            "state": "closed", "milestone": null}),
            );
            let notes = Notes::on(issues);
            Self {
                issues: Arc::clone(&notes.all),
                notes,
            }
        }

        /// Every `glab` run so far, each as its arguments.
        pub fn seen(&self) -> Vec<Vec<String>> {
            self.notes.seen()
        }

        fn issue(&self, key: &str) -> Option<usize> {
            let iid: u64 = key.parse().ok()?;
            self.issues
                .lock()
                .expect("lock")
                .iter()
                .position(|i| i["iid"] == iid)
        }
    }

    impl Transport for Issues {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            self.notes
                .seen
                .lock()
                .expect("lock")
                .push(args.iter().map(ToString::to_string).collect());
            let call = read(args);
            if let Some(said) = self.notes.answer(&call) {
                return said;
            }
            let Some(rest) = call.path.strip_prefix(&format!("{BASE}/")) else {
                return Err("glab: 404 Project Not Found (HTTP 404)".into());
            };
            let at = |s: &str| rest.strip_prefix(s);
            match (call.method.as_str(), rest) {
                ("GET", MILESTONES) => Ok(MILESTONES_FIXTURE.into()),
                ("GET", _) if at(LIST).is_some() => {
                    if at(LIST) != Some("1") {
                        return Ok("[]".into());
                    }
                    let mut open: Vec<Value> = self
                        .issues
                        .lock()
                        .expect("lock")
                        .iter()
                        .filter(|i| i["state"] == "opened")
                        .cloned()
                        .collect();
                    open.sort_by_key(|i| i["iid"].as_u64());
                    Ok(Value::from(open).to_string())
                }
                ("POST", "issues") => {
                    let mut issues = self.issues.lock().expect("lock");
                    let iid = issues
                        .iter()
                        .filter_map(|i| i["iid"].as_u64())
                        .max()
                        .unwrap_or(0)
                        + 1;
                    let milestone = match call.fields.get("milestone_id") {
                        None => Value::Null,
                        Some(id) => {
                            let all: Vec<Value> =
                                serde_json::from_str(MILESTONES_FIXTURE).expect("json");
                            all.into_iter()
                                .find(|m| m["id"].as_u64() == id.parse().ok())
                                .ok_or_else(|| "glab: 400 Bad Request (HTTP 400)".to_string())?
                        }
                    };
                    let labels: Vec<&str> = call
                        .fields
                        .get("labels")
                        .into_iter()
                        .flat_map(|l| l.split(','))
                        .collect();
                    let made = json!({"iid": iid, "title": call.fields["title"],
                    "description": call.fields["description"], "state": "opened",
                    "labels": labels, "milestone": milestone});
                    issues.push(made.clone());
                    Ok(made.to_string())
                }
                (method, _) => {
                    let Some(key) = rest.strip_prefix("issues/") else {
                        return Err(format!("unrecorded: {args:?}"));
                    };
                    let i = self.issue(key).ok_or_else(|| NOT_FOUND.to_string())?;
                    let mut issues = self.issues.lock().expect("lock");
                    match method {
                        "GET" => Ok(issues[i].to_string()),
                        "PUT" => {
                            for (k, v) in &call.fields {
                                match (k.as_str(), v.as_str()) {
                                    ("title", t) => issues[i]["title"] = t.into(),
                                    ("description", text) => issues[i]["description"] = text.into(),
                                    ("add_labels", names) => {
                                        let labels = &mut issues[i]["labels"];
                                        if labels.is_null() {
                                            *labels = json!([]);
                                        }
                                        let list = labels.as_array_mut().unwrap();
                                        for name in names.split(',') {
                                            if !list.iter().any(|l| l == name) {
                                                list.push(json!(name));
                                            }
                                        }
                                    }
                                    ("state_event", "close") => {
                                        issues[i]["state"] = "closed".into()
                                    }
                                    ("state_event", "reopen") => {
                                        issues[i]["state"] = "opened".into();
                                    }
                                    _ => return Err(format!("unrecorded: {args:?}")),
                                }
                            }
                            Ok(issues[i].to_string())
                        }
                        _ => Err(format!("unrecorded: {args:?}")),
                    }
                }
            }
        }
    }

    impl Default for Issues {
        fn default() -> Self {
            Self::new()
        }
    }
}
