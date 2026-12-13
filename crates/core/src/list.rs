//! Open tracker rows, local stages and authorized edits for one project.

mod watch;
pub use watch::Frame;
pub(crate) use watch::Watches;

use crate::World;
use crate::ids::{IssueId, ProjectId};
use crate::version::{self, MirrorObject, Version};
use crate::write::{LabelAction, Progress, Write, WriteRecord, Written, normalize_color};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A label on an issue in a compact listing.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RowLabel {
    pub name: String,
    pub color: String,
}

/// An issue in a compact listing. The mark identifies the source record for guarded edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IssueRow {
    pub number: u64,
    pub title: String,
    pub milestone: Option<u64>,
    pub labels: Vec<RowLabel>,
    pub state: String,
    pub updated_at: Option<String>,
    pub closed_at: Option<String>,
    pub mark: String,
}

/// An open milestone and the counts reported for it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MilestoneRow {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub due_on: Option<String>,
    pub open: u64,
    pub closed: u64,
    pub updated_at: Option<String>,
    pub mark: String,
}

/// The latest complete listings. The generation belongs to this repository in this process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRows {
    pub generation: u64,
    pub issues: Vec<IssueRow>,
    pub milestones: Vec<MilestoneRow>,
}

/// The identity of a tracker row within its configured project.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowId {
    Issue(u64),
    Creating(String),
    Milestone(u64),
}

/// The same fields returned by the one-shot listing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Row {
    Issue(Issue),
    Milestone(Milestone),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub project: ProjectId,
    pub id: RowId,
    pub row: Row,
}

/// A compact local observation. A generation check omits the payload.
pub struct Source {
    pub repository: String,
    pub default_service: bool,
    pub generation: u64,
    pub recent_ms: u64,
    pub rows: Option<OpenRows>,
    pub history: Option<std::sync::Arc<std::sync::Mutex<Listing>>>,
}

#[derive(Default)]
pub struct Listing {
    pub sequence: u64,
    pub history: Reconciliation,
}

impl Source {
    pub fn accepts(&self, repo: &str) -> bool {
        (self.default_service || repo.contains(':'))
            && crate::version::same_repository(repo, &self.repository)
    }
}

/// The compact reply for one project.
#[derive(Debug, Serialize)]
pub struct Snapshot {
    #[serde(skip)]
    pub generation: u64,
    pub milestones: Vec<Milestone>,
    pub issues: Vec<Issue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub number: Option<u64>,
    pub title: String,
    pub milestone: Option<u64>,
    pub labels: Vec<RowLabel>,
    pub state: String,
    pub stage: Option<String>,
    pub stage_version: Option<u64>,
    pub updated_at: Option<String>,
    pub version: Option<Version>,
    pub pending: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    pub number: u64,
    pub title: String,
    pub due_on: Option<String>,
    pub state: String,
    pub updated_at: Option<String>,
    pub version: Version,
    pub pending: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Field {
    Creation,
    Title,
    Updated,
    Labels,
    Milestone,
    Due,
    Name,
    Color,
    Deleted,
}

/// Confirmations already visible in the compact source, per repository.
#[derive(Clone, Default)]
pub struct Reconciliation {
    pub generation: u64,
    retired: BTreeSet<(String, Field)>,
}

type Pending = BTreeMap<usize, String>;

struct Edit<'a> {
    id: &'a str,
    position: usize,
    confirmed: bool,
}

impl Edit<'_> {
    fn mark(&self, pending: &mut Pending) {
        if !self.confirmed {
            pending.insert(self.position, self.id.to_owned());
        }
    }
}

#[derive(Default)]
struct Change<T> {
    confirmed: Option<(String, T)>,
    superseded: Vec<String>,
    pending: Option<T>,
}

impl<T: PartialEq> Change<T> {
    fn set(&mut self, edit: &Edit<'_>, value: T) {
        if edit.confirmed {
            if let Some((id, _)) = self.confirmed.replace((edit.id.to_owned(), value)) {
                self.superseded.push(id);
            }
            self.pending = None;
        } else {
            self.pending = Some(value);
        }
    }

