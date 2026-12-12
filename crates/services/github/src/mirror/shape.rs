//! GitHub's REST answers shaped the way TemeT's cache file holds them: each
//! function takes the answer as a JSON value and gives back the fields TemeT reads.

use std::collections::BTreeMap;

use serde_json::{Value, json};

fn optional_text(field: &Value) -> Option<String> {
    field.as_str().map(String::from)
}

fn listed_issue(item: &Value) -> Option<Value> {
    if item.get("pull_request").is_some() {
        return None;
    }
    let number = item["number"].as_u64()?;
    let mut row = json!({
        "number": number,
        "title": item["title"].as_str().unwrap_or_default(),
        "labels": issue_labels(&item["labels"]),
        "milestone": item["milestone"]["number"].as_u64(),
        "updated_at": item["updated_at"].as_str(),
        "closed_at": item["closed_at"].as_str(),
    });
    let mut record = json!({
        "number": number, "title": row["title"],
        "body": item["body"].as_str().unwrap_or_default(),
        "labels": labels(&item["labels"]), "milestone": row["milestone"],
        "updated_at": row["updated_at"],
    });
    if item["state"] == "closed" {
        record["state"] = json!("closed");
    }
    row["mark"] = json!(::mirror::issue_mark(&record));
    row["state"] = json!(item["state"].as_str().unwrap_or("open"));
    Some(row)
}

#[cfg(feature = "tracker")]
pub(super) fn open_issue(item: &Value) -> Option<Value> {
    (item["state"] != "closed").then(|| listed_issue(item))?
}

#[cfg(feature = "tracker")]
pub(super) fn created_issue(issue: &Value) -> Value {
    let mut record = json!({
        "number": issue["number"], "title": issue["title"], "body": issue["body"],
        "labels": issue["labels"], "milestone": issue["milestone"], "updated_at": issue["updated_at"]
    });
    for label in record["labels"].as_array_mut().into_iter().flatten() {
        if let Some(label) = label.as_object_mut() {
            label.remove("id");
        }
    }
    let mark = ::mirror::issue_mark(&record);
    json!({
        "number": issue["number"], "title": issue["title"], "labels": issue["labels"],
        "milestone": issue["milestone"], "updated_at": issue["updated_at"],
        "state": "open", "closed_at": null, "mark": mark,
    })
}

pub(super) fn row(item: &Value) -> Option<::mirror::IssueRow> {
    Some(::mirror::IssueRow {
        number: item["number"].as_u64()?,
        title: optional_text(&item["title"])?,
        milestone: item["milestone"].as_u64(),
        labels: item["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|label| {
                Some(::mirror::RowLabel {
                    name: optional_text(&label["name"])?,
                    color: optional_text(&label["color"])?,
                })
            })
            .collect(),
        state: optional_text(&item["state"])?,
        updated_at: optional_text(&item["updated_at"]),
        closed_at: optional_text(&item["closed_at"]),
        mark: optional_text(&item["mark"])?,
    })
}

pub(super) fn closed_row(
    item: &Value,
    milestone: u64,
    cutoff_ms: u64,
) -> Option<::mirror::IssueRow> {
    if item["state"] != "closed" || item["milestone"]["number"] != milestone {
        return None;
    }
    let closed = item["closed_at"]
        .as_str()?
        .parse::<jiff::Timestamp>()
        .ok()?;
    if u64::try_from(closed.as_millisecond()).ok()? < cutoff_ms {
        return None;
    }
    row(&listed_issue(item)?)
}

#[cfg(feature = "tracker")]
pub(super) fn open_milestone(item: &Value) -> Option<::mirror::MilestoneRow> {
    if item["state"] == "closed" {
        return None;
    }
    let record = json!({
        "number": item["number"], "title": item["title"], "state": item["state"],
        "description": item["description"].as_str().unwrap_or_default(), "due_on": item["due_on"],
    });
    Some(::mirror::MilestoneRow {
        number: item["number"].as_u64()?,
        title: optional_text(&item["title"])?,
        state: item["state"].as_str().unwrap_or("open").into(),
        due_on: optional_text(&item["due_on"]),
        open: item["open_issues"].as_u64().unwrap_or(0),
        closed: item["closed_issues"].as_u64().unwrap_or(0),
        updated_at: optional_text(&item["updated_at"]),
        mark: ::mirror::milestone_mark(&record),
    })
}

