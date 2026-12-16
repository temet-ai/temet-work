//! Writes an outside client sends to a tracker or code host under an id it chose.
//! Recorded from `WriteAsked`, then `WriteDone` or `WriteFailed`, so the same id
//! makes nothing twice and a cut-off write carries on.

use std::fmt;
use std::sync::Arc;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ids::{IssueId, ProjectId};
use crate::settings::{DEFAULT_IMAGE_BRANCH, Level, Scope};
use crate::world::World;

/// How long a finished write remains visible, in milliseconds.
pub const SHOWN_MS: u64 = 3_600_000;

/// The most characters a write's id may have.
pub const MOST_ID: usize = 100;

/// The most decoded bytes an image write may hold (10 MiB).
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// The most standard padded base64 characters an image write may hold.
pub const MAX_IMAGE_ENCODED: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;

/// Standard padded base64 image content, shared across clones and redacted in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageContent(Arc<str>);

impl ImageContent {
    /// Wraps standard padded base64 text.
    pub fn new(encoded: impl Into<Arc<str>>) -> Self {
        Self(encoded.into())
    }

    /// The encoded base64 text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The number of encoded characters.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the encoded text is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Validates canonical standard padded base64 and decodes 1 byte to 10 MiB.
    pub fn decode(&self) -> Result<Vec<u8>, String> {
        if self.0.is_empty() {
            return Err("an image needs at least 1 byte".into());
        }
        if self.0.len() > MAX_IMAGE_ENCODED {
            return Err(format!("an image is at most {MAX_IMAGE_BYTES} bytes"));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(self.0.as_bytes())
            .map_err(|_| "an image's content must be standard padded base64".to_string())?;
        if bytes.is_empty() {
            return Err("an image needs at least 1 byte".into());
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(format!("an image is at most {MAX_IMAGE_BYTES} bytes"));
        }
        Ok(bytes)
    }

    /// Refuses content that is not canonical standard padded base64 of 1 byte to 10 MiB.
    pub fn refusal(&self) -> Option<String> {
        self.decode().err()
    }
}

impl fmt::Debug for ImageContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<image {} base64 chars>", self.0.len())
    }
}

impl Serialize for ImageContent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ImageContent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|s| Self(Arc::from(s)))
    }
}

/// Which repository label change a `label` write asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelAction {
    /// Create a new repository label.
    Make,
    /// Rename an existing repository label.
    Rename,
    /// Change an existing repository label's colour.
    Recolour,
    /// Delete an existing repository label.
    Delete,
}

/// Controls for a new issue, before its tracker assigns a number.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitialWorkflow {
    #[serde(default = "crate::workflow::automatic")]
    pub runs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stages: Option<Vec<serde_json::Value>>,
}

/// One write, as the client sends it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Write {
    /// Make an issue.
    Issue {
        /// Its title.
        title: String,
        /// Its description.
        #[serde(default)]
        body: String,
        /// The labels it gets, by name.
        #[serde(default)]
        labels: Vec<String>,
        /// The milestone it goes in, by number.
        #[serde(default)]
        milestone: Option<u64>,
        /// Its milestone by name, when no number was given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        milestone_name: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        depends_on: Vec<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workflow: Option<InitialWorkflow>,
    },
    /// Make a milestone.
    Milestone {
        title: String,
        #[serde(default)]
        description: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        due: Option<String>,
    },
    /// Set an issue's labels to this whole set.
    Labels {
        /// The issue.
        issue: u64,
        /// Every label it is to have, by name.
        labels: Vec<String>,
    },
    /// Put an issue in a milestone, or, with none, take it out of its own.
    Move {
        /// The issue.
        issue: u64,
        /// The milestone, by number.
        milestone: Option<u64>,
    },
    /// Merge a pull request.
    Merge {
        /// The pull request.
        pull: u64,
        /// `squash`, `merge` or `rebase`; `squash` when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        method: Option<String>,
        /// The head the client saw: a push after it merges nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha: Option<String>,
    },
    /// Make, rename, recolour or delete a repository label.
    Label {
        /// Which label change to make.
        action: LabelAction,
        /// The label's name (its current name for rename, recolour and delete).
        name: String,
        /// The label's numeric id, for rename, recolour and delete.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label_id: Option<u64>,
        /// The new name, for rename.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        new_name: Option<String>,
        /// Six hex digits with an optional leading `#`, for make and recolour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// Edit an existing milestone's title, description or due date.
    MilestoneEdit {
        /// The milestone number.
        milestone: u64,
        /// The new title; omitted keeps it as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The new description; omitted keeps it as it is, empty clears it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        /// The new due date as `YYYY-MM-DD`; omitted keeps it as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        due_on: Option<String>,
    },
    /// Edit an issue's title, description or both.
    IssueEdit {
        /// The issue number.
        issue: u64,
        /// The new title; omitted keeps it as it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The new description; omitted keeps it as it is, empty clears it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
    },
    /// Put an image on the repository's image branch.
    Image {
        /// Standard padded base64 bytes, 1 byte to 10 MiB decoded.
        content: ImageContent,
        /// Image format extension: `png`, `jpg`, `jpeg`, `gif` or `webp`.
        extension: String,
        /// Optional Markdown alt text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
    },
}

