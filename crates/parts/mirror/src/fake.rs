//! A service that holds repositories in memory: each starts empty, takes the
//! writes it is sent, and fails or loses the answers a test asks it to.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use temet_work_core::settings::DEFAULT_IMAGE_BRANCH;
use temet_work_core::write::{
    LabelAction, Write, Written, escape_markdown_alt, image_path, normalize_color,
};

use crate::{
    After, Call, CompactIssue, Failure, IssueRow, MilestoneRow, Mirror, OpenRows, PullPage,
    PullRow, RecentWrite, RowLabel, WriteContext, hints_from_page,
};

/// A [`Mirror`] for tests.
pub struct FakeMirror {
    id: &'static str,
    state: Mutex<State>,
}

impl Default for FakeMirror {
    fn default() -> Self {
        Self::with_id("fake")
    }
}

#[derive(Clone, Debug)]
struct FakeIssue {
    title: String,
    body: String,
    labels: Vec<String>,
    milestone: Option<u64>,
    updated_at: String,
}

#[derive(Clone, Debug)]
struct FakeLabel {
    id: u64,
    name: String,
    color: String,
    description: String,
}

#[derive(Clone, Debug)]
struct FakeMilestone {
    number: u64,
    title: String,
    description: String,
    due_on: Option<String>,
    state: String,
}

#[derive(Default)]
struct State {
    links: Vec<(String, u64, u64)>,
    block_calls: usize,
    listings: BTreeMap<String, OpenRows>,
    closed: BTreeMap<(String, u64, u64), Result<Vec<IssueRow>, Failure>>,
    open_reads: usize,
    generation_reads: usize,
    closed_reads: usize,
    closed_calls: Vec<(String, u64, u64)>,
    issues: BTreeMap<String, BTreeMap<u64, FakeIssue>>,
    labels: BTreeMap<String, Vec<FakeLabel>>,
    milestones: BTreeMap<String, BTreeMap<u64, FakeMilestone>>,
    branches: BTreeMap<String, BTreeMap<String, String>>,
    images: BTreeMap<(String, String, String), Vec<u8>>,
    next_label_id: u64,
    merged: BTreeMap<(String, u64), String>,
    made: Vec<(String, Write)>,
    contexts: Vec<(String, WriteContext)>,
    finds: usize,
    reads: usize,
    pulls: usize,
    pull_collection_reads: usize,
    linked_branch_reads: usize,
    issue_row_reads: usize,
    issue_row_batches: Vec<(String, Vec<String>)>,
    recent_pulls: BTreeMap<String, Result<Vec<PullRow>, Failure>>,
    pull_pages: BTreeMap<(String, u64), Result<PullPage, Failure>>,
    linked_branches: BTreeMap<String, Result<BTreeMap<String, u64>, Failure>>,
    compact_issues: BTreeMap<String, BTreeMap<String, Option<CompactIssue>>>,
    issue_lookup_error: BTreeMap<String, Failure>,
    lose: usize,
    fail: Vec<Failure>,
}

