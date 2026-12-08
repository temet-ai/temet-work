//! GitLab merge requests and their pipelines, through the `glab` command
//! ([`crate::glab`]). Tests replay recorded `glab` output through [`Transport`].

pub use crate::glab::{Cli, Transport};
use crate::glab::{Failure, classify, encode, host_name};
use ::codehost::{
    BlockingCodeHost, CheckRun, Checks, CodeHostError, FileText, ProposedPull, Pull, PullOfCommit,
    PullState, RunState,
};
use serde_json::{Value, json};

/// The GitLab service.
pub struct GitLab {
    transport: Box<dyn Transport>,
    /// The host `glab` reaches, which the web addresses name.
    host: String,
}

impl Default for GitLab {
    /// Runs the real `glab`, on the host `GITLAB_HOST` names when the daemon has
    /// it, as `glab` does.
    fn default() -> Self {
        Self::with(Box::new(Cli)).host(&std::env::var("GITLAB_HOST").unwrap_or_default())
    }
}

impl GitLab {
    /// A GitLab code host that runs `glab` through `transport`, on gitlab.com.
    pub fn with(transport: Box<dyn Transport>) -> Self {
        Self {
            transport,
            host: "gitlab.com".into(),
        }
    }

    /// The same code host on `host`: a name, or an address whose scheme is
    /// dropped. An empty one leaves it as it was.
    pub fn host(mut self, host: &str) -> Self {
        if let Some(host) = host_name(host) {
            self.host = host;
        }
        self
    }

    fn run(&mut self, args: &[&str]) -> Result<String, CodeHostError> {
        self.transport.glab(args).map_err(failure)
    }

    /// `glab api` at `path` with `args` after it, read as JSON.
    fn api(&mut self, path: &str, args: &[&str]) -> Result<Value, CodeHostError> {
        let mut all = vec!["api", path];
        all.extend_from_slice(args);
        let out = self.run(&all)?;
        serde_json::from_str(&out).map_err(|e| parse_error("glab api", e))
    }

