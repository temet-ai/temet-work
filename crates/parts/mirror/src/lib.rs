//! The mirror part: holds a repository's state for outside clients
//! ([`Mirror::state`]) and makes the writes they send, each once; a write that
//! may have been sent already is looked for ([`Mirror::find`]) before it is sent.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use temet_work_core::ids::ProjectId;
pub use temet_work_core::links::closes_in;
pub use temet_work_core::settings::DEFAULT_IMAGE_BRANCH;
use temet_work_core::settings::Scope;
use temet_work_core::version::{self, MirrorObject};
use temet_work_core::write::{Checkpoint, Link, Progress, WriteRecord};
pub use temet_work_core::write::{
    ImageContent, LabelAction, MAX_IMAGE_BYTES, Write, Written, escape_markdown_alt, image_path,
    normalize_color,
};
use temet_work_core::{Answer, Command, Due, Event, Note, Outcome, Part, Work, World};

pub mod contract;
pub mod fake;
pub mod global;

#[cfg(test)]
mod tests;

/// One call to a service, running on the daemon's runtime.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = Result<T, Failure>> + Send + 'a>>;

/// An asynchronous compact pull collection read returned by [`Mirrors::pulls`].
pub type PullsCall = Pin<Box<dyn Future<Output = Result<Vec<ResolvedPull>, String>> + Send>>;

/// What a failed call leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// The service answered no: a write fails and is not tried again.
    Refused,
    /// No answer, or the service failed (5xx): a write may have been made.
    Unknown,
    /// A rate limit: nothing was made; the call may be made again at this
    /// time, in milliseconds since 1970, or after a minute when none.
    Wait(Option<u64>),
}

/// A failed call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// What went wrong, in a line: the service's own message when it gave one.
    pub why: String,
    /// The service's HTTP status, when it answered.
    pub status: Option<u16>,
    /// What it leads to.
    pub after: After,
}

impl Failure {
    /// A failure that leads to `after`.
    pub fn new(after: After, why: impl Into<String>, status: Option<u16>) -> Self {
        Self {
            why: why.into(),
            status,
            after,
        }
    }
}

/// Context carried with a write and its recovery lookup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WriteContext {
    /// The client's write id.
    pub id: String,
    /// The image branch snapshotted when an image write was accepted.
    pub image_branch: Option<String>,
}

/// One recently finished write from the durable log, passed to [`Mirror::state_with`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentWrite {
    /// The client's write id.
    pub id: String,
    /// When the write finished, in milliseconds since 1970.
    pub finished_ms: u64,
    /// What the write confirmed.
    pub done: Written,
}

use temet_work_core::list::{Inputs, Listing};
pub use temet_work_core::list::{IssueRow, MilestoneRow, OpenRows, RowLabel};

/// Where an issue lives: its tracker service id (`github`, `jira`, ...) and repository or tracker project.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IssueSource {
    pub service: String,
    pub source: String,
}

impl IssueSource {
    /// Creates an issue source reference.
    pub fn new(service: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            source: source.into(),
        }
    }
}

/// A source-qualified issue reference attached to pull collections and pull pages.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IssueKey {
    pub service: String,
    pub source: String,
    pub key: String,
}

impl IssueKey {
    /// Creates a source-qualified issue key.
    pub fn new(
        service: impl Into<String>,
        source: impl Into<String>,
        key: impl Into<String>,
    ) -> Self {
        Self {
            service: service.into(),
            source: source.into(),
            key: key.into(),
        }
    }

    /// Serializes the source-qualified issue key to JSON.
    pub fn to_json(&self) -> Value {
        json!({
            "service": self.service,
            "source": self.source,
            "key": self.key,
        })
    }
}

/// Compact issue fields joined onto pull collections and pull pages.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CompactIssue {
    pub number: u64,
    pub title: String,
    pub milestone: Option<u64>,
    pub labels: Vec<RowLabel>,
    pub state: String,
    pub updated_at: Option<String>,
    pub closed_at: Option<String>,
}

impl From<IssueRow> for CompactIssue {
    fn from(row: IssueRow) -> Self {
        Self {
            number: row.number,
            title: row.title,
            milestone: row.milestone,
            labels: row.labels,
            state: row.state,
            updated_at: row.updated_at,
            closed_at: row.closed_at,
        }
    }
}

impl From<&IssueRow> for CompactIssue {
    fn from(row: &IssueRow) -> Self {
        Self {
            number: row.number,
            title: row.title.clone(),
            milestone: row.milestone,
            labels: row.labels.clone(),
            state: row.state.clone(),
            updated_at: row.updated_at.clone(),
            closed_at: row.closed_at.clone(),
        }
    }
}

impl CompactIssue {
    /// Serializes the compact issue row to JSON without internal comparison marks or bodies.
    pub fn to_json(&self) -> Value {
        json!({
            "number": self.number,
            "title": self.title,
            "milestone": self.milestone,
            "labels": self
                .labels
                .iter()
                .map(|l| json!({"name": l.name, "color": l.color}))
                .collect::<Vec<_>>(),
            "state": self.state,
            "updated_at": self.updated_at,
            "closed_at": self.closed_at,
        })
    }
}

/// Outcome of the same-repository linked-branch fallback for a pull request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LinkedBranchHint {
    /// Not applicable (closed pull or fork) or checked with no matching linked branch.
    #[default]
    None,
    /// Matched an open issue in the same repository.
    Issue(u64),
    /// Open same-repository pull whose linked branches have not been checked yet.
    Unchecked,
    /// Reading linked branches failed or was incomplete; surfaced only if the fallback is needed.
    Failed(String),
}

/// Minimal parsed link hints retained for a pull request without keeping its body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullLinkHints {
    /// Issue number parsed from an `issue-N` or `issue-N-...` head branch.
    pub branch_issue: Option<u64>,
    /// First issue number parsed from closing words in the pull request description.
    pub body_issue: Option<u64>,
    /// Same-repository linked-branch fallback state.
    pub linked_branch: LinkedBranchHint,
    /// Head branch name, used only when an on-demand linked-branch lookup is needed.
    pub branch: String,
}

/// One compact pull request row returned by a mirror service before issue resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRow {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub sha: String,
    pub branch: String,
    pub draft: bool,
    pub checks: String,
    pub hints: PullLinkHints,
}

/// A pull request page returned by a mirror service along with minimal link hints.
#[derive(Clone, Debug, PartialEq)]
pub struct PullPage {
    pub page: Value,
    pub hints: PullLinkHints,
}

/// One compact pull request row with its resolved linked issue reference and compact issue row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPull {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub sha: String,
    pub branch: String,
    pub draft: bool,
    pub checks: String,
    pub issue_key: Option<IssueKey>,
    pub issue: Option<CompactIssue>,
}