    fn observe(
        &mut self,
        field: Field,
        history: &mut Reconciliation,
        matches: impl FnOnce(&T) -> bool,
    ) {
        history
            .retired
            .extend(self.superseded.drain(..).map(|id| (id, field)));
        if let Some((id, value)) = &self.confirmed {
            let key = (id.clone(), field);
            if matches(value) || history.retired.contains(&key) {
                history.retired.insert(key);
                self.confirmed = None;
            }
        }
    }

    fn apply(mut self, source: &mut T, field: Field, history: &mut Reconciliation) {
        self.observe(field, history, |value| value == source);
        if let Some(value) = self.pending.or_else(|| self.confirmed.map(|(_, v)| v)) {
            *source = value;
        }
    }

    fn value(&self) -> Option<&T> {
        self.pending
            .as_ref()
            .or_else(|| self.confirmed.as_ref().map(|(_, v)| v))
    }
}

#[derive(Default)]
struct IssueEdits {
    title: Change<String>,
    updated: Change<Option<String>>,
    milestone: Change<Option<u64>>,
    labels: Change<Vec<String>>,
    pending: Pending,
}

#[derive(Default)]
struct MilestoneEdits {
    title: Change<String>,
    due: Change<Option<String>>,
    pending: Pending,
}

#[derive(Default)]
struct LabelEdits {
    name: Change<String>,
    color: Change<String>,
    deleted: Change<bool>,
    pending: Pending,
}

struct Creation {
    id: String,
    number: Option<u64>,
    title: String,
    milestone: Option<u64>,
    labels: Vec<String>,
    pending: Pending,
}

#[derive(Default)]
struct Palette {
    colors: BTreeMap<String, String>,
    labels: BTreeMap<String, Vec<RowLabel>>,
}

impl Palette {
    fn of(rows: &[IssueRow]) -> Self {
        let mut result = Self::default();
        for row in rows
            .iter()
            .filter(|r| r.state == "open" && r.closed_at.is_none())
        {
            for label in &row.labels {
                let name = label.name.to_lowercase();
                result.colors.insert(name.clone(), label.color.clone());
                let labels = result.labels.entry(name).or_default();
                if !labels.contains(label) {
                    labels.push(label.clone());
                }
            }
        }
        result
    }
}

/// Project data captured before the compact lookup.
#[derive(Default)]
pub struct Inputs {
    stages: BTreeMap<u64, (String, u64)>,
    closed: BTreeSet<u64>,
    issues: BTreeMap<u64, IssueEdits>,
    milestones: BTreeMap<u64, MilestoneEdits>,
    creations: Vec<Creation>,
    labels: BTreeMap<String, LabelEdits>,
    aliases: BTreeMap<String, String>,
    live: BTreeSet<String>,
    palette: Option<std::sync::Arc<Palette>>,
    partial: bool,
}

impl Inputs {
    /// Takes visible fields of authorized writes in acceptance order.
    pub fn capture(
        world: &World,
        project: &ProjectId,
        matches: impl Fn(&str) -> bool,
        now_ms: u64,
        lifetime: u64,
    ) -> Self {
        let mut inputs = Self::stages(world, project, None);
        inputs.overlay(
            world.writes.iter().filter(|(_, w)| matches(&w.repo)),
            now_ms,
            lifetime,
        );
        inputs
    }

    fn stages(world: &World, project: &ProjectId, only: Option<&BTreeSet<RowId>>) -> Self {
        let mut inputs = Self::default();
        let flow = world.project_flow(project);
        let mut stage = |id: &IssueId, issue: &crate::model::Issue| {
            if let Ok(number) = id.key.parse::<u64>()
                && id.key == number.to_string()
            {
                if issue.stage == crate::model::Stage::Done {
                    inputs.closed.insert(number);
                }
                inputs.stages.insert(
                    number,
                    (
                        crate::text::stage_line(world, issue, &flow).0,
                        world.updated.revision(id),
                    ),
                );
            }
        };
        if let Some(keys) = only {
            for key in keys {
                if let RowId::Issue(n) = key {
                    let id = IssueId::new(&project.0, n.to_string());
                    if let Some(issue) = world.issues.get(&id) {
                        stage(&id, issue);
                    }
                }
            }
        } else {
            let first = IssueId::new(&project.0, "");
            for (id, issue) in world
                .issues
                .range(first..)
                .take_while(|(id, _)| &id.project == project)
            {
                stage(id, issue);
            }
        }
        inputs.partial = only.is_some();
        inputs
    }

