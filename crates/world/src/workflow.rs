//! Reading and validating issue workflows.

pub use temet_work_model::workflow::with_plan;
pub use temet_work_model::workflow::{
    Edit, EditableWorkflow, Member, PullChecks, PullReadiness, ROLE_BYTES, ROLES_BYTES, RoleFile,
    RoleRead, START_CLAIM, Stop, check_stage_input, kept, read_refusal,
};

mod control;
mod merge;
mod review;
mod start;
use crate::ids::{IssueId, ProjectId};
use crate::model::{IssueWorkflow, WorkflowStages};
use crate::world::World;
pub use control::Pass;
use std::collections::BTreeMap;

impl World {
    pub fn editable_workflow(
        &self,
        issue: &IssueId,
        project: &crate::flow::Flow,
    ) -> Option<EditableWorkflow> {
        let kept = self.workflows.get(issue);
        let saved = kept.and_then(|w| w.stages.as_ref());
        let inherited = saved.is_none();
        if inherited && (project.stages.is_empty() || project.stages.iter().any(|s| !s.editable()))
        {
            return None;
        }
        let aliases = if inherited {
            crate::view::StageWord::ALL
                .into_iter()
                .filter_map(|word| {
                    let stage = project.stage_at(word)?;
                    let key = stage.key.as_ref().unwrap_or(&stage.name);
                    Some((word.name().into(), key.clone()))
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        let stages = saved
            .cloned()
            .unwrap_or_else(|| WorkflowStages::Checked(project.stages.clone()));
        Some(EditableWorkflow {
            workflow: IssueWorkflow {
                issue: issue.clone(),
                stages: Some(stages),
                agents: Default::default(),
                agents_commit: None,
                planned: !inherited && kept.is_some_and(|w| w.planned),
                runs: kept.is_none_or(|w| w.runs),
                until: kept.and_then(|w| w.until.clone()),
                at_ms: kept.map_or(0, |w| w.at_ms),
            },
            inherited,
            aliases,
        })
    }
}

impl World {
    pub fn issue_instructions(
        &self,
        issue: &IssueId,
        project: &ProjectId,
    ) -> (crate::flow::Flow, BTreeMap<String, String>, bool) {
        let (mut flow, mut agents, default) = self.flow_of(project);
        if let Some(w) = self.workflows.get(issue)
            && let Some(WorkflowStages::Checked(stages)) = &w.stages
        {
            flow.use_stages(stages);
            agents.retain(|_, text| !crate::flow::body(text).is_empty());
            for (name, text) in crate::flow::DEFAULT_AGENTS {
                agents.entry(name.into()).or_insert_with(|| text.into());
            }
            agents.extend(w.agents.clone());
            return (flow, agents, false);
        }
        (flow, agents, default)
    }
}
