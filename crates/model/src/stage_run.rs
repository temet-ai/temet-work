//! Commands before merge, serialized by project and stage with a persisted step.

use crate::Effect;
use crate::flow::{Flow, Kind, Run};
use crate::model::{FlowState, Issue, Stage, Step};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub stage: String,
    pub run: Run,
    pub pre: bool,
    pub step: Option<u32>,
    pub head: Option<String>,
    pub problem: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub commit: String,
    pub exit: i32,
    pub check: bool,
    pub tail: String,
}

impl Flow {
    pub fn before_merge(&self, name: &str) -> bool {
        self.merge_stage()
            .is_none_or(|m| !self.ancestors(name).contains(m.name.as_str()))
    }

    pub fn has_commands(&self) -> bool {
        self.stages
            .iter()
            .any(|s| s.kind == Kind::Run && self.before_merge(&s.name))
    }

    pub fn queue_command(&self, state: &mut FlowState, stage: &crate::flow::Stage) {
        if state.command.is_some() || !self.before_merge(&stage.name) {
            return;
        }
        let Some(run) = stage.run.clone() else { return };
        if state.stage != stage.name {
            state.enter(&stage.name);
        }
        state.command = Some(Pending {
            stage: stage.name.clone(),
            run,
            pre: self.stage_of(Step::Author).is_none() || self.is_pre_worktree(&stage.name),
            step: None,
            head: None,
            problem: None,
        });
    }
}

impl Issue {
    pub fn pending_command(&self) -> Option<&Pending> {
        self.flow.as_ref()?.command.as_ref()
    }
    pub fn command_effect(&self) -> Option<Effect> {
        let job = self.pending_command()?;
        if job.problem.is_some() {
            return None;
        }
        Some(Effect::RunStage {
            issue: self.id.clone(),
            step: job.step?,
        })
    }
    pub fn command_matches(&self, target: &crate::selection::CommandStart, stage: &str) -> bool {
        use crate::selection::CommandInput;
        let pre = match &target.input {
            CommandInput::Merged(_) => return self.after_merge.contains(&target.project),
            CommandInput::Head(head) if self.command_head() != Some(head) => return false,
            CommandInput::Head(_) => false,
            CommandInput::DefaultBranch => true,
        };
        self.merged.is_empty()
            && (self.stage == Stage::New
                || self.pending_command().is_some_and(|job| {
                    job.stage == stage
                        && job.run == target.run
                        && job.pre == pre
                        && job.step.is_none()
                }))
    }

    /// Whether a person asked to start a command after the merge in `project`.
    pub fn asked_after_merge(&self, project: &crate::ids::ProjectId) -> bool {
        self.selection
            .start
            .as_ref()
            .and_then(|r| r.command.as_ref())
            .is_some_and(|c| {
                c.project == *project
                    && matches!(c.input, crate::selection::CommandInput::Merged(_))
            })
    }

    pub fn command_head(&self) -> Option<&String> {
        self.heads
            .get(&self.id.project)
            .or_else(|| self.heads.values().next())
    }
}