impl Write {
    /// The kind, as the client names it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Issue { .. } => "issue",
            Self::Milestone { .. } => "milestone",
            Self::Labels { .. } => "labels",
            Self::Move { .. } => "move",
            Self::Merge { .. } => "merge",
            Self::Label { .. } => "label",
            Self::MilestoneEdit { .. } => "milestone_edit",
            Self::IssueEdit { .. } => "issue_edit",
            Self::Image { .. } => "image",
        }
    }

    /// Why the write cannot be sent as it is, if it cannot.
    pub fn refusal(&self) -> Option<String> {
        match self {
            Self::Issue { depends_on, .. } if depends_on.contains(&0) => {
                Some("depends_on takes positive issue numbers".into())
            }
            Self::Issue { title, .. } if title.trim().is_empty() => {
                Some("an issue needs a title".into())
            }
            Self::Issue {
                milestone_name: Some(name),
                milestone,
                ..
            } => {
                if milestone.is_some() {
                    Some("give either milestone or milestone_name".into())
                } else if name.trim().is_empty() {
                    Some("a milestone name cannot be blank".into())
                } else {
                    None
                }
            }
            Self::Milestone { title, due, .. } => {
                if title.trim().is_empty() {
                    Some("a milestone needs a title".into())
                } else if due.as_deref().is_some_and(|d| !is_iso_date(d)) {
                    Some("due takes a date YYYY-MM-DD".into())
                } else {
                    None
                }
            }
            Self::Merge {
                method: Some(m), ..
            } if !["squash", "merge", "rebase"].contains(&m.as_str()) => {
                Some(format!("a merge is squash, merge or rebase, not {m:?}"))
            }
            Self::Label {
                action,
                name,
                label_id,
                new_name,
                color,
            } => label_refusal(
                *action,
                name,
                *label_id,
                new_name.as_deref(),
                color.as_deref(),
            ),
            Self::MilestoneEdit {
                milestone,
                title,
                description,
                due_on,
            } => milestone_edit_refusal(
                *milestone,
                title.as_deref(),
                description.as_deref(),
                due_on.as_deref(),
            ),
            Self::IssueEdit { issue, title, body } => {
                issue_edit_refusal(*issue, title.as_deref(), body.as_deref())
            }
            Self::Image {
                content, extension, ..
            } => {
                if image_extension(extension).is_none() {
                    return Some(format!(
                        "an image extension is png, jpg, jpeg, gif or webp, not {extension:?}"
                    ));
                }
                content.refusal()
            }
            _ => None,
        }
    }
}

fn label_refusal(
    action: LabelAction,
    name: &str,
    label_id: Option<u64>,
    new_name: Option<&str>,
    color: Option<&str>,
) -> Option<String> {
    if name.trim().is_empty() {
        return Some("a label needs a name".into());
    }
    let need_id = |id: Option<u64>, what: &str| match id {
        Some(n) if n > 0 => None,
        _ => Some(format!("a label {what} needs a positive label_id")),
    };
    let need_color = |raw: Option<&str>, what: &str| match raw {
        Some(c) if normalize_color(c).is_some() => None,
        Some(c) => Some(format!(
            "a label colour is six hex digits with an optional #, not {c:?}"
        )),
        None => Some(format!("a label {what} needs a colour")),
    };
    match action {
        LabelAction::Make => {
            if label_id.is_some() || new_name.is_some() {
                return Some("a label make takes only name and color".into());
            }
            need_color(color, "make")
        }
        LabelAction::Rename => {
            if color.is_some() {
                return Some("a label rename takes only name, label_id and new_name".into());
            }
            need_id(label_id, "rename").or_else(|| match new_name {
                Some(n) if !n.trim().is_empty() => None,
                _ => Some("a label rename needs a non-blank new_name".into()),
            })
        }
        LabelAction::Recolour => {
            if new_name.is_some() {
                return Some("a label recolour takes only name, label_id and color".into());
            }
            need_id(label_id, "recolour").or_else(|| need_color(color, "recolour"))
        }
        LabelAction::Delete => {
            if new_name.is_some() || color.is_some() {
                return Some("a label delete takes only name and label_id".into());
            }
            need_id(label_id, "delete")
        }
    }
}

fn milestone_edit_refusal(
    milestone: u64,
    title: Option<&str>,
    description: Option<&str>,
    due_on: Option<&str>,
) -> Option<String> {
    if milestone == 0 {
        return Some("a milestone edit needs a positive milestone number".into());
    }
    if title.is_none() && description.is_none() && due_on.is_none() {
        return Some("a milestone edit needs a title, description or due_on".into());
    }
    if title.is_some_and(|t| t.trim().is_empty()) {
        return Some("a milestone title cannot be blank".into());
    }
    if let Some(d) = due_on
        && !is_iso_date(d)
    {
        return Some(format!("due_on takes an ISO date YYYY-MM-DD, not {d:?}"));
    }
    None
}

