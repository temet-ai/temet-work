//! Experiments: a change is tried on a share of one project's new issues, and
//! kept or reverted by how those issues score against the rest, its end a
//! decision a person can overturn.

use crate::ids::{ExperimentId, IssueId};
use crate::model::{DecisionKind, Role, Stage};
use crate::world::World;
pub use temet_work_model::experiment::{
    Arm, ArmResult, Better, Budget, Counted, Experiment, ExperimentRef, ExperimentResult, Judge,
    LEAST_SCORED, LEAST_SIZE, Member, OPTIONS, Origin, ReplayMeasure, Start, State, Variant,
    arm_for, interval, milli,
};

impl World {
    /// When `issue` first started, in milliseconds since 1970: the earlier of
    /// its first agent's start and its first step's. None for an issue that has
    /// not started.
    pub fn first_start_ms(&self, issue: &IssueId) -> Option<u64> {
        let i = self.issues.get(issue)?;
        let agent = i.started_by.as_ref().map(|s| s.at_ms);
        let step = self
            .steps
            .range((issue.clone(), 0)..=(issue.clone(), u32::MAX))
            .map(|(_, s)| s.started_ms)
            .min();
        match (agent, step) {
            (Some(0), Some(s)) => Some(s),
            (Some(a), Some(s)) => Some(a.min(s)),
            (Some(a), None) => Some(a),
            (None, s) => s,
        }
    }

    /// The experiment whose variant reaches `issue`, and the variant: a member of its variant arm;
    /// while it runs, an unassigned open issue not started, or started since it began, whose
    /// [`arm_for`] is the variant; once kept, its project's open issues in no arm. Newest wins.
    pub fn experiment_for(&self, issue: &IssueId) -> Option<(&Experiment, &Variant)> {
        let i = self.issues.get(issue)?;
        self.experiments
            .values()
            .rev()
            .filter(|e| e.project == issue.project)
            .find(|e| match e.arm_of(issue) {
                Some(arm) => arm == Arm::Variant,
                None if i.stage == Stage::Done => false,
                None => {
                    let first = self.first_start_ms(issue);
                    match e.state {
                        State::Running => {
                            first.is_none_or(|t| t >= e.started_ms)
                                && arm_for(e.id, issue, e.share) == Arm::Variant
                        }
                        State::Kept => first.is_none_or(|t| t >= e.started_ms),
                        State::Reverted => false,
                    }
                }
            })
            .map(|e| (e, &e.variant))
    }

    /// What the experiments page reads of this world, and nothing else
    /// ([`crate::text::experiments_page`]).
    pub fn experiments_part(&self) -> World {
        let mut issues: Vec<&IssueId> = self
            .experiments
            .values()
            .flat_map(|e| e.members.iter().map(|m| &m.issue))
            .collect();
        issues.extend(
            self.rules
                .values()
                .filter_map(|r| r.trial.as_ref())
                .flat_map(|t| t.issues.iter()),
        );
        World {
            experiments: self.experiments.clone(),
            rules: self.rules.clone(),
            decisions: self
                .decisions
                .iter()
                .filter(|(_, d)| matches!(d.kind, DecisionKind::Experiment { .. }))
                .map(|(k, d)| (*k, d.clone()))
                .collect(),
            issues: issues
                .into_iter()
                .filter_map(|i| self.issues.get_key_value(i))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..World::default()
        }
    }

    /// The value the experiment that reaches `issue` gives the setting `key`
    /// for an agent of `role`, and which experiment gives it.
    pub fn experiment_value(
        &self,
        issue: &IssueId,
        role: Role,
        key: &str,
    ) -> Option<(String, ExperimentId)> {
        let (e, v) = self.experiment_for(issue)?;
        v.value(role, key).map(|s| (s.to_string(), e.id))
    }
}

impl World {
    /// The first `size` members of each arm of `e`, in join order, when every
    /// one of them is done; a member the world no longer holds counts as done.
    pub fn counted(&self, e: &Experiment) -> Option<(Vec<IssueId>, Vec<IssueId>)> {
        let size = usize::try_from(e.size).unwrap_or(usize::MAX);
        let done = |id: &IssueId| self.issues.get(id).is_none_or(|i| i.stage == Stage::Done);
        let take = |arm| -> Option<Vec<IssueId>> {
            let list: Vec<IssueId> = e.arm(arm).take(size).cloned().collect();
            (list.len() == size && list.iter().all(done)).then_some(list)
        };
        Some((take(Arm::Control)?, take(Arm::Variant)?))
    }

    /// Adds `cents` to what each running experiment that `issue` is a member
    /// of has spent; a negative `cents` takes back what an agent's earlier
    /// reading counted, which a later one of the same agent replaces.
    pub(crate) fn spend_on(&mut self, issue: &IssueId, cents: i128) {
        for e in self.experiments.values_mut() {
            if e.state == State::Running && e.arm_of(issue).is_some() {
                let spent = i128::from(e.spent_cents) + cents;
                e.spent_cents = u64::try_from(spent.max(0)).unwrap_or(u64::MAX);
            }
        }
    }

    /// The cents the agents of `issue` the world holds have added.
    pub(crate) fn added_on(&self, issue: &IssueId) -> u64 {
        self.agents
            .values()
            .filter(|a| a.discussion.is_none() && a.issue.as_ref() == Some(issue))
            .filter_map(|a| a.used.and_then(|u| u.added_cents))
            .sum()
    }

    /// The running experiments that may end now: each arm's first `size`
    /// members are done, or what their members cost has reached the budget.
    pub fn experiments_due(&self) -> Vec<ExperimentId> {
        self.experiments
            .values()
            .filter(|e| e.state == State::Running)
            .filter(|e| {
                self.counted(e).is_some()
                    || e.budget.spend_cents.is_some_and(|b| e.spent_cents >= b)
            })
            .map(|e| e.id)
            .collect()
    }
}
