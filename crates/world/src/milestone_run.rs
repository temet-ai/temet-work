//! How a milestone is run: with its group, running, paused or stopped, the stage a run goes
//! up to, the times a run, pause or stop is set for, and the reading of such a time.

pub use temet_work_model::milestone_run::GraphPass;
#[cfg(test)]
#[cfg(test)]
pub use temet_work_model::milestone_run::TRAVERSALS;
pub use temet_work_model::milestone_run::{
    Action, MilestoneRun, Pending, RunState, UNTIL, parse_at, stage_rank, word_rank,
};
use temet_work_model::milestone_run::{Graph, allowed, calculate, walk};

use std::collections::HashSet;
use std::sync::Arc;

use crate::ids::{IssueId, ProjectId};
use sha2::{Digest, Sha256};

impl crate::World {
    pub(crate) fn index_workflow_graph(&mut self, row: &crate::model::IssueWorkflow) {
        let Some(stages) = row.stages.as_ref().and_then(|s| s.checked()) else {
            self.workflow_graphs.remove(&row.issue);
            return;
        };
        walk();
        let mut hash = Sha256::new();
        for stage in stages {
            hash.update(serde_json::to_vec(&(&stage.name, &stage.after)).expect("stage names"));
        }
        self.workflow_graphs
            .insert(row.issue.clone(), hash.finalize().into());
    }

    pub(crate) fn milestone_limit(
        &self,
        id: &IssueId,
        repo: &ProjectId,
        flow: &crate::flow::Flow,
        pinned: bool,
    ) -> Option<Arc<HashSet<String>>> {
        let target = self.cutoff(id)?;
        let graph = if pinned {
            let selection = &self.issues[id].selection;
            Graph::Pinned(
                id.clone(),
                selection.stages.len(),
                selection.merge_execution,
                self.workflows.get(id).map(|w| w.at_ms),
            )
        } else if self.issue_flows_enabled() && self.saved_stages(id).is_some() {
            let Some(key) = self.workflow_graphs.get(id) else {
                return calculate(flow, target);
            };
            Graph::Saved(*key)
        } else {
            Graph::Project(repo.clone())
        };
        allowed(graph, flow, target)
    }
}

use crate::model::Stage;
use crate::view::StageWord;

impl crate::World {
    pub(crate) fn cutoff(&self, id: &crate::ids::IssueId) -> Option<&str> {
        let milestone = self.issues.get(id)?.milestone.as_ref()?;
        self.milestone_runs
            .get(&(id.project.clone(), milestone.clone()))?
            .until_stage
            .as_deref()
    }

    /// Runs, pauses, resumes or stops a milestone, and gives the issues whose next stage may change.
    pub(crate) fn move_milestone(
        &mut self,
        project: &ProjectId,
        milestone: &crate::ids::MilestoneId,
        action: Action,
        (until, until_stage): (Option<StageWord>, &Option<String>),
        at_ms: Option<u64>,
    ) -> Vec<IssueId> {
        let run = self
            .milestone_runs
            .entry((project.clone(), milestone.clone()))
            .or_default();
        let named = run.until_stage.is_some() || until_stage.is_some();
        run.act(action, until, until_stage.clone(), at_ms);
        run.revision += 1;
        if run.state != RunState::Running {
            return Vec::new();
        }
        self.issues
            .values()
            .filter(|i| {
                i.id.project == *project
                    && i.milestone.as_ref() == Some(milestone)
                    && (named || !i.after_merge.is_empty() || i.selection.deferred.is_some())
            })
            .map(|i| i.id.clone())
            .collect()
    }
}

impl crate::World {
    /// The milestone limit that prevents the next stage from starting.
    pub(crate) fn milestone_wait(
        &self,
        issue: &crate::model::Issue,
        flow: &crate::flow::Flow,
    ) -> Option<String> {
        if issue.stage == Stage::Done || (!issue.merged.is_empty() && issue.after_merge.is_empty())
        {
            return None;
        }
        let milestone = issue.milestone.as_ref()?;
        let run = self
            .milestone_runs
            .get(&(issue.id.project.clone(), milestone.clone()))?;
        if !run.blocks(issue.stage) {
            let name = run.until_stage.as_deref()?;
            if !self.waits_at_cutoff(issue, flow) {
                return None;
            }
            return Some(format!("{milestone} runs only to {name}"));
        }
        Some(match (run.state, run.until) {
            (RunState::Running, Some(until)) => {
                format!("{milestone} runs only to {}", flow.stage_name(until))
            }
            (state, _) => format!("{milestone} is {}", state.name()),
        })
    }
}
