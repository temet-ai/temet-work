//! Recorded `glab` output for tests of [`crate::codehost::GitLab`] and
//! [`crate::tracker::GitLab`]. Behind the `fixture` feature, which no build of
//! temet-work turns on.

#[cfg(feature = "codehost")]
pub use code::{AGENTS, NO_COMMIT, PROPOSED, PROPOSED_BRANCH, Proposing, REPO, Recorded, Repo};
#[cfg(feature = "tracker")]
pub use issues::{BASE, Issues, LIST, MILESTONES, PROJECT};

#[cfg(feature = "codehost")]
mod code {
    use crate::glab::Transport;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    /// The project the recordings are of.
    pub const REPO: &str = "example-group/example-project";

    /// A commit the project does not have.
    pub const NO_COMMIT: &str = "0000000000000000000000000000000000000000";

    /// Replays `glab` output made up in the shape `glab api` prints, for
    /// [`REPO`]: merge request 7, merged with a passing pipeline, with the merge
    /// requests of its merge commit, and 8, open with a failed job.
    pub struct Recorded;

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

    /// The branch of [`REPO`] a proposal already put files on, with open merge request
    /// [`PROPOSED`] from it.
    pub const PROPOSED_BRANCH: &str = "temet-work/gate-3";

    /// The open merge request from [`PROPOSED_BRANCH`].
    pub const PROPOSED: &str = "12";

    /// The text of `AGENTS.md` on [`REPO`]'s default branch, `main`.
    pub const AGENTS: &str = "Sam Vimes keeps the watch.\n";

    /// [`REPO`]'s commits, branches and the merge requests proposals open.
    pub struct Repo {
        /// Each commit's files, path to text, by the commit's id.
        pub commits: BTreeMap<String, BTreeMap<String, String>>,
        /// The commit at the head of each branch.
        pub branches: BTreeMap<String, String>,
        /// The merge requests from proposals, by iid.
        pub requests: BTreeMap<u64, Value>,
    }

    impl Repo {
        /// The text of `path` at the head of `branch`.
        pub fn file_on(&self, branch: &str, path: &str) -> Option<String> {
            self.commits
                .get(self.branches.get(branch)?)?
                .get(path)
                .cloned()
        }

        fn request(iid: u64, source: &str, target: &str, title: &str) -> Value {
            json!({
                "iid": iid, "state": "opened", "title": title, "has_conflicts": false,
                "source_branch": source, "target_branch": target,
                "web_url": format!("https://gitlab.com/{REPO}/-/merge_requests/{iid}"),
            })
        }
    }

    /// A `glab api` call read back from its arguments: its method, path and raw fields.
    fn call_of(args: &[&str]) -> (String, String, BTreeMap<String, String>) {
        let (mut method, mut path, mut fields) =
            ("GET".to_string(), String::new(), BTreeMap::new());
        let mut rest = args.iter().skip(1);
        while let Some(a) = rest.next() {
            match *a {
                "-X" => method = rest.next().map_or_else(String::new, ToString::to_string),
                "-H" | "--input" => {
                    rest.next();
                }
                "--raw-field" => {
                    if let Some((k, v)) = rest.next().and_then(|f| f.split_once('=')) {
                        fields.insert(k.to_string(), v.to_string());
                    }
                }
                p => path = p.to_string(),
            }
        }
        (method, path, fields)
    }

    /// [`Recorded`], with [`REPO`]'s commits, branches and proposals' merge requests kept
    /// as GitLab keeps them: `main` holds `AGENTS.md`, and [`PROPOSED_BRANCH`] has an open
    /// merge request. Every run is noted.
    #[derive(Clone)]
    pub struct Proposing {
        /// The repository as it stands.
        pub repo: Arc<Mutex<Repo>>,
        /// Every run, as its arguments.
        pub seen: Arc<Mutex<Vec<Vec<String>>>>,
    }

    impl Default for Proposing {
        fn default() -> Self {
            let main = BTreeMap::from([("AGENTS.md".to_string(), AGENTS.to_string())]);
            let older = BTreeMap::from([(
                "AGENTS.md".to_string(),
                "Fred Colon keeps the watch.\n".to_string(),
            )]);
            let iid = PROPOSED.parse().expect("a number");
            Self {
                repo: Arc::new(Mutex::new(Repo {
                    commits: BTreeMap::from([("c0".into(), main), ("c1".into(), older)]),
                    branches: BTreeMap::from([
                        ("main".into(), "c0".into()),
                        (PROPOSED_BRANCH.into(), "c1".into()),
                    ]),
                    requests: BTreeMap::from([(
                        iid,
                        Repo::request(iid, PROPOSED_BRANCH, "main", "An older proposal"),
                    )]),
                })),
                seen: Arc::default(),
            }
        }
    }

