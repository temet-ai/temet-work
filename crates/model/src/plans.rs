use crate::{
    ids::{IssueId, ProjectId},
    model::{Issue, Stage},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Entry {
    Label(String),
    Blocker(IssueId),
    Related(IssueId),
}

pub type Entries = BTreeSet<Entry>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Publication {
    pub revision: u64,
    pub comparing: bool,
    pub previous: BTreeSet<(ProjectId, String)>,
    pub present: Entries,
    pub owned: Entries,
    pub deleted: Entries,
    pub confirming: Entries,
    pub removed: Entries,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repositories: Vec<ProjectId>,
    pub written_ms: u64,
    pub failures: u32,
    pub retry_ms: Option<u64>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    pub confirmed: Entries,
    pub absent: Entries,
    pub created: Entries,
    pub existing: Entries,
    pub removed: Entries,
    pub failure: Option<String>,
    pub retry_ms: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    pub add: Entries,
    pub remove: Entries,
}

impl Publication {
    pub(crate) fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

impl Delta {
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }
}

impl Issue {
    pub fn blockers(&self) -> impl Iterator<Item = &IssueId> {
        self.depends_on
            .iter()
            .chain(self.plan.iter().flat_map(|p| &p.depends_on).filter(|id| {
                !self.depends_on.contains(id)
                    && !self
                        .publication
                        .deleted
                        .contains(&Entry::Blocker((*id).clone()))
            }))
    }

    pub fn published(&mut self, result: &Published, at: u64) {
        self.observed(&result.confirmed, &result.absent, u64::MAX);
        let p = &mut self.publication;
        p.problem.clone_from(&result.failure);
        p.retry_ms = result.retry_ms;
        p.failures = if p.problem.is_some() {
            p.failures.saturating_add(1)
        } else {
            0
        };
        for entry in result.created.iter().chain(&result.existing) {
            if result.created.contains(entry) {
                p.owned.insert(entry.clone());
                p.confirming.insert(entry.clone());
            }
            p.removed.remove(entry);
            p.present.insert(entry.clone());
            if let Entry::Blocker(on) = entry
                && !self.depends_on.contains(on)
            {
                self.depends_on.push(on.clone());
            }
        }
        for entry in &result.removed {
            p.present.remove(entry);
            p.owned.remove(entry);
            p.confirming.remove(entry);
            p.removed.insert(entry.clone());
            if let Entry::Blocker(on) = entry {
                self.depends_on.retain(|o| o != on);
            }
        }
        if !result.created.is_empty() || !result.removed.is_empty() || !result.existing.is_empty() {
            p.written_ms = at;
        }
    }

    pub fn observed(&mut self, seen: &Entries, absent: &Entries, started: u64) {
        let p = &mut self.publication;
        if started < p.written_ms {
            return;
        }
        for entry in seen {
            p.confirming.remove(entry);
            if p.removed.remove(entry) {
                p.owned.remove(entry);
                p.present.insert(entry.clone());
                p.deleted.remove(entry);
                if let Entry::Blocker(on) = entry
                    && !self.depends_on.contains(on)
                {
                    self.depends_on.push(on.clone());
                }
            } else {
                p.present.insert(entry.clone());
            }
        }
        for entry in absent {
            p.removed.remove(entry);
            if p.confirming.contains(entry) && started < p.written_ms.saturating_add(600_000) {
                continue;
            }
            p.confirming.remove(entry);
            if p.present.remove(entry) {
                p.owned.remove(entry);
                p.deleted.insert(entry.clone());
                if let Entry::Blocker(on) = entry {
                    self.depends_on.retain(|o| o != on);
                }
            }
        }
    }
}

pub type Key = (ProjectId, String);
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    keys: BTreeMap<IssueId, BTreeSet<Key>>,
    names: BTreeMap<Key, BTreeSet<IssueId>>,
    pub dirty: BTreeSet<IssueId>,
    pub verifying: BTreeSet<IssueId>,
}

impl Index {
    pub fn keys_of(&self, id: &IssueId) -> BTreeSet<Key> {
        self.keys.get(id).cloned().unwrap_or_default()
    }

    pub fn matches(&self, id: &IssueId) -> BTreeMap<&str, BTreeSet<&IssueId>> {
        let mut by_name: BTreeMap<&str, BTreeSet<&IssueId>> = BTreeMap::new();
        for key in self.keys.get(id).into_iter().flatten() {
            if let Some(others) = self.names.get(key) {
                by_name
                    .entry(&key.1)
                    .or_default()
                    .extend(others.iter().filter(|other| *other != id));
            }
        }
        by_name
    }

    pub fn matches_functions(
        &self,
        id: &IssueId,
        functions: &[String],
        repos: &[ProjectId],
    ) -> BTreeMap<String, BTreeSet<IssueId>> {
        let repos = if repos.is_empty() {
            std::slice::from_ref(&id.project)
        } else {
            repos
        };
        let mut by_name = BTreeMap::new();
        for name in functions {
            let peers = repos
                .iter()
                .filter_map(|repo| self.names.get(&(repo.clone(), name.clone())))
                .flatten()
                .filter(|peer| *peer != id)
                .cloned()
                .collect::<BTreeSet<_>>();
            by_name.insert(name.clone(), peers);
        }
        by_name
    }

    pub fn peers(&self, id: &IssueId) -> BTreeSet<IssueId> {
        self.keys
            .get(id)
            .into_iter()
            .flatten()
            .flat_map(|key| self.names.get(key).into_iter().flatten())
            .filter(|peer| *peer != id)
            .cloned()
            .collect()
    }

    pub fn replace(&mut self, i: &Issue) {
        let id = &i.id;
        if let Some(keys) = self.keys.remove(id) {
            for key in keys {
                if let Some(set) = self.names.get_mut(&key) {
                    set.remove(id);
                    if set.is_empty() {
                        self.names.remove(&key);
                    }
                }
            }
        }
        if i.stage == Stage::Done {
            return;
        }
        if i.publication.comparing {
            for key in &i.publication.previous {
                self.names
                    .entry(key.clone())
                    .or_default()
                    .insert(id.clone());
                self.keys.entry(id.clone()).or_default().insert(key.clone());
            }
            return;
        }
        let Some(plan) = &i.plan else {
            return;
        };
        let repos = if plan.repos.is_empty() {
            std::slice::from_ref(&id.project)
        } else {
            &plan.repos
        };
        for repo in repos {
            for name in &plan.functions {
                let key = (repo.clone(), name.clone());
                self.names
                    .entry(key.clone())
                    .or_default()
                    .insert(id.clone());
                self.keys.entry(id.clone()).or_default().insert(key);
            }
        }
    }
}
