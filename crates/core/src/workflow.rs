//! An issue's workflow, kept by the daemon so every machine that reaches it
//! reads and writes one copy: its stages, whether it runs and the stage it
//! stops after (`until`). A person or an outside client sets it
//! (`set_workflow`); anyone may read it (`workflow`). The stages are the
//! client's: the core keeps them as they came and reads none of them.

use crate::command::Command;
use crate::ids::{AgentId, IssueId, ProjectId};
use crate::model::{IssueWorkflow, WORKFLOW_BYTES, WORKFLOW_UNTIL_CHARS};
use crate::world::World;

/// What a `set_workflow` the loop takes does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Set {
    /// It is kept, as this.
    Kept(IssueWorkflow),
    /// It is older than the workflow kept, set at `kept_ms`, so nothing
    /// changes.
    Older {
        /// When the kept workflow was set.
        kept_ms: u64,
    },
    /// It is the workflow kept already, so nothing changes.
    Same,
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

impl World {
    /// What a `set_workflow` command from `by` does, or why it is refused: an
    /// agent may not set a workflow, the issue must be one this daemon holds,
    /// the stages take at most [`WORKFLOW_BYTES`] as JSON, `until` names a
    /// stage in 1 to [`WORKFLOW_UNTIL_CHARS`] characters, `at_ms` is not 0,
    /// and a set with `expect` names the workflow kept (its `at_ms`, or 0 for
    /// none) and is newer than it.
    pub fn set_workflow(&self, by: Option<&AgentId>, command: &Command) -> Result<Set, String> {
        let Command::SetWorkflow {
            issue,
            stages,
            planned,
            runs,
            until,
            at_ms,
            expect,
        } = command
        else {
            return Err(format!("{} is not set_workflow", command.name()));
        };
        if let Some(by) = by {
            return Err(format!(
                "set_workflow is a person's or an outside client's: {by} is an agent"
            ));
        }
        if !self.issues.contains_key(issue) {
            return Err(format!("there is no issue {issue}"));
        }
        if let Some(stages) = stages {
            let bytes = serde_json::to_string(stages).map_or(0, |s| s.len());
            if bytes > WORKFLOW_BYTES {
                return Err(format!(
                    "an issue's workflow stages take at most {WORKFLOW_BYTES} bytes as JSON, \
                     and these take {bytes}"
                ));
            }
        }
        // Characters, not bytes: the name is the client's, in any script.
        if let Some(until) = until {
            let chars = until.chars().count();
            if chars == 0 || chars > WORKFLOW_UNTIL_CHARS {
                return Err(format!(
                    "an issue's workflow stops after a stage named in 1 to \
                     {WORKFLOW_UNTIL_CHARS} characters, and the until of {issue} has {chars}"
                ));
            }
        }
        // 0 is what `expect` says for none kept, so no set is made at 0.
        if *at_ms == 0 {
            return Err(format!(
                "a workflow is set at a time after 1970: the set of {issue} says at_ms 0"
            ));
        }
        let kept = self.workflows.get(issue);
        // A compare-and-set: the client read the workflow set at `expect`, or
        // none when 0, and it is refused unless that is still the one kept.
        // It is newer than what it read, so a set at the same time, which
        // replaces the kept one without `expect`, never passes it.
        if let Some(expect) = *expect {
            if *at_ms <= expect {
                return Err(format!(
                    "the set of {issue} at {at_ms} is not after the workflow it read, set at \
                     {expect}"
                ));
            }
            let read = match kept {
                Some(k) => expect != 0 && k.at_ms == expect,
                None => expect == 0,
            };
            if !read {
                let at = kept.map_or(0, |k| k.at_ms);
                return Err(format!(
                    "the workflow of {issue} was set at {at}, not at {expect}"
                ));
            }
        }
        let set = IssueWorkflow {
            issue: issue.clone(),
            stages: stages.clone(),
            planned: *planned,
            runs: *runs,
            until: until.clone(),
            at_ms: *at_ms,
        };
        Ok(match kept {
            Some(kept) if kept.at_ms > *at_ms => Set::Older {
                kept_ms: kept.at_ms,
            },
            Some(kept) if *kept == set => Set::Same,
            _ => Set::Kept(set),
        })
    }

    /// The workflow kept for `issue`, or for every issue of `project`, by
    /// issue; empty when there is none. An experiment's stages variant that
    /// reaches an issue gives it those stages where its kept workflow has
    /// none, and to an open issue with no workflow kept a record of them
    /// that runs nothing by itself, set at 0, so a client's set after it
    /// passes as a first set ([`crate::experiment`]). An issue's own stages,
    /// set by a person or its planner, win.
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

/// What the daemon answers a `set_workflow` that changed nothing with.
pub fn unchanged(issue: &IssueId, at_ms: u64, set: &Set) -> String {
    match set {
        Set::Older { kept_ms } => format!(
            "the workflow of {issue} kept was set at {kept_ms}, after this set at {at_ms}, so \
             nothing changed"
        ),
        _ => kept(issue),
    }
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