fn encode_segments(path: &str) -> String {
    path.split('/')
        .map(|part| {
            part.bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn image_written(repo: &str, branch: &str, path: String, alt: Option<&str>) -> Written {
    let url = format!(
        "https://example.com/{repo}/blob/{}/{}?raw=true",
        encode_segments(branch),
        encode_segments(&path)
    );
    let markdown = format!("![{}]({url})", escape_markdown_alt(alt));
    Written::Image {
        branch: branch.to_string(),
        path,
        url,
        markdown,
    }
}

impl FakeMirror {
    /// Creates a fake mirror with the given service id.
    pub fn with_id(id: &'static str) -> Self {
        Self {
            id,
            state: Mutex::default(),
        }
    }

    /// Supplies the compact pull collection returned for `repo`.
    pub fn set_recent_pulls(&self, repo: &str, result: Result<Vec<PullRow>, Failure>) {
        self.state()
            .recent_pulls
            .insert(repo.to_lowercase(), result);
    }

    /// Supplies pull candidates with their merge and closure times in milliseconds.
    pub fn set_dated_pulls(
        &self,
        repo: &str,
        now_ms: u64,
        candidates: Vec<(PullRow, Option<u64>, Option<u64>)>,
    ) {
        let cutoff = now_ms.saturating_sub(7 * 86_400_000);
        let rows = candidates
            .into_iter()
            .filter_map(|(row, merged, closed)| {
                let at = if row.state == "merged" {
                    merged
                } else {
                    closed
                };
                (row.state == "open" || at.is_some_and(|time| time >= cutoff)).then_some(row)
            })
            .collect();
        self.set_recent_pulls(repo, Ok(rows));
    }

    /// Supplies a custom pull request page and hints for `repo` and `number`.
    pub fn set_pull_page(&self, repo: &str, number: u64, result: Result<PullPage, Failure>) {
        self.state()
            .pull_pages
            .insert((repo.to_lowercase(), number), result);
    }

    /// Supplies the same-repository linked-branch map (branch -> issue number) for `repo`.
    pub fn set_linked_branches(&self, repo: &str, result: Result<BTreeMap<String, u64>, Failure>) {
        self.state()
            .linked_branches
            .insert(repo.to_lowercase(), result);
    }

    /// Supplies or clears a compact issue row for `(repo, key)`.
    pub fn set_compact_issue(&self, repo: &str, key: &str, issue: Option<CompactIssue>) {
        self.state()
            .compact_issues
            .entry(repo.to_lowercase())
            .or_default()
            .insert(key.to_string(), issue);
    }

    /// Injects or clears an error for compact issue lookups in `repo`.
    pub fn fail_issue_rows(&self, repo: &str, failure: Option<Failure>) {
        let mut s = self.state();
        let key = repo.to_lowercase();
        match failure {
            Some(f) => {
                s.issue_lookup_error.insert(key, f);
            }
            None => {
                s.issue_lookup_error.remove(&key);
            }
        }
    }

    /// How many compact pull collection reads were asked.
    pub fn pull_collection_reads(&self) -> usize {
        self.state().pull_collection_reads
    }

    /// How many linked-branch lookups were asked.
    pub fn linked_branch_reads(&self) -> usize {
        self.state().linked_branch_reads
    }

    /// How many compact issue lookup calls were asked.
    pub fn issue_row_reads(&self) -> usize {
        self.state().issue_row_reads
    }

    /// Every `(repo, keys)` batch asked of [`Mirror::issue_rows`], in order.
    pub fn issue_row_batches(&self) -> Vec<(String, Vec<String>)> {
        self.state().issue_row_batches.clone()
    }

    /// Publishes a complete sync or returns its error without changing the last success.
    pub fn sync_rows(
        &self,
        repo: &str,
        rows: Result<(Vec<IssueRow>, Vec<MilestoneRow>), Failure>,
    ) -> Result<(), Failure> {
        let (mut issues, mut milestones) = rows?;
        issues.sort_by_key(|i| i.number);
        milestones.sort_by_key(|m| m.number);
        let mut state = self.state();
        let key = repo.to_lowercase();
        let previous = state.listings.get(&key);
        if previous.is_some_and(|p| p.issues == issues && p.milestones == milestones) {
            return Ok(());
        }
        let generation = previous.map_or(1, |p| p.generation + 1);
        state.listings.insert(
            key,
            OpenRows {
                generation,
                issues,
                milestones,
            },
        );
        Ok(())
    }

    /// Supplies a closed listing for the exact milestone and cutoff.
    pub fn set_closed_rows(
        &self,
        repo: &str,
        milestone: u64,
        cutoff_ms: u64,
        result: Result<Vec<IssueRow>, Failure>,
    ) {
        self.state()
            .closed
            .insert((repo.to_lowercase(), milestone, cutoff_ms), result);
    }

    /// Open lookups and closed listing requests, in order.
    pub fn row_reads(&self) -> (usize, usize) {
        let state = self.state();
        (state.open_reads, state.closed_reads)
    }

    pub fn generation_reads(&self) -> usize {
        self.state().generation_reads
    }

    /// Every `(repo, milestone, cutoff_ms)` passed to [`Mirror::closed_rows`], in order.
    pub fn closed_calls(&self) -> Vec<(String, u64, u64)> {
        self.state().closed_calls.clone()
    }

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

    /// Every context passed to [`Mirror::write`] or [`Mirror::find`], in order.
    pub fn contexts(&self) -> Vec<(String, WriteContext)> {
        self.state().contexts.clone()
    }

    /// How many dependency posts reached the fake.
    pub fn block_calls(&self) -> usize {
        self.state().block_calls
    }

    /// How many recovery lookups were asked.
    pub fn finds(&self) -> usize {
        self.state().finds
    }

    /// How many state reads were asked.
    pub fn reads(&self) -> usize {
        self.state().reads
    }

    /// How many pull request pages were asked.
    pub fn pulls(&self) -> usize {
        self.state().pulls
    }

    /// The bytes stored at `path` on `branch` of `repo`, if uploaded.
    pub fn image_bytes(&self, repo: &str, branch: &str, path: &str) -> Option<Vec<u8>> {
        self.state()
            .images
            .get(&(repo.to_string(), branch.to_string(), path.to_string()))
            .cloned()
    }

    /// Adds an issue to `repo`, as a person would on the service.
    pub fn open(&self, repo: &str, number: u64, title: &str) {
        self.state()
            .issues
            .entry(repo.to_string())
            .or_default()
            .insert(
                number,
                FakeIssue {
                    title: title.into(),
                    body: String::new(),
                    labels: Vec::new(),
                    milestone: None,
                    updated_at: "2026-12-01T00:00:00Z".into(),
                },
            );
    }

    /// Adds a repository label to `repo`.
    pub fn add_label(&self, repo: &str, id: u64, name: &str, color: &str) {
        let mut s = self.state();
        s.next_label_id = s.next_label_id.max(id);
        let hex = normalize_color(color).unwrap_or_else(|| "888888".into());
        s.labels
            .entry(repo.to_string())
            .or_default()
            .push(FakeLabel {
                id,
                name: name.into(),
                color: hex,
                description: String::new(),
            });
    }

    /// Adds an open milestone to `repo`.
    pub fn add_milestone(&self, repo: &str, number: u64, title: &str) {
        self.state()
            .milestones
            .entry(repo.to_string())
            .or_default()
            .insert(
                number,
                FakeMilestone {
                    number,
                    title: title.into(),
                    description: String::new(),
                    due_on: None,
                    state: "open".into(),
                },
            );
    }
}

impl Mirror for FakeMirror {
    fn open_generation(&self, repo: &str) -> Option<u64> {
        let mut state = self.state();
        state.generation_reads += 1;
        state
            .listings
            .get(&repo.to_lowercase())
            .map(|rows| rows.generation)
    }

    fn local_rows(&self, repo: &str) -> Result<OpenRows, Failure> {
        let mut state = self.state();
        state.open_reads += 1;
        state
            .listings
            .get(&repo.to_lowercase())
            .cloned()
            .ok_or_else(|| {
                Failure::new(
                    After::Refused,
                    format!("no complete open listings for {repo}"),
                    None,
                )
            })
    }

    fn closed_rows<'a>(
        &'a self,
        repo: &'a str,
        milestone: u64,
        cutoff_ms: u64,
    ) -> Call<'a, Vec<IssueRow>> {
        Box::pin(async move {
            let mut state = self.state();
            state.closed_reads += 1;
            state
                .closed_calls
                .push((repo.to_string(), milestone, cutoff_ms));
            state
                .closed
                .get(&(repo.to_lowercase(), milestone, cutoff_ms))
                .cloned()
                .unwrap_or_else(|| {
                    Err(Failure::new(
                        After::Refused,
                        format!("no closed listing for {repo} milestone {milestone}"),
                        None,
                    ))
                })
        })
    }

    fn id(&self) -> &'static str {
        self.id
    }

    fn state<'a>(&'a self, repo: &'a str) -> Call<'a, Value> {
        Box::pin(async move {
            let mut s = self.state();
            s.reads += 1;
            let repo_labels = s.labels.get(repo).cloned().unwrap_or_default();
            let color_of = |name: &str| {
                repo_labels
                    .iter()
                    .find(|l| l.name.eq_ignore_ascii_case(name))
                    .map(|l| format!("#{}", l.color))
                    .unwrap_or_else(|| "#888888".into())
            };
            let issues: Vec<Value> = s
                .issues
                .get(repo)
                .into_iter()
                .flatten()
                .map(|(n, i)| {
                    json!({
                        "number": n,
                        "title": i.title,
                        "body": i.body,
                        "labels": i.labels.iter().map(|l| json!({"name": l, "color": color_of(l)})).collect::<Vec<_>>(),
                        "milestone": i.milestone,
                        "linked_branches": [],
                        "updated_at": i.updated_at,
                    })
                })
                .collect();
            let mut labels: Vec<Value> = repo_labels
                .iter()
                .map(|l| {
                    json!({
                        "name": l.name,
                        "color": format!("#{}", l.color),
                        "description": l.description,
                        "id": l.id,
                    })
                })
                .collect();
            labels.sort_by_key(|l| l["name"].as_str().unwrap_or("").to_lowercase());
            let mut milestones: Vec<Value> = s
                .milestones
                .get(repo)
                .into_iter()
                .flatten()
                .map(|(_, m)| {
                    json!({
                        "number": m.number,
                        "title": m.title,
                        "state": m.state,
                        "description": m.description,
                        "due_on": m.due_on,
                        "open": 0,
                        "closed": 0,
                        "url": format!("https://example.com/{repo}/milestone/{}", m.number),
                    })
                })
                .collect();
            milestones.sort_by(|a, b| {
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
            let mut branches = s.branches.get(repo).cloned().unwrap_or_default();
            branches
                .entry("main".into())
                .or_insert_with(|| "mmm".into());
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
                "branches": branches,
                "checks": {},
                "milestones": milestones,
                "issues": issues,
                "closed": [],
                "pulls": pulls,
                "labels": labels,
            }))
        })
    }

    fn block<'a>(&'a self, repo: &'a str, issue: u64, blocker: u64, verify: bool) -> Call<'a, ()> {
        Box::pin(async move {
            let mut s = self.state();
            let edge = (repo.to_string(), issue, blocker);
            if verify && s.links.contains(&edge) {
                return Ok(());
            }
            s.block_calls += 1;
            if !s.fail.is_empty() {
                return Err(s.fail.remove(0));
            }
            s.links.push(edge);
            if s.lose > 0 {
                s.lose -= 1;
                return Err(Failure::new(After::Unknown, "lost answer", None));
            }
            Ok(())
        })
    }

    fn write<'a>(
        &'a self,
        repo: &'a str,
        write: &'a Write,
        context: &'a WriteContext,
    ) -> Call<'a, Written> {
        Box::pin(async move {
            let mut s = self.state();
            if !s.fail.is_empty() {
                return Err(s.fail.remove(0));
            }
            s.made.push((repo.to_string(), write.clone()));
            s.contexts.push((repo.to_string(), context.clone()));
            let done = match write {
                Write::Milestone {
                    title,
                    description,
                    due,
                } => {
                    let entries = s.milestones.entry(repo.to_string()).or_default();
                    let number = entries.keys().next_back().map_or(1, |n| n + 1);
                    entries.insert(
                        number,
                        FakeMilestone {
                            number,
                            title: title.clone(),
                            description: description.clone(),
                            due_on: due.as_ref().map(|d| format!("{d}T00:00:00Z")),
                            state: "open".into(),
                        },
                    );
                    Written::Milestone {
                        milestone: number,
                        url: format!("https://example.com/{repo}/milestone/{number}"),
                    }
                }
                Write::Issue {
                    title,
                    body,
                    labels,
                    milestone,
                    milestone_name,
                    ..
                } => {
                    let milestone = if let Some(name) = milestone_name {
                        Some(
                            s.milestones
                                .get(repo)
                                .into_iter()
                                .flat_map(|ms| ms.values())
                                .find(|m| m.title == *name)
                                .ok_or_else(|| {
                                    Failure::new(After::Refused, "missing milestone", Some(404))
                                })?
                                .number,
                        )
                    } else {
                        *milestone
                    };
                    let issues = s.issues.entry(repo.to_string()).or_default();
                    let n = issues.keys().next_back().map_or(1, |n| n + 1);
                    issues.insert(
                        n,
                        FakeIssue {
                            title: title.clone(),
                            body: body.clone(),
                            labels: labels.clone(),
                            milestone,
                            updated_at: "2026-12-01T00:00:00Z".into(),
                        },
                    );
                    Written::Issue {
                        issue: n,
                        url: format!("https://example.com/{repo}/issues/{n}"),
                    }
                }
                Write::Labels { issue, labels } => {
                    let Some(i) = s.issues.entry(repo.to_string()).or_default().get_mut(issue)
                    else {
                        return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                    };
                    i.labels.clone_from(labels);
                    Written::Labels {
                        issue: *issue,
                        labels: labels.clone(),
                    }
                }
                Write::Move { issue, milestone } => {
                    let Some(i) = s.issues.entry(repo.to_string()).or_default().get_mut(issue)
                    else {
                        return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                    };
                    i.milestone = *milestone;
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
                Write::Label {
                    action,
                    name,
                    label_id,
                    new_name,
                    color,
                } => match action {
                    LabelAction::Make => {
                        let hex = color.as_deref().and_then(normalize_color).ok_or_else(|| {
                            Failure::new(After::Refused, "invalid label colour", Some(422))
                        })?;
                        let existing = s.labels.entry(repo.to_string()).or_default();
                        if existing.iter().any(|l| l.name.eq_ignore_ascii_case(name)) {
                            return Err(Failure::new(
                                After::Refused,
                                "Validation Failed",
                                Some(422),
                            ));
                        }
                        s.next_label_id += 1;
                        let id = s.next_label_id;
                        s.labels
                            .entry(repo.to_string())
                            .or_default()
                            .push(FakeLabel {
                                id,
                                name: name.clone(),
                                color: hex.clone(),
                                description: String::new(),
                            });
                        Written::Label {
                            action: LabelAction::Make,
                            label_id: id,
                            name: name.clone(),
                            previous_name: None,
                            color: Some(format!("#{hex}")),
                        }
                    }
                    LabelAction::Rename => {
                        let wanted_id = label_id.ok_or_else(|| {
                            Failure::new(After::Refused, "missing label_id", Some(422))
                        })?;
                        let next_name = new_name.clone().ok_or_else(|| {
                            Failure::new(After::Refused, "missing new_name", Some(422))
                        })?;
                        let labels = s.labels.entry(repo.to_string()).or_default();
                        let Some(pos) = labels
                            .iter()
                            .position(|l| l.name.eq_ignore_ascii_case(name))
                        else {
                            return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                        };
                        if labels[pos].id != wanted_id {
                            return Err(Failure::new(
                                After::Refused,
                                format!("label id mismatch for {name}"),
                                Some(409),
                            ));
                        }
                        if labels
                            .iter()
                            .any(|l| l.id != wanted_id && l.name.eq_ignore_ascii_case(&next_name))
                        {
                            return Err(Failure::new(
                                After::Refused,
                                "Validation Failed",
                                Some(422),
                            ));
                        }
                        let old_name = labels[pos].name.clone();
                        let hex = labels[pos].color.clone();
                        labels[pos].name = next_name.clone();
                        if let Some(issues) = s.issues.get_mut(repo) {
                            for issue in issues.values_mut() {
                                for l in &mut issue.labels {
                                    if l.eq_ignore_ascii_case(&old_name) {
                                        *l = next_name.clone();
                                    }
                                }
                            }
                        }
                        Written::Label {
                            action: LabelAction::Rename,
                            label_id: wanted_id,
                            name: next_name,
                            previous_name: Some(old_name),
                            color: Some(format!("#{hex}")),
                        }
                    }
                    LabelAction::Recolour => {
                        let wanted_id = label_id.ok_or_else(|| {
                            Failure::new(After::Refused, "missing label_id", Some(422))
                        })?;
                        let hex = color.as_deref().and_then(normalize_color).ok_or_else(|| {
                            Failure::new(After::Refused, "invalid label colour", Some(422))
                        })?;
                        let labels = s.labels.entry(repo.to_string()).or_default();
                        let Some(pos) = labels
                            .iter()
                            .position(|l| l.name.eq_ignore_ascii_case(name))
                        else {
                            return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                        };
                        if labels[pos].id != wanted_id {
                            return Err(Failure::new(
                                After::Refused,
                                format!("label id mismatch for {name}"),
                                Some(409),
                            ));
                        }
                        labels[pos].color = hex.clone();
                        let confirmed = labels[pos].name.clone();
                        Written::Label {
                            action: LabelAction::Recolour,
                            label_id: wanted_id,
                            name: confirmed,
                            previous_name: None,
                            color: Some(format!("#{hex}")),
                        }
                    }
                    LabelAction::Delete => {
                        let wanted_id = label_id.ok_or_else(|| {
                            Failure::new(After::Refused, "missing label_id", Some(422))
                        })?;
                        let labels = s.labels.entry(repo.to_string()).or_default();
                        let Some(pos) = labels
                            .iter()
                            .position(|l| l.name.eq_ignore_ascii_case(name))
                        else {
                            return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                        };
                        if labels[pos].id != wanted_id {
                            return Err(Failure::new(
                                After::Refused,
                                format!("label id mismatch for {name}"),
                                Some(409),
                            ));
                        }
                        let removed = labels.remove(pos);
                        if let Some(issues) = s.issues.get_mut(repo) {
                            for issue in issues.values_mut() {
                                issue
                                    .labels
                                    .retain(|l| !l.eq_ignore_ascii_case(&removed.name));
                            }
                        }
                        Written::Label {
                            action: LabelAction::Delete,
                            label_id: wanted_id,
                            name: removed.name,
                            previous_name: None,
                            color: None,
                        }
                    }
                },
                Write::MilestoneEdit {
                    milestone,
                    title,
                    description,
                    due_on,
                } => {
                    let Some(m) = s
                        .milestones
                        .entry(repo.to_string())
                        .or_default()
                        .get_mut(milestone)
                    else {
                        return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                    };
                    if let Some(t) = title {
                        m.title = t.clone();
                    }
                    if let Some(d) = description {
                        m.description = d.clone();
                    }
                    let confirmed_due = due_on.as_ref().map(|d| format!("{d}T00:00:00Z"));
                    if let Some(due) = &confirmed_due {
                        m.due_on = Some(due.clone());
                    }
                    Written::MilestoneEdit {
                        milestone: *milestone,
                        title: title.clone(),
                        description: description.clone(),
                        due_on: confirmed_due,
                    }
                }
                Write::IssueEdit { issue, title, body } => {
                    let Some(i) = s.issues.entry(repo.to_string()).or_default().get_mut(issue)
                    else {
                        return Err(Failure::new(After::Refused, "Not Found", Some(404)));
                    };
                    if let Some(t) = title {
                        i.title = t.clone();
                    }
                    if let Some(b) = body {
                        i.body = b.clone();
                    }
                    i.updated_at = "2026-12-12T10:00:00Z".into();
                    Written::IssueEdit {
                        issue: *issue,
                        title: title.clone(),
                        body: body.clone(),
                        updated_at: Some(i.updated_at.clone()),
                    }
                }
                Write::Image {
                    content,
                    extension,
                    alt,
                } => {
                    let bytes = content
                        .decode()
                        .map_err(|why| Failure::new(After::Refused, why, Some(422)))?;
                    let branch = context
                        .image_branch
                        .as_deref()
                        .unwrap_or(DEFAULT_IMAGE_BRANCH);
                    let path = image_path(&context.id, extension);
                    let key = (repo.to_string(), branch.to_string(), path.clone());
                    if s.images.contains_key(&key) {
                        return Err(Failure::new(After::Unknown, "Conflict", Some(409)));
                    }
                    let rev = format!("img-{}", s.made.len());
                    s.images.insert(key, bytes);
                    s.branches
                        .entry(repo.to_string())
                        .or_default()
                        .insert(branch.to_string(), rev);
                    image_written(repo, branch, path, alt.as_deref())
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
        context: &'a WriteContext,
    ) -> Call<'a, Option<Written>> {
        let _ = since_ms;
        Box::pin(async move {
            let mut s = self.state();
            s.finds += 1;
            s.contexts.push((repo.to_string(), context.clone()));
            match write {
                Write::Milestone { title, .. } => Ok(s
                    .milestones
                    .get(repo)
                    .into_iter()
                    .flat_map(|ms| ms.values())
                    .find(|m| m.title == *title)
                    .map(|m| Written::Milestone {
                        milestone: m.number,
                        url: format!("https://example.com/{repo}/milestone/{}", m.number),
                    })),
                Write::Issue { title, body, .. } => Ok(s
                    .issues
                    .get(repo)
                    .into_iter()
                    .flatten()
                    .find(|(_, i)| i.title == *title && i.body == *body)
                    .map(|(n, _)| Written::Issue {
                        issue: *n,
                        url: format!("https://example.com/{repo}/issues/{n}"),
                    })),
                Write::Merge { pull, .. } => {
                    Ok(s.merged
                        .get(&(repo.to_string(), *pull))
                        .map(|sha| Written::Merge {
                            pull: *pull,
                            sha: sha.clone(),
                        }))
                }
                Write::Labels { .. } | Write::Move { .. } => Ok(None),
                Write::Label {
                    action,
                    name,
                    label_id,
                    new_name,
                    color,
                } => {
                    let labels = s.labels.get(repo).map(Vec::as_slice).unwrap_or(&[]);
                    match action {
                        LabelAction::Make => {
                            let hex = color.as_deref().and_then(normalize_color);
                            let Some(found) =
                                labels.iter().find(|l| l.name.eq_ignore_ascii_case(name))
                            else {
                                return Ok(None);
                            };
                            if hex.as_deref() == Some(found.color.as_str()) {
                                Ok(Some(Written::Label {
                                    action: LabelAction::Make,
                                    label_id: found.id,
                                    name: found.name.clone(),
                                    previous_name: None,
                                    color: Some(format!("#{}", found.color)),
                                }))
                            } else {
                                Err(Failure::new(
                                    After::Refused,
                                    format!("label {name:?} already exists with another colour"),
                                    Some(422),
                                ))
                            }
                        }
                        LabelAction::Rename => {
                            let Some(wanted_id) = *label_id else {
                                return Ok(None);
                            };
                            let Some(target) = new_name.as_deref() else {
                                return Ok(None);
                            };
                            let Some(found) =
                                labels.iter().find(|l| l.name.eq_ignore_ascii_case(target))
                            else {
                                return Ok(None);
                            };
                            if found.id != wanted_id {
                                return Err(Failure::new(
                                    After::Refused,
                                    format!("label {target:?} belongs to another label"),
                                    Some(409),
                                ));
                            }
                            if found.name == target {
                                Ok(Some(Written::Label {
                                    action: LabelAction::Rename,
                                    label_id: wanted_id,
                                    name: found.name.clone(),
                                    previous_name: Some(name.clone()),
                                    color: Some(format!("#{}", found.color)),
                                }))
                            } else {
                                Ok(None)
                            }
                        }
                        LabelAction::Recolour => {
                            let Some(wanted_id) = *label_id else {
                                return Ok(None);
                            };
                            let hex = color.as_deref().and_then(normalize_color);
                            let Some(found) =
                                labels.iter().find(|l| l.name.eq_ignore_ascii_case(name))
                            else {
                                return Ok(None);
                            };
                            if found.id != wanted_id {
                                return Err(Failure::new(
                                    After::Refused,
                                    format!("label {name:?} belongs to another label"),
                                    Some(409),
                                ));
                            }
                            if hex.as_deref() == Some(found.color.as_str()) {
                                Ok(Some(Written::Label {
                                    action: LabelAction::Recolour,
                                    label_id: wanted_id,
                                    name: found.name.clone(),
                                    previous_name: None,
                                    color: Some(format!("#{}", found.color)),
                                }))
                            } else {
                                Ok(None)
                            }
                        }
                        LabelAction::Delete => {
                            let Some(wanted_id) = *label_id else {
                                return Ok(None);
                            };
                            if labels
                                .iter()
                                .any(|l| l.id == wanted_id && l.name.eq_ignore_ascii_case(name))
                            {
                                return Ok(None);
                            }
                            if let Some(moved) = labels.iter().find(|l| l.id == wanted_id) {
                                return Err(Failure::new(
                                    After::Refused,
                                    format!(
                                        "label {wanted_id} was renamed to {:?}, not deleted",
                                        moved.name
                                    ),
                                    Some(409),
                                ));
                            }
                            Ok(Some(Written::Label {
                                action: LabelAction::Delete,
                                label_id: wanted_id,
                                name: name.clone(),
                                previous_name: None,
                                color: None,
                            }))
                        }
                    }
                }
                Write::MilestoneEdit {
                    milestone,
                    title,
                    description,
                    due_on,
                } => {
                    let Some(m) = s.milestones.get(repo).and_then(|ms| ms.get(milestone)) else {
                        return Ok(None);
                    };
                    let title_ok = title.as_deref().is_none_or(|t| m.title == t);
                    let desc_ok = description.as_deref().is_none_or(|d| m.description == d);
                    let due_ok = due_on.as_deref().is_none_or(|d| {
                        m.due_on
                            .as_deref()
                            .is_some_and(|cur| cur == format!("{d}T00:00:00Z"))
                    });
                    if title_ok && desc_ok && due_ok {
                        Ok(Some(Written::MilestoneEdit {
                            milestone: *milestone,
                            title: title.as_ref().map(|_| m.title.clone()),
                            description: description.as_ref().map(|_| m.description.clone()),
                            due_on: due_on.as_ref().and_then(|_| m.due_on.clone()),
                        }))
                    } else {
                        Ok(None)
                    }
                }
                Write::IssueEdit { issue, title, body } => {
                    let Some(i) = s.issues.get(repo).and_then(|is| is.get(issue)) else {
                        return Ok(None);
                    };
                    let title_ok = title.as_deref().is_none_or(|t| i.title == t);
                    let body_ok = body.as_deref().is_none_or(|b| i.body == b);
                    if title_ok && body_ok {
                        Ok(Some(Written::IssueEdit {
                            issue: *issue,
                            title: title.as_ref().map(|_| i.title.clone()),
                            body: body.as_ref().map(|_| i.body.clone()),
                            updated_at: Some(i.updated_at.clone()),
                        }))
                    } else {
                        Ok(None)
                    }
                }
                Write::Image {
                    content,
                    extension,
                    alt,
                } => {
                    let branch = context
                        .image_branch
                        .as_deref()
                        .unwrap_or(DEFAULT_IMAGE_BRANCH);
                    let path = image_path(&context.id, extension);
                    let key = (repo.to_string(), branch.to_string(), path.clone());
                    let Some(stored) = s.images.get(&key) else {
                        return Ok(None);
                    };
                    let expected = content
                        .decode()
                        .map_err(|why| Failure::new(After::Refused, why, Some(422)))?;
                    if stored == &expected {
                        Ok(Some(image_written(repo, branch, path, alt.as_deref())))
                    } else {
                        Err(Failure::new(
                            After::Refused,
                            format!("another file already occupies {path} on {branch}"),
                            Some(409),
                        ))
                    }
                }
            }
        })
    }

    fn pull<'a>(&'a self, repo: &'a str, number: u64, sha: &'a str) -> Call<'a, Value> {
        Box::pin(async move {
            let mut s = self.state();
            s.pulls += 1;
            if let Some(configured) = s.pull_pages.get(&(repo.to_lowercase(), number)).cloned() {
                return configured.map(|p| p.page);
            }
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

    fn recent_pulls<'a>(
        &'a self,
        repo: &'a str,
        _recent: &'a [RecentWrite],
    ) -> Call<'a, Vec<PullRow>> {
        Box::pin(async move {
            let mut s = self.state();
            s.pull_collection_reads += 1;
            s.recent_pulls
                .get(&repo.to_lowercase())
                .cloned()
                .unwrap_or_else(|| Ok(Vec::new()))
        })
    }

    fn pull_page<'a>(&'a self, repo: &'a str, number: u64, sha: &'a str) -> Call<'a, PullPage> {
        Box::pin(async move {
            let mut s = self.state();
            s.pulls += 1;
            if let Some(configured) = s.pull_pages.get(&(repo.to_lowercase(), number)).cloned() {
                return configured;
            }
            let page = json!({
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
            });
            let hints = hints_from_page(&page);
            Ok(PullPage { page, hints })
        })
    }

    fn linked_branch_issue<'a>(&'a self, repo: &'a str, branch: &'a str) -> Call<'a, Option<u64>> {
        Box::pin(async move {
            let mut s = self.state();
            s.linked_branch_reads += 1;
            match s.linked_branches.get(&repo.to_lowercase()).cloned() {
                Some(Ok(map)) => Ok(map.get(branch).copied()),
                Some(Err(failure)) => Err(failure),
                None => Ok(None),
            }
        })
    }

    fn supports_issue_rows(&self) -> bool {
        true
    }

    fn issue_rows<'a>(
        &'a self,
        repo: &'a str,
        keys: &'a [String],
        _recent: &'a [RecentWrite],
    ) -> Call<'a, BTreeMap<String, Option<CompactIssue>>> {
        Box::pin(async move {
            let mut s = self.state();
            s.issue_row_reads += 1;
            s.issue_row_batches.push((repo.to_string(), keys.to_vec()));
            let key_repo = repo.to_lowercase();
            if let Some(err) = s.issue_lookup_error.get(&key_repo).cloned() {
                return Err(err);
            }
            let repo_labels: Vec<FakeLabel> = s
                .labels
                .iter()
                .find(|(r, _)| r.eq_ignore_ascii_case(repo))
                .map(|(_, ls)| ls.clone())
                .unwrap_or_default();
            let color_of = |name: &str| {
                repo_labels
                    .iter()
                    .find(|l| l.name.eq_ignore_ascii_case(name))
                    .map(|l| format!("#{}", l.color))
                    .unwrap_or_else(|| "#888888".into())
            };
            let mut out = BTreeMap::new();
            for key in keys {
                if let Some(override_row) = s.compact_issues.get(&key_repo).and_then(|m| m.get(key))
                {
                    out.insert(key.clone(), override_row.clone());
                    continue;
                }
                let numeric = key.parse::<u64>().ok();
                if let Some(num) = numeric
                    && let Some(row) = s
                        .listings
                        .get(&key_repo)
                        .and_then(|l| l.issues.iter().find(|i| i.number == num))
                {
                    out.insert(key.clone(), Some(CompactIssue::from(row)));
                    continue;
                }
                if let Some(num) = numeric
                    && let Some(issue) = s
                        .issues
                        .iter()
                        .find(|(r, _)| r.eq_ignore_ascii_case(repo))
                        .and_then(|(_, map)| map.get(&num))
                {
                    out.insert(
                        key.clone(),
                        Some(CompactIssue {
                            number: num,
                            title: issue.title.clone(),
                            milestone: issue.milestone,
                            labels: issue
                                .labels
                                .iter()
                                .map(|l| RowLabel {
                                    name: l.clone(),
                                    color: color_of(l),
                                })
                                .collect(),
                            state: "open".into(),
                            updated_at: Some(issue.updated_at.clone()),
                            closed_at: None,
                        }),
                    );
                    continue;
                }
                out.insert(key.clone(), None);
            }
            Ok(out)
        })
    }
}
