//! Experiments: a change is tried on a share of one project's new issues, and
//! kept or reverted by how those issues score against the rest, its end a
//! decision a person can overturn.

pub use temet_work_model::experiment::{
    Arm, ArmResult, Better, Budget, Counted, Experiment, ExperimentRef, ExperimentResult, Judge,
    LEAST_SCORED, LEAST_SIZE, Member, OPTIONS, Origin, ReplayMeasure, Start, State, Variant,
    arm_for, interval, milli,
};
use temet_work_model::experiment::{judge, outcome_decision, running_on, thousandths};

use std::collections::BTreeMap;

use crate::event::Event;
#[cfg(test)]
use crate::ids::{AgentId, RuleId};
use crate::ids::{DecisionId, ExperimentId, IssueId, ProjectId};
#[cfg(test)]
use crate::model::Decision;
use crate::model::{DecisionKind, Role, RuleState, Stage};
use crate::scores::IssueScore;
use crate::world::World;

impl World {
    /// The number the next experiment takes.
    pub fn next_experiment(&self) -> u64 {
        let held = self.experiments.keys().next_back().map_or(0, |e| e.0);
        self.decision_number(held + 1)
    }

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

    /// The stages the experiment that reaches `issue` gives it.
    pub fn experiment_stages(&self, issue: &IssueId) -> Option<&Vec<serde_json::Value>> {
        match &self.experiment_for(issue)?.1 {
            Variant::Stages { stages } => Some(stages),
            _ => None,
        }
    }

    /// The experiment that runs over `project`'s issues: a split experiment
    /// that runs on it, or a rule on trial in a group that takes it.
    fn running_over(&self, project: &ProjectId) -> Option<String> {
        if let Some(e) = self
            .experiments
            .values()
            .find(|e| e.state == State::Running && &e.project == project)
        {
            return Some(format!("experiment {}", e.id.0));
        }
        self.rules
            .values()
            .filter(|r| r.state == RuleState::OnTrial)
            .find(|r| {
                r.trial.as_ref().is_some_and(|t| {
                    self.groups
                        .get(&t.group)
                        .is_some_and(|g| self.group_repos(g).contains(project))
                })
            })
            .map(|r| format!("a trial of rule {}", r.id.0))
    }

    /// Why a rule cannot go on trial in `group` now: a split experiment runs
    /// on a project the group takes.
    pub(crate) fn trial_overlap(&self, group: &crate::ids::GroupId) -> Result<(), String> {
        let Some(g) = self.groups.get(group) else {
            return Ok(());
        };
        let repos = self.group_repos(g);
        match self
            .experiments
            .values()
            .find(|e| e.state == State::Running && repos.contains(&e.project))
        {
            Some(e) => Err(running_on(&e.project, &format!("experiment {}", e.id.0))),
            None => Ok(()),
        }
    }

