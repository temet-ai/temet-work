//! Reading and validating issue workflows.

pub mod control;
mod merge;
pub mod review;
pub mod start;
pub(crate) use control::Control;
pub use review::{PullChecks, PullReadiness};
pub use start::START_CLAIM;

pub(crate) fn automatic() -> bool {
    true
}

use crate::command::Command;
use crate::flow::workflow::{Input, decode_workflow_input};
use crate::ids::{IssueId, ProjectId};
use crate::model::{IssueWorkflow, WORKFLOW_BYTES, WorkflowStages};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    #[default]
    Keep,
    Stage(String),
    Clear,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub issue: IssueId,
    pub runs: bool,
    #[serde(default)]
    pub chain: bool,
    #[serde(default)]
    pub stop: Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub issue: IssueId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<u64>,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub workflows: Vec<IssueWorkflow>,
    pub events: Vec<crate::Event>,
}

/// The list to edit next, with its saved controls and the identities of loop rows.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EditableWorkflow {
    pub workflow: IssueWorkflow,
    pub inherited: bool,
    pub aliases: BTreeMap<String, String>,
}

/// Why a `workflow` read naming `issue` or `project` is refused: it names
/// both or neither.
pub fn read_refusal(issue: Option<&IssueId>, project: Option<&ProjectId>) -> Result<(), String> {
    match (issue, project) {
        (Some(_), None) | (None, Some(_)) => Ok(()),
        (Some(_), Some(_)) => Err("workflow takes an issue or a project, not both".into()),
        (None, None) => Err("workflow needs an issue or a project".into()),
    }
}

pub fn check_size(stages: &impl serde::Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec(stages).map_err(|e| e.to_string())?.len();
    if bytes > WORKFLOW_BYTES {
        return Err(format!(
            "an issue's workflow stages take at most {WORKFLOW_BYTES} bytes as JSON, \
             and these take {bytes}"
        ));
    }
    Ok(())
}

/// Checks the submitted list before a client reads the workflow version.
pub fn check_stage_input(stages: &[serde_json::Value]) -> Result<(), String> {
    check_size(&stages)?;
    decode_workflow_input(stages, true).map(|_| ())
}

#[derive(Default)]
pub struct Baseline {
    names: BTreeMap<String, Vec<usize>>,
    keys: BTreeMap<String, Vec<usize>>,
    stages: Vec<String>,
}

impl Baseline {
    pub fn add(&mut self, name: &str, key: Option<&str>) {
        let index = self.stages.len();
        self.names.entry(name.into()).or_default().push(index);
        self.keys
            .entry(key.unwrap_or(name).into())
            .or_default()
            .push(index);
        self.stages.push(name.into());
    }

    pub fn from_saved(saved: &WorkflowStages) -> Self {
        let mut baseline = Self::default();
        match saved {
            WorkflowStages::Checked(stages) => {
                for stage in stages {
                    baseline.add(&stage.name, stage.key.as_deref());
                }
            }
            WorkflowStages::Legacy(raw) => {
                for item in raw.as_array().into_iter().flatten() {
                    let text = |k: &str| {
                        item.get(k)
                            .and_then(serde_json::Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                    };
                    let key = text("key");
                    if let Some(name) = text("name").or(key) {
                        baseline.add(name, key);
                    }
                }
            }
        }
        baseline
    }

    pub fn renames(&self, inputs: &[Input]) -> Result<BTreeMap<String, String>, String> {
        let mut claimed = BTreeMap::new();
        let mut renames = BTreeMap::new();
        for input in inputs {
            let name = &input.stage.name;
            let unique =
                |entries: Option<&Vec<usize>>, field: &str| match entries.map(Vec::as_slice) {
                    Some([i]) => Ok(Some(*i)),
                    None => Ok(None),
                    _ => Err(format!("{name}: ambiguous {field}")),
                };
            let key = input.stage.key.as_ref();
            let keyed = unique(key.and_then(|k| self.keys.get(k)), "key")?;
            if let (Some(key), Some(i)) = (key, keyed)
                && self
                    .names
                    .get(key)
                    .is_some_and(|indices| indices.as_slice() != [i])
            {
                return Err(format!("{name}: ambiguous key {key:?}"));
            }
            let (index, field) = if let Some(old) = &input.renamed_from {
                let i = unique(self.names.get(old), "renamed_from")?
                    .ok_or_else(|| format!("{name}: renamed_from names unknown stage {old:?}"))?;
                if keyed.is_some_and(|k| k != i) {
                    return Err(format!(
                        "{name}: key and renamed_from name different stages"
                    ));
                }
                (i, "renamed_from")
            } else if let Some(i) = keyed {
                (i, "key")
            } else if let Some(i) = unique(self.names.get(name), "name")? {
                (i, "name")
            } else {
                continue;
            };
            let old = &self.stages[index];
            if let Some((other, previous)) = claimed.insert(old, (name, field)) {
                return Err(format!(
                    "{name} ({field}) and {other} ({previous}) both match stage {old:?}"
                ));
            }
            if old != name {
                if self.names[old].len() != 1 {
                    return Err(format!(
                        "{name}: {field} matches ambiguous prior name {old:?}"
                    ));
                }
                renames.insert(old.clone(), name.clone());
            }
        }
        Ok(renames)
    }
}

pub type Renames = BTreeMap<String, String>;
pub type WorkflowFiles = (IssueWorkflow, BTreeMap<String, RoleFile>, Renames);

/// What the daemon answers a `set_workflow` whose workflow is kept with,
/// whether the set changed it or it was kept already.
pub fn kept(issue: &IssueId) -> String {
    format!("the workflow of {issue} is kept")
}

pub const ROLE_BYTES: usize = 64 * 1024;
pub const ROLES_BYTES: usize = 256 * 1024;
pub const ROLE_COUNT: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleFile {
    pub stage: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleRead {
    pub issue: IssueId,
    pub commit: String,
    pub files: BTreeMap<String, RoleFile>,
    pub command: Command,
    pub by: Option<crate::ids::AgentId>,
    pub revision: u64,
    pub version: u64,
    pub observed: String,
}

pub fn with_plan(
    mut events: Vec<crate::Event>,
    saved: crate::Event,
) -> Result<Vec<crate::Event>, String> {
    let Some(crate::Event::PlanWritten { issue, .. }) = events.last() else {
        return Err("the stages have no plan".into());
    };
    let workflow = match &saved {
        crate::Event::WorkflowSet { workflow } | crate::Event::WorkflowRenamed { workflow, .. } => {
            workflow
        }
        _ => return Err("expected the stages of the plan".into()),
    };
    if issue != &workflow.issue {
        return Err("the stages belong to another issue".into());
    }
    events.insert(events.len() - 1, saved);
    Ok(events)
}

pub fn keep_role(
    agents: &mut BTreeMap<String, String>,
    agents_commit: &mut Option<String>,
    stage: &str,
    name: &str,
    text: String,
    commit: &str,
) -> Result<(), String> {
    if text.len() > ROLE_BYTES || crate::flow::body(&text).trim().is_empty() {
        return Err(format!(
            "{stage}: agent {name} needs a nonempty body and at most {ROLE_BYTES} bytes"
        ));
    }
    agents.insert(name.into(), text);
    if agents.values().map(String::len).sum::<usize>() > ROLES_BYTES {
        return Err(format!(
            "{stage}: agent {name} exceeds the {ROLES_BYTES} byte workflow agent limit"
        ));
    }
    *agents_commit = Some(commit.into());
    Ok(())
}