fn issue_edit_refusal(issue: u64, title: Option<&str>, body: Option<&str>) -> Option<String> {
    if issue == 0 {
        return Some("an issue edit needs a positive issue number".into());
    }
    if title.is_none() && body.is_none() {
        return Some("an issue edit needs a title or body".into());
    }
    if title.is_some_and(|t| t.trim().is_empty()) {
        return Some("an issue title cannot be blank".into());
    }
    None
}

/// Six lowercase hex digits for a label colour, stripping an optional leading `#`.
pub fn normalize_color(raw: &str) -> Option<String> {
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_ascii_lowercase())
}

/// Whether `date` is a valid calendar ISO date `YYYY-MM-DD`.
pub fn is_iso_date(date: &str) -> bool {
    let b = date.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b[..4]
            .iter()
            .chain(&b[5..7])
            .chain(&b[8..])
            .all(u8::is_ascii_digit)
    {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        date[0..4].parse::<u32>(),
        date[5..7].parse::<u32>(),
        date[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    if y == 0 || !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let max_day = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    d <= max_day
}

/// Canonical lowercase extension for an accepted image format.
pub fn image_extension(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "png" => Some("png"),
        "jpg" | "jpeg" => Some("jpg"),
        "gif" => Some("gif"),
        "webp" => Some("webp"),
        _ => None,
    }
}

/// Deterministic repository path under `images/` derived from the client write id.
pub fn image_path(id: &str, extension: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    let ext = image_extension(extension).unwrap_or("bin");
    format!("images/{hex}.{ext}")
}

/// Escapes optional alt text for Markdown `![alt](url)`, defaulting blank text to `"image"`.
pub fn escape_markdown_alt(alt: Option<&str>) -> String {
    let raw = alt
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '\\' | '[' | ']' => {
                out.push('\\');
                out.push(c);
            }
            '\r' | '\n' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

/// What a write made, from the service's answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Written {
    /// The milestone it made.
    Milestone { milestone: u64, url: String },
    /// The issue it made.
    Issue {
        /// Its number.
        issue: u64,
        /// Where it is on the web.
        url: String,
    },
    /// The labels the issue has now.
    Labels {
        /// The issue.
        issue: u64,
        /// Its labels, by name.
        labels: Vec<String>,
    },
    /// The milestone the issue is in now.
    Move {
        /// The issue.
        issue: u64,
        /// The milestone, by number; none when it is in none.
        milestone: Option<u64>,
    },
    /// The pull request merged.
    Merge {
        /// The pull request.
        pull: u64,
        /// The commit the merge made.
        sha: String,
    },
    /// The repository label change confirmed by the service.
    Label {
        /// Which label change finished.
        action: LabelAction,
        /// The label's numeric id.
        label_id: u64,
        /// The confirmed name (or deleted name for delete).
        name: String,
        /// The previous name, for rename.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_name: Option<String>,
        /// The confirmed colour (`#rrggbb`), when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<String>,
    },
    /// The milestone edit confirmed by the service.
    MilestoneEdit {
        /// The milestone number.
        milestone: u64,
        /// The confirmed title, when edited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The confirmed description, when edited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        /// The confirmed due date timestamp, when edited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        due_on: Option<String>,
    },
    /// The issue edit confirmed by the service.
    IssueEdit {
        /// The issue number.
        issue: u64,
        /// The confirmed title, when edited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The confirmed description, when edited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        body: Option<String>,
        /// The service's update timestamp, when returned.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        updated_at: Option<String>,
    },
    /// The image put on the repository.
    Image {
        /// The branch it was put on.
        branch: String,
        /// Its path in the repository.
        path: String,
        /// Its web URL.
        url: String,
        /// Markdown that shows the image.
        markdown: String,
    },
}

/// Where a write is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Progress {
    /// Not finished.
    Pending,
    /// Done.
    Done {
        /// What it made.
        #[serde(flatten)]
        done: Written,
    },
    /// Failed, and will not be tried again.
    Failed {
        /// The kind of write.
        kind: String,
        /// Why, in a line: the service's own message when it gave one.
        why: String,
        /// The service's HTTP status, when it answered.
        status: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
    },
}

/// The issue returned by the tracker and the outcomes of its dependency calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Creation {
    pub issue: u64,
    pub url: String,
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub blocker: u64,
    pub error: Option<String>,
    pub status: Option<u16>,
}

/// A checkpoint of a multi-step issue write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Checkpoint {
    Dispatch { at_ms: u64 },
    Retry { after_ms: u64, unanswered: u32 },
    Created { issue: u64, url: String },
    Linked(Link),
}

