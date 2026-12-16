//! Reading and validating issue workflows.

pub(crate) use temet_work_command::workflow::{checked_workflow, workflow_plan};
pub use temet_work_command::workflow::{finish_role_read, workflow_claim_refusal};
use temet_work_command::workflow::{plan_for_roles, show_experiment, workflow_files};

pub use temet_work_model::workflow::{
    Edit, EditableWorkflow, Member, PullChecks, PullReadiness, ROLE_BYTES, ROLES_BYTES, RoleFile,
    RoleRead, START_CLAIM, Stop, check_stage_input, kept, read_refusal,
};
pub(crate) use temet_work_world::workflow::Pass;

use crate::command::Command;
use crate::ids::{IssueId, ProjectId};
use crate::model::{IssueWorkflow, WorkflowStages};
use crate::world::World;

/// The workflow kept for `issue`, or for every issue of `project`, by issue; empty when none.
/// An experiment's stages fill in where none is kept, as a record set at 0 that runs nothing
/// by itself ([`crate::experiment`]); stages a person or the planner set win.
pub fn workflows_of(
    world: &World,
    issue: Option<&IssueId>,
    project: Option<&ProjectId>,
) -> Vec<IssueWorkflow> {
    let wanted =
        |id: &IssueId| issue.is_none_or(|i| id == i) && project.is_none_or(|p| id.project == *p);
    let mut out: std::collections::BTreeMap<IssueId, IssueWorkflow> = world
        .workflows
        .values()
        .filter(|w| wanted(&w.issue))
        .map(|w| {
            let mut w = w.clone();
            show_experiment(world, &mut w);
            (w.issue.clone(), w)
        })
        .collect();
    if !world.experiments.is_empty() {
        for id in world.issues.keys().filter(|id| wanted(id)) {
            if out.contains_key(id) || world.workflows.contains_key(id) {
                continue;
            }
            if let Some(stages) = crate::experiment::experiment_stages(world, id) {
                out.insert(
                    id.clone(),
                    IssueWorkflow {
                        agents: Default::default(),
                        agents_commit: None,
                        issue: id.clone(),
                        stages: Some(WorkflowStages::from_values(stages.clone())),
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

pub fn workflow_read(world: &World, command: &Command) -> Result<Option<RoleRead>, String> {
    workflow_read_for(world, None, command)
}

pub fn workflow_read_for(
    world: &World,
    by: Option<&crate::ids::AgentId>,
    command: &Command,
) -> Result<Option<RoleRead>, String> {
    plan_for_roles(world, by, command)?;
    let (workflow, files, _) = workflow_files(world, command)?;
    if files.is_empty() {
        return Ok(None);
    }
    let issue = workflow.issue;
    let project = &world.project_files[&issue.project];
    Ok(Some(RoleRead {
        by: by.cloned(),
        revision: world.updated.revision(&issue),
        version: world.workflows.get(&issue).map_or(0, |w| w.at_ms),
        observed: project.commit.clone(),
        commit: project.applied.clone().ok_or("missing project commit")?,
        command: command.clone(),
        issue,
        files,
    }))
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
