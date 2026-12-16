//! How a milestone is run: with its group, running, paused or stopped, the stage a run goes
//! up to, the times a run, pause or stop is set for, and the reading of such a time.

use crate::World;

pub(crate) use temet_work_model::milestone_run::GraphPass;
#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_model::milestone_run::TRAVERSALS;
pub use temet_work_model::milestone_run::{
    Action, MilestoneRun, Pending, RunState, UNTIL, parse_at, stage_rank, word_rank,
};

use std::collections::BTreeMap;

use crate::ids::ProjectId;
use crate::view::StageWord;

/// Whether a project or area has the milestone: its tracker lists it, or an issue names it.
pub fn has_milestone(
    world: &World,
    project: &crate::ids::ProjectId,
    milestone: &crate::ids::MilestoneId,
) -> bool {
    world
        .milestones
        .get(project)
        .is_some_and(|listed| listed.contains_key(milestone))
        || world
            .issues
            .values()
            .any(|i| i.id.project == *project && i.milestone.as_ref() == Some(milestone))
}

/// The stage `until` names for a run of `milestone`: a word of the loop, or a stage of the
/// project's flow or of a flow one of the milestone's issues has.
pub(crate) fn milestone_limit_named(
    world: &World,
    project: &ProjectId,
    milestone: &crate::ids::MilestoneId,
    until: Option<&str>,
) -> Result<(Option<StageWord>, Option<String>), String> {
    let Some(input) = until else {
        return Ok((None, None));
    };
    if UNTIL.iter().any(|word| word.name() == input) {
        return Ok((StageWord::parse(input).ok(), None));
    }
    let mut choices = BTreeMap::new();
    let mut add = |flow: crate::flow::Flow| {
        for stage in flow.stages {
            let name = stage.name;
            let spelling = if name.starts_with("flow:") || StageWord::parse(&name).is_ok() {
                format!("flow:{name}")
            } else {
                name.clone()
            };
            choices.insert(spelling, name);
        }
    };
    add(world.project_flow(project));
    for issue in world
        .issues
        .values()
        .filter(|i| i.id.project == *project && i.milestone.as_ref() == Some(milestone))
    {
        if !issue.selection.stages.is_empty() || world.saved_stages(&issue.id).is_some() {
            add(crate::selection::selected_flow(world, &issue.id));
        }
    }
    let Some(name) = choices.remove(input) else {
        let listed = choices
            .keys()
            .map(String::as_str)
            .chain(UNTIL.map(|w| w.name()))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!("a run goes up to {listed}, not {input}"));
    };
    Ok((None, Some(name)))
}

/// The event a person's run, pause, resume, stop or cancel of a milestone becomes, or why it
/// is refused. An agent's is refused; so is one the milestone's run does not allow now.
pub(crate) fn check_milestone_run(
    world: &World,
    by: Option<&crate::ids::AgentId>,
    command: &crate::Command,
) -> Result<crate::Event, String> {
    use crate::Command as C;
    let (project, milestone, action, until, at_ms) = match command {
        C::RunMilestone {
            project,
            milestone,
            until,
            at_ms,
            ..
        } => (project, milestone, Action::Run, until.as_deref(), *at_ms),
        C::PauseMilestone {
            project,
            milestone,
            at_ms,
            ..
        } => (project, milestone, Action::Pause, None, *at_ms),
        C::ResumeMilestone {
            project,
            milestone,
            at_ms,
            ..
        } => (project, milestone, Action::Resume, None, *at_ms),
        C::StopMilestone {
            project,
            milestone,
            at_ms,
            ..
        } => (project, milestone, Action::Stop, None, *at_ms),
        C::CancelMilestoneAt {
            project,
            milestone,
            action,
            ..
        } => (project, milestone, *action, None, None),
        _ => return Err(format!("{} is no milestone command", command.name())),
    };
    let cancel = matches!(command, C::CancelMilestoneAt { .. });
    if let Some(by) = by {
        return Err(format!(
            "{} is a person's: {by} is an agent; an agent finishes its step, and a person \
                 runs a milestone from a shell outside any agent's terminal",
            command.name()
        ));
    }
    if !world.projects.contains_key(project) && !world.areas.contains_key(project) {
        return Err(format!("there is no project {project}"));
    }
    if !has_milestone(world, project, milestone) {
        return Err(format!("{project} has no milestone {milestone}"));
    }
    let (until, until_stage) = milestone_limit_named(world, project, milestone, until)?;
    let run = world
        .milestone_runs
        .get(&(project.clone(), milestone.clone()));
    let state = run.map_or(RunState::WithGroup, |r| r.state);
    let name = format!("{project} milestone {milestone}");
    if cancel {
        if run.is_some_and(|r| r.pending.contains_key(&action)) {
            return Ok(crate::Event::MilestoneActionCancelled {
                project: project.clone(),
                milestone: milestone.clone(),
                action,
            });
        }
        return Err(format!("{name} has no time set to {}", action.name()));
    }
    if at_ms.is_none() {
        match (action, state) {
            (Action::Pause, RunState::Paused) => {
                return Err(format!("{name} is already paused; resume lifts it"));
            }
            (Action::Pause, RunState::Stopped) => {
                return Err(format!("{name} is stopped; run it first"));
            }
            (Action::Resume, s) if s != RunState::Paused => {
                return Err(format!("{name} is not paused; run starts it"));
            }
            (Action::Stop, RunState::Stopped) => {
                return Err(format!("{name} is already stopped; run starts it"));
            }
            _ => {}
        }
    }
    Ok(match at_ms {
        Some(at_ms) => crate::Event::MilestoneActionSet {
            project: project.clone(),
            milestone: milestone.clone(),
            action,
            until,
            until_stage,
            at_ms,
        },
        None => crate::Event::MilestoneRunSet {
            project: project.clone(),
            milestone: milestone.clone(),
            action,
            until,
            until_stage,
        },
    })
}