impl InitialWorkflow {
    pub(crate) fn command(&self, issue: IssueId, now: u64) -> crate::Command {
        crate::Command::SetWorkflow {
            issue,
            stages: self.stages.clone(),
            runs: self.runs,
            until: self.until.clone(),
            planned: false,
            at_ms: now.max(1),
            expect: Some(0),
            force: false,
        }
    }
}

impl Write {
    pub fn compound(&self) -> bool {
        matches!(self,Self::Issue{depends_on,workflow,..} if !depends_on.is_empty() || workflow.is_some())
    }
}

/// One write the world knows of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation: Option<Creation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatched_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<(u64, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_error: Option<String>,
    /// The repository, as the client named it (`OWNER/NAME`).
    pub repo: String,
    /// The write.
    pub write: Write,
    /// The image branch snapshotted when an image write was accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_branch: Option<String>,
    /// Where it is.
    pub progress: Progress,
    /// When it was asked for; 0 when the event had no time.
    pub asked_ms: u64,
    /// The order in which the daemon accepted this write.
    #[serde(default)]
    pub accepted: u64,
    /// The reservation sequence of the object, if this write edits one.
    #[serde(default)]
    pub reservation: u64,
    /// When it finished, done or failed.
    pub finished_ms: Option<u64>,
}

impl WriteRecord {
    pub fn next_blocker(&self) -> Option<u64> {
        let creation = self.creation.as_ref()?;
        let Write::Issue { depends_on, .. } = &self.write else {
            return None;
        };
        depends_on
            .iter()
            .copied()
            .find(|n| !creation.links.iter().any(|l| l.blocker == *n))
    }

    pub fn created_issue(&self) -> Option<IssueId> {
        Some(IssueId::new(
            self.project.as_ref()?.0.clone(),
            self.creation.as_ref()?.issue.to_string(),
        ))
    }

    pub(crate) fn checkpoint(&mut self, step: &Checkpoint) {
        match step {
            Checkpoint::Dispatch { at_ms } => {
                self.dispatched_ms = Some(*at_ms);
                return;
            }
            Checkpoint::Retry {
                after_ms,
                unanswered,
            } => {
                self.retry = Some((*after_ms, *unanswered));
                return;
            }
            Checkpoint::Created { issue, url } => {
                self.creation = Some(Creation {
                    issue: *issue,
                    url: url.clone(),
                    links: Vec::new(),
                });
            }
            Checkpoint::Linked(link) => {
                if let Some(c) = &mut self.creation {
                    c.links.push(link.clone())
                }
            }
        }
        self.retry = None;
        self.dispatched_ms = None;
    }
}

impl World {
    pub fn write_workflow_status(&self, record: &WriteRecord) -> Result<bool, String> {
        let Some(issue) = record.created_issue() else {
            return Ok(true);
        };
        if !matches!(
            record.write,
            Write::Issue {
                workflow: Some(_),
                ..
            }
        ) {
            return Ok(true);
        }
        if self.workflows.contains_key(&issue) {
            return Ok(true);
        }
        if let Some(why) = &record.workflow_error {
            return Err(why.clone());
        }
        if !self
            .projects
            .get(&issue.project)
            .is_some_and(|p| tracks(p, &record.repo))
        {
            return Err(format!(
                "the project for {issue} no longer tracks {}",
                record.repo
            ));
        }
        if self
            .issues
            .get(&issue)
            .is_some_and(|i| i.stage == crate::model::Stage::Done)
        {
            return Err(format!("{issue} closed before its workflow was set"));
        }
        Ok(false)
    }
}

pub(crate) fn tracks(p: &crate::model::Project, repo: &str) -> bool {
    let (service, name) = repo
        .split_once(':')
        .map_or((None, repo), |(s, n)| (Some(s), n));
    !p.leaving
        && !p.tracker.is_empty()
        && service.is_none_or(|s| p.tracker.eq_ignore_ascii_case(s))
        && p.name.eq_ignore_ascii_case(name)
}

impl World {
    pub(crate) fn issue_target(&self, repo: &str) -> Result<Option<ProjectId>, String> {
        let mut matches = self.projects.values().filter(|p| tracks(p, repo));
        let project = matches.next().map(|p| p.id.clone());
        if matches.next().is_some() {
            return Err(format!("more than one active project tracks {repo}"));
        }
        Ok(project)
    }
    /// The image branch for `repo`, matching active projects case-insensitively
    /// and respecting an explicit `SERVICE:` prefix. Refuses conflicting overrides.
    pub fn image_branch_for(&self, repo: &str) -> Result<String, String> {
        let qualified = repo.split_once(':');
        let mut overrides: Vec<(String, String)> = Vec::new();
        for p in self.projects.values().filter(|p| !p.leaving) {
            let matches = match qualified {
                Some((service, target)) => {
                    (p.tracker.eq_ignore_ascii_case(service) && p.name.eq_ignore_ascii_case(target))
                        || (p.code_host.eq_ignore_ascii_case(service)
                            && p.repo.eq_ignore_ascii_case(target))
                }
                None => p.name.eq_ignore_ascii_case(repo) || p.repo.eq_ignore_ascii_case(repo),
            };
            if !matches {
                continue;
            }
            if let Some(resolved) =
                self.resolve(&Scope::Project(p.id.clone()), None, "image_branch")
                && resolved.level == Level::Project
            {
                overrides.push((p.id.0.clone(), resolved.value.to_string()));
            }
        }
        let Some((_, first)) = overrides.first() else {
            return Ok(DEFAULT_IMAGE_BRANCH.into());
        };
        if overrides.iter().any(|(_, b)| b != first) {
            let detail: Vec<String> = overrides
                .iter()
                .map(|(id, branch)| format!("{id}={branch}"))
                .collect();
            return Err(format!(
                "conflicting image_branch settings for {repo}: {}",
                detail.join(", ")
            ));
        }
        Ok(first.clone())
    }
}

