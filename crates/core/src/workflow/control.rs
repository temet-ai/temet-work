use crate::flow::{Flow, Kind};
use crate::ids::IssueId;
use crate::model::{Issue, Role, Stage, Step};
use crate::selection::Deferred;
use crate::view::{StageWord, StopState, Wait, WaitKind};
use crate::{Effect, World};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(crate) struct Control {
    pub(super) requested: Option<String>,
    manual: bool,
    milestone: Option<std::sync::Arc<HashSet<String>>>,
    stop: Option<(String, HashSet<String>)>,
}

impl Control {
    pub(crate) fn request(&mut self, name: &str) {
        self.requested = Some(name.to_owned());
    }

    pub(crate) fn until(&self) -> Option<&str> {
        self.stop.as_ref().map(|(name, _)| name.as_str())
    }

    fn outside(&self, stage: &str) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|(_, allowed)| !allowed.contains(stage))
    }

    pub(crate) fn allows(&self, stage: &str) -> bool {
        !self.beyond_milestone(stage) && self.continues(stage)
    }

    fn continues(&self, stage: &str) -> bool {
        self.requested.as_deref() == Some(stage) || (!self.manual && !self.outside(stage))
    }

    pub(crate) fn beyond_milestone(&self, stage: &str) -> bool {
        self.milestone
            .as_ref()
            .is_some_and(|stages| !stages.contains(stage))
    }

    fn wait(&self, stage: &str) -> Option<Wait> {
        if self.requested.as_deref() == Some(stage) {
            return None;
        }
        if let Some(until) = self.until()
            && self.outside(stage)
        {
            return Some(Wait {
                kind: WaitKind::WorkflowStop,
                words: format!("stopped at {until}"),
            });
        }
        self.manual.then(|| Wait {
            kind: WaitKind::WorkflowManual,
            words: format!("waits for a person to start {stage}"),
        })
    }
}

impl World {
    pub(crate) fn controlled(&self, id: &IssueId) -> bool {
        self.cutoff(id).is_some()
            || self
                .workflows
                .get(id)
                .is_some_and(|w| !w.runs || w.until.is_some())
    }

    pub(crate) fn workflow_control(
        &self,
        id: &IssueId,
        repo: &crate::ids::ProjectId,
        flow: &Flow,
        pinned: bool,
    ) -> Control {
        let mut control = self
            .workflows
            .get(id)
            .map(|w| self.control_for(id, flow, w))
            .unwrap_or_default();
        control.milestone = self.milestone_limit(id, repo, flow, pinned);
        control
    }

    pub(super) fn control_for(
        &self,
        id: &IssueId,
        flow: &Flow,
        w: &crate::model::IssueWorkflow,
    ) -> Control {
        let stop = w.until.as_ref().and_then(|name| {
            let selected = self.issues.get(id).map(|i| &i.selection);
            let target = flow.stage_by_name(name).or_else(|| {
                let node = selected?.stages.iter().find(|s| s.current == *name)?;
                flow.stage_by_name(&node.stage.name)
            })?;
            let mut allowed: HashSet<_> = flow
                .ancestors(&target.name)
                .into_iter()
                .map(str::to_owned)
                .collect();
            allowed.insert(target.name.clone());
            if let Some(selection) = selected {
                for node in &selection.stages {
                    if allowed.contains(&node.stage.name) {
                        allowed.insert(node.current.clone());
                    }
                }
            }
            Some((name.clone(), allowed))
        });
        Control {
            requested: self
                .issues
                .get(id)
                .and_then(|i| i.selection.start.as_ref())
                .filter(|s| s.discussion.is_none())
                .filter(|s| {
                    s.command.as_ref().is_none_or(|c| {
                        !matches!(c.input, crate::selection::CommandInput::Merged(_))
                            && flow
                                .stage_by_name(&s.stage)
                                .and_then(|stage| stage.run.as_ref())
                                == Some(&c.run)
                    })
                })
                .map(|s| s.stage.clone()),
            milestone: None,
            manual: !w.runs,
            stop,
        }
    }

