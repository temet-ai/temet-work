//! Commands before merge, serialized by project and stage with a persisted step.

pub use temet_work_model::stage_run::{Pending, Report};

use crate::flow::Kind;
use crate::ids::IssueId;
use crate::model::{Role, Stage, StepResult, StepStart};
use crate::{Effect, World};
use std::collections::BTreeSet;

impl World {
    pub fn initial_command(&mut self, id: &IssueId, pass: &mut crate::workflow::Pass) -> bool {
        if self.issues.get(id).is_none_or(|i| i.flow.is_some()) {
            return false;
        }
        let def = pass.definition(self, id);
        let Some(first) = def.stages.first().filter(|s| s.kind == Kind::Run) else {
            return false;
        };
        let i = self.issues.get_mut(id).expect("issue");
        let state = i.flow.get_or_insert_with(Default::default);
        def.queue_command(state, first);
        state.command.is_some()
    }

    pub(crate) fn command_blocks(&self, e: &Effect) -> bool {
        match e {
            Effect::StartAgent { issue, role, .. } => self.issues.get(issue).is_some_and(|i| {
                i.pending_command().is_some()
                    && match role {
                        Role::Author => !i.fixing_in_review(),
                        Role::Reviewer => i.active_review().is_none(),
                        _ => true,
                    }
            }),
            Effect::RequestFix { issue, .. } => self.issues.get(issue).is_some_and(|i| {
                i.pending_command().is_some()
                    && i.active_review().is_none()
                    && !i.fixing_in_review()
            }),
            Effect::StartReview { issue, .. } | Effect::Merge { issue } => self
                .issues
                .get(issue)
                .is_some_and(|i| i.pending_command().is_some() && i.active_review().is_none()),
            _ => false,
        }
    }

    #[cfg(any(test, feature = "fixture"))]
    pub fn run_commands(&mut self, at: u64, out: &mut Vec<Effect>) {
        self.run_commands_in(at, out, &mut crate::workflow::Pass::default());
    }

    pub(crate) fn run_commands_in(
        &mut self,
        at: u64,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let mut busy = BTreeSet::new();
        let mut waiting = Vec::new();
        let mut skip = Vec::new();
        let mut abandoned = Vec::new();
        for i in self.issues.values() {
            let Some(job) = i.pending_command() else {
                continue;
            };
            if matches!(
                i.stage,
                Stage::New | Stage::Done | Stage::Fixing { .. } | Stage::Working | Stage::Merging
            ) {
                abandoned.push(i.id.clone());
                continue;
            }
            if job.problem.is_some() {
                continue;
            }
            let key = (i.id.project.clone(), job.stage.clone());
            if job.step.is_some() {
                busy.insert(key);
                continue;
            }
            if pass
                .flow(self, &i.id)
                .is_some_and(|def| !def.control.allows(&job.stage))
                || i.selection.start.as_ref().is_some_and(|r| {
                    r.command.as_ref().is_some_and(|c| {
                        !i.command_matches(c, &r.stage) || !self.command_dependencies_met(i)
                    })
                })
                || self.move_blocked(i)
                || i.preparation.pending()
                || self.paused(i)
                || self.stopped_issues.contains_key(&i.id)
            {
                continue;
            }
            let head = if job.pre {
                None
            } else {
                let Some(head) = i.command_head() else {
                    continue;
                };
                if i.flow
                    .as_ref()
                    .and_then(|f| f.passed_commands.get(&job.stage))
                    == Some(head)
                {
                    skip.push((i.id.clone(), job.stage.clone()));
                    continue;
                }
                Some(head.clone())
            };
            let rank = i
                .group
                .as_ref()
                .and_then(|g| self.groups.get(g))
                .map(|g| self.rank(g, i));
            waiting.push((rank, i.id.clone(), key, head));
        }
        for id in abandoned {
            self.cancel_command(&id, at)
        }
        let advanced = !skip.is_empty();
        for (id, stage) in skip {
            self.issues
                .get_mut(&id)
                .unwrap()
                .flow
                .as_mut()
                .unwrap()
                .command = None;
            self.advance_stage(&id, &stage, out, pass.definition(self, &id));
            self.select_executions(&id, false, pass);
        }
        if advanced {
            self.settle_merge_checks_in(out, pass);
        }
        waiting.sort_unstable();
        for (_, id, key, head) in waiting {
            if !busy.insert(key) {
                continue;
            }
            let n = self.next_step_number(&id);
            let Some(i) = self.issues.get_mut(&id) else {
                continue;
            };
            let Some(job) = i.flow.as_mut().and_then(|f| f.command.as_mut()) else {
                continue;
            };
            job.head = head;
            job.step = Some(n);
            if i.selection
                .start
                .as_ref()
                .is_some_and(|r| r.command.is_some())
            {
                i.selection.start = None;
                pass.reopened(&id);
            }
            let stage = job.stage.clone();
            let on = job.run.on.clone();
            let phase = i.stage;
            self.select_executions(&id, false, pass);
            self.open_loop(&id, None, phase, StepStart::Unknown, at, pass);
            let record = self.steps.get_mut(&(id.clone(), n)).expect("command step");
            record.stage = stage;
            record.machine = on;
            out.push(Effect::RunStage { issue: id, step: n });
        }
        if advanced {
            self.run_commands_in(at, out, pass);
        }
    }