impl ResolvedPull {
    /// Serializes the compact pull row to JSON with exact wire fields and no pull details.
    pub fn to_json(&self) -> Value {
        json!({
            "number": self.number,
            "title": self.title,
            "state": self.state,
            "sha": self.sha,
            "branch": self.branch,
            "draft": self.draft,
            "checks": self.checks,
            "issue_key": self.issue_key.as_ref().map(IssueKey::to_json),
            "issue": self.issue.as_ref().map(CompactIssue::to_json),
        })
    }
}

/// Parses an issue number from an `issue-N` or `issue-N-...` branch name.
pub fn branch_issue(branch: &str) -> Option<u64> {
    let rest = branch.strip_prefix("issue-")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let after = &rest[digits.len()..];
    (after.is_empty() || after.starts_with('-'))
        .then(|| digits.parse().ok())
        .flatten()
}

/// Extracts minimal link hints from a pull request page JSON for services that only implement [`Mirror::pull`].
pub fn hints_from_page(page: &Value) -> PullLinkHints {
    let branch = page["branch"].as_str().unwrap_or("").to_string();
    let branch_issue = branch_issue(&branch);
    let body_issue = page["body"]
        .as_str()
        .and_then(|body| closes_in(body).into_iter().next());
    PullLinkHints {
        branch_issue,
        body_issue,
        linked_branch: LinkedBranchHint::None,
        branch,
    }
}

/// The comparison mark of an issue in a repository read.
pub fn issue_mark(record: &Value) -> String {
    version::mirror_mark(
        record,
        MirrorObject::Issue(record["number"].as_u64().unwrap_or_default()),
    )
}

/// The comparison mark of a milestone in a repository read.
pub fn milestone_mark(record: &Value) -> String {
    version::mirror_mark(
        record,
        MirrorObject::Milestone(record["number"].as_u64().unwrap_or_default()),
    )
}

/// A service that holds repositories and makes writes to them.
pub trait Mirror: Send + Sync {
    /// A short, stable id: the name of the service that adds it (`github`).
    fn id(&self) -> &'static str;

    /// Reads the last complete sync from memory.
    fn open_rows<'a>(&'a self, repo: &'a str) -> Call<'a, OpenRows> {
        Box::pin(async move { self.local_rows(repo) })
    }

    /// The generation of the complete listing, excluding the rows.
    fn open_generation(&self, _repo: &str) -> Option<u64> {
        None
    }

    /// The latest rows and generation observed together in memory.
    fn local_rows(&self, _repo: &str) -> Result<OpenRows, Failure> {
        let why = format!("the {} service does not support open listings", self.id());
        Err(Failure::new(After::Refused, why, None))
    }

    /// Lists this milestone's issues closed at or after the cutoff in Unix milliseconds.
    fn closed_rows<'a>(
        &'a self,
        _repo: &'a str,
        _milestone: u64,
        _cutoff_ms: u64,
    ) -> Call<'a, Vec<IssueRow>> {
        let why = format!("the {} service does not support closed listings", self.id());
        Box::pin(async move { Err(Failure::new(After::Refused, why, None)) })
    }

    /// Follows the webhook channel at `url` for `repo`, so a quiet channel
    /// lets the service answer from what it holds; an empty `url` stops
    /// following. A service with no channels ignores it.
    fn follow(&self, repo: &str, url: &str) {
        let _ = (repo, url);
    }

    /// The repository's state, as JSON (`docs/commands.md`, "Repositories for
    /// other clients"), without `pending`, which the part adds.
    fn state<'a>(&'a self, repo: &'a str) -> Call<'a, Value>;

    /// The repository's state, reflecting `recent` durable completed writes
    /// from the shared log.
    fn state_with<'a>(&'a self, repo: &'a str, recent: &'a [RecentWrite]) -> Call<'a, Value> {
        let _ = recent;
        self.state(repo)
    }

    /// Links an issue to its blocker, checking for an earlier attempt when uncertain.
    fn block<'a>(
        &'a self,
        _repo: &'a str,
        _issue: u64,
        _blocker: u64,
        _verify: bool,
    ) -> Call<'a, ()> {
        Box::pin(async {
            Err(Failure::new(
                After::Refused,
                "this service cannot link issues",
                None,
            ))
        })
    }

    /// Makes `write` once under `context`, and says what it made.
    fn write<'a>(
        &'a self,
        repo: &'a str,
        write: &'a Write,
        context: &'a WriteContext,
    ) -> Call<'a, Written>;

    /// What an earlier attempt at `write`, sent no earlier than `since_ms`
    /// under `context`, made, if the service shows it made anything.
    fn find<'a>(
        &'a self,
        repo: &'a str,
        write: &'a Write,
        since_ms: u64,
        context: &'a WriteContext,
    ) -> Call<'a, Option<Written>>;

    /// Pull request `number`'s page at head `sha`, as JSON (`docs/commands.md`,
    /// "Repositories for other clients"); a service that reads none refuses.
    fn pull<'a>(&'a self, repo: &'a str, number: u64, sha: &'a str) -> Call<'a, Value> {
        let _ = (repo, number, sha);
        let why = format!("the {} service reads no pull request's page", self.id());
        Box::pin(async move { Err(Failure::new(After::Refused, why, None)) })
    }

    /// Compact open and recent (last seven rolling days) pull requests for `repo`.
    fn recent_pulls<'a>(
        &'a self,
        _repo: &'a str,
        _recent: &'a [RecentWrite],
    ) -> Call<'a, Vec<PullRow>> {
        let why = format!("the {} service does not support pull listings", self.id());
        Box::pin(async move { Err(Failure::new(After::Refused, why, None)) })
    }

    /// Pull request `number`'s page at head `sha` with minimal parsed link hints.
    /// Services that only implement [`Mirror::pull`] inherit this default.
    fn pull_page<'a>(&'a self, repo: &'a str, number: u64, sha: &'a str) -> Call<'a, PullPage> {
        Box::pin(async move {
            let page = self.pull(repo, number, sha).await?;
            let hints = hints_from_page(&page);
            Ok(PullPage { page, hints })
        })
    }

    /// Looks up the open issue linked to `branch` in `repo` (same-repository linked-branch fallback).
    fn linked_branch_issue<'a>(
        &'a self,
        _repo: &'a str,
        _branch: &'a str,
    ) -> Call<'a, Option<u64>> {
        Box::pin(async { Ok(None) })
    }

    /// Whether this service supports [`Mirror::issue_rows`].
    fn supports_issue_rows(&self) -> bool {
        false
    }

    /// Looks up compact issue rows for `keys` in `repo`, preferring local data and fetching misses in bounded batches.
    fn issue_rows<'a>(
        &'a self,
        _repo: &'a str,
        _keys: &'a [String],
        _recent: &'a [RecentWrite],
    ) -> Call<'a, BTreeMap<String, Option<CompactIssue>>> {
        let why = format!(
            "the {} service does not support compact issue lookups",
            self.id()
        );
        Box::pin(async move { Err(Failure::new(After::Refused, why, None)) })
    }
}

/// How many times a write that may have been made is looked for and sent
/// again before it fails.
pub const MOST_TRIES: u32 = 3;

