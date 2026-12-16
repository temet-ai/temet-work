use super::{Change, Overlap, Trigger, Verb, gallery, plan::Definition};
use crate::ids::{AgentId, ProjectId};
use crate::version::Version;
use crate::{Event, World};

/// A schedule by name and whether its file enables it, or why none is meant.
pub fn schedule_named<'w>(
    world: &'w World,
    project: &ProjectId,
    name: &str,
) -> Result<(&'w Definition, bool), String> {
    world.configured(project)?;
    let plan = world.schedule_plans.get(project);
    plan.and_then(|plan| plan.named(name)).ok_or_else(|| {
        let named = format!("schedule {name} ");
        plan.into_iter()
            .flat_map(|plan| plan.problems())
            .find(|why| why.starts_with(&named))
            .cloned()
            .unwrap_or_else(|| format!("{project} has no schedule {name}"))
    })
}

/// The version of a schedule that `on` and `off` compare.
pub fn schedule_version(world: &World, project: &ProjectId, name: &str) -> Result<Version, String> {
    let (d, _) = schedule_named(world, project, name)?;
    Ok(world.switch_version(project, name, d))
}

/// The event a schedule command becomes, none for a read, or why it is refused.
pub(crate) fn schedule_event(
    world: &World,
    by: Option<&AgentId>,
    project: &ProjectId,
    verb: &Verb,
) -> Result<Option<Event>, String> {
    if verb.changes()
        && let Some(by) = by
    {
        return Err(format!(
            "changing a schedule is a person's: {by} is an agent"
        ));
    }
    world.configured(project)?;
    let event = |name: &str, change| Some(super::plan::event(project, name, change));
    match verb {
        Verb::List | Verb::Gallery => Ok(None),
        Verb::Test { name, .. } => schedule_named(world, project, name).map(|_| None),
        Verb::Match {
            kind,
            key,
            patterns,
        } => Trigger::of(*kind, key, patterns).map(|_| None),
        Verb::Report { name, run } => {
            crate::schedule::summary::schedule_run_of(world, project, name, *run).map(|_| None)
        }
        Verb::Copy { name } => gallery::find(name).map(|_| None),
        Verb::Add { .. } => schedule_addition(world, project, verb).map(|_| None),
        Verb::Switch { name, on, .. } => {
            let (_, enabled) = schedule_named(world, project, name)?;
            if let Some(why) = crate::schedule::summary::schedule_holder_refusal(world, project) {
                return Err(why);
            }
            if !enabled {
                return Err(format!(
                    "{name} is disabled in the file that defines it: change enabled there"
                ));
            }
            let off = world
                .schedule_queues
                .get(project)
                .is_some_and(|q| q.off(name));
            Ok((off == *on)
                .then(|| event(name, Change::Switched { off: !on }))
                .flatten())
        }
        Verb::Run { name } => {
            schedule_run_refusal(world, project, name)?;
            Ok(event(name, Change::Asked))
        }
    }
}

fn schedule_run_refusal(world: &World, project: &ProjectId, name: &str) -> Result<(), String> {
    let (d, enabled) = schedule_named(world, project, name)?;
    if let Some(why) = crate::schedule::summary::schedule_holder_refusal(world, project) {
        return Err(why);
    }
    let queue = world.schedule_queues.get(project);
    if !enabled || queue.is_some_and(|q| q.off(name)) {
        return Err(format!("{name} is off: turn it on to run it"));
    }
    if let Some(why) = world.schedule_blocked(project, d) {
        return Err(format!("{name} cannot run because {why}"));
    }
    let Some(e) = queue
        .and_then(|q| q.entries.get(name))
        .filter(|e| e.key == d.key && !e.dormant)
    else {
        return Err(format!(
            "{name} waits for the zone {} to be read: send this again",
            d.schedule.zone
        ));
    };
    match e.active.keys().next() {
        Some(run) if d.schedule.overlap == Overlap::Skip => Err(format!(
            "{name} skips a start while a run is active, and run {run} has not ended"
        )),
        _ => Ok(()),
    }
}

/// The machine file edit an `add` becomes.
pub fn schedule_addition(
    world: &World,
    project: &ProjectId,
    verb: &Verb,
) -> Result<crate::machine::MachineChange, String> {
    let Verb::Add { name, block } = verb else {
        return Err("only add changes the machine file".into());
    };
    let block = match block {
        Some(block) => block.clone(),
        None => gallery::find(name)?.block.to_owned(),
    };
    gallery::definition(name, &block)?;
    if let Ok((d, _)) = schedule_named(world, project, name) {
        let place = if d.personal {
            "your personal schedules"
        } else {
            "its flow file"
        };
        return Err(format!("{project} already has {name} in {place}"));
    }
    Ok(crate::machine::MachineChange::ScheduleAdd {
        project: project.0.clone(),
        id: name.clone(),
        block: gallery::personal_block(&project.0, &block),
    })
}
