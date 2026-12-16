//! Warm sessions: one for each session stage of a project with `warm` on. It has
//! read the project, and the stage's agents start as forks of it.

use crate::ids::ProjectId;
use crate::{Event, World};
pub use temet_work_model::warm::{
    Fork, ForkFailure, Key, LIFE_MINUTES, Line, Phase, READ_WITHIN_MS, Session, Spec, Start, State,
    TASK, WARM, WARM_LIFE, Warm, reason,
};

/// The version a `warm` command for this stage is checked against.
pub(crate) fn warm_version(world: &World, project: &ProjectId, stage: &str) -> Result<u64, String> {
    if !world.projects.contains_key(project) {
        return Err(format!("there is no project {project}"));
    }
    let stages = world.warm_stages(project);
    if !stages.iter().any(|(s, _)| s.name == stage) {
        let names: Vec<&str> = stages.iter().map(|(s, _)| s.name.as_str()).collect();
        return Err(format!(
            "{project} has no session stage {stage}; its session stages are: {}",
            names.join(", ")
        ));
    }
    let key = (project.clone(), stage.to_string());
    Ok(world.warm.get(&key).map_or(0, |w| w.revision))
}

/// The event of a person's `warm` command, or why it is refused.
pub(crate) fn warm_events(
    world: &World,
    project: &ProjectId,
    stage: &str,
) -> Result<Event, String> {
    warm_version(world, project, stage)?;
    if !world.warms(project) {
        return Err(format!(
            "{project} keeps no warm sessions; turn them on with temet-work set {project} \
                 warm true"
        ));
    }
    let key = (project.clone(), stage.to_string());
    let last = world.warm.get(&key).and_then(|w| w.session.as_ref());
    if last.is_some_and(Session::live) {
        return Err(format!("{project}'s stage {stage} is warming already"));
    }
    if let Some((found, role)) = world
        .warm_stages(project)
        .into_iter()
        .find(|(s, _)| s.name == stage)
    {
        world.warm_spec(project, &found, role)?;
    }
    Ok(Event::WarmAsked {
        project: project.clone(),
        stage: stage.to_string(),
    })
}