    /// The event that starts an experiment, or why it cannot: the share must be 1
    /// to 99, the score a per-issue key, each arm at least [`LEAST_SIZE`], the variant
    /// well formed, the project known, and no other experiment running over it.
    pub(crate) fn experiment_start(&self, start: &Start) -> Result<Event, String> {
        if !(1..=99).contains(&start.share) {
            return Err(format!(
                "--share takes a percent from 1 to 99, not {}",
                start.share
            ));
        }
        if !crate::scores::ISSUE_KEYS.contains(&start.judge.score.as_str()) {
            return Err(format!(
                "no score {}; an experiment is judged by one of {}",
                start.judge.score,
                crate::scores::ISSUE_KEYS.join(", ")
            ));
        }
        if start.size < LEAST_SIZE {
            return Err(format!(
                "--issues takes at least {LEAST_SIZE} per arm, not {}: fewer gives no interval \
                 worth trusting",
                start.size
            ));
        }
        if !self.projects.contains_key(&start.project) {
            return Err(format!("there is no project {}", start.project));
        }
        match &start.variant {
            Variant::Brief { text, .. } if text.len() > crate::model::WORKFLOW_BYTES => {
                return Err(format!(
                    "a brief variant takes at most {} bytes",
                    crate::model::WORKFLOW_BYTES
                ));
            }
            Variant::Corpus { name, .. } if self.variant_named(name).is_none() => {
                return Err(format!("the machine file declares no variant {name}"));
            }
            Variant::Agent {
                runtime: None,
                model: None,
                effort: None,
                ..
            } => return Err("an agent variant gives a runtime, a model or an effort".into()),
            Variant::Stages { stages } => {
                let bytes = serde_json::to_string(stages).map_or(0, |s| s.len());
                if stages.is_empty() || bytes > crate::model::WORKFLOW_BYTES {
                    return Err(format!(
                        "a stages variant takes 1 or more stages, at most {} bytes as JSON",
                        crate::model::WORKFLOW_BYTES
                    ));
                }
            }
            _ => {}
        }
        if !matches!(start.variant, Variant::Stages { .. })
            && !self
                .groups
                .values()
                .any(|g| self.group_repos(g).contains(&start.project))
        {
            return Err(format!(
                "no group takes {}, so no agent the loop starts would read the variant; vary its \
                 stages instead",
                start.project
            ));
        }
        if let Variant::Agent {
            role,
            runtime,
            model,
            effort,
        } = &start.variant
        {
            for (key, _) in [("runtime", runtime), ("model", model), ("effort", effort)] {
                crate::settings::check_role(key, &format!("the {} variant", role.name()))?;
            }
            for (key, value) in [("runtime", runtime), ("model", model), ("effort", effort)] {
                if let Some(v) = value {
                    let value = crate::settings::parse_value(key, v)?;
                    self.check_choice(key, &value)?;
                }
            }
        }
        if let Some(what) = self.running_over(&start.project) {
            return Err(running_on(&start.project, &what));
        }
        if start.budget.cost_percent.is_some()
            && !self.issues.values().any(|i| {
                i.id.project == start.project
                    && i.stage == Stage::Done
                    && self.agents.values().any(|a| {
                        a.discussion.is_none()
                            && a.issue.as_ref() == Some(&i.id)
                            && a.used.is_some_and(|u| u.added_cents.is_some())
                    })
            })
        {
            return Err(format!(
                "no done issue of {} has a cost recorded, so a cost limit could never be judged; \
                 leave out --cost-percent",
                start.project
            ));
        }
        Ok(Event::ExperimentStarted {
            experiment: Box::new(Experiment {
                id: ExperimentId(self.next_experiment()),
                project: start.project.clone(),
                variant: start.variant.clone(),
                share: start.share,
                judge: start.judge.clone(),
                size: start.size,
                budget: start.budget,
                origin: start.origin.clone(),
                replay: start.replay.clone(),
                started_ms: 0,
                members: Vec::new(),
                spent_cents: 0,
                state: State::Running,
                result: None,
                decision: None,
                ended_ms: None,
            }),
        })
    }

    /// What the host logs for experiments after each batch: an
    /// [`Event::ExperimentAssigned`] for each new member, then the end of each
    /// rule trial whose issues have all merged ([`World::trial_events`]).
    pub fn experiment_events(&self) -> Vec<Event> {
        let mut out = Vec::new();
        for e in self
            .experiments
            .values()
            .filter(|e| e.state == State::Running)
        {
            let mut joins: Vec<(u64, &IssueId)> = self
                .issues
                .keys()
                .filter(|id| id.project == e.project && e.arm_of(id).is_none())
                .filter_map(|id| {
                    self.first_start_ms(id)
                        .filter(|t| *t >= e.started_ms)
                        .map(|t| (t, id))
                })
                .collect();
            joins.sort();
            out.extend(joins.into_iter().map(|(_, id)| Event::ExperimentAssigned {
                experiment: e.id,
                issue: id.clone(),
                arm: arm_for(e.id, id, e.share),
            }));
        }
        let mut n = self.next_decision();
        for end in self.trial_events() {
            if let Event::RuleTrialEnded {
                rule, issues, kept, ..
            } = &end
                && let Some(issue) = issues.last()
            {
                let decision = outcome_decision(
                    DecisionId(n),
                    issue.clone(),
                    ExperimentRef::Rule(*rule),
                    *kept,
                    if *kept {
                        "the trial's issues were no worse on overturns and review rounds than as \
                         many before it"
                            .into()
                    } else {
                        "the trial's issues were worse on overturns or review rounds than as many \
                         before it"
                            .into()
                    },
                );
                n = self.decision_number(n + 1);
                out.push(end);
                out.push(Event::DecisionMade { decision });
            } else {
                out.push(end);
            }
        }
        out
    }