    pub(crate) fn cancel_command(&mut self, id: &IssueId, at: u64) {
        if let Some(job) = self
            .issues
            .get_mut(id)
            .and_then(|i| i.flow.as_mut())
            .and_then(|f| f.command.take())
            && let Some(n) = job.step
            && let Some(step) = self.steps.get_mut(&(id.clone(), n))
        {
            step.finish_loop(at, Some(StepResult::Stopped(())));
        }
    }

    pub(crate) fn finish_command(
        &mut self,
        id: &IssueId,
        n: u32,
        report: &Report,
        at: u64,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let Some(i) = self.issues.get(id) else { return };
        let Some(job) = i.pending_command() else {
            return;
        };
        if job.step != Some(n)
            || job.problem.is_some()
            || (!job.pre
                && (i.command_head() != job.head.as_ref()
                    || job.head.as_ref() != Some(&report.commit)))
        {
            return;
        }
        let Some(record) = self.steps.get(&(id.clone(), n)) else {
            return;
        };
        if !record.is_open() || record.stage != job.stage {
            return;
        }
        let name = job.stage.clone();
        let pre = job.pre;
        let round = i
            .flow
            .as_ref()
            .and_then(|f| f.stage_rounds.get(&name))
            .copied()
            .unwrap_or(1);
        let which = if report.check { "check" } else { "run" };
        let tail = crate::tests_changed::tail_lines(
            &report.tail,
            crate::tests_changed::RUN_TAIL_LINES,
            crate::tests_changed::RUN_TAIL_BYTES,
        );
        let text = format!(
            "{name} {which} at {}\nExit: {}\n{tail}",
            report.commit, report.exit
        );
        let key = self.command_result(
            id,
            &id.project,
            &report.commit,
            &format!("run-{name}-{n}"),
            text.clone(),
        );
        if let Some(note) = self.notes.get_mut(&key) {
            note.stage = Some(name.clone());
            note.round = Some(round);
            note.step = Some(n);
            note.at_ms = at;
        }
        let step = self.steps.get_mut(&(id.clone(), n)).expect("step");
        if let Some(details) = &mut step.by_loop {
            details.note = Some(key.clone());
        }
        let failure =
            (report.exit != 0).then(|| StepResult::Failed(format!("exit {}", report.exit)));
        step.finish_loop(at, failure);
        let def = pass.definition(self, id);
        let i = self.issues.get_mut(id).expect("issue");
        let f = i.flow.as_mut().expect("flow");
        if report.exit == 0 {
            f.command = None;
            if !pre {
                f.passed_commands
                    .insert(name.clone(), report.commit.clone());
            }
            f.stage_results.insert(
                name.clone(),
                crate::model::StageResult {
                    note_id: key,
                    generation: f.generation,
                    round,
                },
            );
            self.advance_stage(id, &name, out, def);
        } else {
            f.passed_commands.remove(&name);
            if def.revise_target(&name).is_none() {
                f.command.as_mut().expect("command").problem = Some(text);
                return;
            }
            f.command = None;
            let round = i.round.max(1);
            let sent = i.send_backs;
            let step = self.failed_again(id, round, "run stage", false);
            self.rewind_to_target(id, &name, round, vec![text], false, out, pass);
            let i = self.issues.get_mut(id).expect("issue");
            if i.send_backs == sent {
                Self::step_up(i, step, out);
            }
        }
    }

    pub fn stage_run_problems(&self) -> std::collections::BTreeMap<String, String> {
        self.issues
            .values()
            .filter_map(|i| {
                let job = i.pending_command()?;
                Some((
                    format!("run stage {} of {}", job.stage, i.id),
                    job.problem.clone()?,
                ))
            })
            .collect()
    }
}
