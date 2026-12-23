//! The graph an issue runs, with started executions kept through their round.

use crate::flow::{Flow, Kind, Run, Stage};
use crate::ids::ProjectId;
use crate::model::{Role, Stage as Phase, Step};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<StageStart>,
    #[serde(default, skip_serializing_if = "zero")]
    pub requests: u64,
    #[serde(default, skip_serializing_if = "zero")]
    pub fixes: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub readiness: BTreeMap<ProjectId, crate::workflow::PullReadiness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_check: Option<(ProjectId, String, String)>,
    pub stages: Vec<Selected>,
    pub merges: BTreeMap<ProjectId, Merge>,
    pub merge_execution: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued: Option<crate::model::MergeAttempt>,
    /// The close of the issue with its plan's finding, once admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closing: Option<crate::finding::Closing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deferred: Option<Box<Deferred>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Deferred {
    Advance {
        last: String,
        phase: Phase,
    },
    Submit {
        phase: Phase,
        tests: Option<crate::tests_changed::ReadyTests>,
    },
    Revise {
        from: String,
        round: u8,
        waive: bool,
    },
    Resume(Phase),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selected {
    pub stage: Stage,
    pub current: String,
    pub revision: Option<u64>,
    pub round: u8,
    pub execution: u32,
    pub inputs: BTreeMap<ProjectId, Inputs>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inputs {
    pub local: Option<Stage>,
    pub agents: BTreeMap<String, String>,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Merge {
    pub check: Option<Run>,
    pub commands: Vec<Run>,
}

fn zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageStart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussion: Option<crate::ids::AgentId>,
    pub stage: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Box<CommandStart>>,
    pub round: u8,
    pub execution: u32,
    pub fix: u64,
    pub recipient: Option<crate::ids::AgentId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seats: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<ProjectId, (String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandStart {
    pub request: u64,
    pub project: ProjectId,
    pub run: Run,
    pub input: CommandInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandInput {
    DefaultBranch,
    Head(String),
    Merged(String),
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.readiness.is_empty()
            && self.failed_check.is_none()
            && self.start.is_none()
            && self.closing.is_none()
            && self.requests == 0
            && self.fixes == 0
            && !self.has_execution()
    }

    pub fn has_execution(&self) -> bool {
        !(self.stages.is_empty() && self.merge_execution == 0 && self.deferred.is_none())
    }

    pub fn get(&self, name: &str) -> Option<&Selected> {
        self.stages.iter().find(|s| s.stage.name == name)
    }

    pub fn release_merge(&mut self) {
        self.merges.clear();
        let mut released = BTreeSet::new();
        self.stages.retain(|node| {
            let stage = &node.stage;
            if stage.kind == Kind::Merge || stage.after.iter().any(|p| released.contains(p)) {
                released.insert(stage.name.clone());
                return false;
            }
            true
        });
    }

    pub fn rename(&mut self, names: &BTreeMap<String, String>) {
        for node in &mut self.stages {
            if let Some(new) = names.get(&node.current) {
                node.current.clone_from(new);
            }
        }
    }

    pub fn overlay(&self, flow: &mut Flow, named: bool) -> bool {
        if self.stages.is_empty() {
            return false;
        }
        if self.merges.is_empty()
            && self.stages.iter().all(|node| {
                node.current == node.stage.name
                    && flow
                        .stage_by_name(&node.stage.name)
                        .is_some_and(|s| s.after == node.stage.after)
            })
        {
            for stage in &mut flow.stages {
                if let Some(node) = self.get(&stage.name) {
                    stage.clone_from(&node.stage);
                }
            }
            return false;
        }
        if !self.merges.is_empty() {
            let mut stages = Vec::with_capacity(flow.stages.len());
            let mut selected = BTreeMap::new();
            for node in &self.stages {
                selected.insert(&node.stage.name, &node.stage.after);
                stages.push(node.stage.clone());
            }
            let merge = flow.merge_stage().filter(|_| named);
            let next = merge.map(|m| flow.descendants(&m.name)).unwrap_or_default();
            let saved = stages
                .iter()
                .find(|s| s.kind == Kind::Merge)
                .map(|s| s.name.clone());
            let mut changed = false;
            for stage in &flow.stages {
                if let Some(after) = selected.get(&stage.name) {
                    changed |= *after != &stage.after;
                    continue;
                }
                if !next.contains(stage.name.as_str()) {
                    changed = true;
                    continue;
                }
                let mut stage = stage.clone();
                if let (Some(merge), Some(name)) = (merge, &saved) {
                    for parent in stage.after.iter_mut().filter(|p| **p == merge.name) {
                        changed |= parent != name;
                        parent.clone_from(name);
                    }
                }
                stages.push(stage);
            }
            changed |= stages.len() != flow.stages.len();
            flow.stages = stages;
            return changed;
        }
        let mut changed = false;
        let mut aliases = BTreeMap::new();
        for node in &self.stages {
            let stage = &node.stage;
            let found = flow
                .stage_by_name(&node.current)
                .or_else(|| flow.stage_by_name(&stage.name))
                .or_else(|| {
                    flow.stages
                        .iter()
                        .find(|s| stage.key.is_some() && s.key == stage.key)
                })
                .or_else(|| match stage.kind {
                    Kind::Session if stage.is_worktree() => flow.stage_of(Step::Author),
                    Kind::Session => flow.stage_of(Step::Refine),
                    _ => None,
                });
            changed |= found.is_none_or(|s| s.name != stage.name || s.after != stage.after);
            if let Some(new) = found {
                aliases.insert(new.name.clone(), stage.name.clone());
            }
        }
        let mut pending = std::mem::take(&mut flow.stages);
        pending.retain(|s| !aliases.contains_key(&s.name) && self.get(&s.name).is_none());
        for stage in &mut pending {
            let targets = [&mut stage.on_revise, &mut stage.continues];
            for name in stage.after.iter_mut().chain(targets.into_iter().flatten()) {
                if let Some(old) = aliases.get(name) {
                    name.clone_from(old);
                }
            }
        }
        flow.stages
            .extend(self.stages.iter().map(|s| s.stage.clone()));
        flow.stages.extend(pending);
        changed
    }
}
