//! Open tracker rows, local stages and authorized edits for one project.

use temet_work_model::list::Field;
pub use temet_work_model::list::{
    IssueRow, Listing, MilestoneRow, OpenRows, Reconciliation, RowLabel, Source,
};

use crate::World;
use crate::ids::{IssueId, ProjectId};
use crate::version::{self, MirrorObject, Version};
use crate::write::{LabelAction, Progress, Write, WriteRecord, Written, normalize_color};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The identity of a tracker row within its configured project.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowId {
    Issue(u64),
    Creating(String),
    Milestone(u64),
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

pub type Pending = BTreeMap<usize, String>;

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

pub struct Creation {
    pub id: String,
    pub number: Option<u64>,
    title: String,
    milestone: Option<u64>,
    labels: Vec<String>,
    pending: Pending,
}

#[derive(Default)]
pub struct Palette {
    colors: BTreeMap<String, String>,
    labels: BTreeMap<String, Vec<RowLabel>>,
}

impl Palette {
    pub fn of(rows: &[IssueRow]) -> Self {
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
    pub creations: Vec<Creation>,
    labels: BTreeMap<String, LabelEdits>,
    aliases: BTreeMap<String, String>,
    live: BTreeSet<String>,
    pub palette: Option<std::sync::Arc<Palette>>,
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

    pub fn stages(world: &World, project: &ProjectId, only: Option<&BTreeSet<RowId>>) -> Self {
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

    pub fn overlay<'a>(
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
