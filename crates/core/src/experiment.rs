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
#[cfg(test)]
use crate::ids::{AgentId, RuleId};
use crate::ids::{DecisionId, ExperimentId, IssueId, ProjectId};
#[cfg(test)]
#[cfg(test)]
use crate::model::Decision;
#[cfg(test)]
use crate::model::{DecisionKind, Role};
use crate::model::{RuleState, Stage};
use crate::scores::IssueScore;
use crate::world::World;

/// The number the next experiment takes.
pub fn next_experiment(world: &World) -> u64 {
    let held = world.experiments.keys().next_back().map_or(0, |e| e.0);
    crate::claims::decision_number(world, held + 1)
}

/// The stages the experiment that reaches `issue` gives it.
pub fn experiment_stages<'w>(
    world: &'w World,
    issue: &IssueId,
) -> Option<&'w Vec<serde_json::Value>> {
    match &world.experiment_for(issue)?.1 {
        Variant::Stages { stages } => Some(stages),
        _ => None,
    }
}

/// The experiment that runs over `project`'s issues: a split experiment
/// that runs on it, or a rule on trial in a group that takes it.
fn running_over(world: &World, project: &ProjectId) -> Option<String> {
    if let Some(e) = world
        .experiments
        .values()
        .find(|e| e.state == State::Running && &e.project == project)
    {
        return Some(format!("experiment {}", e.id.0));
    }
    world
        .rules
        .values()
        .filter(|r| r.state == RuleState::OnTrial)
        .find(|r| {
            r.trial.as_ref().is_some_and(|t| {
                world
                    .groups
                    .get(&t.group)
                    .is_some_and(|g| world.group_repos(g).contains(project))
            })
        })
        .map(|r| format!("a trial of rule {}", r.id.0))
}

/// Why a rule cannot go on trial in `group` now: a split experiment runs
/// on a project the group takes.
pub(crate) fn trial_overlap(world: &World, group: &crate::ids::GroupId) -> Result<(), String> {
    let Some(g) = world.groups.get(group) else {
        return Ok(());
    };
    let repos = world.group_repos(g);
    match world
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
pub(crate) fn experiment_start(world: &World, start: &Start) -> Result<Event, String> {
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
    if !world.projects.contains_key(&start.project) {
        return Err(format!("there is no project {}", start.project));
    }
    match &start.variant {
        Variant::Brief { text, .. } if text.len() > crate::model::WORKFLOW_BYTES => {
            return Err(format!(
                "a brief variant takes at most {} bytes",
                crate::model::WORKFLOW_BYTES
            ));
        }
        Variant::Corpus { name, .. } if world.variant_named(name).is_none() => {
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
        && !world
            .groups
            .values()
            .any(|g| world.group_repos(g).contains(&start.project))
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
                crate::settings::check_choice(world, key, &value)?;
            }
        }
    }
    if let Some(what) = running_over(world, &start.project) {
        return Err(running_on(&start.project, &what));
    }
    if start.budget.cost_percent.is_some()
        && !world.issues.values().any(|i| {
            i.id.project == start.project
                && i.stage == Stage::Done
                && world.agents.values().any(|a| {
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
            id: ExperimentId(next_experiment(world)),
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