/// How long a write waits before its next try after one with no answer,
/// times the tries so far.
pub const RETRY_MS: u64 = 10_000;

/// How long a rate limit with no time holds a write.
pub const LIMIT_MS: u64 = 60_000;

/// How long a finished write stays in a repository's `pending`.
pub const KEPT_MS: u64 = temet_work_core::write::SHOWN_MS;

/// How long a finished write is passed to [`Mirror::state_with`] for follower projection.
pub const RECENT_MS: u64 = 600_000;

/// What the part knows of a write in this process.
#[derive(Clone, Debug, Default)]
struct Attempt {
    /// Tries that got no answer.
    unanswered: u32,
    /// Whether the last try may have made it, so the next looks first.
    unsure: bool,
    /// Not before this time.
    wait_until: u64,
    /// A try is running.
    running: bool,
    recovered: Option<Written>,
}

/// What a write's work brought back.
struct Tried {
    id: String,
    blocker: Option<u64>,
    dispatched: u64,
    result: Result<Written, Failure>,
}

/// The part.
#[derive(Default)]
pub struct Mirrors {
    services: Vec<Arc<dyn Mirror>>,
    attempts: BTreeMap<String, Attempt>,
    /// The time of the part's first call, so writes asked for before it are
    /// known to come from an earlier process.
    started_ms: Option<u64>,
    /// The daemon's clock at the part's last call.
    now_ms: u64,
    /// The channel each repository is followed on, by service and name.
    followed: BTreeMap<(usize, String), String>,
    observations: Arc<Mutex<BTreeMap<String, Observation>>>,
    read_sequence: u64,
    listings: BTreeMap<String, Arc<Mutex<Listing>>>,
}

#[derive(Default)]
struct Observation {
    sequence: u64,
    marks: BTreeMap<MirrorObject, String>,
    revisions: BTreeMap<MirrorObject, u64>,
}

fn open_marks(rows: &OpenRows) -> BTreeMap<MirrorObject, String> {
    rows.issues
        .iter()
        .map(|i| (MirrorObject::Issue(i.number), i.mark.clone()))
        .chain(
            rows.milestones
                .iter()
                .map(|m| (MirrorObject::Milestone(m.number), m.mark.clone())),
        )
        .collect::<BTreeMap<_, _>>()
}

impl Observation {
    fn record_open(
        &mut self,
        sequence: u64,
        revisions: BTreeMap<MirrorObject, u64>,
        marks: BTreeMap<MirrorObject, String>,
    ) {
        if sequence > self.sequence {
            self.sequence = sequence;
            self.marks
                .retain(|key, _| matches!(key, MirrorObject::Label(_)));
            self.revisions
                .retain(|key, _| matches!(key, MirrorObject::Label(_)));
            self.marks.extend(marks);
            self.revisions.extend(
                revisions
                    .into_iter()
                    .filter(|(key, _)| !matches!(key, MirrorObject::Label(_))),
            );
        }
    }
}

fn version_repository(
    state: &mut Value,
    repo: &str,
    revisions: &BTreeMap<MirrorObject, u64>,
) -> BTreeMap<MirrorObject, String> {
    let mut marks = BTreeMap::new();
    for (list, key, identity) in [
        (
            "issues",
            "number",
            MirrorObject::Issue as fn(u64) -> MirrorObject,
        ),
        ("closed", "number", MirrorObject::Issue),
        ("milestones", "number", MirrorObject::Milestone),
        ("labels", "id", MirrorObject::Label),
    ] {
        for record in state
            .get_mut(list)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let Some(id) = record[key].as_u64() else {
                continue;
            };
            let object = identity(id);
            let mark = version::mirror_mark(record, object);
            let revision = revisions.get(&object).copied().unwrap_or(0);
            record["version"] = json!(version::token(&((repo, object), revision, Some(&mark))));
            marks.insert(object, mark);
        }
    }
    marks
}

impl Mirrors {
    /// Holds repositories on `service` too.
    pub fn add(&mut self, service: Arc<dyn Mirror>) {
        self.services.push(service);
    }

    /// Reads compact open and recent pull requests for `code_host_repo` with resolved linked
    /// issues; `default_issue_source` sets the tracker for inferred links (`None` uses the repo).
    pub fn pulls(
        &self,
        world: &World,
        code_host_repo: &str,
        default_issue_source: Option<IssueSource>,
    ) -> Result<PullsCall, String> {
        let Some((i, name)) = self.service(code_host_repo) else {
            return Err(format!("no service in this build holds {code_host_repo}"));
        };
        let service = Arc::clone(&self.services[i]);
        let default_source =
            default_issue_source.unwrap_or_else(|| IssueSource::new(service.id(), name.clone()));
        let explicit = snapshot_explicit(world, service.id(), &name);
        let services = self.services.clone();
        let recent_all = snapshot_recent_writes(world, self.now_ms);
        let repo_recent = recent_for(&recent_all, service.id(), &name);
        Ok(Box::pin(async move {
            let rows = service
                .recent_pulls(&name, &repo_recent)
                .await
                .map_err(|f| f.why)?;
            let pairs: Vec<(u64, &PullLinkHints)> =
                rows.iter().map(|r| (r.number, &r.hints)).collect();
            let resolved = resolve_links(
                &pairs,
                &service,
                &name,
                &default_source,
                &explicit,
                &services,
                &recent_all,
            )
            .await?;
            Ok(rows
                .into_iter()
                .zip(resolved)
                .map(|(row, (issue_key, issue))| ResolvedPull {
                    number: row.number,
                    title: row.title,
                    state: row.state,
                    sha: row.sha,
                    branch: row.branch,
                    draft: row.draft,
                    checks: row.checks,
                    issue_key,
                    issue,
                })
                .collect())
        }))
    }

    /// The service a repository's name points at, and the name without the
    /// service's id.
    fn service(&self, repo: &str) -> Option<(usize, String)> {
        match repo.split_once(':') {
            Some((id, name)) => self
                .services
                .iter()
                .position(|s| s.id().eq_ignore_ascii_case(id))
                .map(|i| (i, name.to_string())),
            None => (!self.services.is_empty()).then(|| (0, repo.to_string())),
        }
    }

    fn revisions(world: &World, repo: &str) -> BTreeMap<MirrorObject, u64> {
        world
            .mirror_revisions
            .iter()
            .filter(|((key, _), _)| key == repo)
            .map(|((_, object), revision)| (*object, *revision))
            .collect()
    }

    fn listing_target(
        &self,
        world: &World,
        project: &temet_work_core::ids::ProjectId,
    ) -> Result<(usize, String, String), String> {
        let p = world
            .projects
            .get(project)
            .ok_or_else(|| format!("there is no project {project}"))?;
        if p.tracker.is_empty() || p.name.is_empty() {
            return Err(format!(
                "{project} has no project listing on its area's tracker"
            ));
        }
        let name = p.name.to_ascii_lowercase();
        let repo = format!("{}:{name}", p.tracker);
        let (index, _) = self.service(&repo).ok_or_else(|| {
            format!(
                "this build cannot list projects on the {} tracker",
                p.tracker
            )
        })?;
        Ok((index, name, repo))
    }

