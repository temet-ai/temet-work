//! A person's refine (`temet-work refine`): an issue's title, the checks the
//! person holds it to, and a send to a refiner. `docs/commands.md` says what a
//! send does at each stage; [`World::apply`] carries it out.

pub use temet_work_model::refine::title;

use crate::command::Command;
use crate::event::Event;
use crate::ids::AgentId;
use crate::model::{Check, Issue, Stage, Step};
use crate::placement::Unlisted;
use crate::text::{clean, stage};
use crate::world::World;

/// The event a `refine` from `by` becomes, or why it is refused; none when it
/// changes nothing. Only a person refines; an empty title, a check with an empty
/// done_when and a send [`may_send`] refuses are refused.
pub(crate) fn refined(
    world: &World,
    by: Option<&AgentId>,
    command: &Command,
) -> Result<Option<Event>, String> {
    let Command::Refine {
        issue,
        title: new_title,
        checks,
        send,
    } = command
    else {
        return Err(format!("{} is not refine", command.name()));
    };
    if let Some(by) = by {
        return Err(format!(
            "refine is a person's: {by} is an agent; a refiner sends its plan with \
                 temet-work plan, and a person refines from a shell outside any agent's terminal"
        ));
    }
    let i = world
        .issues
        .get(issue)
        .ok_or_else(|| format!("there is no issue {issue}"))?;
    let new_title = match new_title {
        None => None,
        Some(t) => {
            let t = title(t);
            if t.is_empty() {
                return Err(format!(
                    "a title cannot be empty; {issue} keeps \"{}\"",
                    i.title
                ));
            }
            (t != i.title).then_some(t)
        }
    };
    let checks = match checks {
        None => None,
        Some(list) => {
            let mut kept = Vec::with_capacity(list.len());
            for (n, c) in (1..).zip(list) {
                let done_when = clean(&c.done_when);
                let proven_by = clean(&c.proven_by);
                if done_when.trim().is_empty() {
                    return Err(format!(
                        "every check needs a done_when; check {n} has none{}",
                        if proven_by.trim().is_empty() {
                            String::new()
                        } else {
                            format!(", only proven_by {proven_by:?}")
                        }
                    ));
                }
                kept.push(Check::new(done_when, proven_by));
            }
            (kept != i.person_checks).then_some(kept)
        }
    };
    if *send {
        may_send(world, i)?;
    }
    if new_title.is_none() && checks.is_none() && !send {
        return Ok(None);
    }
    Ok(Some(Event::Refined {
        issue: issue.clone(),
        title: new_title,
        checks,
        send: *send,
    }))
}

/// Why `issue` cannot go to a refiner now: the daemon is held, the issue is
/// merging, done or has a pull request merged, no group in scope refines it,
/// or its refiner has no folder on its machine.
pub(crate) fn may_send(world: &World, i: &Issue) -> Result<(), String> {
    let id = &i.id;
    if world.held {
        return Err(format!(
            "{id} is not sent to a refiner while the daemon is held: a send stops the agents \
                 at work, which the hold lets finish their turn. Run temet-work resume first, or \
                 save without send"
        ));
    }
    match i.stage {
        Stage::Done => {
            return Err(format!(
                "{id} is done, so it is not sent to a refiner: a done issue is worked again \
                     by reopening it in its tracker"
            ));
        }
        Stage::Merging => {
            return Err(format!(
                "{id} is {}, so it is not sent to a refiner: a merge is not undone",
                stage(i.stage)
            ));
        }
        _ => {}
    }
    if !i.merged.is_empty() {
        let merged: Vec<String> = i.merged.iter().map(ToString::to_string).collect();
        return Err(format!(
            "{id} has its pull request in {} merged, so it is not sent to a refiner: a merge \
                 is not undone",
            merged.join(" and ")
        ));
    }
    if i.stage == Stage::New {
        if !world.groups.values().any(|g| world.takes(g, i)) {
            return Err(format!(
                "no group's scope covers {id}, so no group takes it for refining: a group \
                     takes issues of its projects and areas, in its milestones when it names any"
            ));
        }
    } else if let Some(group) = i.group.as_ref().and_then(|g| world.groups.get(g))
        && group.does(Step::Refine)
        && let Some(unlisted) = world.unlisted(group, i)
    {
        let why = match unlisted {
            Unlisted::Project(p) => format!("{p} is not a project of {}", group.id),
            Unlisted::Area(a) => format!("{a} is not an area of {}", group.id),
            Unlisted::Milestone(m) => format!("{m} is not a milestone of {}", group.id),
            Unlisted::NoMilestone => {
                format!("it has no milestone, and {} names some", group.id)
            }
        };
        return Err(format!(
            "{id} has left the scope of {}, so no refiner is started on it: {why}",
            group.id
        ));
    }
    if world.sending_group(i).is_none() {
        return Err(format!(
            "{id} is not sent to a refiner: {}, so none would plan it",
            World::none_does(i, Step::Refine)
        ));
    }
    Ok(())
}