/// Sorts shaped milestones: open ones first, by due date (none last), then by number.
pub fn sort_milestones(out: &mut [Value]) {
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
}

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
    sort_milestones(&mut out);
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

/// Sorts shaped repository labels by case-insensitive name.
pub fn sort_repo_labels(out: &mut [Value]) {
    out.sort_by_key(|l| l["name"].as_str().unwrap_or("").to_lowercase());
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
                "id": l["id"],
            })
        })
        .collect();
    sort_repo_labels(&mut out);
    out
}

/// Each label's name and colour (`#rrggbb`).
pub fn labels(list: &Value) -> Vec<Value> {
    list.as_array().into_iter().flatten().map(label).collect()
}

fn label(l: &Value) -> Value {
    json!({"name": l["name"], "color": format!("#{}", l["color"].as_str().unwrap_or("888888"))})
}

pub(super) fn issue_labels(list: &Value) -> Vec<Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|l| {
            let mut shaped = label(l);
            shaped["id"] = l["id"].clone();
            shaped
        })
        .collect()
}

/// The open issues, without pull requests (GitHub's issue list holds both), by
/// number, each depending on what `blocked` says GitHub links it as blocked by.
pub fn issues(items: &[Value], blocked: &BTreeMap<u64, Vec<u64>>) -> Vec<Value> {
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
                "depends": i["number"]
                    .as_u64()
                    .and_then(|n| blocked.get(&n))
                    .cloned()
                    .unwrap_or_default(),
                "related": related_to(i["body"].as_str().unwrap_or("")),
                "url": i["html_url"],
                "milestone": i["milestone"]["number"],
                "labels": issue_labels(&i["labels"]),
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

/// Whether GitHub's summary of `issue` counts issues it is blocked by, so its
/// blocked-by list is worth asking for.
pub fn links_blockers(issue: &Value) -> bool {
    issue.get("pull_request").is_none()
        && issue
            .pointer("/issue_dependencies_summary/total_blocked_by")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > 0)
}

/// The numbers of `repo`'s issues in a blocked-by list as GitHub gives it; one
/// of another repository is not one of `repo`'s.
pub fn blocked_by(repo: &str, listed: &[Value]) -> Vec<u64> {
    let in_repo = |b: &Value| {
        b["repository_url"].as_str().is_some_and(|u| {
            u.to_lowercase()
                .ends_with(&format!("/repos/{}", repo.to_lowercase()))
        })
    };
    listed
        .iter()
        .filter(|b| in_repo(b))
        .filter_map(|b| b["number"].as_u64())
        .collect()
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
    from_branch.or_else(|| ::mirror::closes_in(pr["body"].as_str()?).first().copied())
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
                "body": p["body"].as_str().unwrap_or(""),
                "url": p["html_url"],
                "state": state,
                "draft": p["draft"].as_bool().unwrap_or(false),
                "branch": p["head"]["ref"],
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

/// What an open pull request's row shows, from GitHub's answer for that one pull
/// request: its size, its comments and GitHub's `mergeable_state` as GitHub gives
/// it; each `null` when that answer was not read.
pub fn pull_counts(pr: Option<&Value>) -> serde_json::Map<String, Value> {
    [
        "additions",
        "deletions",
        "changed_files",
        "commits",
        "comments",
        "review_comments",
        "mergeable_state",
    ]
    .into_iter()
    .map(|k| (k.to_string(), pr.map_or(Value::Null, |p| p[k].clone())))
    .collect()
}

/// A pull request's files, from `pulls/P/files`, each with its patch, `null`
/// when GitHub sends none, as for a binary or a large file.
pub fn files(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|f| {
            json!({
                "filename": f["filename"],
                "status": f["status"],
                "additions": f["additions"],
                "deletions": f["deletions"],
                "changes": f["changes"],
                "previous_filename": f["previous_filename"],
                "patch": f["patch"],
            })
        })
        .collect()
}

