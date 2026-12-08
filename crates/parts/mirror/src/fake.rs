//! A service that holds repositories in memory: each starts empty, takes the
//! writes it is sent, and fails or loses the answers a test asks it to.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use temet_work_core::write::{Write, Written};

use crate::{After, Call, Failure, Mirror};

/// A [`Mirror`] for tests.
#[derive(Default)]
pub struct FakeMirror {
    state: Mutex<State>,
}

/// An issue: title, body, labels, milestone.
type Issue = (String, String, Vec<String>, Option<u64>);

#[derive(Default)]
struct State {
    /// Each repository's issues by number.
    issues: BTreeMap<String, BTreeMap<u64, Issue>>,
    /// Pull requests merged, by repository and number, with the merge commit.
    merged: BTreeMap<(String, u64), String>,
    /// Every write that reached the service, in order.
    made: Vec<(String, Write)>,
    /// How many state reads were asked.
    reads: usize,
    /// How many pull request pages were asked.
    pulls: usize,
    /// The next writes to make but answer as lost.
    lose: usize,
    /// The next writes to fail without making, and how.
    fail: Vec<Failure>,
}

impl FakeMirror {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes the next `times` writes, then answers each as if its answer was
    /// lost: no answer.
    pub fn lose(&self, times: usize) {
        self.state().lose = times;
    }

    /// Fails the next write with `failure`, making nothing.
    pub fn fail(&self, failure: Failure) {
        self.state().fail.push(failure);
    }

    /// Every write that reached it, in order, with its repository.
    pub fn made(&self) -> Vec<(String, Write)> {
        self.state().made.clone()
    }

    /// How many state reads were asked.
    pub fn reads(&self) -> usize {
        self.state().reads
    }

    /// How many pull request pages were asked.
    pub fn pulls(&self) -> usize {
        self.state().pulls
    }

    /// Adds an issue to `repo`, as a person would on the service.
    pub fn open(&self, repo: &str, number: u64, title: &str) {
        self.state()
            .issues
            .entry(repo.to_string())
            .or_default()
            .insert(number, (title.into(), String::new(), Vec::new(), None));
    }
}

impl Mirror for FakeMirror {
    fn id(&self) -> &'static str {
        "fake"
    }

    fn state<'a>(&'a self, repo: &'a str) -> Call<'a, Value> {
        Box::pin(async move {
            let mut s = self.state();
            s.reads += 1;
            let issues: Vec<Value> = s
                .issues
                .get(repo)
                .into_iter()
                .flatten()
                .map(|(n, (title, body, labels, milestone))| {
                    json!({
                        "number": n,
                        "title": title,
                        "body": body,
                        "labels": labels.iter().map(|l| json!({"name": l, "color": "#888888"})).collect::<Vec<_>>(),
                        "milestone": milestone,
                        "linked_branches": [],
                    })
                })
                .collect();
            let pulls: Vec<Value> = s
                .merged
                .iter()
                .filter(|((r, _), _)| r == repo)
                .map(|((_, n), _)| json!({"number": n, "state": "merged"}))
                .collect();
            Ok(json!({
                "repo": repo,
                "url": format!("https://example.com/{repo}"),
                "read_at_ms": 0,
                "following": false,
                "default_branch": "main",
                "branches": {},
                "checks": {},
                "milestones": [],
                "issues": issues,
                "closed": [],
                "pulls": pulls,
                "labels": [],
            }))
        })
    }

    fn write<'a>(&'a self, repo: &'a str, write: &'a Write) -> Call<'a, Written> {
        Box::pin(async move {
            let mut s = self.state();
            if !s.fail.is_empty() {
                return Err(s.fail.remove(0));
            }
            s.made.push((repo.to_string(), write.clone()));
            let issues = s.issues.entry(repo.to_string()).or_default();
            let done = match write {
                Write::Issue {
                    title,
                    body,
                    labels,
                    milestone,
                } => {
                    let n = issues.keys().next_back().map_or(1, |n| n + 1);
                    issues.insert(n, (title.clone(), body.clone(), labels.clone(), *milestone));
                    Written::Issue {
                        issue: n,
                        url: format!("https://example.com/{repo}/issues/{n}"),
                    }
                }
                Write::Labels { issue, labels } => {
                    let Some(i) = issues.get_mut(issue) else {
                        return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                    };
                    i.2.clone_from(labels);
                    Written::Labels {
                        issue: *issue,
                        labels: labels.clone(),
                    }
                }
                Write::Move { issue, milestone } => {
                    let Some(i) = issues.get_mut(issue) else {
                        return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                    };
                    i.3 = *milestone;
                    Written::Move {
                        issue: *issue,
                        milestone: *milestone,
                    }
                }
                Write::Merge { pull, .. } => {
                    let key = (repo.to_string(), *pull);
                    if s.merged.contains_key(&key) {
                        return Err(Failure::new(
                            After::Refused,
                            "Pull Request is not mergeable",
                            Some(405),
                        ));
                    }
                    let sha = format!("merge-{pull}");
                    s.merged.insert(key, sha.clone());
                    Written::Merge { pull: *pull, sha }
                }
            };
            if s.lose > 0 {
                s.lose -= 1;
                return Err(Failure::new(After::Unknown, "timed out", None));
            }
            Ok(done)
        })
    }

    fn find<'a>(
        &'a self,
        repo: &'a str,
        write: &'a Write,
        since_ms: u64,
    ) -> Call<'a, Option<Written>> {
        let _ = since_ms;
        Box::pin(async move {
            let s = self.state();
            Ok(match write {
                Write::Issue { title, body, .. } => s
                    .issues
                    .get(repo)
                    .into_iter()
                    .flatten()
                    .find(|(_, (t, b, _, _))| t == title && b == body)
                    .map(|(n, _)| Written::Issue {
                        issue: *n,
                        url: format!("https://example.com/{repo}/issues/{n}"),
                    }),
                Write::Merge { pull, .. } => {
                    s.merged
                        .get(&(repo.to_string(), *pull))
                        .map(|sha| Written::Merge {
                            pull: *pull,
                            sha: sha.clone(),
                        })
                }
                Write::Labels { .. } | Write::Move { .. } => None,
            })
        })
    }

    fn pull<'a>(&'a self, repo: &'a str, number: u64, sha: &'a str) -> Call<'a, Value> {
        Box::pin(async move {
            self.state().pulls += 1;
            Ok(json!({
                "repo": repo,
                "number": number,
                "sha": sha,
                "files": [{"filename": "src/bell.rs", "status": "modified", "patch": "+ring"}],
                "commits": [],
                "reviews": [],
                "review_comments": [],
                "comments": [],
                "compare": {"ahead_by": 1, "behind_by": 0, "status": "ahead"},
                "failed": [],
            }))
        })
    }
}