    impl Proposing {
        fn answer(&self, args: &[&str]) -> Option<Result<String, String>> {
            let (method, path, fields) = call_of(args);
            let base = format!("projects/{}", crate::glab::encode(REPO));
            let rest = path.strip_prefix(&base)?;
            let mut repo = self.repo.lock().expect("repo");
            let decode = |s: &str| s.replace("%2F", "/");
            let found = |v: Value| Some(Ok(v.to_string()));
            match (method.as_str(), rest) {
                ("GET", "") => {
                    found(json!({ "path_with_namespace": REPO, "default_branch": "main" }))
                }
                ("GET", r) if r.starts_with("/repository/branches/") => {
                    let name = decode(&r["/repository/branches/".len()..]);
                    match repo.branches.get(&name) {
                        Some(id) => found(json!({ "name": name, "commit": { "id": id } })),
                        None => Some(Err("glab: 404 Branch Not Found (HTTP 404)".into())),
                    }
                }
                ("GET", r) if r.starts_with("/repository/files/") => {
                    let (file, at) = r["/repository/files/".len()..].split_once("?ref=")?;
                    let file = decode(file);
                    match repo.commits.get(at).and_then(|c| c.get(&file)) {
                        Some(text) => found(json!({
                            "file_path": file, "ref": at,
                            "content_sha256": codehost::hash_of(text),
                        })),
                        None => Some(Err("glab: 404 File Not Found (HTTP 404)".into())),
                    }
                }
                ("GET", r) if r.starts_with("/merge_requests?state=opened&source_branch=") => {
                    let source = decode(&r["/merge_requests?state=opened&source_branch=".len()..]);
                    let open: Vec<&Value> = repo
                        .requests
                        .values()
                        .filter(|m| m["state"] == "opened" && m["source_branch"] == source.as_str())
                        .collect();
                    found(json!(open))
                }
                ("POST", "/merge_requests") => {
                    let source = fields.get("source_branch").cloned().unwrap_or_default();
                    if repo
                        .requests
                        .values()
                        .any(|m| m["state"] == "opened" && m["source_branch"] == source.as_str())
                    {
                        return Some(Err(
                            "glab: 409 Another open merge request already exists (HTTP 409)".into(),
                        ));
                    }
                    let iid = repo.requests.keys().max().map_or(13, |n| (*n).max(12) + 1);
                    let made = Repo::request(
                        iid,
                        &source,
                        fields.get("target_branch").map_or("", String::as_str),
                        fields.get("title").map_or("", String::as_str),
                    );
                    repo.requests.insert(iid, made.clone());
                    found(made)
                }
                (_, r) if r.starts_with("/merge_requests/") => {
                    let iid: u64 = r["/merge_requests/".len()..].parse().ok()?;
                    let request = repo.requests.get_mut(&iid)?;
                    if method == "PUT"
                        && fields.get("state_event").map(String::as_str) == Some("close")
                    {
                        request["state"] = "closed".into();
                    }
                    found(request.clone())
                }
                _ => None,
            }
        }

        fn commit(&self, input: &str) -> Result<String, String> {
            let body: Value = serde_json::from_str(input).map_err(|e| format!("glab: {e}"))?;
            let mut repo = self.repo.lock().expect("repo");
            let text = |k: &str| body[k].as_str().unwrap_or_default().to_string();
            let branch = text("branch");
            if repo.branches.contains_key(&branch) && body["force"] != true {
                return Err("glab: 400 A branch called this already exists (HTTP 400)".into());
            }
            let Some(mut files) = repo.commits.get(&text("start_sha")).cloned() else {
                return Err("glab: 400 start_sha is not a commit (HTTP 400)".into());
            };
            for action in body["actions"].as_array().into_iter().flatten() {
                let file = action["file_path"].as_str().unwrap_or_default().to_string();
                let held = files.contains_key(&file);
                match (action["action"].as_str(), held) {
                    (Some("create"), false) | (Some("update"), true) => {
                        let content = action["content"].as_str().unwrap_or_default();
                        files.insert(file, content.into());
                    }
                    (Some("delete"), true) => {
                        files.remove(&file);
                    }
                    _ => {
                        return Err(format!(
                            "glab: 400 A file with this name doesn't exist or already exists: {file} (HTTP 400)"
                        ));
                    }
                }
            }
            let id = format!("c{}", repo.commits.len());
            repo.commits.insert(id.clone(), files);
            repo.branches.insert(branch, id.clone());
            Ok(json!({ "id": id }).to_string())
        }
    }