/// A pull request's commits, from `pulls/P/commits`, oldest first.
pub fn commits(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|c| {
            json!({
                "sha": c["sha"],
                "message": c["commit"]["message"],
                "author": if c["author"]["login"].is_string() { &c["author"]["login"] } else { &c["commit"]["author"]["name"] },
                "date": c["commit"]["author"]["date"],
            })
        })
        .collect()
}

/// A pull request's reviews, from `pulls/P/reviews`.
pub fn reviews(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|r| {
            json!({
                "id": r["id"],
                "author": r["user"]["login"],
                "state": r["state"],
                "body": r["body"].as_str().unwrap_or(""),
                "submitted_at": r["submitted_at"],
                "commit_id": r["commit_id"],
                "url": r["html_url"],
            })
        })
        .collect()
}

/// The comments on a pull request's lines, from `pulls/P/comments`.
pub fn review_comments(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|c| {
            json!({
                "id": c["id"],
                "author": c["user"]["login"],
                "body": c["body"].as_str().unwrap_or(""),
                "path": c["path"],
                "line": c["line"],
                "original_line": c["original_line"],
                "side": c["side"],
                "commit_id": c["commit_id"],
                "in_reply_to": c["in_reply_to_id"],
                "created_at": c["created_at"],
                "updated_at": c["updated_at"],
                "url": c["html_url"],
            })
        })
        .collect()
}

/// A pull request's conversation, from `issues/P/comments`.
pub fn comments(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .map(|c| {
            json!({
                "id": c["id"],
                "author": c["user"]["login"],
                "body": c["body"].as_str().unwrap_or(""),
                "created_at": c["created_at"],
                "updated_at": c["updated_at"],
                "url": c["html_url"],
            })
        })
        .collect()
}

/// How far a head is ahead of and behind its base, from `compare/BASE...HEAD`.
pub fn compare(answer: &Value) -> Value {
    json!({
        "ahead_by": answer["ahead_by"],
        "behind_by": answer["behind_by"],
        "status": answer["status"],
    })
}

/// The most lines of a failed job's log a page keeps.
pub const FAILING_LINES: usize = 40;

/// Whether a log line only says a test passed or is slow (nextest's `PASS [`
/// and `SLOW [`, libtest's `... ok`, node's `✔`, TAP's `ok N`): a run prints
/// those after its failure, so they are left out of the failing lines.
fn passing(line: &str) -> bool {
    let l = line.trim_start();
    l.starts_with("PASS [")
        || l.starts_with("SLOW [")
        || (l.starts_with("test ") && (l.ends_with(" ... ok") || l.ends_with(" ... ignored")))
        || l.starts_with("✔ ")
        || l.strip_prefix("ok ")
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// `line` without its terminal colour codes (`ESC [ ... letter`), which a page
/// would show as text.
fn without_colours(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.peek() == Some(&'[') {
            chars.next();
            chars.by_ref().find(char::is_ascii_alphabetic);
        }
    }
    out
}

/// The lines that show why `job` failed: the last [`FAILING_LINES`] its failed
/// steps wrote (of the whole log when it names none), each without its time or
/// colours, leaving out blank lines and the lines of tests that passed.
pub fn failing_lines(job: &Value, log: &str) -> Vec<String> {
    let steps = crate::actions::failed_steps(job, log);
    let mut lines: Vec<String> = steps
        .lines()
        .map(|l| match crate::actions::line_time(l) {
            Some(_) => l.split_once(' ').map_or("", |(_, rest)| rest),
            None => l,
        })
        .map(without_colours)
        .filter(|l| !l.trim().is_empty() && !passing(l))
        .collect();
    let runner_end = |l: &String| l.starts_with("##[error]Process completed with exit code");
    let end = lines
        .iter()
        .rposition(|l| fails(l) && !runner_end(l))
        .or_else(|| lines.iter().rposition(|l| fails(l)))
        .map_or(lines.len(), |i| i + 1);
    lines.truncate(end);
    let from = lines.len().saturating_sub(FAILING_LINES);
    lines.split_off(from)
}

/// Whether a log line says something failed; the failing lines end at the
/// last such line before the runner's own `Process completed` error.
fn fails(line: &str) -> bool {
    let low = line.to_ascii_lowercase();
    ["error", "failed", "panicked", "not ok"]
        .iter()
        .any(|w| low.contains(w))
}