    pub(crate) fn stop_state(&self, i: &Issue, flow: &Flow) -> StopState {
        let policy = &flow.control;
        let Some(target) = policy.until() else {
            return StopState::None;
        };
        let target = i
            .selection
            .stages
            .iter()
            .find(|s| s.current == target)
            .map_or(target, |s| s.stage.name.as_str());
        let mut done = false;
        for step in self.steps_on(&i.id) {
            if policy.outside(&step.stage) {
                return StopState::Past;
            }
            if step.stage == target && step.by_loop.is_none() {
                done = matches!(
                    step.result,
                    Some(crate::model::StepResult::Done(_) | crate::model::StepResult::Note(_))
                );
            }
            if i.flow
                .as_ref()
                .and_then(|state| state.step_rewinds.get(&step.step))
                .is_some_and(|targets| targets.iter().any(|stage| !policy.outside(stage)))
            {
                done = false;
            }
        }
        if i.selection
            .stages
            .iter()
            .any(|s| policy.outside(&s.current))
        {
            return StopState::Past;
        }
        if let Some(state) = &i.flow {
            let skips = i.finding().is_some();
            if state
                .completed
                .iter()
                .any(|s| policy.outside(s) && !(skips && state.skipped_current(s)))
            {
                return StopState::Past;
            }
            if state.stage_rounds.contains_key(target) || state.completed.contains(target) {
                done = state.completed.contains(target);
            }
        }
        if !i.merged.is_empty()
            && let Some(merge) = flow.merge_stage()
        {
            if policy.outside(&merge.name) {
                return StopState::Past;
            }
            done |= merge.name == target;
        }
        for project in &i.after_merge {
            if let Some(p) = self.projects.get(project) {
                for (stage, completed) in p.after_merge.executions(&i.id) {
                    if policy.outside(stage) {
                        return StopState::Past;
                    }
                    done |= completed && target == stage;
                }
            }
        }
        if done {
            StopState::At
        } else {
            StopState::Going
        }
    }
}

impl Flow {
    pub(crate) fn first_name(&self) -> &str {
        self.stages
            .first()
            .map_or_else(|| self.stage_name(StageWord::Refining), |s| &s.name)
    }

    pub(crate) fn review_name<'a>(&'a self, i: &'a Issue) -> &'a str {
        i.active_review()
            .map_or_else(|| self.stage_name(StageWord::InReview), |r| &r.stage)
    }

    pub(crate) fn next_name<'a>(&'a self, i: &'a Issue) -> &'a str {
        if let Some(crate::stage_check::Job {
            action: crate::stage_check::Action::Check { stage, .. },
            ..
        }) = i.preparing()
        {
            return stage;
        }
        if let Some(job) = i.pending_command() {
            return &job.stage;
        }
        match i.stage {
            Stage::New => self.first_name(),
            Stage::Refining => i
                .flow
                .as_ref()
                .filter(|f| !f.stage.is_empty())
                .map_or_else(|| self.stage_name(StageWord::Refining), |f| &f.stage),
            Stage::InReview { .. } if i.fixing_in_review() => self.stage_name(StageWord::Working),
            Stage::Ready | Stage::Working | Stage::Fixing { .. } => {
                self.stage_name(StageWord::Working)
            }
            Stage::InReview { .. } | Stage::Arbitration { .. } if !i.review_ok => {
                self.review_name(i)
            }
            _ => self.stage_name(StageWord::Merging),
        }
    }

    pub(crate) fn due_after<'a>(
        &'a self,
        completed: &BTreeSet<String>,
    ) -> impl Iterator<Item = &'a crate::flow::Stage> {
        self.stages.iter().filter(move |s| {
            !completed.contains(&s.name) && s.after.iter().all(|p| completed.contains(p))
        })
    }

    fn role_allowed(&self, i: &Issue, role: Role) -> bool {
        let name = match role {
            Role::Refiner => self.stage_name(StageWord::Refining),
            Role::Author => self.stage_name(StageWord::Working),
            Role::Reviewer | Role::Arbiter if i.active_review().is_some() => {
                return i.active_reviews().any(|r| {
                    r.arbitrating == (role == Role::Arbiter) && self.control.allows(&r.stage)
                });
            }
            Role::Reviewer | Role::Arbiter => self.review_name(i),
            _ => return true,
        };
        self.control.allows(name)
    }
}

type Inherited = (crate::ids::ProjectId, bool, Option<String>, Option<String>);

#[derive(Default)]
pub(crate) struct Pass {
    issues: HashMap<IssueId, Flow>,
    pub(crate) queues: BTreeSet<crate::ids::ProjectId>,
    inherited: HashMap<Inherited, Flow>,
}

impl Pass {
    pub(crate) fn flow(&mut self, w: &World, id: &IssueId) -> Option<&Flow> {
        w.controlled(id).then(|| self.definition(w, id))
    }

    pub(crate) fn reopened(&mut self, id: &IssueId) {
        self.issues.remove(id);
    }

