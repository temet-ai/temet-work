//! The steps of agents and merges, kept with the issue's client steps.

use crate::flow::Flow;
use crate::ids::{IssueId, MachineId};
use crate::model::{IssueStep, LoopStep, Step, StepKind, StepResult};

impl LoopStep {
    pub fn step(
        self,
        issue: &IssueId,
        flow: &Flow,
        machine: MachineId,
        number: u32,
        at: u64,
    ) -> IssueStep {
        let stage = match self.role {
            Some(role) => {
                let step = Step::of(role);
                flow.stage_of(step).map_or(step.name(), |s| &s.name)
            }
            None => flow.merge_stage().map_or("merge", |s| &s.name),
        };
        IssueStep {
            issue: issue.clone(),
            step: number,
            stage: stage.into(),
            kind: if self.agent.is_some() {
                StepKind::Session
            } else {
                StepKind::Command
            },
            by_loop: Some(self),
            seat: None,
            machine,
            started_ms: at,
            ended_ms: None,
            result: None,
            until_ms: None,
            version: 1,
            again: false,
            was: None,
            body: Default::default(),
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            base: None,
            base_given: false,
            agent: None,
            issue_text: None,
            corpus: None,
            feedback: None,
            outcome_sent: None,
        }
    }
}

impl IssueStep {
    pub fn finish_loop(&mut self, at: u64, result: Option<StepResult>) {
        if self.is_open() {
            self.result = Some(result.unwrap_or_else(|| {
                self.by_loop
                    .as_ref()
                    .and_then(|s| s.note.clone())
                    .map_or(StepResult::Done(()), StepResult::Note)
            }));
            self.ended_ms = Some(at);
            self.version += 1;
        }
    }
}
