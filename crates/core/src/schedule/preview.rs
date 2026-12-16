use super::{Cause, Run, Timing, Waiting};
use crate::ids::ProjectId;
use crate::repository_change::{Change, Detail, Source};
use crate::{World, redact};

/// The answer to `schedule PROJECT test NAME`: what a run would do, and what keeps it waiting.
pub(super) fn schedule_preview(
    world: &World,
    project: &ProjectId,
    name: &str,
    event: Option<&Detail>,
) -> Result<String, String> {
    let (d, enabled) = crate::schedule::control::schedule_named(world, project, name)?;
    let timing = &d.schedule.timing;
    let mut out = format!("{name} starts {}\n", timing.words());
    let mut payload = None;
    match (timing, event) {
        (Timing::On(trigger), Some(detail)) => {
            let change = Change {
                project: project.clone(),
                id: "test".into(),
                at_ms: world.clock.now_ms,
                source: Source::Person,
                detail: detail.clone(),
            };
            let kind = detail.kind().name();
            match trigger.check(&change) {
                Err(why) => {
                    out.push_str(&format!(
                        "this {kind} change does not start it: {why}\nnothing was started\n"
                    ));
                    return Ok(out);
                }
                Ok(found) => {
                    out.push_str(&format!("this {kind} change starts it\n"));
                    for (key, text) in &found.captures {
                        out.push_str(&format!("  {{match.{key}}} is {text}\n"));
                    }
                    payload = Some(Box::new(found));
                }
            }
        }
        (Timing::On(trigger), None) => {
            out.push_str(&format!("it waits for {}", trigger.kind.name()));
            for (key, patterns) in trigger.filters() {
                out.push_str(&format!(", {key} matching {}", patterns.join(" or ")));
            }
            out.push_str("\ngive --event KIND KEY=VALUE... to try a change\n");
        }
        (_, Some(detail)) => {
            out.push_str(&format!(
                "it does not start on {} changes\nnothing was started\n",
                detail.kind().name()
            ));
            return Ok(out);
        }
        (Timing::After(previous), None) => {
            out.push_str(&format!("it runs when {previous} ends\n"));
        }
        (_, None) => match world.schedule_next(project, name, d) {
            Some(at) => out.push_str(&format!("its next time is {}\n", world.clock_time(at))),
            None => out.push_str(&format!(
                "its next time is unknown until the zone {} is read\n",
                d.schedule.zone
            )),
        },
    }
    let queue = world.schedule_queues.get(project);
    let arrival = queue.map_or(0, |q| q.serial).saturating_add(1);
    let run = Run {
        name: name.to_owned(),
        id: arrival,
        input: Waiting {
            due_ms: world.clock.now_ms,
            arrival,
            attempt: 0,
            causes: vec![Cause::Person],
            payload,
        },
        work: d.schedule.work.clone(),
    };
    out.push_str(&redact::text(&world.schedule_work(project, d, &run)));
    let mut waits = Vec::new();
    if !enabled {
        waits.push("its file disables it".to_owned());
    }
    if queue.is_some_and(|q| q.off(name)) {
        waits.push("a person turned it off".into());
    }
    waits.extend(world.schedule_blocked(project, d));
    waits.extend(
        queue
            .and_then(|q| q.entries.get(name))
            .filter(|e| e.key == d.key)
            .and_then(|e| world.schedule_wait(e, d)),
    );
    if run.work.action.on_machine() {
        let machines = world.schedule_machines(&run);
        let tried: Vec<_> = machines
            .iter()
            .map(|m| world.schedule_place(project, &run, m))
            .collect();
        if let Some(Ok(target)) = tried.iter().find(|t| t.is_ok())
            && let (Some(given), Some(account)) = (&target.routed, &target.account)
        {
            let effort = given
                .effort
                .as_ref()
                .map_or_else(String::new, |e| format!(" {e}"));
            out.push_str(&format!(
                "it runs {} {}{effort} on {} ({} of route {})\n",
                account.runtime, given.model, target.machine, given.agent, given.route
            ));
            let named: Vec<_> = ["program", "model", "effort"]
                .into_iter()
                .filter_map(|key| Some(format!("{key} {}", run.work.option(key)?)))
                .filter(|_| !d.personal)
                .collect();
            if !named.is_empty() {
                out.push_str(&format!(
                    "the route passes over the schedule's {}\n",
                    named.join(", ")
                ));
            }
        }
        if !tried.iter().any(Result::is_ok) {
            waits.extend(tried.into_iter().filter_map(Result::err));
        }
    }
    if waits.is_empty() {
        out.push_str("nothing keeps it waiting now\n");
    } else {
        out.push_str(&format!("it would wait: {}\n", waits.join("; ")));
    }
    out.push_str("nothing was started\n");
    Ok(out)
}