    pub(crate) fn definition(&mut self, w: &World, id: &IssueId) -> &Flow {
        self.resolve_with(w, id, || w.issue_flow(id))
    }

    pub(crate) fn resolve_with(
        &mut self,
        w: &World,
        id: &IssueId,
        resolve: impl FnOnce() -> Flow,
    ) -> &Flow {
        let row = w.workflows.get(id);
        if row.is_none_or(|r| r.stages.is_none())
            && w.issues
                .get(id)
                .is_none_or(|i| i.selection.stages.is_empty() && i.selection.start.is_none())
        {
            let key = (
                id.project.clone(),
                row.is_none_or(|r| r.runs),
                row.and_then(|r| r.until.clone()),
                w.cutoff(id).map(str::to_owned),
            );
            return self.inherited.entry(key).or_insert_with(resolve);
        }
        self.issues.entry(id.clone()).or_insert_with(resolve)
    }

    pub(crate) fn author_allowed(&mut self, w: &World, i: &Issue) -> bool {
        i.selection.deferred.is_none()
            && self
                .flow(w, &i.id)
                .is_none_or(|f| f.role_allowed(i, Role::Author))
    }

    pub(crate) fn blocked(&mut self, w: &World, i: &Issue) -> bool {
        i.selection.deferred.is_some() || self.flow(w, &i.id).is_some_and(|def| def.blocks_next(i))
    }

    pub(crate) fn permits(&mut self, w: &World, effect: &Effect) -> bool {
        let id = match effect {
            Effect::StartAgent { issue, .. }
            | Effect::RequestFix { issue, .. }
            | Effect::Prepare { issue, .. }
            | Effect::ReadIssueBranches { issue, .. }
            | Effect::StartReview { issue, .. }
            | Effect::RunBugTest { issue, .. }
            | Effect::PrepareReview { issue, .. }
            | Effect::Merge { issue }
            | Effect::RunMergeCheck { issue, .. }
            | Effect::RunStage { issue, .. } => issue,
            Effect::CloseFinding { issue } => {
                return w
                    .issues
                    .get(issue)
                    .is_some_and(|i| w.close_owed(i).is_some());
            }
            _ => return true,
        };
        let Some(i) = w.issues.get(id) else {
            return true;
        };
        if i.selection.deferred.is_some() || w.move_blocked(i) {
            return false;
        }
        if !w.request_permits(i, effect) {
            return false;
        }
        let Some(def) = self.flow(w, id) else {
            return true;
        };
        match effect {
            Effect::StartAgent {
                role: Role::Arbiter,
                ..
            } if i.open_question().is_some() => def.control.allows(
                w.launch_stage(id, Role::Arbiter)
                    .as_deref()
                    .unwrap_or_else(|| def.next_name(i)),
            ),
            Effect::StartAgent { role, .. } => def.role_allowed(i, *role),
            Effect::RequestFix { .. } if i.stage == Stage::Refining => {
                def.role_allowed(i, Role::Refiner)
            }
            Effect::RequestFix { .. }
            | Effect::ReadIssueBranches { .. }
            | Effect::Prepare { .. } => def.role_allowed(i, Role::Author),
            Effect::StartReview { .. } | Effect::RunBugTest { .. } => {
                def.role_allowed(i, Role::Reviewer)
            }
            Effect::Merge { .. } | Effect::RunMergeCheck { .. } => {
                let stage = def.stage_name(StageWord::Merging);
                if i.merged.is_empty() {
                    def.control.allows(stage)
                } else {
                    def.control.continues(stage)
                }
            }
            Effect::RunStage { .. } => i
                .pending_command()
                .is_some_and(|job| job.step.is_some() || def.control.allows(&job.stage)),
            Effect::PrepareReview { .. } => {
                i.selection
                    .start
                    .as_ref()
                    .is_some_and(|r| (r.review() || r.merge()) && def.control.allows(&r.stage))
                    || def.control.allows(def.next_name(i))
            }
            _ => true,
        }
    }
}

