//! The steps of agents and merges, kept with the issue's client steps.

use crate::flow::Flow;
use crate::ids::{AgentId, IssueId, MachineId};
use crate::model::{
    AgentState, DecisionKind, IssueStep, LoopStep, NoteKind, Role, Stage, Step, StepKind,
    StepResult, StepStart,
};
use crate::runs::{self, RunVerdict};
use crate::{Event, Stream, Verdict, World};

impl LoopStep {
    pub(crate) fn step(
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
    pub(crate) fn finish_loop(&mut self, at: u64, result: Option<StepResult>) {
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

impl World {
    pub(crate) fn agent_step(&self, issue: &IssueId, agent: &AgentId) -> Option<u32> {
        self.steps_on(issue)
            .rev()
            .find(|s| {
                s.is_open() && s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(agent)
            })
            .map(|s| s.step)
    }

    fn agent_step_mut(&mut self, agent: &AgentId) -> Option<&mut IssueStep> {
        let issue = self.agents.get(agent)?.issue.as_ref()?;
        let number = self.agent_step(issue, agent)?;
        self.steps.get_mut(&(issue.clone(), number))
    }

    pub(crate) fn end_agent_step(&mut self, agent: &AgentId, lost: bool, at: u64) {
        let result = if self.person_stops.contains_key(agent) {
            Some(StepResult::Stopped(()))
        } else if lost {
            Some(StepResult::Lost(()))
        } else if let Some(AgentState::Errored { line, .. }) =
            self.agents.get(agent).map(|a| &a.state)
        {
            Some(StepResult::Failed(line.clone()))
        } else {
            None
        };
        if let Some(step) = self.agent_step_mut(agent) {
            step.finish_loop(at, result);
        }
    }

    pub(crate) fn open_loop(
        &mut self,
        issue: &IssueId,
        agent: Option<AgentId>,
        phase: Stage,
        start: StepStart,
        at: u64,
        pass: &mut crate::workflow::Pass,
    ) {
        let a = agent.as_ref().and_then(|id| self.agents.get(id));
        let record = LoopStep {
            stale: false,
            prompts: Vec::new(),
            checks: None,
            role: a.map(|a| a.role),
            agent: agent.clone(),
            phase,
            round: runs::round_of(phase),
            verdict: None,
            start,
            note: None,
            not_started: false,
        };
        let n = self.next_step_number(issue);
        let machine = self.step_machine(issue);
        let mut step = record.step(issue, pass.definition(self, issue), machine, n, at);
        if let Some(a) = a {
            step.machine = a.machine.clone();
            step.runtime.clone_from(&a.runtime);
            step.model.clone_from(&a.model);
            step.effort.clone_from(&a.effort);
            step.session.clone_from(&a.session_id);
            step.brief.clone_from(&a.brief);
            step.base.clone_from(&a.base);
            step.issue_text.clone_from(&a.issue_text);
            if let Some(stage) = &a.stage {
                step.stage = stage.clone();
            }
            step.seat.clone_from(&a.seat);
        }
        self.steps.insert((issue.clone(), n), step);
    }

    fn start_agent_step(
        &mut self,
        issue: &IssueId,
        agent: &AgentId,
        role: Role,
        start: StepStart,
        at: u64,
        pass: &mut crate::workflow::Pass,
    ) {
        let i = self.issues.get(issue);
        let fixing =
            i.is_some_and(|i| matches!(i.stage, Stage::Fixing { .. }) || i.fixing_in_review());
        let round = i.map_or(1, |i| {
            i.review_for(self.agents[agent].stage.as_deref())
                .map_or(i.round.max(1), |r| r.round)
        });
        let Some(phase) = runs::stage_of(role, fixing, round) else {
            return;
        };
        let agent_seat = self.agents[agent].seat.clone();
        if !self.agents[agent].called {
            for (_, step) in self
                .steps
                .range_mut((issue.clone(), 0)..=(issue.clone(), u32::MAX))
            {
                if step.is_open()
                    && self.agents[agent]
                        .stage
                        .as_ref()
                        .is_none_or(|s| *s == step.stage)
                    && (agent_seat.is_none() || step.seat == agent_seat)
                    && step
                        .by_loop
                        .as_ref()
                        .is_some_and(|l| l.role == Some(role) && l.agent.as_ref() != Some(agent))
                {
                    step.finish_loop(at, Some(StepResult::Replaced(agent.clone())));
                }
            }
        }
        self.open_loop(issue, Some(agent.clone()), phase, start, at, pass);
    }

    fn continue_loop(
        &mut self,
        issue: &IssueId,
        role: Role,
        phase: Stage,
        at: u64,
        pass: &mut crate::workflow::Pass,
    ) {
        if let Some(a) = self.running(issue, role).filter(|a| !self.replaced(a)) {
            self.continue_agent(issue, a.id.clone(), phase, at, pass);
        }
    }

    /// Opens the next step of each running reviewer whose review is offered now
    /// and whose seat has no verdict on it.
    fn continue_reviewers(&mut self, issue: &IssueId, at: u64, pass: &mut crate::workflow::Pass) {
        let Some(i) = self.issues.get(issue).filter(|i| self.review_due(i)) else {
            return;
        };
        let due: Vec<_> = self
            .agents
            .values()
            .filter(|a| {
                a.role == Role::Reviewer
                    && a.works_on(issue)
                    && !self.before_move(a)
                    && self.agent_is_active_for_stage(a, i)
                    && !self.replaced(a)
            })
            .filter_map(|a| {
                let review = i.review_for(a.stage.as_deref());
                let decided = review
                    .zip(a.seat.as_deref())
                    .is_some_and(|(r, seat)| r.seat_done(seat));
                let round = review.map_or(i.round, |r| r.round);
                (!decided).then(|| (a.id.clone(), Stage::InReview { round }))
            })
            .collect();
        for (agent, phase) in due {
            self.continue_agent(issue, agent, phase, at, pass);
        }
    }

    fn continue_agent(
        &mut self,
        issue: &IssueId,
        agent: AgentId,
        phase: Stage,
        at: u64,
        pass: &mut crate::workflow::Pass,
    ) {
        if let Some(step) = self.agent_step_mut(&agent) {
            if step.by_loop.as_ref().is_some_and(|l| l.phase == phase) {
                return;
            }
            step.finish_loop(at, None);
        }
        self.open_loop(issue, Some(agent), phase, StepStart::Continued, at, pass);
    }

    fn close_role(&mut self, issue: &IssueId, role: Option<Role>, at: u64) {
        for (_, step) in self
            .steps
            .range_mut((issue.clone(), 0)..=(issue.clone(), u32::MAX))
        {
            if step.by_loop.as_ref().is_some_and(|l| l.role == role) {
                step.finish_loop(at, None);
            }
        }
    }

    fn verdict(
        &mut self,
        issue: &IssueId,
        at: u64,
        verdict: RunVerdict,
        failed: Option<&[usize]>,
        matches: impl Fn(&LoopStep) -> bool,
    ) {
        if let Some((_, step)) = self
            .steps
            .range_mut((issue.clone(), 0)..=(issue.clone(), u32::MAX))
            .rev()
            .find(|(_, step)| {
                step.by_loop
                    .as_ref()
                    .is_some_and(|l| l.verdict.is_none() && matches(l))
            })
            && let Some(l) = &mut step.by_loop
        {
            l.verdict = Some(verdict);
            l.checks = failed.map(<[usize]>::to_vec);
            step.finish_loop(at, None);
        }
    }

    pub(crate) fn stage_before(&self, event: &Event) -> Option<(IssueId, Stage)> {
        let issue = match event {
            Event::IssueSynced { issue, .. } => issue.clone(),
            Event::AgentChanged { .. } | Event::AgentUsed { .. } => return None,
            _ => match self.stream(event) {
                Stream::Issue(id) => id,
                _ => return None,
            },
        };
        let previous = self.issues.get(&issue)?.stage;
        Some((issue, previous))
    }

    pub(crate) fn loop_steps(
        &mut self,
        at: u64,
        event: &Event,
        before: Option<(IssueId, Stage)>,
        pass: &mut crate::workflow::Pass,
    ) {
        match event {
            Event::AgentStarted {
                issue: Some(issue),
                role,
                agent,
                fresh,
                ..
            } => {
                self.start_agent_step(
                    issue,
                    agent,
                    *role,
                    fresh.map_or(StepStart::Unknown, StepStart::Fresh),
                    at,
                    pass,
                );
            }
            Event::PromptRecorded {
                agent,
                issue,
                receipt,
            } => {
                if let Some(step) = self.agent_step_mut(agent)
                    && step.issue == *issue
                    && let Some(l) = step.by_loop.as_mut()
                    && !l.prompts.contains(receipt)
                {
                    l.prompts.push(*receipt.clone());
                    step.version += 1;
                }
            }
            Event::PromptDelivered { agent } => {
                if let Some(step) = self.agent_step_mut(agent)
                    && let Some(l) = step.by_loop.as_mut()
                    && let Some(receipt) = l.prompts.last_mut().filter(|p| !p.delivered)
                {
                    if matches!(l.start, StepStart::Resumed { .. }) {
                        let Some(parts) = receipt.alternative.take() else {
                            return;
                        };
                        receipt.parts = parts;
                    }
                    receipt.alternative = None;
                    receipt.delivered = true;
                    step.version += 1;
                }
            }
            Event::AgentStage {
                agent, stage, seat, ..
            } => {
                if let Some(step) = self.agent_step_mut(agent) {
                    step.stage = stage.clone();
                    step.seat.clone_from(seat);
                    step.version += 1;
                }
            }
            Event::SeatReviewRecorded {
                issue,
                round,
                agent,
                verdict,
                failed,
                ..
            } => {
                let decided = match verdict {
                    crate::event::Verdict::Approve => RunVerdict::Approve,
                    crate::event::Verdict::Block { .. } => RunVerdict::Revise,
                };
                self.verdict(issue, at, decided, Some(failed), |l| {
                    l.role == Some(Role::Reviewer)
                        && l.round == *round
                        && (agent.is_none() || l.agent.as_ref() == agent.as_ref())
                });
            }
            Event::SessionResumed {
                agent,
                from,
                session_id,
            } => {
                if let Some(step) = self.agent_step_mut(agent)
                    && let Some(l) = &mut step.by_loop
                {
                    step.session = Some(session_id.clone());
                    l.start = StepStart::Resumed {
                        from: from.clone(),
                        session: session_id.clone(),
                    };
                    step.version += 1;
                }
            }
            Event::SessionNotResumed { agent, from, why } => {
                if let Some(step) = self.agent_step_mut(agent)
                    && let Some(l) = &mut step.by_loop
                {
                    l.start = StepStart::NotResumed {
                        from: from.clone(),
                        why: why.clone(),
                    };
                    step.version += 1;
                }
            }
            Event::SessionFound { agent, session_id } => {
                if let Some(issue) = self.agents.get(agent).and_then(|a| a.issue.as_ref()) {
                    for (_, step) in self
                        .steps
                        .range_mut((issue.clone(), 0)..=(issue.clone(), u32::MAX))
                    {
                        if step.session.is_none()
                            && step.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(agent)
                        {
                            step.session = Some(session_id.clone());
                            step.version += 1;
                        }
                    }
                }
            }
            Event::NoteWritten { note } => {
                if note.kind == NoteKind::Result
                    && self
                        .notes
                        .get(&note.id)
                        .is_some_and(|kept| kept.at == self.applied)
                    && let Some(agent) = &note.by
                    && let Some(step) = self.agent_step_mut(agent)
                    && step.issue == note.issue
                    && note.step.is_none_or(|n| n == step.step)
                    && let Some(l) = &mut step.by_loop
                {
                    l.note = Some(note.id.clone());
                    step.version += 1;
                }
            }
            Event::AgentNotStarted { agent, why } => {
                if let Some(step) = self.agent_step_mut(agent)
                    && let Some(l) = &mut step.by_loop
                {
                    l.not_started = true;
                    step.finish_loop(at, Some(StepResult::Failed(why.clone())));
                }
            }
            Event::Assigned { agent, issue, from }
                if self
                    .agents
                    .get(agent)
                    .is_some_and(|a| a.assigned_at == Some(self.applied)) =>
            {
                if let Some(n) = self.agent_step(from, agent)
                    && let Some(step) = self.steps.get_mut(&(from.clone(), n))
                {
                    step.finish_loop(at, None);
                }
                self.start_agent_step(
                    issue,
                    agent,
                    self.agents[agent].role,
                    StepStart::Continued,
                    at,
                    pass,
                );
            }
            _ => {}
        }
        let Some((issue, previous)) = before else {
            return;
        };
        let Some(i) = self.issues.get(&issue) else {
            return;
        };
        let stage = i.stage;
        match event {
            Event::StageMoved { change, .. } => self.stop_displaced_steps(&issue, change, at),
            Event::PullRequestReady { .. } | Event::Moved { .. } => {
                self.close_role(&issue, Some(Role::Author), at)
            }
            Event::ReviewFinished {
                round,
                verdict,
                failed,
                ..
            } if previous == (Stage::InReview { round: *round }) => {
                let verdict = match verdict {
                    Verdict::Approve => RunVerdict::Approve,
                    Verdict::Block { .. } => RunVerdict::Revise,
                };
                self.verdict(&issue, at, verdict, failed.as_deref(), |l| {
                    l.role == Some(Role::Reviewer) && l.round == *round
                });
            }
            Event::DecisionMade { decision } => {
                if let DecisionKind::Ruling { approve } = decision.kind {
                    self.verdict(
                        &issue,
                        at,
                        if approve {
                            RunVerdict::Approve
                        } else {
                            RunVerdict::Fix
                        },
                        None,
                        |l| l.agent.as_ref() == Some(&decision.by),
                    );
                }
            }
            Event::ChecksFinished { passed: false, .. } if i.fixing_in_review() => {
                self.continue_loop(
                    &issue,
                    Role::Author,
                    Stage::Fixing { round: i.round },
                    at,
                    pass,
                );
            }
            Event::ChecksFinished { passed: true, .. }
                if matches!(previous, Stage::InReview { .. }) =>
            {
                self.close_role(&issue, Some(Role::Author), at);
            }
            _ => {}
        }
        if matches!(
            event,
            Event::PullRequestReady { .. }
                | Event::PullHead { .. }
                | Event::ReviewWorkFinished { .. }
                | Event::BugTestRan { .. }
                | Event::ChecksFinished { passed: true, .. }
        ) {
            self.continue_reviewers(&issue, at, pass);
        }
        if previous != stage {
            if previous == Stage::Merging {
                self.close_role(&issue, None, at);
            }
            match stage {
                Stage::Fixing { .. } => self.continue_loop(&issue, Role::Author, stage, at, pass),
                Stage::Merging => self.open_loop(&issue, None, stage, StepStart::Merge, at, pass),
                _ => {}
            }
        }
    }
}

impl World {
    /// Issues this daemon keeps whose earlier agents still lack steps.
    pub fn unfolded_issues(&self) -> Vec<IssueId> {
        let mut missing: std::collections::BTreeSet<_> = self
            .issues
            .values()
            .filter(|i| {
                i.started_by.is_some()
                    && self.keeps_steps(&i.id)
                    && !self.steps_on(&i.id).any(|s| s.by_loop.is_some())
            })
            .map(|i| i.id.clone())
            .collect();
        for a in self.agents.values() {
            if let Some(issue) = &a.issue
                && a.discussion.is_none()
                && runs::stage_of(a.role, false, 1).is_some()
                && a.moved_from.is_none()
                && self.keeps_steps(issue)
                && !self
                    .steps_on(issue)
                    .any(|s| s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(&a.id))
            {
                missing.insert(issue.clone());
            }
        }
        missing.into_iter().collect()
    }

    /// The issue's steps after appending earlier work to the numbers already in use.
    pub fn folded_steps(&self, issue: IssueId, fold: runs::Fold) -> Event {
        let mut steps: Vec<_> = self.steps_on(&issue).cloned().collect();
        let existing: std::collections::BTreeSet<_> = steps
            .iter()
            .filter_map(|s| s.by_loop.as_ref().map(|l| l.agent.clone()))
            .collect();
        let mut next = self.next_step_number(&issue);
        for mut step in fold.steps(&issue, &self.issue_flow(&issue)) {
            if let Some(l) = &step.by_loop
                && !existing.contains(&l.agent)
            {
                step.step = next;
                steps.push(step);
                next += 1;
            }
        }
        Event::StepsFolded { issue, steps }
    }
}