/// Why `id` cannot name a write, if it cannot: it has 1 to [`MOST_ID`] of
/// `A-Za-z0-9._-`.
pub fn id_refusal(id: &str) -> Option<String> {
    let fits = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    if id.is_empty() || id.chars().count() > MOST_ID || !id.chars().all(fits) {
        return Some(format!(
            "a write's id is 1 to {MOST_ID} of A-Za-z0-9._-, not {id:?}"
        ));
    }
    None
}

/// Why `repo` cannot name a repository, if it cannot: it is `OWNER/NAME`,
/// with a service's id and a colon before it or not (`SERVICE:OWNER/NAME`).
pub fn repo_refusal(repo: &str) -> Option<String> {
    let name = repo.split_once(':').map_or(repo, |(_, n)| n);
    let mut parts = name.split('/');
    let fits = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
        })
    };
    if !(fits(parts.next()) && fits(parts.next()) && parts.next().is_none()) {
        return Some(format!("a repository is OWNER/NAME, not {repo:?}"));
    }
    None
}

/// Why `sha` cannot name a commit, if it cannot: it is 7 to 64 hex digits.
pub fn sha_refusal(sha: &str) -> Option<String> {
    let fits = (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit());
    (!fits).then(|| format!("a commit is 7 to 64 hex digits, not {sha:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::event::Event;
    use crate::ids::ProjectId;
    use crate::settings::Value;

    #[test]
    fn each_write_has_its_clients_line_checked_ids_and_an_issue_needs_only_a_title() {
        for (write, line) in [
            (
                Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    milestone_name: None,
                    title: "Nobby's ferret".into(),
                    body: "It bit the Patrician.".into(),
                    labels: vec!["area: watch".into()],
                    milestone: Some(3),
                },
                r#"{"kind":"issue","title":"Nobby's ferret","body":"It bit the Patrician.","labels":["area: watch"],"milestone":3}"#,
            ),
            (
                Write::Labels {
                    issue: 12,
                    labels: vec!["plan".into()],
                },
                r#"{"kind":"labels","issue":12,"labels":["plan"]}"#,
            ),
            (
                Write::Move {
                    issue: 12,
                    milestone: None,
                },
                r#"{"kind":"move","issue":12,"milestone":null}"#,
            ),
            (
                Write::Merge {
                    pull: 14,
                    method: None,
                    sha: Some("abc".into()),
                },
                r#"{"kind":"merge","pull":14,"sha":"abc"}"#,
            ),
            (
                Write::Label {
                    action: LabelAction::Make,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: None,
                    color: Some("#d94fb0".into()),
                },
                r##"{"kind":"label","action":"make","name":"area: boots","color":"#d94fb0"}"##,
            ),
            (
                Write::Label {
                    action: LabelAction::Rename,
                    name: "area: boots".into(),
                    label_id: Some(7),
                    new_name: Some("area: soles".into()),
                    color: None,
                },
                r#"{"kind":"label","action":"rename","name":"area: boots","label_id":7,"new_name":"area: soles"}"#,
            ),
            (
                Write::Label {
                    action: LabelAction::Recolour,
                    name: "area: boots".into(),
                    label_id: Some(7),
                    new_name: None,
                    color: Some("123456".into()),
                },
                r#"{"kind":"label","action":"recolour","name":"area: boots","label_id":7,"color":"123456"}"#,
            ),
            (
                Write::Label {
                    action: LabelAction::Delete,
                    name: "area: boots".into(),
                    label_id: Some(7),
                    new_name: None,
                    color: None,
                },
                r#"{"kind":"label","action":"delete","name":"area: boots","label_id":7}"#,
            ),
            (
                Write::MilestoneEdit {
                    milestone: 1,
                    title: Some("Night Watch".into()),
                    description: Some(String::new()),
                    due_on: Some("2026-12-31".into()),
                },
                r#"{"kind":"milestone_edit","milestone":1,"title":"Night Watch","description":"","due_on":"2026-12-31"}"#,
            ),
            (
                Write::IssueEdit {
                    issue: 12,
                    title: Some("New boots".into()),
                    body: None,
                },
                r#"{"kind":"issue_edit","issue":12,"title":"New boots"}"#,
            ),
            (
                Write::Image {
                    content: ImageContent::new("AQID"),
                    extension: "png".into(),
                    alt: Some("boots".into()),
                },
                r#"{"kind":"image","content":"AQID","extension":"png","alt":"boots"}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&write).expect("json"), line);
            assert_eq!(serde_json::from_str::<Write>(line).expect("a write"), write);
            assert_eq!(write.refusal(), None, "{line}");
        }

        let w: Write =
            serde_json::from_str(r#"{"kind":"issue","title":"Vimes"}"#).expect("a write");
        assert_eq!(
            w,
            Write::Issue {
                depends_on: Vec::new(),
                workflow: None,
                milestone_name: None,
                title: "Vimes".into(),
                body: String::new(),
                labels: Vec::new(),
                milestone: None
            }
        );

        for (done, line) in [
            (
                Written::Issue {
                    issue: 161,
                    url: "https://example.com/watch/issues/161".into(),
                },
                r#"{"state":"done","kind":"issue","issue":161,"url":"https://example.com/watch/issues/161"}"#,
            ),
            (
                Written::Label {
                    action: LabelAction::Rename,
                    label_id: 7,
                    name: "area: soles".into(),
                    previous_name: Some("area: boots".into()),
                    color: Some("#d94fb0".into()),
                },
                r##"{"state":"done","kind":"label","action":"rename","label_id":7,"name":"area: soles","previous_name":"area: boots","color":"#d94fb0"}"##,
            ),
            (
                Written::MilestoneEdit {
                    milestone: 1,
                    title: Some("Day Watch".into()),
                    description: None,
                    due_on: Some("2026-12-31T00:00:00Z".into()),
                },
                r#"{"state":"done","kind":"milestone_edit","milestone":1,"title":"Day Watch","due_on":"2026-12-31T00:00:00Z"}"#,
            ),
            (
                Written::IssueEdit {
                    issue: 12,
                    title: None,
                    body: Some(String::new()),
                    updated_at: Some("2026-12-12T10:00:00Z".into()),
                },
                r#"{"state":"done","kind":"issue_edit","issue":12,"body":"","updated_at":"2026-12-12T10:00:00Z"}"#,
            ),
            (
                Written::Image {
                    branch: "temet-images".into(),
                    path: "images/abc.png".into(),
                    url: "https://example.com/ankh-morpork/watch/blob/temet-images/images/abc.png?raw=true".into(),
                    markdown: "![boots](https://example.com/ankh-morpork/watch/blob/temet-images/images/abc.png?raw=true)".into(),
                },
                r#"{"state":"done","kind":"image","branch":"temet-images","path":"images/abc.png","url":"https://example.com/ankh-morpork/watch/blob/temet-images/images/abc.png?raw=true","markdown":"![boots](https://example.com/ankh-morpork/watch/blob/temet-images/images/abc.png?raw=true)"}"#,
            ),
        ] {
            let progress = Progress::Done { done };
            assert_eq!(serde_json::to_string(&progress).expect("json"), line);
            assert_eq!(
                serde_json::from_str::<Progress>(line).expect("progress"),
                progress
            );
        }

        let failed = Progress::Failed {
            kind: "merge".into(),
            why: "Pull Request is not mergeable".into(),
            status: Some(405),
            issue: None,
            url: None,
        };
        let line = r#"{"state":"failed","kind":"merge","why":"Pull Request is not mergeable","status":405}"#;
        assert_eq!(serde_json::to_string(&failed).expect("json"), line);
        assert_eq!(
            serde_json::from_str::<Progress>(line).expect("progress"),
            failed
        );

        let old_record = r#"{"repo":"ankh-morpork/watch","write":{"kind":"move","issue":1,"milestone":null},"progress":{"state":"pending"},"asked_ms":10,"finished_ms":null}"#;
        let parsed: WriteRecord = serde_json::from_str(old_record).expect("old record");
        assert_eq!(parsed.image_branch, None);

        assert_eq!(id_refusal("omit-1796201000000-4211"), None);
        assert!(id_refusal("").is_some());
        assert!(id_refusal("a b").is_some());
        assert!(id_refusal(&"a".repeat(101)).is_some());
        assert_eq!(repo_refusal("ankh-morpork/watch"), None);
        assert_eq!(repo_refusal("fake:ankh-morpork/watch"), None);
        assert!(repo_refusal("watch").is_some());
        assert!(repo_refusal("a/b/c").is_some());
        assert!(repo_refusal("a/").is_some());
        assert_eq!(sha_refusal("c0ffee1"), None);
        assert_eq!(sha_refusal(&"a".repeat(40)), None);
        assert!(sha_refusal("abc").is_some());
        assert!(sha_refusal("main..x").is_some());
        assert!(sha_refusal(&"a".repeat(65)).is_some());
        assert_eq!(escape_markdown_alt(None), "image");
        assert_eq!(escape_markdown_alt(Some("   ")), "image");
        assert_eq!(escape_markdown_alt(Some("a[b]\\c\nd")), "a\\[b\\]\\\\c d");
        assert_eq!(image_extension("JPEG"), Some("jpg"));
        assert!(image_path("omit-1", "jpeg").starts_with("images/"));
        assert!(image_path("omit-1", "jpeg").ends_with(".jpg"));
    }

    #[test]
    fn invalid_writes_and_image_bounds_are_refused_before_events_and_debug_redacts_bytes() {
        let world = World::default();
        let exact_10_mib =
            base64::engine::general_purpose::STANDARD.encode(vec![0x5a; MAX_IMAGE_BYTES]);
        assert_eq!(exact_10_mib.len(), MAX_IMAGE_ENCODED);
        let over_10_mib =
            base64::engine::general_purpose::STANDARD.encode(vec![0x5a; MAX_IMAGE_BYTES + 1]);

        let valid_exact = Write::Image {
            content: ImageContent::new(exact_10_mib.clone()),
            extension: "webp".into(),
            alt: None,
        };
        assert_eq!(valid_exact.refusal(), None);
        let debug = format!("{valid_exact:?}");
        assert!(!debug.contains("Wlpa"), "debug leaked base64: {debug}");
        assert!(debug.contains("13981016 base64 chars"), "{debug}");
        let events = world
            .events(
                None,
                &Command::Write {
                    guard: Default::default(),
                    repo: "ankh-morpork/watch".into(),
                    id: "img-exact".into(),
                    write: valid_exact,
                },
            )
            .expect("exact ceiling accepted");
        assert_eq!(events.len(), 1);

        let refused_cases = [
            (
                "blank milestone",
                Write::Milestone {
                    title: " ".into(),
                    description: String::new(),
                    due: None,
                },
            ),
            (
                "bad date",
                Write::Milestone {
                    title: "Parade".into(),
                    description: String::new(),
                    due: Some("2027-02-29".into()),
                },
            ),
            (
                "ambiguous milestone",
                Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    title: "Boots".into(),
                    body: String::new(),
                    labels: vec![],
                    milestone: Some(1),
                    milestone_name: Some("Parade".into()),
                },
            ),
            (
                "blank name",
                Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    title: "Boots".into(),
                    body: String::new(),
                    labels: vec![],
                    milestone: None,
                    milestone_name: Some(" ".into()),
                },
            ),
            (
                "blank issue title",
                Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    milestone_name: None,
                    title: " ".into(),
                    body: String::new(),
                    labels: Vec::new(),
                    milestone: None,
                },
            ),
            (
                "blank label make name",
                Write::Label {
                    action: LabelAction::Make,
                    name: "   ".into(),
                    label_id: None,
                    new_name: None,
                    color: Some("#d94fb0".into()),
                },
            ),
            (
                "label make missing color",
                Write::Label {
                    action: LabelAction::Make,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: None,
                    color: None,
                },
            ),
            (
                "label make invalid color",
                Write::Label {
                    action: LabelAction::Make,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: None,
                    color: Some("#ggg000".into()),
                },
            ),
            (
                "label rename blank new_name",
                Write::Label {
                    action: LabelAction::Rename,
                    name: "area: boots".into(),
                    label_id: Some(7),
                    new_name: Some("  ".into()),
                    color: None,
                },
            ),
            (
                "label rename missing label_id",
                Write::Label {
                    action: LabelAction::Rename,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: Some("area: soles".into()),
                    color: None,
                },
            ),
            (
                "label rename zero label_id",
                Write::Label {
                    action: LabelAction::Rename,
                    name: "area: boots".into(),
                    label_id: Some(0),
                    new_name: Some("area: soles".into()),
                    color: None,
                },
            ),
            (
                "label recolour missing color",
                Write::Label {
                    action: LabelAction::Recolour,
                    name: "area: boots".into(),
                    label_id: Some(7),
                    new_name: None,
                    color: None,
                },
            ),
            (
                "label delete missing label_id",
                Write::Label {
                    action: LabelAction::Delete,
                    name: "area: boots".into(),
                    label_id: None,
                    new_name: None,
                    color: None,
                },
            ),
            (
                "milestone edit zero number",
                Write::MilestoneEdit {
                    milestone: 0,
                    title: Some("Night Watch".into()),
                    description: None,
                    due_on: None,
                },
            ),
            (
                "milestone edit no-op",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: None,
                    description: None,
                    due_on: None,
                },
            ),
            (
                "milestone edit blank title",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: Some("  ".into()),
                    description: None,
                    due_on: None,
                },
            ),
            (
                "milestone edit bad due_on",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: None,
                    description: None,
                    due_on: Some("2026-02-29".into()),
                },
            ),
            (
                "milestone edit signed month",
                Write::MilestoneEdit {
                    milestone: 1,
                    title: None,
                    description: None,
                    due_on: Some("2026-+1-01".into()),
                },
            ),
            (
                "issue edit zero number",
                Write::IssueEdit {
                    issue: 0,
                    title: Some("Boots".into()),
                    body: None,
                },
            ),
            (
                "issue edit no-op",
                Write::IssueEdit {
                    issue: 1,
                    title: None,
                    body: None,
                },
            ),
            (
                "issue edit blank title",
                Write::IssueEdit {
                    issue: 1,
                    title: Some("\t".into()),
                    body: Some("kept".into()),
                },
            ),
            (
                "image unsupported extension",
                Write::Image {
                    content: ImageContent::new("AQID"),
                    extension: "svg".into(),
                    alt: None,
                },
            ),
            (
                "image empty content",
                Write::Image {
                    content: ImageContent::new(""),
                    extension: "png".into(),
                    alt: None,
                },
            ),
            (
                "image unpadded base64",
                Write::Image {
                    content: ImageContent::new("AQ"),
                    extension: "png".into(),
                    alt: None,
                },
            ),
            (
                "image non-canonical trailing bits",
                Write::Image {
                    content: ImageContent::new("AB=="),
                    extension: "png".into(),
                    alt: None,
                },
            ),
            (
                "image one byte over 10 MiB",
                Write::Image {
                    content: ImageContent::new(over_10_mib),
                    extension: "png".into(),
                    alt: None,
                },
            ),
        ];
        for (case, write) in refused_cases {
            let err = world
                .events(
                    None,
                    &Command::Write {
                        guard: Default::default(),
                        repo: "ankh-morpork/watch".into(),
                        id: "refused-id".into(),
                        write,
                    },
                )
                .expect_err(case);
            assert!(!err.contains("Wlpa"), "{case} leaked content: {err}");
        }
    }

    #[test]
    fn image_branch_resolves_snapshots_across_changes_and_replays() {
        let mut world = World::default();
        let mut log = Vec::new();
        let mut emit = |w: &mut World, e: Event| {
            w.apply_at(1_000, &e);
            log.push(e);
        };
        emit(
            &mut world,
            Event::ProjectAdded {
                project: ProjectId::new("watch"),
                tracker: "clacks".into(),
                name: "Ankh-Morpork/Watch".into(),
                code_host: Some("clacks".into()),
                repo: Some("Ankh-Morpork/Watch".into()),
            },
        );
        emit(
            &mut world,
            Event::ProjectAdded {
                project: ProjectId::new("watch-alt"),
                tracker: "other".into(),
                name: "ankh-morpork/watch".into(),
                code_host: Some("other".into()),
                repo: Some("ankh-morpork/watch".into()),
            },
        );
        assert_eq!(
            world.image_branch_for("ankh-morpork/guild"),
            Ok("temet-images".into())
        );

        emit(
            &mut world,
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("assets/images".into()),
                by: "person".into(),
            },
        );
        assert_eq!(
            world.image_branch_for("ankh-morpork/watch"),
            Ok("assets/images".into())
        );
        assert_eq!(
            world.image_branch_for("clacks:ANKH-MORPORK/WATCH"),
            Ok("assets/images".into())
        );
        assert_eq!(
            world.image_branch_for("other:ankh-morpork/watch"),
            Ok("temet-images".into())
        );

        let img = Write::Image {
            content: ImageContent::new("AQID"),
            extension: "png".into(),
            alt: Some("boots".into()),
        };
        let cmd = Command::Write {
            guard: Default::default(),
            repo: "ankh-morpork/watch".into(),
            id: "img-1".into(),
            write: img.clone(),
        };
        for e in world.events(None, &cmd).expect("accepted") {
            emit(&mut world, e);
        }
        assert_eq!(
            world.writes["img-1"].image_branch.as_deref(),
            Some("assets/images")
        );

        emit(
            &mut world,
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("later/images".into()),
                by: "person".into(),
            },
        );
        assert_eq!(
            world.writes["img-1"].image_branch.as_deref(),
            Some("assets/images")
        );
        assert_eq!(world.events(None, &cmd), Ok(Vec::new()));

        emit(
            &mut world,
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch-alt")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("rival/images".into()),
                by: "person".into(),
            },
        );
        let conflict = world
            .events(
                None,
                &Command::Write {
                    guard: Default::default(),
                    repo: "ankh-morpork/watch".into(),
                    id: "img-conflict".into(),
                    write: img.clone(),
                },
            )
            .expect_err("conflicting overrides refused");
        assert!(conflict.contains("conflicting image_branch"), "{conflict}");
        assert_eq!(
            world.image_branch_for("other:ankh-morpork/watch"),
            Ok("rival/images".into())
        );
        assert_eq!(
            world.events(None, &cmd),
            Ok(Vec::new()),
            "duplicate id still returns original write even after later conflict"
        );

        let mut replayed = World::default();
        for e in &log {
            replayed.apply_at(1_000, e);
        }
        assert_eq!(
            replayed.writes["img-1"].image_branch.as_deref(),
            Some("assets/images")
        );
    }
}
