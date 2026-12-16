//! How a milestone is run: with its group, running, paused or stopped, the stage a run goes
//! up to, the times a run, pause or stop is set for, and the reading of such a time.

pub(crate) use temet_work_model::milestone_run::GraphPass;
#[cfg(test)]
pub(crate) use temet_work_model::milestone_run::TRAVERSALS;
pub use temet_work_model::milestone_run::{
    Action, MilestoneRun, Pending, RunState, UNTIL, parse_at, stage_rank, word_rank,
};
use temet_work_model::milestone_run::{Graph, allowed, calculate, walk};

use std::collections::{BTreeMap, HashSet};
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

    /// Whether a project or area has the milestone: its tracker lists it, or an issue names it.
    pub fn has_milestone(
        &self,
        project: &crate::ids::ProjectId,
        milestone: &crate::ids::MilestoneId,
    ) -> bool {
        self.milestones
            .get(project)
            .is_some_and(|listed| listed.contains_key(milestone))
            || self
                .issues
                .values()
                .any(|i| i.id.project == *project && i.milestone.as_ref() == Some(milestone))
    }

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

    /// The stage `until` names for a run of `milestone`: a word of the loop, or a stage of the
    /// project's flow or of a flow one of the milestone's issues has.
    pub(crate) fn milestone_limit_named(
        &self,
        project: &ProjectId,
        milestone: &crate::ids::MilestoneId,
        until: Option<&str>,
    ) -> Result<(Option<StageWord>, Option<String>), String> {
        let Some(input) = until else {
            return Ok((None, None));
        };
        if UNTIL.iter().any(|word| word.name() == input) {
            return Ok((StageWord::parse(input).ok(), None));
        }
        let mut choices = BTreeMap::new();
        let mut add = |flow: crate::flow::Flow| {
            for stage in flow.stages {
                let name = stage.name;
                let spelling = if name.starts_with("flow:") || StageWord::parse(&name).is_ok() {
                    format!("flow:{name}")
                } else {
                    name.clone()
                };
                choices.insert(spelling, name);
            }
        };
        add(self.project_flow(project));
        for issue in self
            .issues
            .values()
            .filter(|i| i.id.project == *project && i.milestone.as_ref() == Some(milestone))
        {
            if !issue.selection.stages.is_empty() || self.saved_stages(&issue.id).is_some() {
                add(self.selected_flow(&issue.id));
            }
        }
        let Some(name) = choices.remove(input) else {
            let listed = choices
                .keys()
                .map(String::as_str)
                .chain(UNTIL.map(|w| w.name()))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("a run goes up to {listed}, not {input}"));
        };
        Ok((None, Some(name)))
    }

    /// The event a person's run, pause, resume, stop or cancel of a milestone becomes, or why it
    /// is refused. An agent's is refused; so is one the milestone's run does not allow now.
    pub(crate) fn check_milestone_run(
        &self,
        by: Option<&crate::ids::AgentId>,
        command: &crate::Command,
    ) -> Result<crate::Event, String> {
        use crate::Command as C;
        let (project, milestone, action, until, at_ms) = match command {
            C::RunMilestone {
                project,
                milestone,
                until,
                at_ms,
                ..
            } => (project, milestone, Action::Run, until.as_deref(), *at_ms),
            C::PauseMilestone {
                project,
                milestone,
                at_ms,
                ..
            } => (project, milestone, Action::Pause, None, *at_ms),
            C::ResumeMilestone {
                project,
                milestone,
                at_ms,
                ..
            } => (project, milestone, Action::Resume, None, *at_ms),
            C::StopMilestone {
                project,
                milestone,
                at_ms,
                ..
            } => (project, milestone, Action::Stop, None, *at_ms),
            C::CancelMilestoneAt {
                project,
                milestone,
                action,
                ..
            } => (project, milestone, *action, None, None),
            _ => return Err(format!("{} is no milestone command", command.name())),
        };
        let cancel = matches!(command, C::CancelMilestoneAt { .. });
        if let Some(by) = by {
            return Err(format!(
                "{} is a person's: {by} is an agent; an agent finishes its step, and a person \
                 runs a milestone from a shell outside any agent's terminal",
                command.name()
            ));
        }
        if !self.projects.contains_key(project) && !self.areas.contains_key(project) {
            return Err(format!("there is no project {project}"));
        }
        if !self.has_milestone(project, milestone) {
            return Err(format!("{project} has no milestone {milestone}"));
        }
        let (until, until_stage) = self.milestone_limit_named(project, milestone, until)?;
        let run = self
            .milestone_runs
            .get(&(project.clone(), milestone.clone()));
        let state = run.map_or(RunState::WithGroup, |r| r.state);
        let name = format!("{project} milestone {milestone}");
        if cancel {
            if run.is_some_and(|r| r.pending.contains_key(&action)) {
                return Ok(crate::Event::MilestoneActionCancelled {
                    project: project.clone(),
                    milestone: milestone.clone(),
                    action,
                });
            }
            return Err(format!("{name} has no time set to {}", action.name()));
        }
        if at_ms.is_none() {
            match (action, state) {
                (Action::Pause, RunState::Paused) => {
                    return Err(format!("{name} is already paused; resume lifts it"));
                }
                (Action::Pause, RunState::Stopped) => {
                    return Err(format!("{name} is stopped; run it first"));
                }
                (Action::Resume, s) if s != RunState::Paused => {
                    return Err(format!("{name} is not paused; run starts it"));
                }
                (Action::Stop, RunState::Stopped) => {
                    return Err(format!("{name} is already stopped; run starts it"));
                }
                _ => {}
            }
        }
        Ok(match at_ms {
            Some(at_ms) => crate::Event::MilestoneActionSet {
                project: project.clone(),
                milestone: milestone.clone(),
                action,
                until,
                until_stage,
                at_ms,
            },
            None => crate::Event::MilestoneRunSet {
                project: project.clone(),
                milestone: milestone.clone(),
                action,
                until,
                until_stage,
            },
        })
    }
}