    impl Transport for Proposing {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            self.seen
                .lock()
                .expect("seen")
                .push(args.iter().map(ToString::to_string).collect());
            self.answer(args).unwrap_or_else(|| Recorded.glab(args))
        }

        fn glab_input(&mut self, args: &[&str], input: &str) -> Result<String, String> {
            self.seen
                .lock()
                .expect("seen")
                .push(args.iter().map(ToString::to_string).collect());
            let (method, path, _) = call_of(args);
            let commits = format!("projects/{}/repository/commits", crate::glab::encode(REPO));
            if method == "POST" && path == commits {
                return self.commit(input);
            }
            Err("glab: 404 Not Found".into())
        }
    }
}

#[cfg(feature = "tracker")]
mod issues {
    use crate::glab::Transport;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    pub const PROJECT: &str = "ankh-morpork/watch";
    pub const BASE: &str = "projects/ankh-morpork%2Fwatch";
    pub const LIST: &str = "issues?state=opened&issue_type=issue&order_by=created_at&sort=asc\
                    &per_page=100&page=";
    pub const MILESTONES: &str = "milestones?state=active&include_ancestors=true&per_page=100";
    const ISSUES_PAGE_1: &str = include_str!("../tests/fixtures/tracker-issues-page-1.json");
    const MILESTONES_FIXTURE: &str = include_str!("../tests/fixtures/tracker-milestones.json");

    type Seen = Arc<Mutex<Vec<Vec<String>>>>;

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

    /// GitLab issues replayed for the made-up project `ankh-morpork/watch`: open
    /// issues 3, 5 and 8, a closed issue 1, and its milestones and its group's. A write
    /// changes what later reads give, and every run is noted.
    #[derive(Clone)]
    pub struct Issues {
        seen: Seen,
        issues: Arc<Mutex<Vec<Value>>>,
    }

    impl Issues {
        /// The project as recorded, with no run noted yet.
        pub fn new() -> Self {
            let mut issues: Vec<Value> = serde_json::from_str(ISSUES_PAGE_1).expect("json");
            issues.push(
                json!({"iid": 1, "title": "Find the dragon", "description": "",
            "state": "closed", "milestone": null}),
            );
            Self {
                seen: Seen::default(),
                issues: Arc::new(Mutex::new(issues)),
            }
        }

        /// Every `glab` run so far, each as its arguments.
        pub fn seen(&self) -> Vec<Vec<String>> {
            self.seen.lock().expect("lock").clone()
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

    const NOT_FOUND: &str = "glab: 404 Not found (HTTP 404)";

    impl Transport for Issues {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            self.seen
                .lock()
                .expect("lock")
                .push(args.iter().map(ToString::to_string).collect());
            let call = read(args);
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
                    let made = json!({"iid": iid, "title": call.fields["title"],
                    "description": call.fields["description"], "state": "opened",
                    "milestone": milestone});
                    issues.push(made.clone());
                    Ok(made.to_string())
                }
                (method, _) => {
                    let (key, notes) = match rest.strip_prefix("issues/") {
                        Some(k) => match k.strip_suffix("/notes") {
                            Some(k) => (k, true),
                            None => (k, false),
                        },
                        None => return Err(format!("unrecorded: {args:?}")),
                    };
                    let i = self.issue(key).ok_or_else(|| NOT_FOUND.to_string())?;
                    let mut issues = self.issues.lock().expect("lock");
                    match (method, notes) {
                        ("GET", false) => Ok(issues[i].to_string()),
                        ("POST", true) => {
                            Ok(json!({"id": 9001, "body": call.fields["body"]}).to_string())
                        }
                        ("PUT", false) => {
                            for (k, v) in &call.fields {
                                match (k.as_str(), v.as_str()) {
                                    ("title", t) => issues[i]["title"] = t.into(),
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
