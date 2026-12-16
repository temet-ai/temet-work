use crate::ids::ProjectId;
use crate::schedule_run::Execution;
use crate::{Stream, World};

/// Why this daemon decides no schedule of `project`, naming the daemon that does.
pub fn schedule_holder_refusal(world: &World, project: &ProjectId) -> Option<String> {
    if world.decides(&Stream::Project(project.clone())) {
        return None;
    }
    Some(match world.claims.as_ref()?.project_holder(project) {
        (_, Some(why)) => format!("work on {project} is paused: {why}"),
        (Some(holder), None) => format!(
            "{project} is worked by {holder}, which holds its claim: send this to that daemon"
        ),
        (None, None) => format!("no daemon holds the claim for {project} yet"),
    })
}

/// One run of a schedule, by the number `schedule PROJECT` shows.
pub fn schedule_run_of<'w>(
    world: &'w World,
    project: &ProjectId,
    name: &str,
    run: u64,
) -> Result<&'w Execution, String> {
    match world.schedule_runs.get(&(project.clone(), run)) {
        Some(e) if e.run.name == name => Ok(e),
        Some(e) => Err(format!(
            "run {run} of {project} belongs to {}, not {name}",
            e.run.name
        )),
        None => Err(format!("{project} keeps no run {run} of {name}")),
    }
}