    fn list(
        &mut self,
        world: &World,
        project: &temet_work_core::ids::ProjectId,
        now_ms: u64,
    ) -> Result<Answer, String> {
        let (index, name, repo) = self.listing_target(world, project)?;
        let service = Arc::clone(&self.services[index]);
        let inputs = Inputs::capture(
            world,
            project,
            |alias| {
                self.service(alias)
                    .is_some_and(|(i, n)| i == index && n.eq_ignore_ascii_case(&name))
            },
            now_ms,
            RECENT_MS,
        );
        let revisions = Self::revisions(world, &repo);
        self.read_sequence += 1;
        let sequence = self.read_sequence;
        let observations = Arc::clone(&self.observations);
        let listing = Arc::clone(self.listings.entry(repo.clone()).or_default());
        Ok(Answer::Future(Box::pin(async move {
            let rows = service.open_rows(&name).await.map_err(|f| f.why)?;
            let mut listing = listing.lock().unwrap_or_else(|e| e.into_inner());
            if listing.sequence > sequence {
                return Err("a newer project listing has already completed".into());
            }
            let marks = open_marks(&rows);
            let snapshot = inputs.project(rows, &mut listing.history, &repo, &revisions)?;
            listing.sequence = sequence;
            drop(listing);
            {
                let mut cache = observations.lock().unwrap_or_else(|e| e.into_inner());
                cache
                    .entry(repo)
                    .or_default()
                    .record_open(sequence, revisions, marks);
            }
            serde_json::to_string(&snapshot).map_err(|e| e.to_string())
        })))
    }

    /// Follows each project's webhook channel on the service that holds its
    /// repository, and stops following the ones no project names any more.
    fn follow(&mut self, world: &World) {
        let mut now = BTreeMap::new();
        for p in world.projects.values().filter(|p| !p.leaving) {
            let url = world
                .text_at(&Scope::Project(p.id.clone()), None, "webhook_channel")
                .unwrap_or_default();
            if url.is_empty() {
                continue;
            }
            for (host, name) in [(&p.tracker, &p.name), (&p.code_host, &p.repo)] {
                if let Some(i) = self.services.iter().position(|s| s.id() == host.as_str()) {
                    now.insert((i, name.to_lowercase()), url.clone());
                }
            }
        }
        for (key, _) in self.followed.iter().filter(|(k, _)| !now.contains_key(*k)) {
            self.services[key.0].follow(&key.1, "");
        }
        for (key, url) in &now {
            if self.followed.get(key) != Some(url) {
                self.services[key.0].follow(&key.1, url);
            }
        }
        self.followed = now;
    }

    /// The work that tries `id` once: looking first when the last try may have
    /// made it.
    fn try_write(
        &self,
        id: &str,
        record: &WriteRecord,
        unsure: bool,
        recovered: Option<Written>,
    ) -> Option<Work> {
        let (i, name) = self.service(&record.repo)?;
        let service = Arc::clone(&self.services[i]);
        let write = record.write.clone();
        let blocker = record.next_blocker();
        let dispatched = self.now_ms;
        let created = record.creation.as_ref().map(|c| (c.issue, c.url.clone()));
        let since = record.asked_ms;
        let context = WriteContext {
            id: id.to_string(),
            image_branch: record.image_branch.clone(),
        };
        let id = id.to_string();
        let lost_id = id.clone();
        Some(Work::future_or(
            async move {
                let result = async {
                    if let (Some(blocker), Some((issue, url))) = (blocker, created) {
                        if issue == blocker {
                            return Err(Failure::new(
                                After::Refused,
                                "an issue cannot depend on itself",
                                None,
                            ));
                        }
                        service.block(&name, issue, blocker, unsure).await?;
                        return Ok(Written::Issue { issue, url });
                    }
                    if unsure {
                        let found = service.find(&name, &write, since, &context).await;
                        if let Some(done) = recovered {
                            return Ok(done);
                        }
                        if let Some(made) = found? {
                            return Ok(made);
                        }
                    }
                    service.write(&name, &write, &context).await
                }
                .await;
                Tried {
                    id,
                    result,
                    blocker,
                    dispatched,
                }
            },
            move |why| Tried {
                id: lost_id,
                blocker,
                dispatched,
                result: Err(Failure::new(After::Unknown, why, None)),
            },
        ))
    }
}

