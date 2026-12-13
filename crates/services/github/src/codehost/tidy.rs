use super::{CodeHost, CodeHostError, GitHub, error, same_repo};
use ::codehost::tidy::{Checked, Delete, failed, keep, valid_repo, verified};
use serde_json::Value;

fn encode(text: &str) -> String {
    let mut path = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            path.push(char::from(byte));
        } else {
            path.push_str(&format!("%{byte:02X}"));
        }
    }
    path
}

impl GitHub {
    pub(super) async fn delete_sources(
        &self,
        repo: &str,
        targets: &[Delete],
    ) -> Result<Vec<Checked>, CodeHostError> {
        if !valid_repo(repo) || !targets.iter().any(Delete::valid) {
            return Ok(vec![keep("invalid source"); targets.len()]);
        }
        let policy = self
            .api()?
            .0
            .get_once(&format!("/repos/{repo}"))
            .await
            .map_err(error)?;
        let mut results = Vec::new();
        for t in targets {
            results.push(
                self.check_source(repo, &policy, t)
                    .await
                    .unwrap_or_else(|_| failed()),
            );
        }
        Ok(results)
    }

    async fn check_source(
        &self,
        repo: &str,
        policy: &Value,
        t: &Delete,
    ) -> Result<Checked, CodeHostError> {
        let Some(url) = self.clone_address(repo) else {
            return Ok(keep("missing repository address"));
        };
        let Some((owner, _)) = repo.split_once('/') else {
            return Ok(keep("unknown owner"));
        };
        let (Some(default), Some(auto)) = (
            policy["default_branch"].as_str(),
            policy["delete_branch_on_merge"].as_bool(),
        ) else {
            return Ok(keep("unknown branch policy"));
        };
        if !t.valid()
            || !same_repo(policy, repo)
            || policy["clone_url"] != url
            || default.is_empty()
            || default == t.branch
        {
            return Ok(keep("unverified repository or default branch"));
        }
        let api = &self.api()?.0;
        let base = format!("/repos/{repo}");
        let pr = api
            .get_once(&format!("{base}/pulls/{}", t.number))
            .await
            .map_err(error)?;
        if pr["merged"] != true
            || pr["number"].as_u64().map(|n| n.to_string()).as_ref() != Some(&t.number)
            || !same_repo(&pr["head"]["repo"], repo)
            || !same_repo(&pr["base"]["repo"], repo)
            || pr["head"]["ref"] != t.branch
            || pr["head"]["sha"] != t.head
        {
            return Ok(keep("unverified merged pull request"));
        }
        let branch = encode(&t.branch);
        let opened = api
            .get_once(&format!(
                "{base}/pulls?state=open&head={owner}:{branch}&per_page=1"
            ))
            .await
            .map_err(error)?;
        if opened.as_array().is_none_or(|list| !list.is_empty()) {
            return Ok(keep("open pull request or incomplete listing"));
        }
        let bases = api
            .get_once(&format!("{base}/pulls?state=open&base={branch}&per_page=1"))
            .await
            .map_err(error)?;
        if bases.as_array().is_none_or(|list| !list.is_empty()) {
            return Ok(keep("open pull request destination or incomplete listing"));
        }
        let current = match api
            .get_once(&format!("{base}/git/ref/heads/{branch}"))
            .await
            .map_err(error)
        {
            Ok(r)
                if r["ref"] == format!("refs/heads/{}", t.branch)
                    && r["object"]["type"] == "commit"
                    && r["object"]["sha"].is_string() =>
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
            current.as_ref().and_then(|r| r["object"]["sha"].as_str()),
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
        let fake = crate::fixture::Pulls::new();
        fake.tidy(case);
        let host = fake
            .github()
            .host("example.com")
            .with_lease(Lease::Fixture(state.clone()));
        let result = crate::wait(host.delete_branch("ankh-morpork/watch", &[target])).unwrap();
        let reads = fake.seen().len();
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