/// Whether a check run failed.
pub fn run_failed(run: &Value) -> bool {
    failed(run)
}

/// What says whether a commit's check runs changed: each run's id, status and
/// conclusion, from [`check_runs`] or GitHub's own runs.
pub fn run_keys(runs: &[Value]) -> Vec<Value> {
    runs.iter()
        .map(|r| json!({"id": r["id"], "status": r["status"], "conclusion": r["conclusion"]}))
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

/// One answer to `LINKED_QUERY`: the branches on `repo` linked to each issue, by
/// issue, and the cursor of the next page. An answer with errors and no data is an error.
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

/// A commit's check runs, each as `{id, name, status, conclusion, started_at,
/// completed_at, html_url}`, from `commits/SHA/check-runs`.
pub fn check_runs(runs: &Value) -> Vec<Value> {
    runs["check_runs"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|r| {
                    json!({
                        "id": r["id"],
                        "name": r["name"],
                        "status": r["status"],
                        "conclusion": r["conclusion"],
                        "started_at": r["started_at"],
                        "completed_at": r["completed_at"],
                        "html_url": r["html_url"],
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A closed issue as the mod shows it: like an open one, with when it closed.
/// What it was blocked by is not read: nothing waits on a closed issue's own.
pub fn closed_issue(item: &Value) -> Option<Value> {
    let mut issue = issues(std::slice::from_ref(item), &BTreeMap::new())
        .into_iter()
        .next()?;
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
    fn failing_lines_are_the_last_forty_of_the_failed_steps_without_times() {
        let line = |s: u32, text: &str| format!("2026-11-23T13:01:{s:02}.1234567Z {text}");
        let mut log: Vec<String> = (0..50).map(|n| line(0, &format!("built {n}"))).collect();
        log.extend((0..45).map(|n| line(20, &format!("test {n} failed"))));
        log.push(line(20, "##[error]Process completed with exit code 101."));
        let log = log.join("\n");
        let steps = json!({"steps": [
            {"conclusion": "success", "started_at": "2026-11-23T13:01:00Z", "completed_at": "2026-11-23T13:01:10Z"},
            {"conclusion": "failure", "started_at": "2026-11-23T13:01:20Z", "completed_at": "2026-11-23T13:01:20Z"},
        ]});
        let lines = failing_lines(&steps, &log);
        assert_eq!(lines.len(), FAILING_LINES);
        assert_eq!(
            lines.last().map(String::as_str),
            Some("test 44 failed"),
            "the runner's closing error is passed over to the failure before it"
        );
        assert!(lines.iter().all(|l| l.starts_with("test ")));
        let whole = failing_lines(&json!({"steps": []}), &log);
        assert_eq!(whole.len(), FAILING_LINES, "the last of the whole log");
        let short = failing_lines(&json!({}), "2026-11-23T13:01:20.1Z only\n\n");
        assert_eq!(short, ["only"]);
    }

    #[test]
    fn failing_lines_pass_over_the_tests_that_passed_to_reach_the_panic() {
        let mut log: Vec<String> = vec![
            "        FAIL [   8.278s] (174/446) temet-work::agent_usage dirty".into(),
            "  stderr ───".into(),
            String::new(),
            "    thread 'dirty' (4905) panicked at tests/agent_usage.rs:115:5:".into(),
        ];
        log.extend((175..=446).map(|i| {
            format!("\u{1b}[32;1m        PASS\u{1b}[0m [   0.008s] ({i}/446) \u{1b}[35;1mcases\u{1b}[0m c{i}")
        }));
        log.extend((0..20).map(|i| format!("        SLOW [>  2.000s] (───────) slow_{i}")));
        log.extend([
            "test lib::it_works ... ok".into(),
            "test lib::later ... ignored".into(),
            "✔ draws (1.2ms)".into(),
            "ok 3 - draws".into(),
            "     Summary [  18.654s] 446 tests run: 445 passed, 1 failed, 0 skipped".into(),
            "\u{1b}[31;1merror\u{1b}[0m: test run failed".into(),
            "##[error]Process completed with exit code 100.".into(),
            "Cleaning up orphan processes".into(),
            "##[warning]Node.js 20 is deprecated.".into(),
        ]);
        let log: String = log
            .iter()
            .map(|l| format!("2026-12-08T08:03:05.7015004Z {l}\n"))
            .collect();
        let lines = failing_lines(&json!({}), &log);
        assert!(
            lines
                .iter()
                .any(|l| l.contains("panicked at tests/agent_usage.rs:115:5"))
        );
        assert!(
            lines.iter().all(|l| !l.trim().is_empty() && !passing(l)),
            "{lines:?}"
        );
        assert!(lines.iter().all(|l| !l.contains('\u{1b}')), "{lines:?}");
        assert!(
            lines.iter().any(|l| l == "error: test run failed"),
            "{lines:?}"
        );
        assert_eq!(
            lines.last().map(String::as_str),
            Some("error: test run failed"),
            "the lines end at the failure, not at the job's cleanup after it"
        );
        assert_eq!(lines.len(), 5, "{lines:?}");
    }

    #[test]
    fn an_open_pull_requests_counts_are_taken_or_null() {
        let pr = json!({"additions": 12, "deletions": 3, "changed_files": 2, "commits": 4,
            "comments": 1, "review_comments": 5, "mergeable_state": "behind", "title": "x"});
        let counts = pull_counts(Some(&pr));
        assert_eq!(counts.len(), 7);
        assert_eq!(counts["mergeable_state"], "behind");
        assert_eq!(counts["review_comments"], 5);
        assert!(pull_counts(None).values().all(Value::is_null));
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
            json!({"number": 9, "title": "b", "body": null, "milestone": {"number": 2}, "labels": [{"id": 7, "name": "bug", "color": "d73a4a"}], "assignees": [], "user": {"login": "d"}}),
            json!({"number": 3, "title": "pr", "pull_request": {}}),
            json!({"number": 4, "title": "a", "body": "x", "milestone": null, "labels": [], "assignees": [{"login": "d"}], "user": {"login": "d"}}),
        ];
        let out = issues(&items, &BTreeMap::new());
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["number"], 4);
        assert_eq!(out[0]["milestone"], Value::Null);
        assert_eq!(out[1]["milestone"], 2);
        assert_eq!(
            out[1]["labels"],
            json!([{"id": 7, "name": "bug", "color": "#d73a4a"}])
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
    fn an_issue_is_blocked_by_its_repositorys_issues_github_links() {
        let listed = vec![
            json!({"number": 2, "repository_url": "https://api.github.com/repos/Temet-AI/radar"}),
            json!({"number": 7, "repository_url": "https://api.github.com/repos/ankh/morpork"}),
        ];
        assert_eq!(blocked_by("temet-ai/radar", &listed), vec![2]);
        let summed =
            |n: u64| json!({"number": 1, "issue_dependencies_summary": {"total_blocked_by": n}});
        assert!(links_blockers(&summed(1)));
        assert!(!links_blockers(&summed(0)));
        assert!(!links_blockers(&json!({"number": 1})));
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
    fn a_depends_on_line_temet_added_is_related() {
        let line = "Depends on #78 (added by TemeT: both change Issues.issueRow)";
        assert_eq!(related_to(line), vec![78]);
        let body = "Depends on #5\n\nDepends on #6 (added by TemeT: both change main::main)\n\nRelated: #6";
        assert_eq!(related_to(body), vec![6]);
        let items = vec![
            json!({"number": 9, "title": "x", "body": body, "html_url": "u", "labels": [], "assignees": [], "user": {"login": "a"}}),
        ];
        assert_eq!(issues(&items, &BTreeMap::new())[0]["related"], json!([6]));
    }

    #[test]
    fn an_issue_carries_what_github_links_it_as_blocked_by_not_its_text() {
        let items = vec![
            json!({"number": 5, "title": "x", "body": "Depends on #2", "html_url": "u", "labels": [], "assignees": [], "user": {"login": "a"}}),
        ];
        assert_eq!(issues(&items, &BTreeMap::new())[0]["depends"], json!([]));
        let blocked = BTreeMap::from([(5, vec![3])]);
        assert_eq!(issues(&items, &blocked)[0]["depends"], json!([3]));
    }
}