/// A write as the repository's `pending` lists it.
pub fn pending_entry(id: &str, record: &WriteRecord) -> Value {
    let (state, error) = match &record.progress {
        Progress::Pending => ("pending", Value::Null),
        Progress::Done { .. } => ("done", Value::Null),
        Progress::Failed { why, .. } => ("failed", json!(why)),
    };
    let mut entry = json!({
        "id": id,
        "kind": record.write.kind(),
        "state": state,
        "sent_ms": record.asked_ms,
        "done_ms": record.finished_ms,
        "error": error,
        "issue": Value::Null,
    });
    match &record.write {
        Write::Issue {
            title,
            body,
            labels,
            milestone,
            milestone_name,
            ..
        } => {
            if let Progress::Done {
                done: Written::Issue { issue, url },
            } = &record.progress
            {
                entry["issue"] = json!(issue);
                entry["url"] = json!(url);
            }
            if let Some(c) = &record.creation {
                entry["issue"] = json!(c.issue);
                entry["url"] = json!(c.url);
                entry["linked"] = json!(
                    c.links
                        .iter()
                        .filter(|l| l.error.is_none())
                        .map(|l| l.blocker)
                        .collect::<Vec<_>>()
                );
            }
            entry["title"] = json!(title);
            entry["body"] = json!(body);
            entry["labels"] = json!(labels);
            entry["milestone"] = json!(milestone);
            if let Some(name) = milestone_name {
                entry["milestone_name"] = json!(name);
            }
        }
        Write::Milestone {
            title,
            description,
            due,
        } => {
            entry["title"] = json!(title);
            entry["description"] = json!(description);
            entry["due"] = json!(due);
            if let Progress::Done {
                done: Written::Milestone { milestone, url },
            } = &record.progress
            {
                entry["milestone"] = json!(milestone);
                entry["url"] = json!(url);
            }
        }
        Write::Labels { issue, labels } => {
            entry["issue"] = json!(issue);
            entry["labels"] = json!(labels);
        }
        Write::Move { issue, milestone } => {
            entry["issue"] = json!(issue);
            entry["milestone"] = json!(milestone);
        }
        Write::Merge { pull, .. } => {
            entry["pull"] = json!(pull);
            if let Progress::Done {
                done: Written::Merge { sha, .. },
            } = &record.progress
            {
                entry["sha"] = json!(sha);
            }
        }
        Write::Label {
            action,
            name,
            label_id,
            new_name,
            color,
        } => {
            entry["action"] = json!(action);
            entry["name"] = json!(name);
            if let Some(id) = label_id {
                entry["label_id"] = json!(id);
            }
            if let Some(n) = new_name {
                entry["new_name"] = json!(n);
            }
            if let Some(c) = color {
                entry["color"] = json!(c);
            }
            if let Progress::Done {
                done:
                    Written::Label {
                        label_id,
                        name,
                        previous_name,
                        color,
                        ..
                    },
            } = &record.progress
            {
                entry["label_id"] = json!(label_id);
                entry["name"] = json!(name);
                if let Some(prev) = previous_name {
                    entry["previous_name"] = json!(prev);
                }
                if let Some(c) = color {
                    entry["color"] = json!(c);
                }
            }
        }
        Write::MilestoneEdit {
            milestone,
            title,
            description,
            due_on,
        } => {
            entry["milestone"] = json!(milestone);
            if let Some(t) = title {
                entry["title"] = json!(t);
            }
            if let Some(d) = description {
                entry["description"] = json!(d);
            }
            if let Some(due) = due_on {
                entry["due_on"] = json!(due);
            }
            if let Progress::Done {
                done:
                    Written::MilestoneEdit {
                        title,
                        description,
                        due_on,
                        ..
                    },
            } = &record.progress
            {
                if let Some(t) = title {
                    entry["title"] = json!(t);
                }
                if let Some(d) = description {
                    entry["description"] = json!(d);
                }
                if let Some(due) = due_on {
                    entry["due_on"] = json!(due);
                }
            }
        }
        Write::IssueEdit { issue, title, body } => {
            entry["issue"] = json!(issue);
            if let Some(t) = title {
                entry["title"] = json!(t);
            }
            if let Some(b) = body {
                entry["body"] = json!(b);
            }
            if let Progress::Done {
                done:
                    Written::IssueEdit {
                        title,
                        body,
                        updated_at,
                        ..
                    },
            } = &record.progress
            {
                if let Some(t) = title {
                    entry["title"] = json!(t);
                }
                if let Some(b) = body {
                    entry["body"] = json!(b);
                }
                if let Some(at) = updated_at {
                    entry["updated_at"] = json!(at);
                }
            }
        }
        Write::Image { extension, alt, .. } => {
            entry["branch"] = json!(
                record
                    .image_branch
                    .as_deref()
                    .unwrap_or(DEFAULT_IMAGE_BRANCH)
            );
            entry["extension"] = json!(extension);
            if let Some(a) = alt {
                entry["alt"] = json!(a);
            }
            if let Progress::Done {
                done:
                    Written::Image {
                        branch,
                        path,
                        url,
                        markdown,
                    },
            } = &record.progress
            {
                entry["branch"] = json!(branch);
                entry["path"] = json!(path);
                entry["url"] = json!(url);
                entry["markdown"] = json!(markdown);
            }
        }
    }
    entry
}

/// The repository's writes that are not finished, or finished within
/// [`KEPT_MS`] of `now_ms`, oldest first.
pub fn pending(world: &World, repo: &str, now_ms: u64) -> Value {
    let mut out: Vec<(&u64, &String, &WriteRecord)> = world
        .writes
        .iter()
        .filter(|(_, w)| version::same_repository(&w.repo, repo))
        .filter(|(_, w)| w.finished_ms.is_none_or(|at| at + KEPT_MS > now_ms))
        .map(|(id, w)| (&w.asked_ms, id, w))
        .collect();
    out.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    Value::Array(
        out.into_iter()
            .map(|(_, id, w)| pending_entry(id, w))
            .collect(),
    )
}

fn list_answer(call: PullsCall) -> Answer {
    Answer::Future(Box::pin(async move {
        let rows = call.await?;
        let list = rows.iter().map(ResolvedPull::to_json).collect();
        Ok(Value::Array(list).to_string())
    }))
}

fn issue_source_of(world: &World, id: &ProjectId) -> Option<IssueSource> {
    let project = world.projects.get(id);
    if let Some(p) = project.filter(|p| !p.tracker.is_empty()) {
        return Some(IssueSource::new(
            &p.tracker,
            if p.name.is_empty() { &p.repo } else { &p.name },
        ));
    }
    if let Some(area) = world.areas.values().find(|a| {
        (&a.id == id || a.projects.contains(id))
            && !a.tracker.is_empty()
            && !a.tracker_name.is_empty()
    }) {
        return Some(IssueSource::new(&area.tracker, &area.tracker_name));
    }
    project.map(|p| IssueSource::new(&p.code_host, &p.repo))
}

fn page_source(world: &World, host: &str, repo: &str) -> IssueSource {
    let mut sources = world
        .projects
        .values()
        .filter(|p| p.code_host.eq_ignore_ascii_case(host) && p.repo.eq_ignore_ascii_case(repo))
        .filter_map(|p| issue_source_of(world, &p.id));
    if let Some(first) = sources.next()
        && sources.all(|source| source == first)
    {
        return first;
    }
    IssueSource::new(host, repo)
}

fn snapshot_explicit(
    world: &World,
    code_host_id: &str,
    code_host_repo: &str,
) -> BTreeMap<u64, IssueKey> {
    let matches_repo = |project_id: &ProjectId| {
        world.projects.get(project_id).is_some_and(|p| {
            p.code_host.eq_ignore_ascii_case(code_host_id)
                && p.repo.eq_ignore_ascii_case(code_host_repo)
        })
    };
    let mut active = BTreeMap::new();
    let mut closed = BTreeMap::new();
    for issue in world.issues.values() {
        let Some(source) = issue_source_of(world, &issue.id.project) else {
            continue;
        };
        let key = IssueKey::new(source.service, source.source, issue.id.key.clone());
        for pulled in world.pulled(issue) {
            if !matches_repo(&pulled.project) {
                continue;
            }
            let Ok(number) = pulled.number.trim_start_matches('#').parse::<u64>() else {
                continue;
            };
            if pulled.closed {
                closed.entry(number).or_insert_with(|| key.clone());
            } else {
                active.entry(number).or_insert_with(|| key.clone());
            }
        }
        for (project_id, closed_pull) in &issue.closed {
            if !matches_repo(project_id) {
                continue;
            }
            let Ok(number) = closed_pull.number.trim_start_matches('#').parse::<u64>() else {
                continue;
            };
            closed.entry(number).or_insert_with(|| key.clone());
        }
    }
    closed.extend(active);
    closed
}

