//! Experiments: a change is tried on a share of one project's new issues, and
//! kept or reverted by how those issues score against the rest, its end a
//! decision a person can overturn.

pub(crate) use temet_work_command::experiment::experiment_start;
pub use temet_work_command::experiment::{experiment_stages, next_experiment};

pub use temet_work_model::experiment::{
    Arm, ArmResult, Better, Budget, Counted, Experiment, ExperimentRef, ExperimentResult, Judge,
    LEAST_SCORED, LEAST_SIZE, Member, OPTIONS, Origin, ReplayMeasure, Start, State, Variant,
    arm_for, interval, milli,
};
use temet_work_model::experiment::{judge, outcome_decision, thousandths};

use std::collections::BTreeMap;

use crate::event::Event;
#[cfg(test)]
use crate::ids::ProjectId;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::ids::{AgentId, RuleId};
use crate::ids::{DecisionId, ExperimentId, IssueId};
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::model::Decision;
#[cfg(test)]
#[cfg(test)]
use crate::model::{DecisionKind, Role};
#[cfg(test)]
use crate::model::{RuleState, Stage};
use crate::scores::IssueScore;
use crate::world::World;

/// What the host logs for experiments after each batch: an
/// [`Event::ExperimentAssigned`] for each new member, then the end of each
/// rule trial whose issues have all merged ([`World::trial_events`]).
pub fn experiment_events(world: &World) -> Vec<Event> {
    let mut out = Vec::new();
    for e in world
        .experiments
        .values()
        .filter(|e| e.state == State::Running)
    {
        let mut joins: Vec<(u64, &IssueId)> = world
            .issues
            .keys()
            .filter(|id| id.project == e.project && e.arm_of(id).is_none())
            .filter_map(|id| {
                world
                    .first_start_ms(id)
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
    let mut n = crate::world::next_decision(world);
    for end in world.trial_events() {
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
            n = crate::claims::decision_number(world, n + 1);
            out.push(end);
            out.push(Event::DecisionMade { decision });
        } else {
            out.push(end);
        }
    }
    out
}

/// The end of experiment `id` from the per-issue `scores`: its
/// [`Event::ExperimentEnded`] and the [`Event::DecisionMade`] that records
/// it, or nothing when it is not due by them.
pub fn experiment_end(world: &World, id: ExperimentId, scores: &[IssueScore]) -> Vec<Event> {
    let Some(e) = world
        .experiments
        .get(&id)
        .filter(|e| e.state == State::Running)
    else {
        return Vec::new();
    };
    let by_issue: BTreeMap<&IssueId, &IssueScore> = scores.iter().map(|s| (&s.issue, s)).collect();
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
            mean: (!values.is_empty()).then(|| values.iter().sum::<i64>() / values.len() as i64),
            cost_mean_cents: (!costs.is_empty())
                .then(|| costs.iter().sum::<u64>() / costs.len() as u64),
            counted,
        }
    };
    let result = match world.counted(e) {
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
        DecisionId(crate::world::next_decision(world)),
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

#[cfg(test)]
#[path = "experiment_tests.rs"]
mod tests;