    fn overlay<'a>(
        &mut self,
        writes: impl Iterator<Item = (&'a String, &'a WriteRecord)>,
        now_ms: u64,
        lifetime: u64,
    ) {
        let mut writes: Vec<_> = writes
            .filter(|(_, w)| match w.progress {
                Progress::Pending => true,
                Progress::Done { .. } => {
                    now_ms < w.finished_ms.unwrap_or(w.asked_ms).saturating_add(lifetime)
                }
                Progress::Failed { .. } => false,
            })
            .collect();
        writes.sort_by_key(|(_, w)| (w.accepted, w.asked_ms, w.reservation));
        for (position, (id, record)) in writes.into_iter().enumerate() {
            self.accept(id, position, record);
        }
    }

    fn accept(&mut self, id: &str, position: usize, record: &WriteRecord) {
        let done = match &record.progress {
            Progress::Pending => None,
            Progress::Done { done } => Some(done),
            Progress::Failed { .. } => return,
        };
        let edit = Edit {
            id,
            position,
            confirmed: done.is_some(),
        };
        if edit.confirmed {
            self.live.insert(id.to_owned());
        }
        match &record.write {
            Write::Issue {
                title,
                labels,
                milestone,
                ..
            } => {
                let number = match done {
                    Some(Written::Issue { issue, .. }) => Some(*issue),
                    None => None,
                    _ => return,
                };
                let mut pending = Pending::new();
                edit.mark(&mut pending);
                self.creations.push(Creation {
                    id: id.into(),
                    number,
                    title: title.clone(),
                    labels: labels.clone(),
                    milestone: *milestone,
                    pending,
                });
            }
            Write::IssueEdit {
                issue,
                title: Some(title),
                ..
            } => {
                let row = self.issues.entry(*issue).or_default();
                edit.mark(&mut row.pending);
                let mut value = title;
                if let Some(Written::IssueEdit {
                    title, updated_at, ..
                }) = done
                {
                    value = title.as_ref().unwrap_or(value);
                    if updated_at.is_some() {
                        row.updated.set(&edit, updated_at.clone());
                    }
                }
                row.title.set(&edit, value.clone());
            }
            Write::Move { issue, milestone } => {
                let row = self.issues.entry(*issue).or_default();
                edit.mark(&mut row.pending);
                let value = match done {
                    Some(Written::Move { milestone, .. }) => *milestone,
                    _ => *milestone,
                };
                row.milestone.set(&edit, value);
            }
            Write::Labels { issue, labels } => {
                let row = self.issues.entry(*issue).or_default();
                edit.mark(&mut row.pending);
                let names = match done {
                    Some(Written::Labels { labels, .. }) => labels,
                    _ => labels,
                };
                row.labels.set(&edit, names.clone());
            }
            Write::MilestoneEdit {
                milestone,
                title,
                due_on,
                ..
            } => {
                let row = self.milestones.entry(*milestone).or_default();
                let (actual_title, actual_due) = match done {
                    Some(Written::MilestoneEdit { title, due_on, .. }) => (title, due_on),
                    _ => (title, due_on),
                };
                if let Some(title) = title {
                    edit.mark(&mut row.pending);
                    row.title
                        .set(&edit, actual_title.as_ref().unwrap_or(title).clone());
                }
                if due_on.is_some() {
                    edit.mark(&mut row.pending);
                    row.due
                        .set(&edit, actual_due.clone().or_else(|| due_on.clone()));
                }
            }
            Write::Label {
                action,
                name,
                label_id,
                new_name,
                color,
            } => {
                let (key, target, colour) = match done {
                    Some(Written::Label {
                        label_id,
                        name,
                        previous_name,
                        color,
                        ..
                    }) => {
                        let key = label_id.to_string();
                        if let Some(old) = previous_name {
                            self.aliases.insert(old.to_lowercase(), key.clone());
                        }
                        (key, name, color)
                    }
                    _ => (
                        label_id.map_or_else(|| format!("new:{id}"), |n| n.to_string()),
                        new_name.as_ref().unwrap_or(name),
                        color,
                    ),
                };
                self.aliases.insert(name.to_lowercase(), key.clone());
                self.aliases.insert(target.to_lowercase(), key.clone());
                let label = self.labels.entry(key).or_default();
                edit.mark(&mut label.pending);
                if *action == LabelAction::Rename {
                    label.name.set(&edit, target.clone());
                }
                if matches!(action, LabelAction::Recolour | LabelAction::Make)
                    && let Some(hex) = colour.as_deref().and_then(normalize_color)
                {
                    label.color.set(&edit, format!("#{hex}"));
                }
                if *action == LabelAction::Delete {
                    label.deleted.set(&edit, true);
                }
            }
            Write::Milestone { .. }
            | Write::IssueEdit { title: None, .. }
            | Write::Image { .. }
            | Write::Merge { .. } => {}
        }
    }

    /// Pairs a temporary creation with its own client id even when other edits also mark it.
    pub fn followed(
        self,
        project: &ProjectId,
        rows: OpenRows,
        history: &mut Reconciliation,
        repo: &str,
        revisions: &BTreeMap<MirrorObject, u64>,
    ) -> Result<crate::follow::Snapshot, String> {
        use crate::follow::{Item, Snapshot};
        let temporary: Vec<_> = self
            .creations
            .iter()
            .filter(|c| c.number.is_none())
            .map(|c| c.id.clone())
            .collect();
        let mut ids = temporary.into_iter();
        let listing = self.project(rows, history, repo, revisions)?;
        let mut held = Snapshot::default();
        let mut put = |id, row| {
            let item = Item::List(Box::new(Entry {
                project: project.clone(),
                id,
                row,
            }));
            held.items.insert(item.key(), item);
        };
        for m in listing.milestones {
            put(RowId::Milestone(m.number), Row::Milestone(m));
        }
        for i in listing.issues {
            let id = match i.number {
                Some(n) => RowId::Issue(n),
                None => RowId::Creating(ids.next().ok_or("a creation has no client id")?),
            };
            put(id, Row::Issue(i));
        }
        Ok(held)
    }

    /// Projects one compact generation using the matching source marks and revisions.
    pub fn project(
        mut self,
        rows: OpenRows,
        history: &mut Reconciliation,
        repo: &str,
        revisions: &BTreeMap<MirrorObject, u64>,
    ) -> Result<Snapshot, String> {
        if rows.generation < history.generation {
            return Err("a newer open listing is already available".into());
        }
        history.generation = rows.generation;
        if !self.partial {
            history.retired.retain(|(id, _)| self.live.contains(id));
        }
        let version = |object, mark: &str| {
            let revision = revisions.get(&object).copied().unwrap_or_default();
            version::token(&((repo, object), revision, Some(mark)))
        };
        let mut milestones = Vec::new();
        for mut m in rows.milestones {
            if m.state != "open" {
                continue;
            }
            let edits = self.milestones.remove(&m.number).unwrap_or_default();
            edits.title.apply(&mut m.title, Field::Title, history);
            edits.due.apply(&mut m.due_on, Field::Due, history);
            milestones.push(Milestone {
                number: m.number,
                title: m.title,
                due_on: m.due_on,
                state: m.state,
                updated_at: m.updated_at,
                version: version(MirrorObject::Milestone(m.number), &m.mark),
                pending: edits.pending.into_values().collect(),
            });
        }
        let present: BTreeSet<_> = rows.issues.iter().map(|r| r.number).collect();
        let palette = self
            .palette
            .take()
            .unwrap_or_else(|| std::sync::Arc::new(Palette::of(&rows.issues)));
        let colors = &palette.colors;
        let mut observed: BTreeMap<&str, Vec<&RowLabel>> = BTreeMap::new();
        for (name, key) in &self.aliases {
            if let Some(labels) = palette.labels.get(name) {
                observed.entry(key.as_str()).or_default().extend(labels);
            }
        }
        for (key, edits) in &mut self.labels {
            let source = observed.get(key.as_str());
            edits.name.observe(Field::Name, history, |name| {
                source.is_some_and(|labels| labels.iter().all(|l| &l.name == name))
            });
            edits.color.observe(Field::Color, history, |color| {
                source.is_some_and(|labels| labels.iter().all(|l| &l.color == color))
            });
            edits
                .deleted
                .observe(Field::Deleted, history, |_| source.is_none());
        }
        let mut issues = Vec::new();
        for row in rows.issues {
            if row.state != "open" || row.closed_at.is_some() {
                continue;
            }
            let issue = Issue {
                number: Some(row.number),
                title: row.title,
                milestone: row.milestone,
                labels: row.labels,
                state: row.state,
                stage: None,
                stage_version: None,
                updated_at: row.updated_at,
                version: Some(version(MirrorObject::Issue(row.number), &row.mark)),
                pending: Vec::new(),
            };
            issues.push(self.issue(issue, Pending::new(), colors, history));
        }
        for creation in std::mem::take(&mut self.creations) {
            if let Some(number) = creation.number {
                let key = (creation.id, Field::Creation);
                if present.contains(&number) || self.closed.contains(&number) {
                    history.retired.insert(key);
                    continue;
                }
                if history.retired.contains(&key) {
                    continue;
                }
            }
            let issue = Issue {
                number: creation.number,
                title: creation.title,
                milestone: creation.milestone,
                labels: named_labels(creation.labels, colors),
                state: "open".into(),
                stage: None,
                stage_version: None,
                updated_at: None,
                version: creation.number.map(|n| version(MirrorObject::Issue(n), "")),
                pending: Vec::new(),
            };
            issues.push(self.issue(issue, creation.pending, colors, history));
        }
        Ok(Snapshot {
            generation: rows.generation,
            milestones,
            issues,
        })
    }

    fn issue(
        &mut self,
        mut row: Issue,
        mut pending: Pending,
        colors: &BTreeMap<String, String>,
        history: &mut Reconciliation,
    ) -> Issue {
        if let Some(number) = row.number {
            if let Some((stage, revision)) = self.stages.remove(&number) {
                row.stage = Some(stage);
                row.stage_version = Some(revision);
            }
            if let Some(edits) = self.issues.remove(&number) {
                pending.extend(edits.pending);
                edits.title.apply(&mut row.title, Field::Title, history);
                edits
                    .updated
                    .apply(&mut row.updated_at, Field::Updated, history);
                edits
                    .milestone
                    .apply(&mut row.milestone, Field::Milestone, history);
                let mut labels = edits.labels;
                labels.observe(Field::Labels, history, |names| {
                    let identity = |name: &str| {
                        let name = name.to_lowercase();
                        match self.aliases.get(&name) {
                            Some(id) => (true, id.clone()),
                            None => (false, name),
                        }
                    };
                    let expected: BTreeSet<_> = names.iter().map(|name| identity(name)).collect();
                    let actual: BTreeSet<_> = row
                        .labels
                        .iter()
                        .map(|label| identity(&label.name))
                        .collect();
                    actual == expected
                });
                if let Some(names) = labels.value() {
                    row.labels = named_labels(names.clone(), colors);
                }
            }
        }
        row.labels.retain_mut(|label| {
            let Some(edits) = self
                .aliases
                .get(&label.name.to_lowercase())
                .and_then(|id| self.labels.get(id))
            else {
                return true;
            };
            pending.extend(edits.pending.clone());
            if let Some(name) = edits.name.value() {
                label.name.clone_from(name);
            }
            if let Some(color) = edits.color.value() {
                label.color.clone_from(color);
            }
            edits.deleted.value() != Some(&true)
        });
        row.pending = pending.into_values().collect();
        row
    }
}

