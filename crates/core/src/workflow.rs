//! An issue's workflow, kept by the daemon as one copy: its stages, whether it
//! runs and the stage it stops after (`until`). A person or an outside client
//! sets it; the core keeps the stages as they came and reads none of them.

use crate::command::Command;
use crate::ids::{IssueId, ProjectId};
use crate::model::{IssueWorkflow, WORKFLOW_BYTES, WORKFLOW_UNTIL_CHARS};
use crate::world::World;

/// Why a `workflow` read naming `issue` or `project` is refused: it names
/// both or neither.
pub fn read_refusal(issue: Option<&IssueId>, project: Option<&ProjectId>) -> Result<(), String> {
    match (issue, project) {
        (Some(_), None) | (None, Some(_)) => Ok(()),
        (Some(_), Some(_)) => Err("workflow takes an issue or a project, not both".into()),
        (None, None) => Err("workflow needs an issue or a project".into()),
    }
}

impl World {
    /// Builds the next workflow after the command's version is checked.
    pub(crate) fn checked_workflow(&self, command: &Command) -> Result<IssueWorkflow, String> {
        let Command::SetWorkflow {
            issue,
            stages,
            planned,
            runs,
            until,
            at_ms,
            expect,
            force,
        } = command
        else {
            return Err(format!("{} is not set_workflow", command.name()));
        };
        if let Some(stages) = stages {
            let bytes = serde_json::to_string(stages).map_or(0, |s| s.len());
            if bytes > WORKFLOW_BYTES {
                return Err(format!(
                    "an issue's workflow stages take at most {WORKFLOW_BYTES} bytes as JSON, \
                     and these take {bytes}"
                ));
            }
        }
        if let Some(until) = until {
            let chars = until.chars().count();
            if chars == 0 || chars > WORKFLOW_UNTIL_CHARS {
                return Err(format!(
                    "an issue's workflow stops after a stage named in 1 to \
                     {WORKFLOW_UNTIL_CHARS} characters, and the until of {issue} has {chars}"
                ));
            }
        }
        if *at_ms == 0 {
            return Err(format!(
                "a workflow is set at a time after 1970: the set of {issue} says at_ms 0"
            ));
        }
        let current = self.workflows.get(issue).map_or(0, |kept| kept.at_ms);
        let at_ms = if *force && *at_ms <= current {
            current.checked_add(1).ok_or("workflow version exhausted")?
        } else if expect.is_some() && *at_ms <= current {
            return Err(format!(
                "the set of {issue} at {at_ms} is not after the workflow it read, set at {current}"
            ));
        } else {
            *at_ms
        };
        Ok(IssueWorkflow {
            issue: issue.clone(),
            stages: stages.clone(),
            planned: *planned,
            runs: *runs,
            until: until.clone(),
            at_ms,
        })
    }

    /// The workflow kept for `issue`, or for every issue of `project`, by issue; empty when none.
    /// An experiment's stages fill in where none is kept, as a record set at 0 that runs nothing
    /// by itself ([`crate::experiment`]); stages a person or the planner set win.
    pub fn workflows_of(
        &self,
        issue: Option<&IssueId>,
        project: Option<&ProjectId>,
    ) -> Vec<IssueWorkflow> {
        let wanted = |id: &IssueId| {
            issue.is_none_or(|i| id == i) && project.is_none_or(|p| id.project == *p)
        };
        let mut out: std::collections::BTreeMap<IssueId, IssueWorkflow> = self
            .workflows
            .values()
            .filter(|w| wanted(&w.issue))
            .map(|w| {
                let mut w = w.clone();
                if w.stages.is_none() {
                    w.stages = self.experiment_stages(&w.issue).cloned();
                }
                (w.issue.clone(), w)
            })
            .collect();
        if !self.experiments.is_empty() {
            for id in self.issues.keys().filter(|id| wanted(id)) {
                if out.contains_key(id) || self.workflows.contains_key(id) {
                    continue;
                }
                if let Some(stages) = self.experiment_stages(id) {
                    out.insert(
                        id.clone(),
                        IssueWorkflow {
                            issue: id.clone(),
                            stages: Some(stages.clone()),
                            planned: false,
                            runs: false,
                            until: None,
                            at_ms: 0,
                        },
                    );
                }
            }
        }
        out.into_values().collect()
    }
}

/// What the daemon answers a `set_workflow` whose workflow is kept with,
/// whether the set changed it or it was kept already.
pub fn kept(issue: &IssueId) -> String {
    format!("the workflow of {issue} is kept")
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
