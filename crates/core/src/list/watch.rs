//! Project listings held while a summary connection listens.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::follow::{Change, Item, Key, Snapshot};
use crate::ids::ProjectId;
use crate::version::MirrorObject;
use crate::write::{Progress, Write, WriteRecord, Written};
use crate::{Event, World};

use super::{Inputs, OpenRows, Palette, Reconciliation, Row, RowId, Source};

/// A committed set of row changes, or a listing that can no longer be served.
#[derive(Clone, Debug)]
pub struct Frame {
    pub project: ProjectId,
    pub version: u64,
    pub changes: Option<Arc<Vec<Change>>>,
}

#[derive(Default)]
pub(crate) struct Watches {
    active: BTreeMap<ProjectId, Watch>,
    cursor: u64,
    frames: Vec<Frame>,
}

struct Watch {
    source: Source,
    index: Index,
    history: Reconciliation,
    held: Snapshot,
    dirty: bool,
}

struct Index {
    rows: OpenRows,
    palette: Arc<Palette>,
    issues: BTreeMap<u64, usize>,
    milestones: BTreeMap<u64, usize>,
    labels: BTreeMap<String, BTreeSet<RowId>>,
    edits: BTreeMap<RowId, BTreeSet<String>>,
    label_edits: BTreeSet<String>,
}

impl Index {
    fn new(rows: OpenRows) -> Self {
        let mut index = Self {
            palette: Arc::new(Palette::of(&rows.issues)),
            issues: rows
                .issues
                .iter()
                .enumerate()
                .map(|(i, r)| (r.number, i))
                .collect(),
            milestones: rows
                .milestones
                .iter()
                .enumerate()
                .map(|(i, r)| (r.number, i))
                .collect(),
            labels: BTreeMap::new(),
            edits: BTreeMap::new(),
            label_edits: BTreeSet::new(),
            rows,
        };
        for r in &index.rows.issues {
            for l in &r.labels {
                index
                    .labels
                    .entry(l.name.to_lowercase())
                    .or_default()
                    .insert(RowId::Issue(r.number));
            }
        }
        index
    }

    fn note(&mut self, item: &Item) {
        if let Item::List(entry) = item
            && let Row::Issue(row) = &entry.row
        {
            for label in &row.labels {
                self.labels
                    .entry(label.name.to_lowercase())
                    .or_default()
                    .insert(entry.id.clone());
            }
        }
    }

    fn track(&mut self, id: &str, record: &WriteRecord) {
        if matches!(record.write, Write::Label { .. }) {
            self.label_edits.insert(id.into());
            return;
        }
        for key in self.affected(id, record) {
            if matches!(key, RowId::Creating(_)) && record.progress != Progress::Pending {
                self.edits.remove(&key);
            } else {
                self.edits.entry(key).or_default().insert(id.into());
            }
        }
    }

    fn affected(&self, id: &str, record: &WriteRecord) -> BTreeSet<RowId> {
        let mut keys = BTreeSet::new();
        match &record.write {
            Write::Issue { .. } => {
                keys.insert(RowId::Creating(id.into()));
                if let Progress::Done {
                    done: Written::Issue { issue, .. },
                } = &record.progress
                {
                    keys.insert(RowId::Issue(*issue));
                }
            }
            Write::IssueEdit { issue, .. }
            | Write::Move { issue, .. }
            | Write::Labels { issue, .. } => {
                keys.insert(RowId::Issue(*issue));
            }
            Write::MilestoneEdit { milestone, .. } => {
                keys.insert(RowId::Milestone(*milestone));
            }
            Write::Label { name, new_name, .. } => {
                let mut include = |name: &str| {
                    if let Some(affected) = self.labels.get(&name.to_lowercase()) {
                        keys.extend(affected.iter().cloned());
                    }
                };
                include(name);
                if let Some(name) = new_name {
                    include(name);
                }
                if let Progress::Done {
                    done:
                        Written::Label {
                            name,
                            previous_name,
                            ..
                        },
                } = &record.progress
                {
                    include(name);
                    if let Some(name) = previous_name {
                        include(name);
                    }
                }
            }
            _ => {}
        }
        keys
    }

    fn select(&self, keys: &BTreeSet<RowId>) -> OpenRows {
        let mut rows = OpenRows {
            generation: self.rows.generation,
            issues: Vec::new(),
            milestones: Vec::new(),
        };
        for id in keys {
            match id {
                RowId::Issue(n) => {
                    if let Some(i) = self.issues.get(n) {
                        rows.issues.push(self.rows.issues[*i].clone());
                    }
                }
                RowId::Milestone(n) => {
                    if let Some(i) = self.milestones.get(n) {
                        rows.milestones.push(self.rows.milestones[*i].clone());
                    }
                }
                RowId::Creating(_) => {}
            }
        }
        rows
    }
}

impl Watch {
    fn projection(
        &mut self,
        world: &World,
        project: &ProjectId,
        at: u64,
        only: Option<&BTreeSet<RowId>>,
    ) -> Result<Snapshot, String> {
        let repo = &self.source.repository;
        let mut inputs = Inputs::stages(world, project, only);
        let rows = if let Some(keys) = only {
            let ids = keys
                .iter()
                .filter_map(|key| self.index.edits.get(key))
                .flatten()
                .chain(&self.index.label_edits);
            inputs.overlay(
                ids.filter_map(|id| world.writes.get_key_value(id)),
                at,
                self.source.recent_ms,
            );
            self.index.select(keys)
        } else {
            let writes = world
                .writes
                .iter()
                .filter(|(_, w)| self.source.accepts(&w.repo));
            inputs.overlay(
                writes.inspect(|(id, record)| self.index.track(id, record)),
                at,
                self.source.recent_ms,
            );
            self.index.rows.clone()
        };
        inputs.palette = Some(self.index.palette.clone());
        let revisions = rows
            .issues
            .iter()
            .map(|row| MirrorObject::Issue(row.number))
            .chain(
                rows.milestones
                    .iter()
                    .map(|row| MirrorObject::Milestone(row.number)),
            )
            .chain(
                inputs
                    .creations
                    .iter()
                    .filter_map(|c| c.number.map(MirrorObject::Issue)),
            )
            .filter_map(|obj| {
                world
                    .mirror_revisions
                    .get(&(repo.clone(), obj))
                    .map(|v| (obj, *v))
            })
            .collect();
        super::followed(inputs, project, rows, &mut self.history, repo, &revisions)
    }