    /// `glab api` at `path`; none when GitLab has nothing there.
    fn api_if(&mut self, path: &str) -> Result<Option<Value>, CodeHostError> {
        match self.api(path, &[]) {
            Ok(v) => Ok(Some(v)),
            Err(CodeHostError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

fn failure(e: String) -> CodeHostError {
    match classify(e) {
        Failure::NotFound(e) => CodeHostError::NotFound(e),
        Failure::Denied(e) => CodeHostError::Denied(e),
        Failure::Other(e) => CodeHostError::Other(e),
    }
}

/// The merge request a proposal opened or found, from GitLab's answer.
fn proposed_of(m: &Value) -> Result<ProposedPull, CodeHostError> {
    let number = m
        .get("iid")
        .and_then(Value::as_u64)
        .ok_or_else(|| CodeHostError::Other("glab api gave no iid".into()))?;
    let address = m
        .get("web_url")
        .and_then(Value::as_str)
        .ok_or_else(|| CodeHostError::Other("glab api gave no web_url".into()))?;
    Ok(ProposedPull {
        number: number.to_string(),
        address: address.to_string(),
    })
}

/// What a pipeline's status and jobs say. A failure is reported as soon as one
/// job that may not fail has failed, so the author can start on it while others
/// still run. `name` is what a pipeline that failed with no failed job is called.
pub fn checks_of(status: &str, jobs: &[Value], name: &str) -> Checks {
    let failing: Vec<String> = jobs
        .iter()
        .filter(|j| j.get("status").and_then(Value::as_str) == Some("failed"))
        .filter(|j| j.get("allow_failure").and_then(Value::as_bool) != Some(true))
        .map(|j| {
            j.get("name")
                .and_then(Value::as_str)
                .unwrap_or("a job without a name")
                .to_string()
        })
        .collect();
    if !failing.is_empty() {
        return Checks::Failed { failing };
    }
    match status {
        "success" | "manual" | "skipped" => Checks::Passed,
        "failed" | "canceled" => Checks::Failed {
            failing: vec![name.to_string()],
        },
        _ => Checks::Pending,
    }
}

fn parse_error(what: &str, e: impl std::fmt::Display) -> CodeHostError {
    CodeHostError::Other(format!("{what}: {e}"))
}

impl GitLab {
    /// The merge request `number` of the project with API path segment `project`.
    fn request(&mut self, project: &str, number: &str) -> Result<Value, CodeHostError> {
        let out = self.run(&[
            "api",
            &format!("projects/{project}/merge_requests/{number}"),
        ])?;
        serde_json::from_str(&out).map_err(|e| parse_error("glab api", e))
    }

    /// The jobs of pipeline `id` that failed, run in the project `runs_in`.
    fn failed_jobs(&mut self, runs_in: &str, id: u64) -> Result<Vec<Value>, CodeHostError> {
        let out = self.run(&[
            "api",
            &format!("projects/{runs_in}/pipelines/{id}/jobs?scope[]=failed&per_page=100"),
        ])?;
        serde_json::from_str(&out).map_err(|e| parse_error("glab api jobs", e))
    }
}

/// The project a merge request's pipeline runs in, as an API path segment: a
/// merge request from a fork runs its pipeline in the fork.
fn runs_in(request: &Value, pipeline: &Value, project: &str) -> String {
    match pipeline.get("project_id").and_then(Value::as_u64) {
        Some(other)
            if request.get("source_project_id") != request.get("target_project_id")
                && request.get("source_project_id").and_then(Value::as_u64) == Some(other) =>
        {
            other.to_string()
        }
        _ => project.to_string(),
    }
}

/// What a job's `status` says, as a check's state.
fn run_state(status: &str) -> RunState {
    match status {
        "success" => RunState::Passed,
        "failed" => RunState::Failed,
        "manual" => RunState::Waiting,
        "skipped" => RunState::Skipped,
        "canceled" => RunState::Cancelled,
        _ => RunState::Running,
    }
}

/// What a pipeline is called when it failed with no failed job to name.
fn pipeline_name(pipeline: &Value, id: Option<u64>) -> String {
    match (pipeline.get("name").and_then(Value::as_str), id) {
        (Some(name), _) if !name.is_empty() => name.to_string(),
        (_, Some(id)) => format!("pipeline {id}"),
        _ => "the pipeline".into(),
    }
}

/// The merged merge request whose merge made `commit`, among the merge requests
/// GitLab links to it (`listed`): the one whose merge or squash commit it is, else
/// the only merged one; with its description.
fn merged_by(listed: &[Value], commit: &str) -> Option<PullOfCommit> {
    let merged: Vec<&Value> = listed
        .iter()
        .filter(|m| m.get("state").and_then(Value::as_str) == Some("merged"))
        .collect();
    let made = merged.iter().copied().find(|m| {
        ["merge_commit_sha", "squash_commit_sha"].iter().any(|k| {
            m.get(*k)
                .and_then(Value::as_str)
                .is_some_and(|sha| sha.eq_ignore_ascii_case(commit))
        })
    });
    let request = made.or(match merged.as_slice() {
        [only] => Some(*only),
        _ => None,
    })?;
    Some(PullOfCommit {
        number: request.get("iid").and_then(Value::as_u64)?.to_string(),
        text: request
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

impl BlockingCodeHost for GitLab {
    fn id(&self) -> &'static str {
        "gitlab"
    }

    fn pull(&mut self, repo: &str, number: &str, ci: bool) -> Result<Pull, CodeHostError> {
        let project = encode(repo);
        let v = self.request(&project, number)?;
        let iid = v
            .get("iid")
            .and_then(Value::as_u64)
            .ok_or_else(|| CodeHostError::Other("glab api gave no iid".into()))?;
        let state = match v.get("state").and_then(Value::as_str) {
            Some("merged") => PullState::Merged,
            Some("closed" | "locked") => PullState::Closed,
            _ => PullState::Open,
        };
        let pipeline = v
            .get("head_pipeline")
            .filter(|p| p.is_object())
            .or_else(|| v.get("pipeline").filter(|p| p.is_object()));
        let checks = match pipeline {
            _ if !ci => None,
            None => Some(Checks::None),
            Some(p) => {
                let status = p.get("status").and_then(Value::as_str).unwrap_or("pending");
                let id = p.get("id").and_then(Value::as_u64);
                let jobs = match (id, status) {
                    (Some(_), "success" | "manual" | "skipped") | (None, _) => Vec::new(),
                    (Some(id), _) => {
                        let runs_in = runs_in(&v, p, &project);
                        self.failed_jobs(&runs_in, id)?
                    }
                };
                Some(checks_of(status, &jobs, &pipeline_name(p, id)))
            }
        };
        Ok(Pull {
            number: iid.to_string(),
            state,
            checks,
            conflicting: v.get("has_conflicts").and_then(Value::as_bool) == Some(true),
            draft: false,
            branch: v
                .get("source_branch")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            head: String::new(),
            runs: None,
        })
    }

    fn merge(
        &mut self,
        repo: &str,
        number: &str,
        how: &str,
        head: Option<&str>,
    ) -> Result<(), CodeHostError> {
        let flag = match how {
            "squash" => Some("--squash"),
            "merge" => None,
            "rebase" => Some("--rebase"),
            other => {
                return Err(CodeHostError::Other(format!(
                    "no way to merge called {other}; squash, merge or rebase"
                )));
            }
        };
        let mut args = vec![
            "mr",
            "merge",
            number,
            "-R",
            repo,
            "--yes",
            "--auto-merge=false",
        ];
        args.extend(flag);
        if let Some(head) = head {
            args.extend(["--sha", head]);
        }
        self.run(&args).map(|_| ())
    }

    fn pull_of_commit(
        &mut self,
        repo: &str,
        commit: &str,
    ) -> Result<Option<PullOfCommit>, CodeHostError> {
        let project = encode(repo);
        let out = match self.run(&[
            "api",
            &format!("projects/{project}/repository/commits/{commit}/merge_requests"),
        ]) {
            Ok(out) => out,
            Err(CodeHostError::NotFound(why))
                if why.to_lowercase().contains("commit not found") =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let listed: Vec<Value> = serde_json::from_str(&out)
            .map_err(|e| parse_error("glab api merge requests of a commit", e))?;
        Ok(merged_by(&listed, commit))
    }

    fn address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}/{repo}", self.host))
    }

    fn pull_address(&self, repo: &str) -> Option<String> {
        Some(format!(
            "https://{}/{repo}/-/merge_requests/{{}}",
            self.host
        ))
    }

    fn clone_address(&self, repo: &str) -> Option<String> {
        Some(format!("https://{}/{repo}.git", self.host))
    }

    fn pull_ref(&self, number: &str) -> String {
        format!("refs/merge-requests/{number}/head")
    }

    /// One commit through `repository/commits` on the base head, with `force` so the branch
    /// is made or moved there, each file created, updated or deleted as the base head holds
    /// it. An open merge request from the branch is given before one is opened.
    fn propose_files(
        &mut self,
        repo: &str,
        base: Option<&str>,
        branch: &str,
        files: Vec<FileText>,
        title: &str,
        body: &str,
    ) -> Result<ProposedPull, CodeHostError> {
        let project = encode(repo);
        let at = format!("projects/{project}");
        let base = match base {
            Some(b) => b.to_string(),
            None => self.api(&at, &[])?["default_branch"]
                .as_str()
                .ok_or_else(|| CodeHostError::Other("glab api gave no default_branch".into()))?
                .to_string(),
        };
        let start =
            self.api(&format!("{at}/repository/branches/{}", encode(&base)), &[])?["commit"]["id"]
                .as_str()
                .ok_or_else(|| CodeHostError::Other(format!("glab api gave no head of {base}")))?
                .to_string();
        let mut actions = Vec::new();
        for f in files {
            let held = match self.api_if(&format!(
                "{at}/repository/files/{}?ref={start}",
                encode(&f.path)
            ))? {
                Some(found) => Some(
                    found["content_sha256"]
                        .as_str()
                        .ok_or_else(|| {
                            CodeHostError::Other(format!(
                                "glab api gave no content_sha256 for {}",
                                f.path
                            ))
                        })?
                        .to_string(),
                ),
                None => None,
            };
            if !codehost::still_to_write(&f, held.as_deref())? {
                continue;
            }
            let action = match (&f.text, held.is_some()) {
                (Some(_), true) => "update",
                (Some(_), false) => "create",
                (None, _) => "delete",
            };
            let mut one = json!({ "action": action, "file_path": f.path });
            if let Some(text) = f.text {
                one["content"] = text.into();
            }
            actions.push(one);
        }
        if actions.is_empty() {
            return Err(CodeHostError::Other(format!(
                "nothing to propose: {base} already holds the files as proposed"
            )));
        }
        let commit = json!({
            "branch": branch, "start_sha": start, "force": true,
            "commit_message": title, "actions": actions,
        });
        let path = format!("{at}/repository/commits");
        self.transport
            .glab_input(
                &[
                    "api",
                    "-X",
                    "POST",
                    &path,
                    "-H",
                    "Content-Type: application/json",
                    "--input",
                    "-",
                ],
                &commit.to_string(),
            )
            .map_err(failure)?;
        let open = self.api(
            &format!(
                "{at}/merge_requests?state=opened&source_branch={}",
                encode(branch)
            ),
            &[],
        )?;
        if let Some(m) = open.as_array().and_then(|ms| ms.first()) {
            return proposed_of(m);
        }
        let field = |k: &str, v: &str| format!("{k}={v}");
        let made = self.api(
            &format!("{at}/merge_requests"),
            &[
                "-X",
                "POST",
                "--raw-field",
                &field("source_branch", branch),
                "--raw-field",
                &field("target_branch", &base),
                "--raw-field",
                &field("title", title),
                "--raw-field",
                &field("description", body),
                "--raw-field",
                "remove_source_branch=true",
            ],
        )?;
        proposed_of(&made)
    }

    fn close_pull(&mut self, repo: &str, number: &str) -> Result<(), CodeHostError> {
        let project = encode(repo);
        match self.pull(repo, number, false)?.state {
            PullState::Merged => Err(CodeHostError::Other(format!(
                "merge request {number} has merged"
            ))),
            PullState::Closed => Ok(()),
            PullState::Open => self
                .api(
                    &format!("projects/{project}/merge_requests/{number}"),
                    &["-X", "PUT", "--raw-field", "state_event=close"],
                )
                .map(|_| ()),
        }
    }

    fn ci(&mut self, repo: &str, number: &str) -> Result<Vec<CheckRun>, CodeHostError> {
        let project = encode(repo);
        let v = self.request(&project, number)?;
        let pipeline = v
            .get("head_pipeline")
            .filter(|p| p.is_object())
            .or_else(|| v.get("pipeline").filter(|p| p.is_object()));
        let Some(pipeline) = pipeline else {
            return Ok(Vec::new());
        };
        let Some(id) = pipeline.get("id").and_then(Value::as_u64) else {
            return Ok(Vec::new());
        };
        let runs_in = runs_in(&v, pipeline, &project);
        let out = self.run(&[
            "api",
            &format!("projects/{runs_in}/pipelines/{id}/jobs?per_page=100"),
        ])?;
        let jobs: Vec<Value> =
            serde_json::from_str(&out).map_err(|e| parse_error("glab api jobs", e))?;
        let mut runs = Vec::new();
        for job in &jobs {
            let text = |k: &str| job.get(k).and_then(Value::as_str);
            let state = run_state(text("status").unwrap_or("pending"));
            let name = match (text("stage"), text("name")) {
                (Some(stage), Some(name)) if !stage.is_empty() => format!("{stage}: {name}"),
                (_, Some(name)) => name.to_string(),
                _ => "a job without a name".into(),
            };
            let summary = if state == RunState::Failed
                && job.get("allow_failure").and_then(Value::as_bool) == Some(true)
            {
                "failed, allowed to fail".to_string()
            } else {
                String::new()
            };
            let log = match (state, job.get("id").and_then(Value::as_u64)) {
                (RunState::Failed, Some(job_id)) => self
                    .run(&["api", &format!("projects/{runs_in}/jobs/{job_id}/trace")])
                    .ok(),
                _ => None,
            };
            runs.push(CheckRun {
                name,
                state,
                log,
                summary,
                address: text("web_url").map(str::to_string),
            });
        }
        Ok(runs)
    }

    fn main_pipeline(&mut self, repo: &str, number: &str) -> Result<Checks, CodeHostError> {
        let project = encode(repo);
        let v = self.request(&project, number)?;
        if v.get("state").and_then(Value::as_str) != Some("merged") {
            return Err(CodeHostError::Other(format!(
                "merge request {number} has not merged"
            )));
        }
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        let sha = text("merge_commit_sha")
            .or_else(|| text("squash_commit_sha"))
            .or_else(|| text("sha"))
            .ok_or_else(|| CodeHostError::Other("glab api gave no merged commit".into()))?;
        let branch = text("target_branch")
            .ok_or_else(|| CodeHostError::Other("glab api gave no target branch".into()))?;
        let out = self.run(&[
            "api",
            &format!(
                "projects/{project}/pipelines?sha={sha}&ref={}",
                encode(branch)
            ),
        ])?;
        let pipelines: Vec<Value> =
            serde_json::from_str(&out).map_err(|e| parse_error("glab api pipelines", e))?;
        let Some(p) = pipelines.first() else {
            return Ok(Checks::None);
        };
        let status = p.get("status").and_then(Value::as_str).unwrap_or("pending");
        let id = p.get("id").and_then(Value::as_u64);
        let jobs = match (id, status) {
            (Some(_), "success" | "skipped") | (None, _) => Vec::new(),
            (Some(id), _) => self.failed_jobs(&project, id)?,
        };
        let name = pipeline_name(p, id);
        match checks_of(status, &jobs, &name) {
            Checks::Passed if status == "manual" => {
                let at = p
                    .get("web_url")
                    .and_then(Value::as_str)
                    .map_or_else(String::new, |url| format!(" ({url})"));
                Err(CodeHostError::Other(format!(
                    "{name} on {branch}{at} is held at a manual job; it passes once someone runs it"
                )))
            }
            checks => Ok(checks),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{REPO, Recorded};
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<Vec<String>>>>;

    /// Remembers the arguments it was run with and answers with `reply`.
    struct Spy(Seen, Result<String, String>);

    impl Transport for Spy {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            self.0
                .lock()
                .expect("lock")
                .push(args.iter().map(ToString::to_string).collect());
            self.1.clone()
        }
    }

    fn job(name: &str, status: &str, allow: bool) -> Value {
        json!({"name": name, "status": status, "allow_failure": allow})
    }

    #[test]
    fn the_code_is_on_gitlab_or_the_host_gitlab_host_names() {
        let at = |host: GitLab| host.address("ankh-morpork/watch/clacks");
        assert_eq!(
            at(GitLab::with(Box::new(Recorded))).as_deref(),
            Some("https://gitlab.com/ankh-morpork/watch/clacks")
        );
        for host in ["git.example.com", "https://git.example.com/"] {
            assert_eq!(
                at(GitLab::with(Box::new(Recorded)).host(host)).as_deref(),
                Some("https://git.example.com/ankh-morpork/watch/clacks")
            );
        }
    }

    #[test]
    fn a_merge_request_is_on_gitlab_by_its_number() {
        let host = GitLab::with(Box::new(Recorded)).host("git.example.com");
        assert_eq!(
            host.pull_address("ankh-morpork/watch").as_deref(),
            Some("https://git.example.com/ankh-morpork/watch/-/merge_requests/{}")
        );
    }

    #[test]
    fn a_merge_commit_gives_the_merged_merge_request_that_made_it() {
        let mut host = GitLab::with(Box::new(Recorded));
        let found = host
            .pull_of_commit(REPO, "4b1d0c7e")
            .expect("recorded")
            .expect("a merge request");
        assert_eq!(found.number, "7");
        assert_eq!(
            found.text,
            "Adds the rota the night watch keeps.\n\nCloses #3"
        );
        assert_eq!(
            host.pull_of_commit(REPO, crate::fixture::NO_COMMIT),
            Ok(None)
        );
        let seen = Seen::default();
        let mut missing = GitLab::with(Box::new(Spy(
            Arc::clone(&seen),
            Err("glab: 404 Project Not Found (HTTP 404)".into()),
        )));
        assert!(matches!(
            missing.pull_of_commit("ankh-morpork/watch", "4b1d0c7e"),
            Err(CodeHostError::NotFound(_))
        ));
        assert_eq!(
            seen.lock().expect("lock")[0],
            [
                "api",
                "projects/ankh-morpork%2Fwatch/repository/commits/4b1d0c7e/merge_requests"
            ]
        );
        let request = |iid: u64, state: &str, merge: Option<&str>, squash: Option<&str>| {
            json!({
                "iid": iid,
                "state": state,
                "merge_commit_sha": merge,
                "squash_commit_sha": squash,
                "description": format!("Closes #{iid}"),
            })
        };
        let of = |listed: Vec<Value>| merged_by(&listed, "c0ffee").map(|p| p.number);
        assert_eq!(
            of(vec![
                request(7, "merged", Some("beef"), None),
                request(8, "merged", None, Some("c0ffee")),
            ])
            .as_deref(),
            Some("8")
        );
        assert_eq!(
            of(vec![
                request(7, "closed", Some("c0ffee"), None),
                request(8, "merged", None, None),
            ])
            .as_deref(),
            Some("8")
        );
        assert_eq!(
            of(vec![
                request(7, "merged", Some("beef"), None),
                request(8, "merged", None, None),
            ]),
            None
        );
        assert_eq!(of(vec![request(7, "opened", None, None)]), None);
    }

    #[test]
    fn reads_a_pull_requests_branch() {
        let mut host = GitLab::with(Box::new(Recorded));
        assert_eq!(
            host.pull(REPO, "7", true).expect("recorded").branch,
            "night-watch"
        );
        let body = json!({"iid": 3, "state": "opened", "source_branch": "watch-12-night-shift"});
        let mut host = GitLab::with(Box::new(Spy(Seen::default(), Ok(body.to_string()))));
        assert_eq!(
            host.pull(REPO, "3", true).expect("parses").branch,
            "watch-12-night-shift"
        );
        let none = json!({"iid": 3, "state": "opened"});
        let mut host = GitLab::with(Box::new(Spy(Seen::default(), Ok(none.to_string()))));
        assert_eq!(host.pull(REPO, "3", true).expect("parses").branch, "");
    }

    #[test]
    fn reads_a_merged_request_whose_pipeline_passed() {
        let pull = GitLab::with(Box::new(Recorded))
            .pull(REPO, "7", true)
            .expect("recorded");
        assert_eq!(pull.number, "7", "the iid, not the global id");
        assert_eq!(pull.state, PullState::Merged);
        assert_eq!(pull.checks, Some(Checks::Passed));
        assert!(!pull.conflicting);
    }

    #[test]
    fn reads_the_main_pipeline_of_the_commit_a_request_merged_as() {
        let mut host = GitLab::with(Box::new(Recorded));
        assert_eq!(host.main_pipeline(REPO, "7"), Ok(Checks::Passed));
        assert!(host.main_pipeline(REPO, "8").is_err(), "8 has not merged");
    }

    /// A merged request, then the pipelines of its commit.
    struct Main(&'static str);

    impl Transport for Main {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            Ok(if args[1].contains("/jobs") {
                "[]".into()
            } else if args[1].contains("/pipelines?") {
                assert!(args[1].ends_with("pipelines?sha=abc&ref=release%2F2"));
                self.0.into()
            } else {
                json!({"iid": 3, "state": "merged", "merge_commit_sha": null,
                    "squash_commit_sha": "abc", "sha": "head", "target_branch": "release/2"})
                .to_string()
            })
        }
    }

    #[test]
    fn a_main_pipeline_that_is_missing_held_or_failed_does_not_pass() {
        let read = |pipelines| GitLab::with(Box::new(Main(pipelines))).main_pipeline(REPO, "3");
        assert_eq!(read("[]"), Ok(Checks::None));
        assert_eq!(
            read(r#"[{"id":1,"status":"manual","web_url":"https://gitlab.example.com/p/1"}]"#),
            Err(CodeHostError::Other(
                "pipeline 1 on release/2 (https://gitlab.example.com/p/1) is held at a manual \
                 job; it passes once someone runs it"
                    .into()
            ))
        );
        assert_eq!(
            read(r#"[{"id":1,"status":"running"}]"#),
            Ok(Checks::Pending)
        );
        assert_eq!(
            read(r#"[{"id":1,"status":"failed"}]"#),
            Ok(Checks::Failed {
                failing: vec!["pipeline 1".into()]
            })
        );
    }

    #[test]
    fn reads_an_open_request_with_a_failed_job() {
        let pull = GitLab::with(Box::new(Recorded))
            .pull(REPO, "8", true)
            .expect("recorded");
        assert_eq!(pull.state, PullState::Open);
        assert_eq!(
            pull.checks,
            Some(Checks::Failed {
                failing: vec!["unit-tests".into()]
            }),
            "the job that may fail is not counted"
        );
    }

    #[test]
    fn asks_for_the_request_with_the_path_encoded() {
        let seen = Seen::default();
        let mut host = GitLab::with(Box::new(Spy(seen.clone(), Err("boom".into()))));
        let _ = host.pull("group/sub/project", "12", true);
        assert_eq!(
            *seen.lock().expect("lock"),
            vec![vec![
                "api",
                "projects/group%2Fsub%2Fproject/merge_requests/12"
            ]]
        );
    }

    #[test]
    fn reads_the_request_state_and_conflicts() {
        for (state, want) in [
            ("opened", PullState::Open),
            ("merged", PullState::Merged),
            ("closed", PullState::Closed),
            ("locked", PullState::Closed),
        ] {
            let body = json!({"iid": 3, "id": 999, "state": state, "has_conflicts": true});
            let mut host = GitLab::with(Box::new(Spy(Seen::default(), Ok(body.to_string()))));
            let pull = host.pull(REPO, "3", true).expect("parses");
            assert_eq!(pull.state, want, "{state}");
            assert_eq!(pull.number, "3");
            assert!(pull.conflicting);
            assert_eq!(pull.checks, Some(Checks::None), "no pipeline");
        }
    }

    #[test]
    fn maps_each_pipeline_status() {
        for (status, want) in [
            ("running", Checks::Pending),
            ("pending", Checks::Pending),
            ("created", Checks::Pending),
            ("waiting_for_resource", Checks::Pending),
            ("waiting", Checks::Pending),
            ("preparing", Checks::Pending),
            ("scheduled", Checks::Pending),
            ("success", Checks::Passed),
            ("manual", Checks::Passed),
            ("skipped", Checks::Passed),
            (
                "failed",
                Checks::Failed {
                    failing: vec!["pipeline 5".into()],
                },
            ),
            (
                "canceled",
                Checks::Failed {
                    failing: vec!["pipeline 5".into()],
                },
            ),
        ] {
            assert_eq!(checks_of(status, &[], "pipeline 5"), want, "{status}");
        }
    }

    #[test]
    fn a_failed_job_is_reported_while_others_still_run() {
        let jobs = [
            job("build", "success", false),
            job("lint", "failed", true),
            job("unit-tests", "failed", false),
            job("deploy", "running", false),
        ];
        assert_eq!(
            checks_of("running", &jobs, "pipeline 5"),
            Checks::Failed {
                failing: vec!["unit-tests".into()]
            }
        );
        assert_eq!(
            checks_of("running", &jobs[..2], "pipeline 5"),
            Checks::Pending,
            "a job allowed to fail does not fail the pipeline"
        );
    }

    /// Answers a request from a fork with a failed pipeline, then its jobs.
    struct Fork(Seen);

    impl Transport for Fork {
        fn glab(&mut self, args: &[&str]) -> Result<String, String> {
            self.0
                .lock()
                .expect("lock")
                .push(args.iter().map(ToString::to_string).collect());
            Ok(if args[1].contains("/jobs") {
                "[]".into()
            } else {
                json!({"iid": 4, "state": "opened", "source_project_id": 77, "target_project_id": 5501,
                    "head_pipeline": {"id": 9, "project_id": 77, "status": "failed", "name": "nightly"}})
                .to_string()
            })
        }
    }

    #[test]
    fn a_read_without_ci_asks_for_the_merge_request_alone() {
        let seen = Seen::default();
        let pull = GitLab::with(Box::new(Fork(seen.clone())))
            .pull(REPO, "4", false)
            .expect("parses");
        assert_eq!(pull.checks, None);
        assert_eq!(seen.lock().expect("lock").len(), 1, "no jobs asked for");
    }

    #[test]
    fn a_fork_pipeline_is_read_in_the_fork_and_named_when_no_job_is() {
        let seen = Seen::default();
        let pull = GitLab::with(Box::new(Fork(seen.clone())))
            .pull(REPO, "4", true)
            .expect("parses");
        assert_eq!(
            pull.checks,
            Some(Checks::Failed {
                failing: vec!["nightly".into()]
            })
        );
        assert_eq!(
            seen.lock().expect("lock")[1][1],
            "projects/77/pipelines/9/jobs?scope[]=failed&per_page=100"
        );
    }

    #[test]
    fn the_merge_setting_picks_the_arguments_glab_gets() {
        for (how, extra) in [
            ("squash", Some("--squash")),
            ("merge", None),
            ("rebase", Some("--rebase")),
        ] {
            let seen = Seen::default();
            let mut host = GitLab::with(Box::new(Spy(seen.clone(), Ok(String::new()))));
            host.merge(REPO, "7", how, None).expect("merges");
            let mut want = vec![
                "mr",
                "merge",
                "7",
                "-R",
                REPO,
                "--yes",
                "--auto-merge=false",
            ];
            want.extend(extra);
            assert_eq!(*seen.lock().expect("lock"), vec![want], "{how}");
        }
        let seen = Seen::default();
        let mut host = GitLab::with(Box::new(Spy(seen.clone(), Ok(String::new()))));
        host.merge(REPO, "7", "squash", Some("c0ffee"))
            .expect("merges");
        assert_eq!(
            seen.lock().expect("lock")[0][7..],
            ["--squash", "--sha", "c0ffee"]
        );
        let mut host = GitLab::with(Box::new(Recorded));
        assert!(
            host.merge(REPO, "7", "fast-forward", None)
                .is_err_and(|e| e.to_string().contains("squash, merge or rebase"))
        );
    }

    #[test]
    fn glab_errors_map_to_the_contract_errors() {
        let read = |msg: &str| {
            GitLab::with(Box::new(Spy(Seen::default(), Err(msg.into()))))
                .pull(REPO, "1", true)
                .expect_err("fails")
        };
        assert!(matches!(
            read("GET https://gitlab.example.com/api/v4/x: 404 Not Found"),
            CodeHostError::NotFound(_)
        ));
        for msg in ["merge request not found", "glab: 404 Nothing (HTTP 404)"] {
            assert!(matches!(read(msg), CodeHostError::NotFound(_)), "{msg}");
        }
        let url = "Get https://gitlab.example.com/api/v4/merge_requests/403: timed out";
        assert!(matches!(read(url), CodeHostError::Other(_)));
        for msg in [
            "401 Unauthorized",
            "403 Forbidden",
            "you do not have permission",
        ] {
            assert!(matches!(read(msg), CodeHostError::Denied(_)), "{msg}");
        }
        assert_eq!(
            read("connection reset"),
            CodeHostError::Other("connection reset".into())
        );
    }

    #[test]
    fn reads_every_job_of_a_failing_pipeline_as_a_check() {
        let runs = GitLab::with(Box::new(Recorded))
            .ci(REPO, "8")
            .expect("recorded");
        let seen: Vec<(&str, RunState)> = runs.iter().map(|r| (r.name.as_str(), r.state)).collect();
        assert_eq!(
            seen,
            vec![
                ("deploy: nightly", RunState::Cancelled),
                ("deploy: e2e", RunState::Running),
                ("deploy: release", RunState::Waiting),
                ("build: package", RunState::Skipped),
                ("test: lint", RunState::Failed),
                ("test: unit-tests", RunState::Failed),
                ("build: build", RunState::Passed),
            ]
        );
        assert_eq!(
            runs[5].address.as_deref(),
            Some("https://gitlab.example.com/example-group/example-project/-/jobs/70002")
        );
    }

    #[test]
    fn a_failed_job_carries_its_whole_trace_and_no_other_job_has_a_log() {
        let runs = GitLab::with(Box::new(Recorded))
            .ci(REPO, "8")
            .expect("recorded");
        let trace = include_str!("../tests/fixtures/job-70002-trace.txt");
        let unit = runs
            .iter()
            .find(|r| r.name == "test: unit-tests")
            .expect("job");
        assert_eq!(unit.log.as_deref(), Some(trace));
        assert!(trace.contains("section_start:") && trace.contains("\x1b["));
        assert!(unit.summary.is_empty());
        assert_eq!(runs.iter().filter(|r| r.log.is_some()).count(), 1);
    }

    #[test]
    fn a_failed_job_that_may_fail_says_so_and_keeps_its_check_when_its_trace_cannot_be_read() {
        let runs = GitLab::with(Box::new(Recorded))
            .ci(REPO, "8")
            .expect("recorded");
        let lint = runs.iter().find(|r| r.name == "test: lint").expect("job");
        assert_eq!(lint.state, RunState::Failed);
        assert_eq!(lint.log, None);
        assert_eq!(lint.summary, "failed, allowed to fail");
        assert!(lint.address.is_some());
    }

    #[test]
    fn a_request_with_no_pipeline_has_no_checks_and_one_that_is_missing_is_an_error() {
        let body = json!({"iid": 3, "state": "opened"}).to_string();
        let mut host = GitLab::with(Box::new(Spy(Seen::default(), Ok(body))));
        assert_eq!(host.ci(REPO, "3"), Ok(Vec::new()));
        let mut host = GitLab::with(Box::new(Recorded));
        assert!(matches!(
            host.ci(REPO, "999999999"),
            Err(CodeHostError::NotFound(_))
        ));
    }

    #[test]
    fn runs_nothing_in_the_sandbox() {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            assert!(Cli.glab(&["--version"]).is_err());
            assert!(Cli.glab_input(&["--version"], "{}").is_err());
        }
    }

    fn file(path: &str, text: Option<&str>, replaces: Option<&str>) -> FileText {
        FileText {
            path: path.into(),
            text: text.map(str::to_string),
            replaces: replaces.map(codehost::hash_of),
        }
    }

    #[test]
    fn a_proposal_over_a_file_that_changed_since_the_gates_record_commits_nothing() {
        use crate::fixture::{AGENTS, Proposing};
        let glab = Proposing::default();
        let mut host = GitLab::with(Box::new(glab.clone()));
        for (files, path) in [
            (
                vec![file(
                    "AGENTS.md",
                    Some("Sam Vimes keeps the watch with Nobby.\n"),
                    Some("Carrot keeps the watch.\n"),
                )],
                "AGENTS.md",
            ),
            (
                vec![file(
                    "docs/ORDERS.md",
                    Some("Report at dawn.\n"),
                    Some(AGENTS),
                )],
                "docs/ORDERS.md",
            ),
        ] {
            let refused = host.propose_files(REPO, None, "temet-work/gate-7", files, "gate-7", "");
            assert!(
                refused.as_ref().is_err_and(|e| e
                    .to_string()
                    .contains(&format!("{path} changed since the gate's record"))),
                "{refused:?}"
            );
        }
        let commits = glab
            .seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|a| a.iter().any(|w| w == "--input"))
            .count();
        assert_eq!(commits, 0);
    }

    #[test]
    fn a_proposal_commits_with_force_from_the_default_branchs_head_and_opens_one_merge_request() {
        use crate::fixture::{AGENTS, Proposing};
        let glab = Proposing::default();
        let mut host = GitLab::with(Box::new(glab.clone()));
        let files = vec![
            file(
                "AGENTS.md",
                Some("Sam Vimes keeps the watch with Nobby.\n"),
                Some(AGENTS),
            ),
            file(
                "docs/ORDERS.md",
                Some("Report to the Yard at dawn.\n"),
                None,
            ),
            file("docs/OLD.md", None, None),
        ];
        let mut call = || {
            host.propose_files(
                REPO,
                None,
                "temet-work/gate-7",
                files.clone(),
                "gate-7: change AGENTS.md",
                "The watch grows.",
            )
        };
        let first = call().expect("proposed");
        assert_eq!(first.number, "13");
        assert_eq!(
            first.address,
            format!("https://gitlab.com/{REPO}/-/merge_requests/13")
        );
        assert_eq!(call().expect("proposed again"), first);
        let repo = glab.repo.lock().expect("repo");
        assert_eq!(repo.requests.len(), 2, "the older proposal's and this one");
        assert_eq!(
            repo.file_on("temet-work/gate-7", "AGENTS.md").as_deref(),
            Some("Sam Vimes keeps the watch with Nobby.\n")
        );
        assert_eq!(
            repo.file_on("temet-work/gate-7", "docs/ORDERS.md")
                .as_deref(),
            Some("Report to the Yard at dawn.\n")
        );
        assert_eq!(repo.file_on("main", "AGENTS.md").as_deref(), Some(AGENTS));
        let commits = glab
            .seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|a| a.iter().any(|w| w == "--input"))
            .count();
        assert_eq!(commits, 2, "each call commits once");
    }

    #[test]
    fn a_proposal_on_a_branch_with_an_open_merge_request_gives_that_one() {
        use crate::fixture::{AGENTS, PROPOSED, PROPOSED_BRANCH, Proposing};
        let glab = Proposing::default();
        let mut host = GitLab::with(Box::new(glab.clone()));
        let proposed = host
            .propose_files(
                REPO,
                Some("main"),
                PROPOSED_BRANCH,
                vec![file(
                    "AGENTS.md",
                    Some("Carrot keeps the watch.\n"),
                    Some(AGENTS),
                )],
                "gate-3: change AGENTS.md",
                "",
            )
            .expect("proposed");
        assert_eq!(proposed.number, PROPOSED);
        let repo = glab.repo.lock().expect("repo");
        assert_eq!(repo.requests.len(), 1);
        assert_eq!(
            repo.file_on(PROPOSED_BRANCH, "AGENTS.md").as_deref(),
            Some("Carrot keeps the watch.\n")
        );
    }

    #[test]
    fn closing_a_merge_request_closes_an_open_one_once_and_refuses_a_merged_one() {
        use crate::fixture::{PROPOSED, Proposing};
        let glab = Proposing::default();
        let mut host = GitLab::with(Box::new(glab.clone()));
        host.close_pull(REPO, PROPOSED).expect("closed");
        assert_eq!(
            host.pull(REPO, PROPOSED, false).expect("read").state,
            PullState::Closed
        );
        host.close_pull(REPO, PROPOSED).expect("closed again");
        let puts = glab
            .seen
            .lock()
            .expect("seen")
            .iter()
            .filter(|a| a.iter().any(|w| w == "PUT"))
            .count();
        assert_eq!(puts, 1);
        assert!(
            host.close_pull(REPO, "7")
                .is_err_and(|e| e.to_string().contains("has merged"))
        );
    }
}
