//! Experiments: a change is tried on a share of one project's new issues, and
//! kept or reverted by how those issues score against the rest, its end a
//! decision a person can overturn.

use temet_work_model::experiment::running_on;
pub use temet_work_model::experiment::{
    Arm, ArmResult, Better, Budget, Counted, Experiment, ExperimentRef, ExperimentResult, Judge,
    LEAST_SCORED, LEAST_SIZE, Member, OPTIONS, Origin, ReplayMeasure, Start, State, Variant,
    arm_for, interval, milli,
};

use crate::event::Event;
use crate::ids::{ExperimentId, IssueId, ProjectId};
use crate::model::{RuleState, Stage};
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
pub fn experiment_start(world: &World, start: &Start) -> Result<Event, String> {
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