impl Flow {
    pub(crate) fn blocked_after_author<'a>(&'a self, i: &Issue) -> Option<&'a str> {
        if !self.control.manual && self.control.stop.is_none() && self.control.milestone.is_none() {
            return None;
        }
        if !i.review_waived
            && let Some(author) = self.stage_of(Step::Author)
        {
            let mut completed: BTreeSet<_> = self
                .ancestors(&author.name)
                .into_iter()
                .map(str::to_owned)
                .collect();
            completed.insert(author.name.clone());
            if let Some(first) = self
                .due_after(&completed)
                .find(|s| matches!(s.kind, Kind::Run | Kind::Review | Kind::Merge))
            {
                if self.due_after(&completed).any(|s| {
                    matches!(s.kind, Kind::Run | Kind::Review | Kind::Merge)
                        && self.control.allows(&s.name)
                }) {
                    return None;
                }
                return Some(&first.name);
            }
        }
        let name = self.stage_name(if i.review_waived {
            StageWord::Merging
        } else {
            StageWord::InReview
        });
        (!self.control.allows(name)).then_some(name)
    }

    pub(crate) fn blocks_next(&self, i: &Issue) -> bool {
        let stage = self.next_name(i);
        if !i.merged.is_empty() && i.stage == Stage::Merging {
            !self.control.continues(stage)
        } else {
            !self.control.allows(stage)
        }
    }

    pub(super) fn pending_name<'a>(&'a self, i: &'a Issue, deferred: &Deferred) -> Option<&'a str> {
        match deferred {
            Deferred::Advance { .. } => {
                let state = i.flow.as_ref()?;
                self.due_after(&state.completed)
                    .next()
                    .map(|s| s.name.as_str())
            }
            Deferred::Submit { .. } => self.blocked_after_author(i),
            Deferred::Revise { from, .. } => self.revise_target(from).map(|s| s.name.as_str()),
            Deferred::Resume(Stage::InReview { .. }) if i.checks_ok == Some(false) => {
                Some(self.stage_name(StageWord::Working))
            }
            Deferred::Resume(Stage::Merging) => Some(self.stage_name(StageWord::Merging)),
            Deferred::Resume(Stage::Arbitration { .. } | Stage::InReview { .. }) => {
                Some(self.review_name(i))
            }
            Deferred::Resume(Stage::Refining) => Some(self.stage_name(StageWord::Refining)),
            Deferred::Resume(_) => Some(self.stage_name(StageWord::Working)),
        }
    }
}

impl Issue {
    pub(crate) fn defer(&mut self, due: Deferred) {
        self.selection.deferred = Some(Box::new(due));
        self.stage = Stage::Ready;
    }
}

impl World {
    pub(crate) fn waits_at_cutoff(&self, i: &Issue, flow: &Flow) -> bool {
        if !i.after_merge.is_empty() {
            return i.after_merge.iter().any(|project| {
                self.projects
                    .get(project)
                    .and_then(|p| p.after_merge.waiting_stage(&i.id))
                    .is_some_and(|stage| {
                        self.workflow_control(
                            &i.id,
                            project,
                            &self.latest_flow(&i.id, project),
                            false,
                        )
                        .beyond_milestone(stage)
                    })
            });
        }
        if let Some(due) = &i.selection.deferred {
            return flow
                .pending_name(i, due)
                .is_some_and(|stage| flow.control.beyond_milestone(stage));
        }
        flow.control.beyond_milestone(flow.next_name(i))
            || i.flow.as_ref().is_some_and(|state| {
                flow.due_after(&state.completed)
                    .any(|s| flow.control.beyond_milestone(&s.name))
            })
    }

    pub(crate) fn workflow_waits(&self, i: &Issue, flow: &Flow, out: &mut Vec<Wait>) {
        if !self.controlled(&i.id) || i.selection.closing.is_some() {
            return;
        }
        let mut add = |name: &str| {
            if let Some(wait) = flow.control.wait(name)
                && !out.contains(&wait)
            {
                out.push(wait);
            }
        };
        if !i.after_merge.is_empty() {
            for project in &i.after_merge {
                if let Some(next) = self
                    .projects
                    .get(project)
                    .and_then(|p| p.after_merge.waiting_stage(&i.id))
                {
                    add(next);
                }
            }
        } else if let Some(deferred) = &i.selection.deferred {
            if let Some(name) = flow.pending_name(i, deferred) {
                add(name);
            }
        } else {
            if i.pending_command().is_none_or(|job| job.step.is_none()) {
                add(flow.next_name(i));
            }
            for review in i.active_reviews() {
                add(&review.stage);
            }
            if let Some(state) = &i.flow {
                for s in flow
                    .due_after(&state.completed)
                    .filter(|s| matches!(s.kind, Kind::Review | Kind::Run))
                {
                    if !state.reviews().any(|r| r.stage == s.name) {
                        add(&s.name);
                    }
                }
            }
        }
    }

