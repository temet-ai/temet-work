use crate::{
    Effect, World,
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

    pub(crate) fn published(&mut self, result: &Published, at: u64) {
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

    pub(crate) fn observed(&mut self, seen: &Entries, absent: &Entries, started: u64) {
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

type Key = (ProjectId, String);
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    keys: BTreeMap<IssueId, BTreeSet<Key>>,
    names: BTreeMap<Key, BTreeSet<IssueId>>,
    pub dirty: BTreeSet<IssueId>,
    pub verifying: BTreeSet<IssueId>,
}

impl Index {
    pub(crate) fn keys_of(&self, id: &IssueId) -> BTreeSet<Key> {
        self.keys.get(id).cloned().unwrap_or_default()
    }

    pub(crate) fn matches(&self, id: &IssueId) -> BTreeMap<&str, BTreeSet<&IssueId>> {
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

    pub(crate) fn matches_functions(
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

    fn peers(&self, id: &IssueId) -> BTreeSet<IssueId> {
        self.keys
            .get(id)
            .into_iter()
            .flatten()
            .flat_map(|key| self.names.get(key).into_iter().flatten())
            .filter(|peer| *peer != id)
            .cloned()
            .collect()
    }

    fn replace(&mut self, i: &Issue) {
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

impl World {
    pub fn plan_delta(&self, id: &IssueId) -> Delta {
        let Some(i) = self.issues.get(id) else {
            return Delta::default();
        };
        let p = &i.publication;
        if p.comparing {
            return Delta::default();
        }
        let mut wanted = Entries::new();
        if i.stage != Stage::Done
            && let Some(plan) = &i.plan
        {
            wanted.extend(plan.labels.iter().cloned().map(Entry::Label));
            wanted.extend(plan.depends_on.iter().cloned().map(Entry::Blocker));
            wanted.extend(self.plans.peers(id).into_iter().map(Entry::Related));
        }
        Delta {
            add: wanted
                .difference(&p.present)
                .filter(|e| !p.deleted.contains(e))
                .cloned()
                .collect(),
            remove: p
                .owned
                .difference(&wanted)
                .filter(|e| {
                    matches!(e, Entry::Related(_))
                        || (i.stage != Stage::Done && matches!(e, Entry::Blocker(_)))
                })
                .cloned()
                .collect(),
        }
    }

    pub(crate) fn plan_changed(&mut self, id: &IssueId, out: &mut Vec<Effect>) {
        let Some(i) = self.issues.get(id) else { return };
        let old = self.plans.peers(id);
        self.plans.replace(i);
        let new = self.plans.peers(id);
        for other in old.symmetric_difference(&new).chain([id]) {
            self.queue_plan(other, out);
        }
    }

    pub(crate) fn queue_plan(&mut self, id: &IssueId, out: &mut Vec<Effect>) {
        if self.issues[id].publication.confirming.is_empty() {
            self.plans.verifying.remove(id);
        } else {
            self.plans.verifying.insert(id.clone());
        }
        if self.plan_delta(id).is_empty() {
            self.plans.dirty.remove(id);
            if let Some(issue) = self.issues.get_mut(id)
                && issue.publication.confirming.is_empty()
            {
                issue.publication.problem = None;
                issue.publication.failures = 0;
                issue.publication.retry_ms = None;
            }
        } else {
            self.plans.dirty.insert(id.clone());
            if !self.issues[id].publication.comparing {
                out.push(Effect::PublishPlan { issue: id.clone() });
            }
        }
    }

    pub(crate) fn rebuild_plans(&mut self) {
        for issue in self.issues.values() {
            self.plans.replace(issue);
            if !issue.publication.confirming.is_empty() {
                self.plans.verifying.insert(issue.id.clone());
            }
        }
        self.plans.dirty = self
            .issues
            .keys()
            .filter(|id| !self.plan_delta(id).is_empty())
            .cloned()
            .collect();
    }

    pub(crate) fn finish_comparison(
        &mut self,
        issue: &IssueId,
        out: &mut Vec<Effect>,
        def: &crate::flow::Flow,
    ) {
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        i.publication.comparing = false;
        i.publication.previous.clear();
        if let Some(flow) = &i.flow {
            let stage = flow.stage.clone();
            self.advance_stage(issue, &stage, out, def);
        }
    }
}