    fn patch(
        &mut self,
        world: &World,
        project: &ProjectId,
        at: u64,
        keys: BTreeSet<RowId>,
    ) -> Result<Vec<Change>, String> {
        let mut next = self.projection(world, project, at, Some(&keys))?;
        let mut changes = Vec::new();
        for id in keys {
            let key = Key::List(project.clone(), id);
            match next.items.remove(&key) {
                Some(item) if self.held.items.get(&key) != Some(&item) => {
                    self.index.note(&item);
                    changes.push(Change::Put(item));
                }
                None if self.held.items.contains_key(&key) => changes.push(Change::Gone(key)),
                _ => {}
            }
        }
        self.held.apply(&changes);
        Ok(changes)
    }
}

impl Watches {
    pub(crate) fn projects(&self) -> impl Iterator<Item = &ProjectId> {
        self.active.keys()
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(&ProjectId) -> bool) {
        self.active.retain(|p, _| keep(p));
    }

    pub(crate) fn dirty(&mut self, p: &ProjectId, stamp: &Source) -> bool {
        let Some(watch) = self.active.get_mut(p) else {
            return false;
        };
        watch.dirty |= watch.source.generation != stamp.generation
            || watch.source.repository != stamp.repository;
        watch.dirty
    }

    pub(crate) fn pending(&self, project: &ProjectId) -> Option<bool> {
        self.active.get(project).map(|watch| watch.dirty)
    }

    pub(crate) fn prime(
        &mut self,
        project: &ProjectId,
        mut source: Source,
        world: &World,
        at: u64,
    ) -> Result<(), String> {
        let rows = source.rows.take().ok_or("missing local listing")?;
        let previous = self.active.get(project);
        let mut history = previous
            .filter(|w| {
                w.source.repository == source.repository && w.source.generation <= source.generation
            })
            .map(|w| w.history.clone())
            .unwrap_or_default();
        let shared = source.history.take();
        let mut listing = shared
            .as_ref()
            .map(|cache| cache.lock().unwrap_or_else(|e| e.into_inner()));
        if let Some(cache) = &listing
            && cache.history.generation <= source.generation
        {
            history
                .retired
                .extend(cache.history.retired.iter().cloned());
        }
        let mut watch = Watch {
            source,
            index: Index::new(rows),
            history,
            held: Snapshot::default(),
            dirty: false,
        };
        let mut next = watch.projection(world, project, at, None)?;
        if let Some(cache) = &mut listing {
            cache.history.clone_from(&watch.history);
        }
        drop(listing);
        for item in next.items.values() {
            watch.index.note(item);
        }
        if let Some(old) = previous {
            let changes = old.held.diff(&next);
            if !changes.is_empty() {
                self.cursor += 1;
                self.frames.push(Frame {
                    project: project.clone(),
                    version: self.cursor,
                    changes: Some(Arc::new(changes)),
                });
            }
        }
        next.version = self.cursor;
        watch.held = next;
        self.active.insert(project.clone(), watch);
        Ok(())
    }

    pub(crate) fn baseline(&self, project: &ProjectId) -> Option<crate::Reply> {
        self.active.get(project).map(|w| crate::Reply::Changed {
            version: w.held.version,
            changes: w.held.puts(),
        })
    }

    pub(crate) fn unavailable(&mut self, project: &ProjectId) {
        if self.active.remove(project).is_some() {
            self.cursor += 1;
            self.frames.push(Frame {
                project: project.clone(),
                version: self.cursor,
                changes: None,
            });
        }
    }

    pub(crate) fn applied(&mut self, world: &World, event: &Event, at: u64) {
        if self.active.is_empty() {
            return;
        }
        let (Event::WriteAsked { id, .. }
        | Event::WriteDone { id, .. }
        | Event::WriteFailed { id, .. }) = event
        else {
            if crate::view::shows(event) {
                let affected = match world.stream(event) {
                    crate::Stream::Issue(i) => Some(i.project),
                    crate::Stream::Project(p) => Some(p),
                    crate::Stream::Global | crate::Stream::Origin(_) => None,
                };
                for (project, watch) in &mut self.active {
                    watch.dirty |= affected.as_ref().is_none_or(|p| p == project);
                }
            }
            return;
        };
        let Some(record) = world.writes.get(id) else {
            return;
        };
        self.active.retain(|project, watch| {
            if !watch.source.accepts(&record.repo) {
                return true;
            }
            watch.index.track(id, record);
            let keys = watch.index.affected(id, record);
            if keys.is_empty() {
                return true;
            }
            let changes = watch.patch(world, project, at, keys);
            if changes.as_ref().is_ok_and(Vec::is_empty) {
                return true;
            }
            self.cursor += 1;
            watch.held.version = self.cursor;
            let kept = changes.is_ok();
            self.frames.push(Frame {
                project: project.clone(),
                version: self.cursor,
                changes: changes.ok().map(Arc::new),
            });
            kept
        });
    }

    pub(crate) fn drain(&mut self) -> Vec<Frame> {
        std::mem::take(&mut self.frames)
    }
}