    pub(crate) fn recheck_member(&mut self, id: &IssueId, out: &mut Vec<Effect>, pass: &mut Pass) {
        let i = &self.issues[id];
        if matches!(i.stage, Stage::New | Stage::Done)
            || self.paused(i)
            || self.stopped_by(id).is_some()
        {
            return;
        }
        if !i.after_merge.is_empty() {
            self.release_after_merge(id, out, pass);
            return;
        }
        self.resume_workflow(id, out, pass);
        self.select_executions(id, false, pass);
    }

    pub(crate) fn resume_workflow(&mut self, id: &IssueId, out: &mut Vec<Effect>, pass: &mut Pass) {
        self.release_after_merge(id, out, pass);
        let Some(item) = self.issues.get(id) else {
            return;
        };
        if item.selection.deferred.is_none() {
            self.refresh_pending(id, out, pass);
            self.resume_checks(id, out, pass);
            return;
        }
        if item.stage != Stage::Ready {
            return;
        }
        let flow = pass.definition(self, id);
        let item = self.issues.get_mut(id).unwrap();
        let due = item.selection.deferred.take().unwrap();
        if !matches!(*due, Deferred::Advance { .. })
            && !item
                .selection
                .start
                .as_ref()
                .is_some_and(|r| r.review() && matches!(*due, Deferred::Resume(_)))
            && flow
                .pending_name(item, &due)
                .is_some_and(|s| !flow.control.allows(s))
        {
            item.selection.deferred = Some(due);
            return;
        }
        match *due {
            Deferred::Advance { last, phase } => {
                item.stage = phase;
                self.advance_stage(id, &last, out, flow);
                self.resume_checks(id, out, pass);
            }
            Deferred::Submit { phase, tests } => {
                item.stage = phase;
                let reviewed = !flow.has(Step::Author) || flow.has(Step::Review);
                Self::enter_ready(item, id, flow, reviewed, &tests, out);
                item.preparation.admit_checks(flow);
                self.offer_stage_job(id, out);
            }
            Deferred::Revise { from, round, waive } => {
                let points = std::mem::take(&mut item.fix);
                self.rewind_to_target(id, &from, round, points, waive, out, pass);
            }
            Deferred::Resume(phase) => {
                item.stage = phase;
                match phase {
                    Stage::Merging if !self.person_merges(id) => {
                        out.push(Effect::Merge { issue: id.clone() })
                    }
                    Stage::Fixing { .. } | Stage::InReview { .. } => out.push(Effect::RequestFix {
                        issue: id.clone(),
                        points: self.issues[id].fix.clone(),
                    }),
                    _ => {}
                }
            }
        }
    }
}

impl World {
    pub(crate) fn defer_transition(
        &mut self,
        id: &IssueId,
        event: &crate::Event,
        effects: &[Effect],
        pass: &mut Pass,
    ) {
        let Some(i) = self.issues.get(id) else { return };
        if matches!(i.stage, Stage::New | Stage::Done) {
            if i.selection.deferred.is_some() {
                self.issues.get_mut(id).unwrap().selection.deferred = None;
            }
            return;
        }
        if i.selection.deferred.is_some() || i.selection.closing.is_some() || !i.merged.is_empty() {
            return;
        }
        if matches!(
            event,
            crate::Event::WorkflowSet { .. } | crate::Event::WorkflowRenamed { .. }
        ) {
            return;
        }
        if (matches!(i.stage, Stage::Fixing { .. }) || i.fixing_in_review())
            && !effects
                .iter()
                .any(|e| matches!(e, Effect::RequestFix { issue, .. } if issue == id))
        {
            return;
        }
        let Some(flow) = pass.flow(self, id) else {
            return;
        };
        if i.fixing_in_review() && !flow.role_allowed(i, Role::Author) {
            let phase = i.stage;
            self.issues
                .get_mut(id)
                .unwrap()
                .defer(Deferred::Resume(phase));
            return;
        }
        if matches!(i.stage, Stage::Arbitration { .. })
            && let Some(request) = i.review_request()
            && let Some(review) = i.review_for(Some(&request.stage))
            && review.generation == request.execution
            && review.round == request.round
            && flow.control.allows(&request.stage)
        {
            return;
        }
        if !flow.blocks_next(i) {
            return;
        }
        if matches!(
            i.stage,
            Stage::Merging | Stage::Fixing { .. } | Stage::Arbitration { .. }
        ) && i.selection.merge_execution == 0
        {
            let phase = i.stage;
            self.issues
                .get_mut(id)
                .unwrap()
                .defer(Deferred::Resume(phase));
        }
    }
}