fn snapshot_recent_writes(world: &World, now_ms: u64) -> Vec<(String, RecentWrite)> {
    let mut out: Vec<(u64, u64, String, RecentWrite)> = world
        .writes
        .iter()
        .filter(|(_, w)| {
            now_ms == 0
                || w.finished_ms
                    .is_none_or(|at| at.saturating_add(RECENT_MS) > now_ms)
        })
        .filter_map(|(id, w)| match &w.progress {
            Progress::Done { done } => {
                let finished_ms = w.finished_ms.unwrap_or(w.asked_ms);
                Some((
                    finished_ms,
                    w.asked_ms,
                    w.repo.clone(),
                    RecentWrite {
                        id: id.clone(),
                        finished_ms,
                        done: done.clone(),
                    },
                ))
            }
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| (a.0, a.1, &a.3.id).cmp(&(b.0, b.1, &b.3.id)));
    out.into_iter().map(|(_, _, repo, rw)| (repo, rw)).collect()
}

fn recent_for(all: &[(String, RecentWrite)], service_id: &str, repo: &str) -> Vec<RecentWrite> {
    all.iter()
        .filter(|(w_repo, _)| match w_repo.split_once(':') {
            Some((svc, name)) => {
                svc.eq_ignore_ascii_case(service_id) && name.eq_ignore_ascii_case(repo)
            }
            None => w_repo.eq_ignore_ascii_case(repo),
        })
        .map(|(_, rw)| rw.clone())
        .collect()
}

async fn resolve_links(
    items: &[(u64, &PullLinkHints)],
    code_host: &Arc<dyn Mirror>,
    code_host_repo: &str,
    default_source: &IssueSource,
    explicit: &BTreeMap<u64, IssueKey>,
    services: &[Arc<dyn Mirror>],
    recent_all: &[(String, RecentWrite)],
) -> Result<Vec<(Option<IssueKey>, Option<CompactIssue>)>, String> {
    let mut chosen: Vec<Option<IssueKey>> = Vec::with_capacity(items.len());
    let mut checked_branches: BTreeMap<String, Option<u64>> = BTreeMap::new();
    for (number, hints) in items {
        let key = if let Some(key) = explicit.get(number) {
            Some(key.clone())
        } else if let Some(n) = hints.branch_issue {
            Some(IssueKey::new(
                &default_source.service,
                &default_source.source,
                n.to_string(),
            ))
        } else if let Some(n) = hints.body_issue {
            Some(IssueKey::new(
                &default_source.service,
                &default_source.source,
                n.to_string(),
            ))
        } else {
            match &hints.linked_branch {
                LinkedBranchHint::Issue(n) => Some(IssueKey::new(
                    &default_source.service,
                    &default_source.source,
                    n.to_string(),
                )),
                LinkedBranchHint::Failed(why) => return Err(why.clone()),
                LinkedBranchHint::Unchecked => {
                    let found = if let Some(cached) = checked_branches.get(&hints.branch) {
                        *cached
                    } else {
                        let found = code_host
                            .linked_branch_issue(code_host_repo, &hints.branch)
                            .await
                            .map_err(|f| f.why)?;
                        checked_branches.insert(hints.branch.clone(), found);
                        found
                    };
                    found.map(|n| {
                        IssueKey::new(
                            &default_source.service,
                            &default_source.source,
                            n.to_string(),
                        )
                    })
                }
                LinkedBranchHint::None => None,
            }
        };
        chosen.push(key);
    }

    let mut groups: BTreeMap<(String, String), (String, BTreeSet<String>)> = BTreeMap::new();
    for key in chosen.iter().flatten() {
        let group_key = (
            key.service.to_ascii_lowercase(),
            key.source.to_ascii_lowercase(),
        );
        groups
            .entry(group_key)
            .or_insert_with(|| (key.source.clone(), BTreeSet::new()))
            .1
            .insert(key.key.clone());
    }

    let mut resolved_rows: BTreeMap<(String, String, String), Option<CompactIssue>> =
        BTreeMap::new();
    for ((svc_lower, src_lower), (source_name, keys)) in groups {
        let Some(service) = services
            .iter()
            .find(|s| s.id().eq_ignore_ascii_case(&svc_lower))
            .filter(|s| s.supports_issue_rows())
        else {
            continue;
        };
        let key_list: Vec<String> = keys.into_iter().collect();
        let recent = recent_for(recent_all, service.id(), &source_name);
        let found = service
            .issue_rows(&source_name, &key_list, &recent)
            .await
            .map_err(|f| f.why)?;
        for (k, row) in found {
            resolved_rows.insert((svc_lower.clone(), src_lower.clone(), k), row);
        }
    }

    Ok(chosen
        .into_iter()
        .map(|key| {
            let issue = key.as_ref().and_then(|k| {
                resolved_rows
                    .get(&(
                        k.service.to_ascii_lowercase(),
                        k.source.to_ascii_lowercase(),
                        k.key.clone(),
                    ))
                    .cloned()
                    .flatten()
            });
            (key, issue)
        })
        .collect())
}

/// The repository's finished writes within [`RECENT_MS`] of `now_ms`, oldest first.
pub fn recent_writes(world: &World, repo: &str, now_ms: u64) -> Vec<RecentWrite> {
    let mut out: Vec<(u64, u64, RecentWrite)> = world
        .writes
        .iter()
        .filter(|(_, w)| version::same_repository(&w.repo, repo))
        .filter(|(_, w)| {
            now_ms == 0
                || w.finished_ms
                    .is_none_or(|at| at.saturating_add(RECENT_MS) > now_ms)
        })
        .filter_map(|(id, w)| match &w.progress {
            Progress::Done { done } => {
                let finished_ms = w.finished_ms.unwrap_or(w.asked_ms);
                Some((
                    finished_ms,
                    w.asked_ms,
                    RecentWrite {
                        id: id.clone(),
                        finished_ms,
                        done: done.clone(),
                    },
                ))
            }
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| (a.0, a.1, &a.2.id).cmp(&(b.0, b.1, &b.2.id)));
    out.into_iter().map(|(_, _, r)| r).collect()
}

fn finish_creation(id: &str, w: &WriteRecord, world: &World) -> Option<Event> {
    let c = w.creation.as_ref()?;
    let workflow = world.write_workflow_status(w);
    if workflow == Ok(false) {
        return None;
    }
    let mut errors: Vec<_> = c
        .links
        .iter()
        .filter_map(|l| Some(format!("#{}: {}", l.blocker, l.error.as_ref()?)))
        .collect();
    errors.extend(workflow.err());
    let id = id.to_owned();
    let repo = w.repo.clone();
    Some(if errors.is_empty() {
        Event::WriteDone {
            id,
            repo,
            done: Written::Issue {
                issue: c.issue,
                url: c.url.clone(),
            },
        }
    } else {
        Event::WriteFailed {
            id,
            repo,
            kind: "issue".into(),
            why: errors.join("; "),
            status: c.links.iter().find_map(|l| l.status),
        }
    })
}

impl Part for Mirrors {
    fn id(&self) -> &'static str {
        "mirror"
    }

    fn reloaded(&mut self, before: &World, restored: &World) {
        for (id, record) in &restored.writes {
            if record.write.compound() {
                self.attempts.remove(id);
                if record.creation.is_none()
                    && let Some(c) = before.writes.get(id).and_then(|w| w.creation.as_ref())
                {
                    self.attempts.insert(
                        id.clone(),
                        Attempt {
                            unsure: true,
                            recovered: Some(Written::Issue {
                                issue: c.issue,
                                url: c.url.clone(),
                            }),
                            ..Attempt::default()
                        },
                    );
                }
                continue;
            }
            if record.progress == Progress::Pending
                && let Some(previous) = before.writes.get(id)
                && let Progress::Done { done } = &previous.progress
            {
                self.attempts.insert(
                    id.clone(),
                    Attempt {
                        unsure: true,
                        recovered: Some(done.clone()),
                        ..Attempt::default()
                    },
                );
            }
        }
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        self.now_ms = now_ms;
        let started = *self.started_ms.get_or_insert(now_ms);
        self.follow(world);
        let mut due = Due::nothing();
        let mut next = BTreeMap::new();
        let mut ready = Vec::new();
        for (id, record) in &world.writes {
            if record.progress != Progress::Pending {
                self.attempts.remove(id);
                continue;
            }
            let Some(object) = MirrorObject::edited(&record.write) else {
                ready.push((id, record));
                continue;
            };
            let key = self
                .service(&record.repo)
                .map(|(index, name)| format!("{}:{name}", self.services[index].id()))
                .unwrap_or_else(|| record.repo.clone());
            let entry = next
                .entry(version::mirror_key(&key, object))
                .or_insert((id, record));
            if (record.reservation, record.asked_ms, id)
                < (entry.1.reservation, entry.1.asked_ms, entry.0)
            {
                *entry = (id, record);
            }
        }
        ready.extend(next.into_values());
        for (id, record) in ready {
            if record.creation.is_some() && record.next_blocker().is_none() {
                due.events.extend(finish_creation(id, record, world));
                continue;
            }
            let attempt = self.attempts.entry(id.clone()).or_default();
            if attempt.running {
                continue;
            }
            if let Some((at, count)) = record.retry {
                attempt.wait_until = at;
                attempt.unanswered = count;
            }
            if attempt.wait_until > now_ms {
                due.next_ms = Some(
                    due.next_ms
                        .map_or(attempt.wait_until, |n| n.min(attempt.wait_until)),
                );
                continue;
            }
            let unsure = attempt.unsure
                || record.dispatched_ms.is_some()
                || (record.creation.is_none() && record.asked_ms < started);
            let attempt = attempt.clone();
            match self.try_write(id, record, unsure, attempt.recovered.clone()) {
                Some(work) => {
                    self.attempts.insert(
                        id.clone(),
                        Attempt {
                            running: true,
                            ..attempt
                        },
                    );
                    if record.write.compound() {
                        due.events.push(Event::WriteAdvanced {
                            id: id.clone(),
                            step: Checkpoint::Dispatch { at_ms: now_ms },
                        });
                    }
                    due.work.push(work);
                }
                None => due.events.push(Event::WriteFailed {
                    id: id.clone(),
                    repo: record.repo.clone(),
                    kind: record.write.kind().into(),
                    why: format!("no service in this build holds {}", record.repo),
                    status: None,
                }),
            }
        }
        due
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        self.now_ms = now_ms;
        let Ok(tried) = note.downcast::<Tried>() else {
            return Outcome::done();
        };
        let Tried {
            id,
            result,
            blocker,
            dispatched,
        } = *tried;
        let Some(record) = world.writes.get(&id) else {
            return Outcome::done();
        };
        if record.progress != Progress::Pending {
            self.attempts.remove(&id);
            return Outcome::done();
        }
        if record.next_blocker() != blocker
            || (record.write.compound() && record.dispatched_ms != Some(dispatched))
        {
            return Outcome::done();
        }
        let mut attempt = self.attempts.remove(&id).unwrap_or_default();
        attempt.running = false;
        let advanced = |step| Event::WriteAdvanced {
            id: id.clone(),
            step,
        };
        let linked = |blocker, error, status| {
            advanced(Checkpoint::Linked(Link {
                blocker,
                error,
                status,
            }))
        };
        let failed = |why, status| match blocker {
            Some(n) => linked(n, Some(why), status),
            None => Event::WriteFailed {
                id: id.clone(),
                repo: record.repo.clone(),
                kind: record.write.kind().into(),
                why,
                status,
            },
        };
        let event = match result {
            Ok(_) if blocker.is_some() => linked(blocker.unwrap(), None, None),
            Ok(Written::Issue { issue, url }) if record.write.compound() => {
                advanced(Checkpoint::Created { issue, url })
            }
            Ok(done) => Event::WriteDone {
                id: id.clone(),
                repo: record.repo.clone(),
                done,
            },
            Err(f) if f.after == After::Refused => failed(f.why, f.status),
            Err(f) if f.after == After::Unknown && attempt.unanswered + 1 >= MOST_TRIES => failed(
                format!(
                    "no answer after {MOST_TRIES} tries, and none of them shows: {}",
                    f.why
                ),
                f.status,
            ),
            Err(f) => {
                attempt.wait_until = match f.after {
                    After::Wait(at) => at.unwrap_or(now_ms + LIMIT_MS).max(now_ms + 1000),
                    After::Unknown => {
                        attempt.unanswered += 1;
                        attempt.unsure = true;
                        now_ms + RETRY_MS * u64::from(attempt.unanswered)
                    }
                    After::Refused => unreachable!(),
                };
                let step = Checkpoint::Retry {
                    after_ms: attempt.wait_until,
                    unanswered: attempt.unanswered,
                };
                self.attempts.insert(id.clone(), attempt);
                if !record.write.compound() {
                    return Outcome::done();
                }
                advanced(step)
            }
        };
        Outcome::Done {
            events: vec![event],
            effects: Vec::new(),
        }
    }

    fn listing_source(
        &mut self,
        world: &World,
        project: &temet_work_core::ids::ProjectId,
        rows: bool,
    ) -> Option<Result<temet_work_core::list::Source, String>> {
        Some((|| {
            let (index, name, repository) = self.listing_target(world, project)?;
            let service = &self.services[index];
            let rows = if rows {
                Some(service.local_rows(&name).map_err(|e| e.why)?)
            } else {
                None
            };
            let generation = rows
                .as_ref()
                .map(|r| r.generation)
                .or_else(|| service.open_generation(&name))
                .ok_or_else(|| format!("no complete local listing for {project}"))?;
            let history = rows.as_ref().map(|rows| {
                let listing = self.listings.entry(repository.clone()).or_default().clone();
                self.read_sequence += 1;
                listing.lock().unwrap_or_else(|e| e.into_inner()).sequence = self.read_sequence;
                let mut cache = self.observations.lock().unwrap_or_else(|e| e.into_inner());
                cache.entry(repository.clone()).or_default().record_open(
                    self.read_sequence,
                    Self::revisions(world, &repository),
                    open_marks(rows),
                );
                listing
            });
            Ok(temet_work_core::list::Source {
                history,
                repository,
                default_service: index == 0,
                generation,
                recent_ms: RECENT_MS,
                rows,
            })
        })())
    }

    fn mirror_repo(&self, repo: &str) -> Option<String> {
        let (i, name) = self.service(repo)?;
        Some(format!("{}:{name}", self.services[i].id()))
    }

    fn mirror_mark(
        &self,
        world: &World,
        repo: &str,
        object: MirrorObject,
    ) -> Option<(String, Option<String>)> {
        let (i, name) = self.service(repo)?;
        let repo = format!("{}:{}", self.services[i].id(), name.to_ascii_lowercase());
        let cache = self.observations.lock().unwrap_or_else(|e| e.into_inner());
        let revision = world
            .mirror_revisions
            .get(&version::mirror_key(&repo, object))
            .copied()
            .unwrap_or(0);
        let mark = cache
            .get(&repo)
            .filter(|found| {
                found.revisions.get(&object).copied().unwrap_or(0) == revision
                    || world.writes.values().any(|record| {
                        record.reservation == revision
                            && record.progress == Progress::Pending
                            && record.repo == repo
                            && MirrorObject::edited(&record.write) == Some(object)
                    })
            })
            .map(|found| found.marks.get(&object).cloned().unwrap_or_default());
        Some((repo, mark))
    }

    fn read(&mut self, world: &World, command: &Command) -> Option<Result<Answer, String>> {
        if let Command::List { project } = command {
            return Some(self.list(world, project, world.clock.now_ms.max(self.now_ms)));
        }
        if let Command::ClosedMilestone {
            project,
            milestone,
            days,
        } = command
        {
            let now_ms = world.clock.now_ms;
            let cutoff_ms = match temet_work_core::closed::cutoff_ms(now_ms, *milestone, *days) {
                Ok(cutoff) => cutoff,
                Err(why) => return Some(Err(why)),
            };
            let (tracker, tracker_repo) = match world.tracker_repo(project) {
                Ok(pair) => pair,
                Err(why) => return Some(Err(why)),
            };
            let qualified = format!("{tracker}:{tracker_repo}");
            let Some((i, name)) = self.service(&qualified) else {
                return Some(Err(format!("no service in this build holds {qualified}")));
            };
            let service = Arc::clone(&self.services[i]);
            let (milestone, days) = (*milestone, *days);
            return Some(Ok(Answer::Future(Box::pin(async move {
                let rows = service
                    .closed_rows(&name, milestone, cutoff_ms)
                    .await
                    .map_err(|f| f.why)?;
                let candidates = rows
                    .into_iter()
                    .map(|row| temet_work_core::closed::Candidate {
                        repo: name.clone(),
                        number: row.number,
                        title: row.title,
                        milestone: row.milestone,
                        state: row.state,
                        is_pull_request: false,
                        closed_at: row.closed_at,
                        updated_at: row.updated_at,
                    });
                let selected =
                    temet_work_core::closed::select(&name, milestone, days, now_ms, candidates)?;
                serde_json::to_string(&selected).map_err(|e| e.to_string())
            }))));
        }
        let qualified;
        let (repo, source) = match command {
            Command::Pulls { project }
            | Command::Pull {
                project: Some(project),
                ..
            } => {
                let Some(p) = world.projects.get(project) else {
                    return Some(Err(format!("there is no project {project}")));
                };
                qualified = format!("{}:{}", p.code_host, p.repo);
                let source = issue_source_of(world, project);
                let Command::Pull { repo, .. } = command else {
                    return Some(self.pulls(world, &qualified, source).map(list_answer));
                };
                if !repo.eq_ignore_ascii_case(&p.repo) && !repo.eq_ignore_ascii_case(&qualified) {
                    return Some(Err(format!(
                        "{repo} is not the repository of {project} ({qualified})"
                    )));
                }
                (&qualified, source)
            }
            Command::Repo { repo } | Command::Pull { repo, .. } => (repo, None),
            _ => return None,
        };
        let Some((i, name)) = self.service(repo) else {
            return Some(Err(format!("no service in this build holds {repo}")));
        };
        let service = Arc::clone(&self.services[i]);
        if let Command::Pull { number, sha, .. } = command {
            let (number, sha) = (*number, sha.clone());
            let explicit = snapshot_explicit(world, service.id(), &name);
            let default_source = source.unwrap_or_else(|| page_source(world, service.id(), &name));
            let services = self.services.clone();
            let recent_all = snapshot_recent_writes(world, self.now_ms);
            return Some(Ok(Answer::Future(Box::pin(async move {
                let PullPage { mut page, hints } = service
                    .pull_page(&name, number, &sha)
                    .await
                    .map_err(|f| f.why)?;
                let resolved = resolve_links(
                    &[(number, &hints)],
                    &service,
                    &name,
                    &default_source,
                    &explicit,
                    &services,
                    &recent_all,
                )
                .await?;
                let (issue_key, issue) = resolved.into_iter().next().unwrap_or((None, None));
                if let Some(obj) = page.as_object_mut() {
                    obj.insert(
                        "issue_key".into(),
                        issue_key.as_ref().map_or(Value::Null, IssueKey::to_json),
                    );
                    obj.insert(
                        "issue".into(),
                        issue.as_ref().map_or(Value::Null, CompactIssue::to_json),
                    );
                }
                Ok(page.to_string())
            }))));
        }
        let repo = format!("{}:{}", service.id(), name.to_ascii_lowercase());
        let now_ms = self.now_ms;
        let pending = pending(world, &repo, now_ms);
        let recent = recent_writes(world, &repo, now_ms);
        let revisions = Self::revisions(world, &repo);
        self.read_sequence += 1;
        let sequence = self.read_sequence;
        let observations = Arc::clone(&self.observations);
        Some(Ok(Answer::Future(Box::pin(async move {
            let mut state = service
                .state_with(&name, &recent)
                .await
                .map_err(|f| f.why)?;
            let marks = version_repository(&mut state, &repo, &revisions);
            let mut cache = observations.lock().unwrap_or_else(|e| e.into_inner());
            let found = cache.entry(repo).or_default();
            if sequence > found.sequence {
                *found = Observation {
                    sequence,
                    marks,
                    revisions,
                };
            }
            drop(cache);
            if let Some(rows) = state["issues"].as_array_mut() {
                for entry in pending.as_array().into_iter().flatten() {
                    if let Some(links) = entry["linked"].as_array()
                        && !links.is_empty()
                        && entry["done_ms"]
                            .as_u64()
                            .is_none_or(|at| at.saturating_add(RECENT_MS) > now_ms)
                        && let Some(row) = rows.iter_mut().find(|r| r["number"] == entry["issue"])
                    {
                        if !row["depends"].is_array() {
                            row["depends"] = json!([]);
                        }
                        if let Some(depends) = row["depends"].as_array_mut() {
                            for n in links {
                                if !depends.contains(n) {
                                    depends.push(n.clone());
                                }
                            }
                        }
                    }
                }
            }
            state["pending"] = pending;
            Ok(state.to_string())
        }))))
    }
}
