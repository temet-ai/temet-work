//! The graph an issue runs, with started executions kept through their round.

use crate::World;
use crate::flow::{Flow, Kind, Run, Stage};
use crate::ids::{IssueId, ProjectId};
use crate::model::{AgentState, Issue, Role, Stage as Phase, Step, WorkflowStages};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) start: Option<StageStart>,
    #[serde(default, skip_serializing_if = "zero")]
    pub(crate) requests: u64,
    #[serde(default, skip_serializing_if = "zero")]
    pub(crate) fixes: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub readiness: BTreeMap<ProjectId, crate::workflow::PullReadiness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) failed_check: Option<(ProjectId, String, String)>,
    pub stages: Vec<Selected>,
    pub merges: BTreeMap<ProjectId, Merge>,
    pub merge_execution: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued: Option<crate::model::MergeAttempt>,
    /// The close of the issue with its plan's finding, once admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closing: Option<crate::finding::Closing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) deferred: Option<Box<Deferred>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Deferred {
    Advance {
        last: String,
        phase: Phase,
    },
    Submit {
        phase: Phase,
        tests: Option<crate::tests_changed::ReadyTests>,
    },
    Revise {
        from: String,
        round: u8,
        waive: bool,
    },
    Resume(Phase),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selected {
    pub stage: Stage,
    pub current: String,
    pub revision: Option<u64>,
    pub round: u8,
    pub execution: u32,
    pub inputs: BTreeMap<ProjectId, Inputs>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inputs {
    pub local: Option<Stage>,
    pub agents: BTreeMap<String, String>,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Merge {
    pub check: Option<Run>,
    pub commands: Vec<Run>,
}

fn zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageStart {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussion: Option<crate::ids::AgentId>,
    pub stage: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Box<CommandStart>>,
    pub round: u8,
    pub execution: u32,
    pub fix: u64,
    pub recipient: Option<crate::ids::AgentId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seats: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<ProjectId, (String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandStart {
    pub request: u64,
    pub project: ProjectId,
    pub run: Run,
    pub input: CommandInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CommandInput {
    DefaultBranch,
    Head(String),
    Merged(String),
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.readiness.is_empty()
            && self.failed_check.is_none()
            && self.start.is_none()
            && self.closing.is_none()
            && self.requests == 0
            && self.fixes == 0
            && !self.has_execution()
    }

    pub(crate) fn has_execution(&self) -> bool {
        !(self.stages.is_empty() && self.merge_execution == 0 && self.deferred.is_none())
    }

    pub fn get(&self, name: &str) -> Option<&Selected> {
        self.stages.iter().find(|s| s.stage.name == name)
    }

    pub(crate) fn release_merge(&mut self) {
        self.merges.clear();
        let mut released = BTreeSet::new();
        self.stages.retain(|node| {
            let stage = &node.stage;
            if stage.kind == Kind::Merge || stage.after.iter().any(|p| released.contains(p)) {
                released.insert(stage.name.clone());
                return false;
            }
            true
        });
    }

    pub(crate) fn rename(&mut self, names: &BTreeMap<String, String>) {
        for node in &mut self.stages {
            if let Some(new) = names.get(&node.current) {
                node.current.clone_from(new);
            }
        }
    }

    fn overlay(&self, flow: &mut Flow, named: bool) -> bool {
        if self.stages.is_empty() {
            return false;
        }
        if self.merges.is_empty()
            && self.stages.iter().all(|node| {
                node.current == node.stage.name
                    && flow
                        .stage_by_name(&node.stage.name)
                        .is_some_and(|s| s.after == node.stage.after)
            })
        {
            for stage in &mut flow.stages {
                if let Some(node) = self.get(&stage.name) {
                    stage.clone_from(&node.stage);
                }
            }
            return false;
        }
        if !self.merges.is_empty() {
            let mut stages = Vec::with_capacity(flow.stages.len());
            let mut selected = BTreeMap::new();
            for node in &self.stages {
                selected.insert(&node.stage.name, &node.stage.after);
                stages.push(node.stage.clone());
            }
            let merge = flow.merge_stage().filter(|_| named);
            let next = merge.map(|m| flow.descendants(&m.name)).unwrap_or_default();
            let saved = stages
                .iter()
                .find(|s| s.kind == Kind::Merge)
                .map(|s| s.name.clone());
            let mut changed = false;
            for stage in &flow.stages {
                if let Some(after) = selected.get(&stage.name) {
                    changed |= *after != &stage.after;
                    continue;
                }
                if !next.contains(stage.name.as_str()) {
                    changed = true;
                    continue;
                }
                let mut stage = stage.clone();
                if let (Some(merge), Some(name)) = (merge, &saved) {
                    for parent in stage.after.iter_mut().filter(|p| **p == merge.name) {
                        changed |= parent != name;
                        parent.clone_from(name);
                    }
                }
                stages.push(stage);
            }
            changed |= stages.len() != flow.stages.len();
            flow.stages = stages;
            return changed;
        }
        let mut changed = false;
        let mut aliases = BTreeMap::new();
        for node in &self.stages {
            let stage = &node.stage;
            let found = flow
                .stage_by_name(&node.current)
                .or_else(|| flow.stage_by_name(&stage.name))
                .or_else(|| {
                    flow.stages
                        .iter()
                        .find(|s| stage.key.is_some() && s.key == stage.key)
                })
                .or_else(|| match stage.kind {
                    Kind::Session if stage.is_worktree() => flow.stage_of(Step::Author),
                    Kind::Session => flow.stage_of(Step::Refine),
                    _ => None,
                });
            changed |= found.is_none_or(|s| s.name != stage.name || s.after != stage.after);
            if let Some(new) = found {
                aliases.insert(new.name.clone(), stage.name.clone());
            }
        }
        let mut pending = std::mem::take(&mut flow.stages);
        pending.retain(|s| !aliases.contains_key(&s.name) && self.get(&s.name).is_none());
        for stage in &mut pending {
            for name in stage.after.iter_mut().chain(&mut stage.on_revise) {
                if let Some(old) = aliases.get(name) {
                    name.clone_from(old);
                }
            }
        }
        flow.stages
            .extend(self.stages.iter().map(|s| s.stage.clone()));
        flow.stages.extend(pending);
        changed
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static RESOLUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl World {
    pub fn issue_flows_enabled(&self) -> bool {
        self.counters.issue_flows
    }

    pub(crate) fn saved_stages(&self, id: &IssueId) -> Option<&[Stage]> {
        self.workflows
            .get(id)?
            .stages
            .as_ref()
            .and_then(WorkflowStages::checked)
    }

    pub(crate) fn latest_flow(&self, id: &IssueId, repo: &ProjectId) -> Flow {
        let mut flow = self.project_flow(repo);
        if self.issue_flows_enabled()
            && let Some(stages) = self.saved_stages(id)
        {
            flow.use_stages(stages);
        }
        flow
    }

    pub(crate) fn issue_flow(&self, id: &IssueId) -> Flow {
        let (mut flow, pinned) = self.projected_flow(id);
        flow.control = self.workflow_control(id, &id.project, &flow, pinned);
        flow
    }

    pub(crate) fn selected_flow(&self, id: &IssueId) -> Flow {
        self.projected_flow(id).0
    }

    fn projected_flow(&self, id: &IssueId) -> (Flow, bool) {
        #[cfg(test)]
        RESOLUTIONS.set(RESOLUTIONS.get() + 1);
        let mut flow = self.latest_flow(id, &id.project);
        let pinned = self.pin_executions(id, &mut flow);
        (flow, pinned)
    }

    fn pin_executions(&self, id: &IssueId, flow: &mut Flow) -> bool {
        self.issues.get(id).is_some_and(|item| {
            item.selection
                .overlay(flow, self.after_merge_stages_enabled())
        })
    }

    /// The issue's flow once `stages` are its own.
    pub(crate) fn proposed_flow(&self, id: &IssueId, stages: &[Stage]) -> Flow {
        let mut flow = self.project_flow(&id.project);
        flow.use_stages(stages);
        self.pin_executions(id, &mut flow);
        flow
    }

    pub(crate) fn flow_for_view<'a>(
        &self,
        i: &Issue,
        project: &'a Flow,
        pass: &'a mut crate::workflow::Pass,
    ) -> &'a Flow {
        if !i.selection.has_execution()
            && !self.controlled(&i.id)
            && (!self.issue_flows_enabled() || self.saved_stages(&i.id).is_none())
        {
            return project;
        }
        pass.resolve_with(self, &i.id, || {
            let mut flow = project.clone();
            if self.issue_flows_enabled()
                && let Some(stages) = self.saved_stages(&i.id)
            {
                flow.use_stages(stages);
            }
            let pinned = i
                .selection
                .overlay(&mut flow, self.after_merge_stages_enabled());
            flow.control = self.workflow_control(&i.id, &i.id.project, &flow, pinned);
            flow
        })
    }

    pub(crate) fn enable_issue_flows(&mut self, out: &mut Vec<crate::Effect>) {
        if self.issue_flows_enabled() {
            let ids: Vec<_> = self
                .issues
                .values()
                .filter(|i| i.lacks_flow_state())
                .map(|i| i.id.clone())
                .collect();
            for id in ids {
                let mut pass = Default::default();
                self.select_executions(&id, false, &mut pass);
                self.refresh_pending(&id, out, &mut pass);
            }
            return;
        }
        let ids: Vec<_> = self
            .issues
            .values()
            .filter(|i| !matches!(i.stage, Phase::New | Phase::Done))
            .map(|i| i.id.clone())
            .collect();
        for id in &ids {
            self.select_executions(id, true, &mut Default::default());
        }
        let failures: Vec<_> = self
            .projects
            .values()
            .filter(|p| !p.after_merge.failed.is_empty())
            .map(|p| (p.id.clone(), self.project_flow(&p.id).after_merge()))
            .collect();
        for (repo, commands) in failures {
            self.projects
                .get_mut(&repo)
                .unwrap()
                .after_merge
                .group_prior_failures(commands);
        }
        for project in self.projects.values_mut() {
            if let Some(check) = &mut project.merge_check
                && let Some(i) = self.issues.get(&check.issue)
            {
                check.execution = i.selection.merge_execution;
            }
        }
        self.counters.issue_flows = true;
        for id in ids {
            if self.saved_stages(&id).is_some() || self.issues[&id].lacks_flow_state() {
                self.refresh_pending(&id, out, &mut Default::default());
            }
        }
    }

    pub(crate) fn select_executions(
        &mut self,
        id: &IssueId,
        upgrade: bool,
        pass: &mut crate::workflow::Pass,
    ) {
        if !upgrade && !self.issue_flows_enabled() {
            return;
        }
        let Some(i) = self.issues.get(id) else { return };
        if i.selection.deferred.is_some() || matches!(i.stage, Phase::New | Phase::Done) {
            return;
        }
        let merging = i.stage == Phase::Merging && i.selection.merges.is_empty();
        let state = i.flow.as_ref();
        let mut wanted = BTreeSet::new();
        if let Some(state) = state {
            wanted.extend(state.reviews().map(|r| r.stage.as_str()));
            if let Some(job) = &state.command
                && job.step.is_some()
            {
                wanted.insert(&job.stage);
            }
            if upgrade {
                wanted.extend(state.completed.iter().map(String::as_str));
            }
        }
        if let Some(job) = i.preparing()
            && let crate::stage_check::Action::Check { stage, .. } = &job.action
        {
            wanted.insert(stage);
        }
        let session = match i.stage {
            Phase::Refining if i.pending_command().is_none() => Some(Step::Refine),
            Phase::Working | Phase::Fixing { .. } => Some(Step::Author),
            Phase::InReview { .. } | Phase::Arbitration { .. }
                if state.is_none() && !i.review_ok =>
            {
                Some(Step::Review)
            }
            _ => None,
        };
        if !merging
            && !upgrade
            && wanted.iter().all(|s| i.selection.get(s).is_some())
            && session.is_none_or(|step| {
                i.selection.stages.iter().any(|s| match step {
                    Step::Author => s.stage.is_worktree(),
                    Step::Refine => s.stage.kind == Kind::Session && !s.stage.is_worktree(),
                    _ => s.stage.kind == Kind::Review,
                })
            })
        {
            return;
        }
        let flow = pass.definition(self, id);
        if let Some(step) = session
            && let Some(stage) = flow.stage_of(step)
        {
            wanted.insert(&stage.name);
        }
        if upgrade {
            if i.plan.is_some()
                && let Some(s) = flow.stage_of(Step::Refine)
            {
                wanted.insert(&s.name);
            }
            if !i.pulls.is_empty()
                && let Some(s) = flow.stage_of(Step::Author)
            {
                wanted.insert(&s.name);
            }
        }
        let mut repos = self.repos_of(i);
        if !repos.contains(&id.project) {
            repos.push(id.project.clone());
        }
        let mut merges = BTreeMap::new();
        if merging {
            for repo in &repos {
                let local = self.latest_flow(id, repo);
                merges.insert(
                    repo.clone(),
                    Merge {
                        check: local.merge_check(),
                        commands: if self.after_merge_stages_enabled() {
                            Vec::new()
                        } else {
                            local.after_merge()
                        },
                    },
                );
            }
            if let Some(s) = flow.merge_stage() {
                wanted.insert(&s.name);
                if i.skips_stages() {
                    wanted.extend(flow.ancestors(&s.name));
                }
                if !self.after_merge_stages_enabled() {
                    wanted.extend(flow.descendants(&s.name));
                }
            }
        }
        let revision = self
            .workflows
            .get(id)
            .filter(|_| !upgrade && self.saved_stages(id).is_some())
            .map(|w| w.at_ms);
        let mut added = Vec::new();
        for stage in &flow.stages {
            let name = stage.name.as_str();
            if !wanted.contains(name) || i.selection.get(name).is_some() {
                continue;
            }
            let mut inputs = BTreeMap::new();
            if matches!(stage.kind, Kind::Session | Kind::Review) {
                for repo in &repos {
                    let (local, mut agents, default) = if upgrade {
                        self.flow_of(repo)
                    } else {
                        self.issue_instructions(id, repo)
                    };
                    let other = if repo == &id.project || revision.is_some() {
                        None
                    } else {
                        local
                            .stage_by_name(name)
                            .or_else(|| {
                                let step = match stage.kind {
                                    Kind::Review => Step::Review,
                                    _ if stage.is_worktree() => Step::Author,
                                    _ => Step::Refine,
                                };
                                local.stage_of(step)
                            })
                            .cloned()
                    };
                    let selected = other.as_ref().unwrap_or(stage);
                    agents.retain(|role, _| {
                        selected.agent() == Some(role)
                            || selected.arbiter.as_ref() == Some(role)
                            || selected.reviewers.contains(role)
                    });
                    inputs.insert(
                        repo.clone(),
                        Inputs {
                            local: other,
                            agents,
                            default,
                        },
                    );
                }
            }
            let mut stage = stage.clone();
            if matches!(stage.kind, Kind::Run | Kind::Review)
                && let Some(target) = flow.revise_target(name)
            {
                stage.on_revise = Some(target.name.clone());
            }
            added.push(Selected {
                current: name.to_owned(),
                stage,
                revision,
                inputs,
                execution: state.and_then(|s| s.execution(name)).unwrap_or(1),
                round: state
                    .and_then(|s| s.stage_rounds.get(name))
                    .copied()
                    .unwrap_or(1),
            });
        }
        let i = self.issues.get_mut(id).unwrap();
        i.selection.stages.extend(added);
        if i.skips_stages() {
            i.selection
                .stages
                .sort_by_key(|s| flow.stage_index(&s.stage.name));
        }
        if merging {
            i.selection.merges = merges;
            i.selection.merge_execution = i.selection.merge_execution.saturating_add(1);
        }
    }

    pub fn merge_command(&self, id: &IssueId, repo: &ProjectId) -> Option<&Run> {
        if let Some(merge) = self.issues.get(id)?.selection.merges.get(repo) {
            return merge.check.as_ref();
        }
        self.merge_commands.get(repo)
    }

    pub(crate) fn after_merge_commands(&self, id: &IssueId, repo: &ProjectId) -> Vec<Run> {
        if self.after_merge_stages_enabled() {
            return self.latest_flow(id, repo).after_merge();
        }
        if let Some(merge) = self
            .issues
            .get(id)
            .and_then(|i| i.selection.merges.get(repo))
        {
            return merge.commands.clone();
        }
        self.latest_flow(id, repo).after_merge()
    }

    pub fn needs_merge_commit(&self, id: &IssueId, repo: &ProjectId) -> bool {
        if self.after_merge_stages_enabled() {
            return !self.latest_flow(id, repo).after_merge().is_empty();
        }
        match self
            .issues
            .get(id)
            .and_then(|i| i.selection.merges.get(repo))
        {
            Some(merge) => !merge.commands.is_empty(),
            None => !self.after_merge_commands(id, repo).is_empty(),
        }
    }

    pub(crate) fn instruction_stage<'a>(
        &'a self,
        id: &IssueId,
        role: Role,
        name: Option<&str>,
    ) -> Option<&'a Selected> {
        let i = self.issues.get(id)?;
        let selection = &i.selection;
        if let Some(name) = name {
            return selection.get(name);
        }
        if matches!(role, Role::Reviewer | Role::Arbiter)
            && let Some(review) = i.active_review()
        {
            return selection.get(&review.stage);
        }
        selection.stages.iter().find(|s| match role {
            Role::Author => s.stage.is_worktree(),
            Role::Refiner => s.stage.kind == Kind::Session && !s.stage.is_worktree(),
            Role::Reviewer | Role::Arbiter => s.stage.kind == Kind::Review,
            _ => false,
        })
    }
}

impl World {
    pub(crate) fn start_session(
        &mut self,
        id: &IssueId,
        step: Step,
        pass: &mut crate::workflow::Pass,
    ) {
        if !self.issue_flows_enabled() {
            return;
        }
        if let Some(stage) = pass.definition(self, id).stage_of(step) {
            let state = self
                .issues
                .get_mut(id)
                .unwrap()
                .flow
                .get_or_insert_default();
            if state.stage != stage.name {
                state.enter(&stage.name);
            }
        }
        self.select_executions(id, false, pass);
    }

    pub(crate) fn lacks_flow_state(&self) -> bool {
        self.issue_flows_enabled() && self.issues.values().any(Issue::lacks_flow_state)
    }

    /// Puts an issue sent back to its author at the author's stage, which its next launch names.
    pub(crate) fn enter_fix(&mut self, id: &IssueId, pass: &mut crate::workflow::Pass) {
        let Some(i) = self.issues.get(id) else { return };
        if i.lacks_flow_state() {
            let def = pass.definition(self, id);
            self.record_flow_state(id, def);
        } else if matches!(i.stage, Phase::Fixing { .. })
            && let Some(author) = pass.definition(self, id).stage_of(Step::Author)
            && let Some(flow) = &mut self.issues.get_mut(id).unwrap().flow
            && flow.stage != author.name
        {
            flow.enter(&author.name);
        }
    }

    /// Gives an issue in progress without flow state the one its stage and reviews show.
    /// A reviewer or arbiter already at work goes on in the review this records.
    pub(crate) fn record_flow_state(&mut self, id: &IssueId, def: &Flow) {
        let Some(i) = self.issues.get_mut(id).filter(|i| i.lacks_flow_state()) else {
            return;
        };
        let step = match i.stage {
            Phase::Refining => Step::Refine,
            Phase::InReview { .. } | Phase::Arbitration { .. } => Step::Review,
            _ => Step::Author,
        };
        let Some(stage) = def.stage_of(step) else {
            return;
        };
        let mut state = crate::model::FlowState::default();
        for node in &i.selection.stages {
            if node.stage.kind == Kind::Session {
                state.enter(&node.stage.name);
            }
        }
        if step != Step::Review && state.stage != stage.name {
            state.enter(&stage.name);
        }
        state
            .completed
            .extend(def.ancestors(&stage.name).into_iter().map(str::to_owned));
        let round = match i.stage {
            Phase::InReview { round } | Phase::Arbitration { round } => round,
            _ => i.next_round(),
        }
        .max(1);
        if let Some(author) = def.stage_of(Step::Author)
            && step != Step::Refine
        {
            state.stage_rounds.insert(author.name.clone(), round);
        }
        let last = i.reviews.len().checked_sub(1);
        if let Some(review) = def.stage_of(Step::Review)
            && step != Step::Refine
        {
            if let Some(last) = last {
                state.last_review.insert(review.name.clone(), last);
            }
            if round > 1 {
                state.stage_rounds.insert(review.name.clone(), round - 1);
                state.review_budgets.insert(review.name.clone(), round - 1);
            }
            if matches!(i.stage, Phase::Fixing { .. }) && last.is_some() {
                state.revised_by = Some(review.name.clone());
            }
        }
        if step == Step::Review {
            state.stage.clone_from(&stage.name);
            if i.review_ok || i.review_waived {
                state.completed.insert(stage.name.clone());
            } else {
                state.enter_review(stage, false, None, round, true);
            }
        }
        let arbitrating = matches!(i.stage, Phase::Arbitration { .. });
        if let Some(review) = &mut state.review {
            let role = if arbitrating {
                review.arbitrating = true;
                review.block_points = last.map_or_else(Vec::new, |n| i.reviews[n].points.clone());
                state.review_budgets.insert(stage.name.clone(), round);
                Role::Arbiter
            } else {
                Role::Reviewer
            };
            let seat = review.seats.first().cloned();
            if let Some(a) = self
                .agents
                .values_mut()
                .filter(|a| {
                    a.role == role
                        && a.works_on(id)
                        && a.discussion.is_none()
                        && a.state != AgentState::Ended
                })
                .max_by_key(|a| a.started)
            {
                a.stage = Some(review.stage.clone());
                a.execution = Some(review.generation);
                if role == Role::Reviewer
                    && let Some(seat) = seat
                {
                    review.seat_state.entry(seat.clone()).or_default().told = i.told;
                    a.seat = Some(seat);
                }
            }
        }
        i.flow = Some(state);
    }

    pub(crate) fn refresh_pending(
        &mut self,
        id: &IssueId,
        out: &mut Vec<crate::Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        if !self.issue_flows_enabled() {
            return;
        }
        let Some(i) = self.issues.get(id) else { return };
        if matches!(i.stage, Phase::Merging | Phase::Done | Phase::New) {
            return;
        }
        let def = pass.definition(self, id);
        self.refresh_review_checks(id, def);
        self.record_flow_state(id, def);
        let i = self.issues.get_mut(id).unwrap();
        let Some(state) = &mut i.flow else { return };
        if i.stage == Phase::Ready
            && let Some(author) = def.stage_of(Step::Author)
            && state.stage != author.name
            && !state.stage.is_empty()
        {
            let round = state.stage_rounds.remove(&state.stage).unwrap_or(1);
            state.stage.clone_from(&author.name);
            state.stage_rounds.insert(author.name.clone(), round);
        }
        if let Some(job) = &state.command
            && job.step.is_none()
        {
            let pre = job.pre;
            state.command = None;
            if let Some(prior) = def
                .stages
                .iter()
                .rev()
                .find(|s| state.completed.contains(&s.name))
            {
                self.advance_stage(id, &prior.name, out, def);
            } else {
                def.activate_reviews(state, true);
                if pre
                    && state.command.is_none()
                    && let Some(stage) = def.stage_of(Step::Refine)
                {
                    state.enter(&stage.name);
                    if let Some(group) = &i.group {
                        out.push(crate::Effect::StartAgent {
                            group: group.clone(),
                            issue: id.clone(),
                            role: Role::Refiner,
                            folder: None,
                        });
                    }
                }
            }
            return;
        }
        if state.review.is_some() && !i.review_waived {
            def.activate_reviews(state, true);
            i.sync_review();
            return;
        }
        if matches!(i.stage, Phase::InReview { .. }) && i.review_ok && !i.review_waived {
            def.activate_reviews(state, true);
            if state.review.is_some() || state.command.is_some() {
                i.review_ok = false;
                i.focus_review();
            }
            return;
        }
        if i.stage == Phase::Ready
            && let Some(prior) = def
                .stages
                .iter()
                .rev()
                .find(|s| state.completed.contains(&s.name))
            && def.stages.iter().any(|s| {
                matches!(s.kind, Kind::Review | Kind::Run)
                    && def.is_pre_worktree(&s.name)
                    && !state.completed.contains(&s.name)
                    && s.after.iter().all(|p| state.completed.contains(p))
            })
        {
            self.advance_stage(id, &prior.name, out, def);
        }
    }

    pub(crate) fn reopen_target(
        &mut self,
        id: &IssueId,
        old: &Flow,
        name: &str,
        out: &mut Vec<crate::Effect>,
    ) -> Option<String> {
        let i = self.issues.get(id)?;
        if !i.selection.has_execution() {
            return Some(name.to_string());
        }
        let latest = self.latest_flow(id, &id.project);
        let current = |name: &str| {
            let selected = i.selection.get(name);
            latest
                .stage_by_name(selected.map_or(name, |s| s.current.as_str()))
                .or_else(|| latest.stage_by_name(name))
                .or_else(|| {
                    let key = selected?.stage.key.as_ref()?;
                    latest.stages.iter().find(|s| s.key.as_ref() == Some(key))
                })
        };
        let mut level = BTreeSet::from([name]);
        let mut visited = BTreeSet::new();
        let (before, target) = loop {
            if let Some(pair) = old
                .stages
                .iter()
                .filter(|s| level.contains(s.name.as_str()))
                .find_map(|s| Some((s.name.as_str(), current(&s.name)?)))
            {
                break pair;
            }
            visited.extend(level.iter().copied());
            level = old
                .stages
                .iter()
                .filter(|s| level.contains(s.name.as_str()))
                .flat_map(|s| s.after.iter().map(String::as_str))
                .filter(|p| !visited.contains(p))
                .collect();
            if level.is_empty() {
                break ("", latest.stages.first()?);
            }
        };
        let downstream = old.descendants(before);
        let reopened = latest.descendants(&target.name);
        let affected = |name: &str| {
            before.is_empty()
                || name == before
                || downstream.contains(name)
                || current(name).is_some_and(|s| reopened.contains(s.name.as_str()))
        };
        let removed: Vec<_> = i
            .selection
            .stages
            .iter()
            .filter(|s| affected(&s.stage.name))
            .map(|s| {
                (
                    s.stage.name.clone(),
                    current(&s.stage.name).map(|s| s.name.clone()),
                )
            })
            .collect();
        out.extend(self.stop_reviews(id, affected));
        let i = self.issues.get_mut(id)?;
        let state = i.flow.as_mut()?;
        for (name, new) in removed {
            i.selection.stages.retain(|s| s.stage.name != name);
            state.retain_reviews(|r| r.stage != name);
            state.completed.remove(&name);
            state.stage_results.remove(&name);
            state.passed_commands.remove(&name);
            state.waived_reviews.remove(&name);
            if let Some(new) = new
                && new != name
            {
                if let Some(round) = state.stage_rounds.remove(&name) {
                    state.stage_rounds.insert(new.clone(), round);
                }
                if let Some(budget) = state.review_budgets.remove(&name) {
                    state.review_budgets.insert(new.clone(), budget);
                }
                if let Some(index) = state.last_review.remove(&name) {
                    state.last_review.insert(new, index);
                }
            }
        }
        i.selection.merges.clear();
        Some(target.name.clone())
    }
}