fn named_labels(names: Vec<String>, colors: &BTreeMap<String, String>) -> Vec<RowLabel> {
    names
        .into_iter()
        .map(|name| RowLabel {
            color: colors
                .get(&name.to_lowercase())
                .cloned()
                .unwrap_or_default(),
            name,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Event;
    use serde_json::{Value, json};

    const REPO: &str = "fake:ankh-morpork/watch";

    fn row(number: u64, name: &str) -> IssueRow {
        IssueRow {
            number,
            title: "Lamp".into(),
            milestone: Some(3),
            labels: vec![RowLabel {
                name: name.into(),
                color: "#111111".into(),
            }],
            state: "open".into(),
            updated_at: None,
            closed_at: None,
            mark: "secret-mark".into(),
        }
    }

    fn ask(world: &mut World, id: &str, write: Write) {
        world.apply_at(
            10,
            &Event::WriteAsked {
                id: id.into(),
                repo: REPO.into(),
                write,
            },
        );
    }

    fn done(world: &mut World, id: &str, done: Written) {
        world.apply_at(
            20,
            &Event::WriteDone {
                id: id.into(),
                repo: REPO.into(),
                done,
            },
        );
    }

    fn fail(world: &mut World, id: &str) {
        world.apply_at(
            21,
            &Event::WriteFailed {
                id: id.into(),
                repo: REPO.into(),
                kind: "issue_edit".into(),
                why: "secret-error".into(),
                status: Some(403),
            },
        );
    }

    #[test]
    fn open_rows_reconcile_authorized_writes() {
        let project = ProjectId::new("watch");
        let issue = IssueId::new("watch", "12");
        let mut world = World::default();
        world.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        world.apply(&Event::ProjectFileRead {
            project: project.clone(),
            commit: "c0ffee11111111".into(),
            text: None,
            briefs: BTreeMap::from([(
                crate::flow::FILE.into(),
                include_str!("../../../tests/fixtures/stage-files/own/.temet/flow.toml").into(),
            )]),
        });
        for id in [issue.clone(), IssueId::new("guild", "13")] {
            world.apply(&Event::IssueSynced {
                labels: None,
                issue: id,
                title: "private-world".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
        }
        world.issues.get_mut(&issue).unwrap().stage = crate::model::Stage::Working;
        let mut history = Reconciliation::default();
        let milestone = MilestoneRow {
            number: 3,
            title: "Rota".into(),
            state: "open".into(),
            due_on: None,
            open: 2,
            closed: 4,
            updated_at: None,
            mark: "secret-mark".into(),
        };
        let mut rows = OpenRows {
            generation: 1,
            issues: vec![
                row(12, "day"),
                row(13, "night"),
                IssueRow {
                    state: "closed".into(),
                    ..row(14, "secret-closed")
                },
            ],
            milestones: vec![
                milestone.clone(),
                MilestoneRow {
                    number: 4,
                    state: "closed".into(),
                    ..milestone
                },
            ],
        };
        let mut read = |world: &World, rows: &OpenRows, at| {
            let inputs = Inputs::capture(
                world,
                &project,
                |repo| version::same_repository(repo, REPO),
                at,
                100,
            );
            let snapshot = inputs
                .project(rows.clone(), &mut history, REPO, &BTreeMap::new())
                .unwrap();
            let wire = serde_json::to_string(&snapshot).unwrap();
            for forbidden in [
                "secret",
                "private-world",
                "raw-write",
                "description",
                "body",
                "mark",
                "generation",
                "closed",
            ] {
                assert!(!wire.contains(forbidden), "{forbidden} in {wire}");
            }
            serde_json::from_str::<Value>(&wire).unwrap()
        };
        let labels = |name: &str| Write::Labels {
            issue: 12,
            labels: vec![name.into()],
        };
        for repo in ["other:ankh-morpork/watch", "ankh-morpork/guild"] {
            world.apply_at(
                10,
                &Event::WriteAsked {
                    id: repo.into(),
                    repo: repo.into(),
                    write: labels("secret"),
                },
            );
        }
        ask(&mut world, "z", labels("night"));
        world.writes.get_mut("z").unwrap().repo = "Ankh-Morpork/Watch".into();
        let list = read(&world, &rows, 10);
        assert_eq!(list["issues"].as_array().unwrap().len(), 2);
        assert_eq!(list["milestones"].as_array().unwrap().len(), 1);
        assert_eq!(list["issues"][1]["stage"], Value::Null);
        assert_eq!(
            list["issues"][0],
            json!({
                "number":12,"title":"Lamp","labels":[{"name":"night","color":"#111111"}],"state":"open",
                "milestone":3,"stage":"build","stage_version":world.updated.revision(&issue),"updated_at":null,
                "version":version::token(&((REPO,MirrorObject::Issue(12)),0,Some("secret-mark"))),"pending":["z"]
            })
        );
        assert_eq!(
            list["milestones"][0],
            json!({
                "number":3,"title":"Rota","state":"open","updated_at":null,"due_on":null,"pending":[],
                "version":version::token(&((REPO,MirrorObject::Milestone(3)),0,Some("secret-mark")))
            })
        );
        let back = crate::Command::Move {
            issue: issue.clone(),
            stage: "new".into(),
            guard: version::Guard {
                expect: Some(
                    serde_json::from_value(list["issues"][0]["stage_version"].clone()).unwrap(),
                ),
                force: false,
            },
        };
        for event in world.events(None, &back).unwrap() {
            world.apply_at(11, &event);
        }
        assert_eq!(read(&world, &rows, 11)["issues"][0]["stage"], "plan");
        assert!(world.check_version(None, &back).is_err());
        done(
            &mut world,
            "z",
            Written::Labels {
                issue: 12,
                labels: vec!["night".into()],
            },
        );
        for (source, expected) in [("day", "night"), ("night", "night"), ("dawn", "dawn")] {
            rows.generation += 1;
            rows.issues[0] = row(12, source);
            let list = read(&world, &rows, 21);
            assert_eq!(list["issues"][0]["labels"][0]["name"], expected, "{source}");
            assert_eq!(list["issues"][0]["pending"], json!([]), "{source}");
        }
        let title = |name: &str| Write::IssueEdit {
            issue: 12,
            title: Some(name.into()),
            body: Some("secret-body".into()),
        };
        let mut full = World::default();
        for id in ["colon", "nobby"] {
            ask(&mut full, id, title("Watch"));
            fail(&mut full, id);
        }
        ask(&mut full, "sybil", title("Bell"));
        ask(&mut full, "sybil", title("Bell"));
        let mut kept = full.objects();
        kept.objects.retain(
            |_, object| !matches!(object, crate::Object::Write(w) if w.finished_ms.is_some()),
        );
        let mut reloaded = World::from_loaded(kept, BTreeMap::new());
        assert_eq!(reloaded.writes.len(), 1);
        assert_eq!(reloaded.writes["sybil"].accepted, 3);
        ask(&mut full, "detritus", title("Lantern"));
        ask(&mut reloaded, "detritus", title("Lantern"));
        assert_eq!(reloaded.writes["detritus"].accepted, 4);
        assert_eq!(reloaded.writes["detritus"], full.writes["detritus"]);
        assert_eq!(reloaded.counters, full.counters);
        let list = Inputs::capture(&reloaded, &project, |repo| repo == REPO, 22, 100)
            .project(
                rows.clone(),
                &mut Reconciliation::default(),
                REPO,
                &BTreeMap::new(),
            )
            .unwrap();
        assert_eq!(list.issues[0].pending, ["sybil", "detritus"]);
        assert_eq!(list.issues[0].title, "Lantern");

        ask(&mut world, "vimes", title("Bell"));
        ask(
            &mut world,
            "carrot",
            Write::Move {
                issue: 12,
                milestone: None,
            },
        );
        ask(&mut world, "angua", title("Boots"));
        ask(
            &mut world,
            "raw-write",
            Write::IssueEdit {
                issue: 12,
                title: None,
                body: Some("secret-body".into()),
            },
        );
        ask(
            &mut world,
            "rota",
            Write::MilestoneEdit {
                milestone: 3,
                title: Some("Watch".into()),
                due_on: Some("2026-12-31".into()),
                description: Some("secret-description".into()),
            },
        );
        let list = read(&world, &rows, 22);
        assert_eq!(
            list["issues"][0]["pending"],
            json!(["vimes", "carrot", "angua"])
        );
        assert_eq!(list["issues"][0]["title"], "Boots");
        assert_eq!(list["issues"][0]["milestone"], Value::Null);
        assert_eq!(list["milestones"][0]["pending"], json!(["rota"]));
        assert_eq!(list["milestones"][0]["due_on"], "2026-12-31");
        let confirmed = |name: &str| Written::IssueEdit {
            issue: 12,
            title: Some(name.into()),
            body: Some("secret-body".into()),
            updated_at: Some("noon".into()),
        };
        done(&mut world, "angua", confirmed("Dry boots"));
        done(&mut world, "vimes", confirmed("Bell"));
        done(
            &mut world,
            "rota",
            Written::MilestoneEdit {
                milestone: 3,
                title: Some("Night".into()),
                description: Some("secret".into()),
                due_on: Some("2026-12-31T00:00:00Z".into()),
            },
        );
        ask(&mut world, "late", title("Gate"));
        assert_eq!(read(&world, &rows, 22)["issues"][0]["title"], "Gate");
        fail(&mut world, "late");
        let list = read(&world, &rows, 23);
        assert_eq!(list["issues"][0]["title"], "Dry boots");
        assert_eq!(list["issues"][0]["updated_at"], "noon");
        assert_eq!(list["issues"][0]["pending"], json!(["carrot"]));
        assert_eq!(list["milestones"][0]["title"], "Night");
        rows.issues[0].title = "Dry boots".into();
        rows.milestones[0].title = "Night".into();
        read(&world, &rows, 24);
        rows.issues[0].title = "Wicks".into();
        rows.milestones[0].title = "Morning".into();
        let list = read(&world, &rows, 25);
        assert_eq!(list["issues"][0]["title"], "Wicks");
        assert_eq!(list["milestones"][0]["title"], "Morning");
        assert_eq!(list["milestones"][0]["due_on"], "2026-12-31T00:00:00Z");
        let label = |action, name: &str| Write::Label {
            action,
            name: name.into(),
            label_id: Some(7),
            new_name: (action == LabelAction::Rename).then(|| "dusk".into()),
            color: (action == LabelAction::Recolour).then(|| "ABCDEF".into()),
        };
        ask(&mut world, "rename", label(LabelAction::Rename, "dawn"));
        ask(&mut world, "colour", label(LabelAction::Recolour, "dusk"));
        let list = read(&world, &rows, 26);
        assert_eq!(
            list["issues"][0]["pending"],
            json!(["carrot", "rename", "colour"])
        );
        assert_eq!(
            list["issues"][0]["labels"],
            json!([{"name":"dusk","color":"#abcdef"}])
        );
        assert_eq!(list["issues"][1]["pending"], json!([]));
        done(
            &mut world,
            "rename",
            Written::Label {
                action: LabelAction::Rename,
                label_id: 7,
                name: "dusk".into(),
                previous_name: Some("dawn".into()),
                color: None,
            },
        );
        ask(&mut world, "drop", label(LabelAction::Delete, "dusk"));
        assert_eq!(read(&world, &rows, 27)["issues"][0]["labels"], json!([]));
        fail(&mut world, "drop");
        assert_eq!(
            read(&world, &rows, 28)["issues"][0]["labels"][0]["name"],
            "dusk"
        );
        ask(
            &mut world,
            "new",
            Write::Issue {
                depends_on: Vec::new(),
                workflow: None,
                milestone_name: None,
                title: "Kettle".into(),
                body: "secret".into(),
                labels: vec![],
                milestone: None,
            },
        );
        let list = read(&world, &rows, 29);
        assert_eq!(list["issues"][2]["pending"], json!(["new"]));
        assert_eq!(list["issues"][2]["number"], Value::Null);
        done(
            &mut world,
            "new",
            Written::Issue {
                issue: 15,
                url: "secret".into(),
            },
        );
        let list = read(&world, &rows, 30);
        assert_eq!(list["issues"][2]["number"], 15);
        assert_eq!(list["issues"][2]["pending"], json!([]));
        rows.issues.push(row(15, "night"));
        assert_eq!(
            read(&world, &rows, 31)["issues"].as_array().unwrap().len(),
            3
        );
        rows.issues.retain(|r| r.number != 15 && r.number != 12);
        assert_eq!(
            read(&world, &rows, 32)["issues"].as_array().unwrap().len(),
            1
        );
        rows.issues.push(row(12, "dawn"));
        let list = read(&world, &rows, 120);
        assert_eq!(list["milestones"][0]["due_on"], Value::Null);
        assert_eq!(list["issues"][1]["updated_at"], Value::Null);
        assert_eq!(list["issues"][1]["pending"], json!(["carrot"]));
        let current = history.generation;
        rows.generation = current - 1;
        assert!(
            Inputs::default()
                .project(rows, &mut history, REPO, &BTreeMap::new())
                .is_err()
        );
        assert_eq!(history.generation, current);
    }
}
