use super::{BlockingCodeHost, CodeHostError, GitLab, encode, parse_error};
use ::codehost::tidy::{Checked, Delete, failed, keep, valid_repo, verified};
use serde_json::Value;

impl GitLab {
    fn read_source(&mut self, route: &str) -> Result<Value, CodeHostError> {
        let text = self
            .transport
            .glab_within(&["api", route], std::time::Duration::from_secs(30))
            .map_err(|err| {
                if err.contains("HTTP 404") || err.contains("404 Not Found") {
                    CodeHostError::NotFound(err)
                } else {
                    CodeHostError::Other(err)
                }
            })?;
        serde_json::from_str(&text).map_err(|e| parse_error("glab api", e))
    }

    pub(super) fn delete_sources(
        &mut self,
        repo: &str,
        targets: &[Delete],
    ) -> Result<Vec<Checked>, CodeHostError> {
        if !valid_repo(repo) || !targets.iter().any(Delete::valid) {
            return Ok(vec![keep("invalid source"); targets.len()]);
        }
        let policy = self.read_source(&format!("projects/{}", encode(repo)))?;
        Ok(targets
            .iter()
            .map(|t| {
                self.check_source(repo, &policy, t)
                    .unwrap_or_else(|_| failed())
            })
            .collect())
    }

    fn check_source(
        &mut self,
        repo: &str,
        policy: &Value,
        t: &Delete,
    ) -> Result<Checked, CodeHostError> {
        let Some(url) = self.clone_address(repo) else {
            return Ok(keep("missing repository address"));
        };
        let (Some(id), Some(default), Some(auto)) = (
            policy["id"].as_u64(),
            policy["default_branch"].as_str(),
            policy["remove_source_branch_after_merge"].as_bool(),
        ) else {
            return Ok(keep("unknown branch policy"));
        };
        if !t.valid()
            || policy["path_with_namespace"] != repo
            || policy["http_url_to_repo"] != url
            || default.is_empty()
            || default == t.branch
        {
            return Ok(keep("unverified repository or default branch"));
        }
        let project = encode(repo);
        let mr = self.read_source(&format!("projects/{project}/merge_requests/{}", t.number))?;
        if mr["state"] != "merged"
            || mr["iid"].as_u64().map(|n| n.to_string()).as_ref() != Some(&t.number)
            || mr["source_project_id"] != id
            || mr["target_project_id"] != id
            || mr["source_branch"] != t.branch
            || mr["sha"]
                .as_str()
                .or_else(|| mr["diff_refs"]["head_sha"].as_str())
                != Some(t.head.as_str())
        {
            return Ok(keep("unverified merged request"));
        }
        let auto = auto
            || mr["force_remove_source_branch"] == true
            || mr["should_remove_source_branch"] == true;
        if !auto
            && (mr["force_remove_source_branch"] != false
                || mr["should_remove_source_branch"] != false)
        {
            return Ok(keep("unknown merge request removal policy"));
        }
        let branch = encode(&t.branch);
        let opened = self.read_source(&format!(
            "projects/{project}/merge_requests?state=opened&source_branch={branch}&per_page=1"
        ))?;
        if opened.as_array().is_none_or(|list| !list.is_empty()) {
            return Ok(keep("open merge request or incomplete listing"));
        }
        let bases = self.read_source(&format!(
            "projects/{project}/merge_requests?state=opened&target_branch={branch}&per_page=1"
        ))?;
        if bases.as_array().is_none_or(|list| !list.is_empty()) {
            return Ok(keep("open merge request destination or incomplete listing"));
        }
        let current =
            match self.read_source(&format!("projects/{project}/repository/branches/{branch}")) {
                Ok(r)
                    if r["name"] == t.branch
                        && r["default"] == false
                        && r["commit"]["id"].is_string() =>
                {
                    Some(r)
                }
                Ok(_) => return Ok(keep("unknown source ref")),
                Err(CodeHostError::NotFound(_)) => None,
                Err(e) => return Err(e),
            };
        Ok(verified(
            t,
            auto,
            current.as_ref().and_then(|r| r["commit"]["id"].as_str()),
            {
                let lease = self.lease.clone();
                let target = t.clone();
                move |permit| lease.remove_if(&url, &target, permit)
            },
        ))
    }
}

#[test]
fn tidy_checks_the_source_and_leases_the_write() {
    use ::codehost::tidy::{Action, Lease, Ref};
    use std::sync::{Arc, Mutex};
    for case in [
        "preview",
        "auto",
        "absent",
        "open",
        "fork",
        "default",
        "invalid",
        "moved",
        "apply",
        "destination",
        "request",
        "force",
    ] {
        let head = "a".repeat(40);
        let state = Arc::new(Mutex::new(Ref {
            tip: Some(if case == "moved" {
                "b".repeat(40)
            } else {
                head.clone()
            }),
            attempts: 0,
        }));
        let target = Delete {
            branch: "rota".into(),
            number: "12".into(),
            head: if case == "invalid" {
                String::new()
            } else {
                head
            },
            dry_run: case == "preview",
            retired: false,
            defer: false,
        };
        let seen = Arc::default();
        let mut host = GitLab::with(Box::new(crate::fixture::Tidy(case, Arc::clone(&seen))))
            .host("example.com")
            .with_lease(Lease::Fixture(state.clone()));
        let result = host.delete_branch("ankh-morpork/watch", &[target]).unwrap();
        let reads = seen.lock().unwrap().len();
        assert_eq!(
            reads,
            match case {
                "invalid" => 0,
                "default" => 1,
                "fork" => 2,
                "open" => 3,
                "destination" => 4,
                _ => 5,
            },
            "{case}"
        );
        let state = state.lock().unwrap();
        assert_eq!(
            state.attempts,
            usize::from(matches!(case, "apply" | "moved")),
            "{case}"
        );
        assert_eq!(state.tip.is_none(), case == "apply", "{case}");
        if case == "moved" {
            assert_eq!(state.tip, Some("b".repeat(40)));
        }
        assert!(
            match case {
                "preview" | "apply" => result[0].action == Action::Remove,
                "absent" => result[0].action == Action::Absent,
                "auto" | "force" | "request" => result[0].action == Action::Automatic,
                "moved" => matches!(result[0].action, Action::Failed(_)),
                _ => !result[0].local_safe,
            },
            "{case}: {result:?}"
        );
    }
}