    /// The first `size` members of each arm of `e`, in join order, when every
    /// one of them is done; a member the world no longer holds counts as done.
    fn counted(&self, e: &Experiment) -> Option<(Vec<IssueId>, Vec<IssueId>)> {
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

    /// The end of experiment `id` from the per-issue `scores`: its
    /// [`Event::ExperimentEnded`] and the [`Event::DecisionMade`] that records
    /// it, or nothing when it is not due by them.
    pub fn experiment_end(&self, id: ExperimentId, scores: &[IssueScore]) -> Vec<Event> {
        let Some(e) = self
            .experiments
            .get(&id)
            .filter(|e| e.state == State::Running)
        else {
            return Vec::new();
        };
        let by_issue: BTreeMap<&IssueId, &IssueScore> =
            scores.iter().map(|s| (&s.issue, s)).collect();
        let cost = |i: &IssueId| by_issue.get(i).and_then(|s| s.cost_cents);
        let spent: u64 = e.members.iter().filter_map(|m| cost(&m.issue)).sum();
        let arm_result = |list: &[IssueId]| -> ArmResult {
            let counted: Vec<Counted> = list
                .iter()
                .map(|i| Counted {
                    issue: i.clone(),
                    value: by_issue
                        .get(i)
                        .and_then(|s| crate::scores::issue_value(s, &e.judge.score))
                        .map(thousandths),
                    cost_cents: cost(i),
                })
                .collect();
            let values: Vec<i64> = counted.iter().filter_map(|c| c.value).collect();
            let costs: Vec<u64> = counted.iter().filter_map(|c| c.cost_cents).collect();
            ArmResult {
                scored: values.len() as u64,
                mean: (!values.is_empty())
                    .then(|| values.iter().sum::<i64>() / values.len() as i64),
                cost_mean_cents: (!costs.is_empty())
                    .then(|| costs.iter().sum::<u64>() / costs.len() as u64),
                counted,
            }
        };
        let result = match self.counted(e) {
            Some((control, variant)) => {
                let (control, variant) = (arm_result(&control), arm_result(&variant));
                judge(e, control, variant, spent)
            }
            None => match e.budget.spend_cents.filter(|b| spent >= *b) {
                Some(b) => {
                    let arm = |a| arm_result(&e.arm(a).cloned().collect::<Vec<_>>());
                    ExperimentResult {
                        control: arm(Arm::Control),
                        variant: arm(Arm::Variant),
                        difference: None,
                        interval: None,
                        spent_cents: spent,
                        kept: false,
                        why: format!(
                            "its members cost {spent} cents, reaching its budget of {b} before \
                             each arm had {} done",
                            e.size
                        ),
                    }
                }
                None => return Vec::new(),
            },
        };
        let issue = e
            .members
            .iter()
            .rev()
            .find(|m| {
                result.control.counted.iter().any(|c| c.issue == m.issue)
                    || result.variant.counted.iter().any(|c| c.issue == m.issue)
            })
            .or(e.members.last())
            .map(|m| m.issue.clone());
        let Some(issue) = issue else {
            return Vec::new();
        };
        let decision = outcome_decision(
            DecisionId(self.next_decision()),
            issue,
            ExperimentRef::Split(id),
            result.kept,
            result.why.clone(),
        );
        vec![
            Event::ExperimentEnded {
                experiment: id,
                result: Box::new(result),
            },
            Event::DecisionMade { decision },
        ]
    }
}

#[cfg(test)]
#[path = "experiment_tests.rs"]
mod tests;
