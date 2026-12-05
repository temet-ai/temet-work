//! These shape GitHub's REST answers the way TemeT's cache file holds them
//! (temet-herdr `src/github.rs`), so a client can take a repository's state
//! as is. Each function takes the answer as a JSON value and gives back the
//! fields TemeT reads.

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// The milestones: open ones first, by due date (none last), then by number.
pub fn milestones(items: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = items
        .iter()
        .map(|m| {
            json!({
                "number": m["number"],
                "title": m["title"],
                "state": m["state"],
                "description": m["description"].as_str().unwrap_or(""),
                "due_on": m["due_on"],
                "open": m["open_issues"],
                "closed": m["closed_issues"],
                "url": m["html_url"],
            })
        })
        .collect();
    out.sort_by(|a, b| {
        let key = |m: &Value| {
            (
                m["state"] != "open",
                m["due_on"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| "~".into()),
                m["number"].as_u64().unwrap_or(0),
            )
        };
        key(a).cmp(&key(b))
    });
    out
}

/// A label name (or any text) as one part of a URL's path: every byte
/// outside `A-Za-z0-9-._~` as `%XX` (`area: board` is `area%3A%20board`).
pub fn path_part(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The repository's labels: name, colour, description and GitHub's id, by name.
pub fn repo_labels(items: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = items
        .iter()
        .map(|l| {
            json!({
                "name": l["name"],
                "color": format!("#{}", l["color"].as_str().unwrap_or("888888")),
                "description": l["description"].as_str().unwrap_or(""),
                // Grows with each label made: the order area labels took their colours in.
                "id": l["id"],
            })
        })
        .collect();
    out.sort_by_key(|l| l["name"].as_str().unwrap_or("").to_lowercase());
    out
}

/// Each label's name and colour (`#rrggbb`).
pub fn labels(list: &Value) -> Vec<Value> {
    list.as_array()
        .map(|a| {
            a.iter()
                .map(|l| json!({"name": l["name"], "color": format!("#{}", l["color"].as_str().unwrap_or("888888"))}))
                .collect()
        })
        .unwrap_or_default()
}

/// The open issues, without pull requests (GitHub's issue list holds both), by number.
pub fn issues(items: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = items
        .iter()
        .filter(|i| i.get("pull_request").is_none())
        .map(|i| {
            let names = |list: &Value, field: &str| -> Vec<Value> {
                list.as_array()
                    .map(|a| a.iter().map(|x| x[field].clone()).collect())
                    .unwrap_or_default()
            };
            json!({
                "number": i["number"],
                "title": i["title"],
                "body": i["body"].as_str().unwrap_or(""),
                "depends": depends_on(i["body"].as_str().unwrap_or("")),
                "related": related_to(i["body"].as_str().unwrap_or("")),
                "url": i["html_url"],
                "milestone": i["milestone"]["number"],
                "labels": labels(&i["labels"]),
                "assignees": names(&i["assignees"], "login"),
                "author": i["user"]["login"],
                "comments": i["comments"],
                "created_at": i["created_at"],
                "updated_at": i["updated_at"],
            })
        })
        .collect();
    out.sort_by_key(|i| i["number"].as_u64().unwrap_or(0));
    out
}

/// The issues of the same repository an issue's description says it waits for,
/// by the daemon's own rule ([`::tracker::depends_on`]), so the mirror and the
/// daemon agree: the `#N` on a line that starts with `Depends on`, up to where
/// the line gives its reason. A `#N` on any other line does not count, nor a
/// line TemeT added for a function two plans both change (`(added by TemeT:`):
/// that one is related.
pub fn depends_on(body: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for line in body.lines().filter(|l| !added_by_temet(l)) {
        for n in ::tracker::depends_on(line)
            .iter()
            .filter_map(|k| k.parse::<u64>().ok())
        {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// The issues an issue's description names as related, with no waiting:
/// every `#N` on a line that starts with `Related` or `Related:`, and on a
/// `Depends on` line TemeT added, which no longer holds the issue.
pub fn related_to(body: &str) -> Vec<u64> {
    let mut out = numbers_on(body, "related", |_| true);
    for n in numbers_on(body, "depends on", added_by_temet) {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Whether TemeT added the line, for a function or area two plans share.
pub fn added_by_temet(line: &str) -> bool {
    line.contains("(added by TemeT:")
}

/// Every `#N` on the lines that start with `word` (any case, after spaces or
/// a list mark, with a `:` after it or not) and that `keep` takes, each once.
fn numbers_on(body: &str, word: &str, keep: impl Fn(&str) -> bool) -> Vec<u64> {
    let mut out = Vec::new();
    for line in body.lines().filter(|l| keep(l)) {
        let t = line
            .trim_start()
            .trim_start_matches(['-', '*', '>'])
            .trim_start();
        if !t
            .get(..word.len())
            .is_some_and(|w| w.eq_ignore_ascii_case(word))
        {
            continue;
        }
        let rest = &t[word.len()..];
        // `Relatedness` is not `Related`.
        if rest.chars().next().is_some_and(char::is_alphanumeric) {
            continue;
        }
        for (at, _) in rest.match_indices('#') {
            let digits: String = rest[at + 1..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(n) = digits.parse::<u64>()
                && !out.contains(&n)
            {
                out.push(n);
            }
        }
    }
    out
}

/// The issue a pull request works on: its branch is `issue-N` or
/// `issue-N-...`, or its description closes `#N`.
pub fn linked_issue(pr: &Value) -> Option<u64> {
    let from_branch = pr["head"]["ref"].as_str().and_then(|b| {
        let rest = b.strip_prefix("issue-")?;
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let after = &rest[digits.len()..];
        (after.is_empty() || after.starts_with('-'))
            .then(|| digits.parse().ok())
            .flatten()
    });
    from_branch.or_else(|| {
        let body = pr["body"].as_str()?.to_ascii_lowercase();
        let words = [
            "close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved",
        ];
        words.iter().find_map(|w| {
            body.match_indices(&format!("{w} #")).find_map(|(at, m)| {
                let starts_word = at == 0 || !body.as_bytes()[at - 1].is_ascii_alphanumeric();
                let digits: String = body[at + m.len()..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                starts_word.then(|| digits.parse().ok()).flatten()
            })
        })
    })
}

/// The pull requests that work on an issue, and every open one: number,
/// title, state (`open`, `closed` or `merged`), branch, the repository it is
/// on, head commit and issue.
pub fn pulls(items: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = items
        .iter()
        .filter_map(|p| {
            let issue = linked_issue(p);
            let state = if !p["merged_at"].is_null() {
                "merged"
            } else {
                p["state"].as_str().unwrap_or("open")
            };
            if issue.is_none() && state != "open" {
                return None;
            }
            Some(json!({
                "number": p["number"],
                "title": p["title"],
                // A schedule's run finds the pull requests it opened by a line in their body.
                "body": p["body"].as_str().unwrap_or(""),
                "url": p["html_url"],
                "state": state,
                "draft": p["draft"].as_bool().unwrap_or(false),
                "branch": p["head"]["ref"],
                // A fork's branch is not origin's, so no worktree is made on it.
                "head_repo": p["head"]["repo"]["full_name"],
                "base": p["base"]["ref"],
                "sha": p["head"]["sha"],
                "issue": issue,
                "updated_at": p["updated_at"],
                "created_at": p["created_at"],
                "merged_at": p["merged_at"],
                "author": p["user"]["login"],
                "labels": labels(&p["labels"]),
            }))
        })
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse(p["number"].as_u64().unwrap_or(0)));
    out
}

/// The paths a pull request changed, from `pulls/P/files`.
pub fn files(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter_map(|f| f["filename"].as_str().map(str::to_string))
        .collect()
}

/// The conclusions of a check run that failed.
pub const FAILED: [&str; 5] = [
    "failure",
    "timed_out",
    "cancelled",
    "action_required",
    "startup_failure",
];

/// Branch names by issue number.
pub type Linked = BTreeMap<u64, Vec<String>>;

/// The branches GitHub links to each open issue (an issue's Development
/// section), a page of 100 issues at a time: `$after` is the last page's
/// `endCursor`.
pub const LINKED_QUERY: &str = "query($owner: String!, $name: String!, $after: String) { repository(owner: $owner, name: $name) { \
issues(states: OPEN, first: 100, after: $after) { pageInfo { hasNextPage endCursor } \
nodes { number linkedBranches(first: 10) { nodes { ref { name repository { nameWithOwner } } } } } } } }";

/// One answer to `LINKED_QUERY`: the branches on `repo` linked to each issue,
/// by issue (a branch on a fork is left out, as is an issue with none), and
/// the cursor of the next page, if there is one. An answer with errors and no
/// data is an error.
pub fn linked_branches(answer: &Value, repo: &str) -> Result<(Linked, Option<String>), String> {
    let issues = &answer["data"]["repository"]["issues"];
    if issues.is_null() {
        let why = answer["errors"][0]["message"]
            .as_str()
            .unwrap_or("GitHub's answer has no issues");
        return Err(format!("the linked branches were not read: {why}"));
    }
    let mut out = BTreeMap::new();
    for issue in issues["nodes"].as_array().into_iter().flatten() {
        let Some(n) = issue["number"].as_u64() else {
            continue;
        };
        let names: Vec<String> = issue["linkedBranches"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| {
                b["ref"]["repository"]["nameWithOwner"]
                    .as_str()
                    .is_some_and(|r| r.eq_ignore_ascii_case(repo))
            })
            .filter_map(|b| b["ref"]["name"].as_str().map(str::to_string))
            .collect();
        if !names.is_empty() {
            out.insert(n, names);
        }
    }
    let next = (issues["pageInfo"]["hasNextPage"] == true)
        .then(|| issues["pageInfo"]["endCursor"].as_str().map(str::to_string))
        .flatten();
    Ok((out, next))
}

fn failed(run: &Value) -> bool {
    run["conclusion"]
        .as_str()
        .is_some_and(|c| FAILED.contains(&c))
}

/// One word for a commit's check runs: `failed` when any failed, `running`
/// while any has not finished, `passed` when all passed, None when it has none.
pub fn checks(runs: &Value) -> Option<&'static str> {
    let list = runs["check_runs"].as_array()?;
    if list.is_empty() {
        return None;
    }
    if list.iter().any(failed) {
        Some("failed")
    } else if list.iter().any(|r| r["status"] != "completed") {
        Some("running")
    } else {
        Some("passed")
    }
}

/// The check runs that failed, each as `{"name", "url"}`: the run's page on
/// GitHub, which shows its output.
pub fn failed_checks(runs: &Value) -> Vec<Value> {
    runs["check_runs"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter(|r| failed(r))
                .map(|r| json!({"name": r["name"], "url": if r["html_url"].is_string() { &r["html_url"] } else { &r["details_url"] }}))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether a pull request can merge into its base, from GitHub's answer for
/// that one pull request (the list leaves it out): `conflicting`, `clean`, or
/// `unknown` while GitHub is still working it out, and for one already merged.
pub fn merge_state(pr: &Value) -> &'static str {
    if pr["mergeable"] == false || pr["mergeable_state"] == "dirty" {
        "conflicting"
    } else if pr["mergeable"] == true {
        "clean"
    } else {
        "unknown"
    }
}

/// Each branch's head, by name, from `branches`.
pub fn branches(items: &[Value]) -> BTreeMap<String, String> {
    items
        .iter()
        .filter_map(|b| {
            Some((
                b["name"].as_str()?.to_string(),
                b["commit"]["sha"].as_str()?.to_string(),
            ))
        })
        .collect()
}

/// A commit's check runs, each as `{id, name, status, conclusion}`, from
/// `commits/SHA/check-runs`.
pub fn check_runs(runs: &Value) -> Vec<Value> {
    runs["check_runs"]
        .as_array()
        .map(|list| list.iter().map(|r| json!({"id": r["id"], "name": r["name"], "status": r["status"], "conclusion": r["conclusion"]})).collect())
        .unwrap_or_default()
}

/// A closed issue as the mod shows it: like an open one, with when it closed.
pub fn closed_issue(item: &Value) -> Option<Value> {
    let mut issue = issues(std::slice::from_ref(item)).into_iter().next()?;
    issue["state"] = item["state"].clone();
    issue["closed_at"] = item["closed_at"].clone();
    Some(issue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_name_is_encoded_for_a_url_path() {
        assert_eq!(path_part("area: issue list"), "area%3A%20issue%20list");
        assert_eq!(path_part("good-first_issue.v2~"), "good-first_issue.v2~");
        assert_eq!(path_part("a/b?c#d%"), "a%2Fb%3Fc%23d%25");
        assert_eq!(path_part("é"), "%C3%A9");
    }

    #[test]
    fn a_pull_request_finds_its_issue_by_branch_or_description() {
        let pr = |branch: &str, body: &str| json!({"head": {"ref": branch}, "body": body});
        assert_eq!(linked_issue(&pr("issue-271", "")), Some(271));
        assert_eq!(linked_issue(&pr("issue-12-config", "")), Some(12));
        assert_eq!(linked_issue(&pr("issue-12x", "")), None);
        assert_eq!(
            linked_issue(&pr("feature", "This change.\n\nCloses #44")),
            Some(44)
        );
        assert_eq!(linked_issue(&pr("feature", "Fixes #7 and more")), Some(7));
        assert_eq!(linked_issue(&pr("feature", "prefixes #7")), None);
        assert_eq!(linked_issue(&pr("feature", "see #7")), None);
    }

    #[test]
    fn checks_are_one_word() {
        let runs = |v: Value| json!({"check_runs": v});
        assert_eq!(checks(&runs(json!([]))), None);
        assert_eq!(
            checks(&runs(
                json!([{"status": "completed", "conclusion": "success"}])
            )),
            Some("passed")
        );
        assert_eq!(
            checks(&runs(
                json!([{"status": "completed", "conclusion": "success"}, {"status": "in_progress", "conclusion": null}])
            )),
            Some("running")
        );
        assert_eq!(
            checks(&runs(
                json!([{"status": "in_progress"}, {"status": "completed", "conclusion": "failure"}])
            )),
            Some("failed")
        );
    }

    #[test]
    fn merge_state_from_recorded_answers() {
        let clean = json!({"base": {"ref": "main"}, "draft": false, "head": {"ref": "title-case-29", "sha": "e66613109f0cd7fff518e4b33c0ba3ccde4cd35e"}, "html_url": "https://example.com/ankh-morpork/watch/pull/31", "mergeable": true, "mergeable_state": "clean", "merged_at": null, "number": 31, "state": "open"});
        let conflicting = json!({"base": {"ref": "main"}, "draft": false, "head": {"ref": "fix/gate-test-if-let", "sha": "af7da6580ef473519aed818650f32c36602d749c"}, "html_url": "https://example.com/ankh-morpork/watch/pull/425", "mergeable": false, "mergeable_state": "dirty", "merged_at": null, "number": 425, "state": "open"});
        let unknown = json!({"base": {"ref": "main"}, "draft": false, "head": {"ref": "issue-2", "sha": "9ba6718af7a650e05fdc4cc7e616183f50c828a4"}, "html_url": "https://example.com/ankh-morpork/watch/pull/10", "mergeable": null, "mergeable_state": "unknown", "merged_at": "2026-11-30T11:49:02Z", "number": 10, "state": "closed"});
        assert_eq!(merge_state(&clean), "clean");
        assert_eq!(merge_state(&conflicting), "conflicting");
        assert_eq!(merge_state(&unknown), "unknown");
        assert_eq!(merge_state(&json!({})), "unknown");
        let out = pulls(&[conflicting]);
        assert_eq!(out[0]["base"], "main");
    }

    #[test]
    fn failed_checks_name_their_page() {
        let run = |name: &str, conclusion: &str, id: u64| {
            let url = format!("https://example.com/ankh-morpork/watch/actions/runs/{id}");
            json!({"conclusion": conclusion, "details_url": url, "html_url": url, "name": name, "status": "completed"})
        };
        let runs = json!({"check_runs": [
            run("CodeQL", "success", 1),
            run("Landed through a pull request", "skipped", 2),
            run("Rust integration tests 1/3", "failure", 3),
            run("Rust fast tests", "failure", 4),
            run("review", "success", 5),
        ]});
        assert_eq!(checks(&runs), Some("failed"));
        let failed = failed_checks(&runs);
        let names: Vec<&str> = failed.iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"Rust fast tests"));
        assert!(
            !names.contains(&"CodeQL"),
            "a check that passed is not named"
        );
        assert!(
            !names.contains(&"Landed through a pull request"),
            "a skipped check is not named"
        );
        assert!(failed.iter().all(|c| {
            c["url"]
                .as_str()
                .is_some_and(|u| u.starts_with("https://example.com/"))
        }));
        assert_eq!(
            failed_checks(
                &json!({"check_runs": [{"name": "x", "conclusion": "failure", "details_url": "https://ci.example/1"}]})
            )[0]["url"],
            "https://ci.example/1"
        );
        assert!(failed_checks(&json!({})).is_empty());
    }

    #[test]
    fn merged_and_linked_pulls_are_kept() {
        let items = vec![
            json!({"number": 1, "state": "closed", "merged_at": "2026-11-30T00:00:00Z", "head": {"ref": "issue-5"}, "body": ""}),
            json!({"number": 2, "state": "closed", "merged_at": null, "head": {"ref": "other"}, "body": ""}),
            json!({"number": 3, "state": "open", "merged_at": null, "head": {"ref": "other"}, "body": null}),
        ];
        let out = pulls(&items);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["number"], 3);
        assert_eq!(out[0]["issue"], Value::Null);
        assert_eq!(out[1]["state"], "merged");
        assert_eq!(out[1]["issue"], 5);
    }

    #[test]
    fn linked_branches_keep_this_repositorys_and_the_cursor() {
        let answer = json!({"data": {"repository": {"issues": {
            "pageInfo": {"hasNextPage": true, "endCursor": "Y3Vyc29yOnYyOpK0"},
            "nodes": [
                {"number": 8, "linkedBranches": {"nodes": [{"ref": {"name": "design-8", "repository": {"nameWithOwner": "o/r"}}}]}},
                {"number": 12, "linkedBranches": {"nodes": [{"ref": {"name": "their-fix", "repository": {"nameWithOwner": "someone/r"}}}]}},
                {"number": 13, "linkedBranches": {"nodes": []}},
            ],
        }}}});
        let (linked, next) = linked_branches(&answer, "o/r").unwrap();
        assert_eq!(linked.get(&8), Some(&vec!["design-8".to_string()]));
        assert_eq!(linked.get(&12), None, "a fork's branch is left out");
        assert_eq!(linked.get(&13), None, "an issue with none");
        assert_eq!(next.as_deref(), Some("Y3Vyc29yOnYyOpK0"));
        let last = json!({"data": {"repository": {"issues": {"pageInfo": {"hasNextPage": false, "endCursor": "x"}, "nodes": []}}}});
        assert_eq!(linked_branches(&last, "o/r").unwrap().1, None);
        let refused = json!({"errors": [{"message": "Resource not accessible by integration"}]});
        assert!(
            linked_branches(&refused, "o/r")
                .unwrap_err()
                .contains("not accessible")
        );
    }

    #[test]
    fn a_pull_request_says_which_repository_its_branch_is_on() {
        let pr = json!({"number": 3, "state": "open", "merged_at": null, "head": {"ref": "fix", "repo": {"full_name": "someone/r"}}, "body": ""});
        assert_eq!(pulls(&[pr])[0]["head_repo"], "someone/r");
        let gone = json!({"number": 4, "state": "open", "merged_at": null, "head": {"ref": "fix", "repo": null}, "body": ""});
        assert_eq!(pulls(&[gone])[0]["head_repo"], Value::Null);
    }

    #[test]
    fn a_pull_request_keeps_its_body_for_a_runs_report() {
        let pr = json!({"number": 5, "state": "open", "merged_at": null, "head": {"ref": "x"}, "body": "Notes\n<!-- temet-run docs/3 -->"});
        assert_eq!(pulls(&[pr])[0]["body"], "Notes\n<!-- temet-run docs/3 -->");
        let none = json!({"number": 6, "state": "open", "merged_at": null, "head": {"ref": "y"}, "body": null});
        assert_eq!(pulls(&[none])[0]["body"], "");
    }

    #[test]
    fn pull_requests_are_left_out_and_issues_sorted() {
        let items = vec![
            json!({"number": 9, "title": "b", "body": null, "milestone": {"number": 2}, "labels": [{"name": "bug", "color": "d73a4a"}], "assignees": [], "user": {"login": "d"}}),
            json!({"number": 3, "title": "pr", "pull_request": {}}),
            json!({"number": 4, "title": "a", "body": "x", "milestone": null, "labels": [], "assignees": [{"login": "d"}], "user": {"login": "d"}}),
        ];
        let out = issues(&items);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["number"], 4);
        assert_eq!(out[0]["milestone"], Value::Null);
        assert_eq!(out[1]["milestone"], 2);
        assert_eq!(
            out[1]["labels"],
            json!([{"name": "bug", "color": "#d73a4a"}])
        );
        assert_eq!(out[1]["body"], "");
    }

    #[test]
    fn open_milestones_come_first_by_due_date() {
        let items = vec![
            json!({"number": 1, "title": "old", "state": "closed", "due_on": null}),
            json!({"number": 2, "title": "later", "state": "open", "due_on": null}),
            json!({"number": 3, "title": "soon", "state": "open", "due_on": "2026-12-01T00:00:00Z"}),
        ];
        let titles: Vec<_> = milestones(&items)
            .iter()
            .map(|m| m["title"].clone())
            .collect();
        assert_eq!(titles, vec![json!("soon"), json!("later"), json!("old")]);
    }

    #[test]
    fn an_issue_depends_on_the_issues_its_depends_on_lines_name() {
        let own = "<!-- slop-lint-ignore -->\nDepends on #2 (Auto works on an issue that follows the project's stages)\n\n## What happens now";
        assert_eq!(depends_on(own), vec![2]);
        assert_eq!(depends_on("Depends on #2 and #3"), vec![2, 3]);
        assert_eq!(depends_on("Depends on #2\n  depends on #9, #2"), vec![2, 9]);
        assert_eq!(depends_on("- Depends on #4"), vec![4]);
        assert_eq!(depends_on("Depends on #2\nSee #7 too"), vec![2]);
        assert_eq!(
            depends_on("This one depends on #7 a little"),
            Vec::<u64>::new()
        );
        assert_eq!(depends_on("Depends on nothing yet"), Vec::<u64>::new());
        assert_eq!(depends_on(""), Vec::<u64>::new());
        // As the daemon reads them: a reason after a colon or in brackets names
        // no dependency, a colon after "Depends on" is fine, and an issue of
        // another repository is not one of this repository's.
        assert_eq!(
            depends_on("Depends on #390: it starts experiments, as #12 does"),
            vec![390]
        );
        assert_eq!(
            depends_on("Depends on #371 (the plan says: #9 reads it)"),
            vec![371]
        );
        assert_eq!(depends_on("**Depends on:** #12, #13"), vec![12, 13]);
        assert_eq!(depends_on("Depends on klatch#5 and #6"), vec![6]);
    }

    #[test]
    fn an_issue_is_related_to_the_issues_its_related_lines_name() {
        assert_eq!(related_to("Related: #79"), vec![79]);
        assert_eq!(
            related_to(
                "Depends on #2\nrelated #5, #6\n- Related: #5 (added by TemeT: both in area: board)"
            ),
            vec![5, 6]
        );
        assert_eq!(related_to("Relatedly, #4 is close"), Vec::<u64>::new());
        assert_eq!(related_to("This is related to #4"), Vec::<u64>::new());
    }

    #[test]
    fn a_depends_on_line_temet_added_is_related_and_holds_nothing() {
        let line = "Depends on #78 (added by TemeT: both change Issues.issueRow)";
        assert_eq!(depends_on(line), Vec::<u64>::new());
        assert_eq!(related_to(line), vec![78]);
        let body = "Depends on #5\n\nDepends on #6 (added by TemeT: both change main::main)\n\nRelated: #6";
        assert_eq!(depends_on(body), vec![5]);
        assert_eq!(related_to(body), vec![6]);
        let items = vec![
            json!({"number": 9, "title": "x", "body": body, "html_url": "u", "labels": [], "assignees": [], "user": {"login": "a"}}),
        ];
        assert_eq!(issues(&items)[0]["depends"], json!([5]));
        assert_eq!(issues(&items)[0]["related"], json!([6]));
    }

    #[test]
    fn an_issue_carries_what_it_depends_on() {
        let items = vec![
            json!({"number": 5, "title": "x", "body": "Depends on #2", "html_url": "u", "labels": [], "assignees": [], "user": {"login": "a"}}),
        ];
        assert_eq!(issues(&items)[0]["depends"], json!([2]));
    }
}
