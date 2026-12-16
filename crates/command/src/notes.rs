//! Notes: what an agent, a person or an outside client learned on an issue,
//! kept on it for the agents that come after. `temet-work note` records one;
//! the same id again records nothing.

pub use temet_work_model::notes::is_uuid;

use crate::command::Command;
use crate::ids::{AgentId, IssueId};
use crate::model::{NOTE_BYTES, Note, NoteKind, Role, Stage, Step};
use crate::text::clean;
use crate::world::World;

pub(crate) fn result_edits(world: &World, note: &Note) -> Vec<crate::Event> {
    use crate::Event;
    use crate::model::{Message, ResultChange};
    let mut out = vec![];
    let Some(old) = note.replaces.as_ref().and_then(|id| world.notes.get(id)) else {
        return out;
    };
    if old.text == note.text {
        return out;
    }
    let chain = world.note_chain(old);
    let issue = &note.issue;
    let mut n = u32::try_from(world.messages_on(issue).len()).unwrap_or(u32::MAX);
    let same = old
        .text
        .chars()
        .zip(note.text.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let excerpt = |s: &str| {
        s.chars()
            .skip(same.saturating_sub(60))
            .take(240)
            .collect::<String>()
    };
    for step in world.steps_on(issue) {
        let Some(run) = &step.by_loop else { continue };
        let (Some(reader), Some(to)) = (&run.agent, run.role) else {
            continue;
        };
        let Some((_, read)) = step
            .first_reads()
            .find(|(_, r)| chain.contains(r.note.as_str()))
        else {
            continue;
        };
        if !run.stale {
            let mut changed = step.clone();
            changed.by_loop.as_mut().unwrap().stale = true;
            changed.version += 1;
            out.push(Event::StepChanged { step: changed });
        }
        n = n.saturating_add(1);
        let from = note
            .by
            .clone()
            .unwrap_or_else(|| AgentId::new("person/client"));
        let text = format!(
            "{from} changed note {} on {issue}, first read as {} by step {}. New note {}.\nBefore: {}\nAfter: {}\nRead the current notes with temet-work notes {issue}. No reply is needed.",
            old.id,
            read.note,
            step.step,
            note.id,
            excerpt(&old.text),
            excerpt(&note.text)
        );
        let message = Message {
            n,
            issue: issue.clone(),
            from_role: world.agents.get(&from).map_or(to, |a| a.role),
            from,
            to,
            text,
            at: 0,
            heard_by: None,
            not_heard: None,
            peer: None,
            change: Some(ResultChange {
                reader: reader.clone(),
                step: step.step,
                session: step
                    .session
                    .clone()
                    .or_else(|| world.agents.get(reader)?.session_id.clone()),
                edit: note.id.clone(),
            }),
        };
        let failure = world.change_failure(&message);
        out.push(Event::MessageSent { message });
        out.extend(failure);
    }
    out
}

/// The note a `note` command from `by` records: `Ok(None)` when a note with
/// its id is on record already, or why it is refused. An agent may note only
/// on the open issue it works on; a person or an outside client on any issue.
pub fn note(
    world: &World,
    by: Option<&AgentId>,
    command: &Command,
) -> Result<Option<Note>, String> {
    let Command::Note {
        issue,
        id,
        kind,
        text,
        replaces,
        step,
    } = command
    else {
        return Err(format!("{} is not note", command.name()));
    };
    if !is_uuid(id) {
        return Err(format!(
            "a note's id is a UUID its writer makes, such as \
                 0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b; {id:?} is not one"
        ));
    }
    let kind = NoteKind::parse(kind)?;
    let text = crate::redact::text(clean(text).trim()).into_owned();
    if let Some(known) = world.notes.get(id) {
        if known.issue == *issue
            && known.kind == kind
            && known.text == text
            && (known.step == *step
                || (step.is_none()
                    && by.is_some()
                    && known.by.as_ref() == by
                    && known
                        .step
                        .and_then(|n| world.steps.get(&(issue.clone(), n)))
                        .and_then(|s| s.by_loop.as_ref())
                        .and_then(|l| l.agent.as_ref())
                        == by))
        {
            return Ok(None);
        }
        return Err(format!(
            "note {id} was sent before with another issue, kind, step or text; an id names \
                 one note"
        ));
    }
    let Some(i) = world.issues.get(issue) else {
        return Err(format!("there is no issue {issue}"));
    };
    if let Some(n) = *step {
        note_step_refusal(world, issue, n)?;
    }
    if i.stage == Stage::Done && by.is_some() {
        return Err(format!(
            "{issue} is done, so its agents note nothing more on it; temet-work notes \
                 {issue} prints the ones it has"
        ));
    }
    if text.is_empty() {
        return Err("a note needs its text".into());
    }
    if text.len() > NOTE_BYTES {
        return Err(format!(
            "a note holds at most {NOTE_BYTES} bytes, what the database can index, and this \
                 one has {}",
            text.len()
        ));
    }
    if let Some(r) = replaces {
        match world.notes.get(r) {
            Some(n) if n.issue == *issue => {}
            Some(n) => {
                return Err(format!(
                    "note {r} is on {}, not {issue}; a note replaces one on its own issue",
                    n.issue
                ));
            }
            None => return Err(format!("{issue} has no note {r} to replace")),
        }
    }
    let (stage, round, session) = match by {
        None => (None, (i.round > 0).then_some(i.round), None),
        Some(by) => {
            let Some(agent) = world.agents.get(by) else {
                return Err(format!(
                    "note on {issue} is for the agents that work on it: {by} is not an agent \
                         this daemon started"
                ));
            };
            if !agent.works_on(issue) {
                let holds = match (&agent.issue, agent.unassigned) {
                    (Some(i), false) if i != issue => format!("works on {i}"),
                    (Some(_), true) => "was taken off it by a person".to_string(),
                    _ if agent.state == crate::model::AgentState::Ended => "has ended".to_string(),
                    _ => "works on no issue".to_string(),
                };
                return Err(format!(
                    "note on {issue} is for the agents that work on it: {by} {holds}; note \
                         on the issue you work on"
                ));
            }
            if kind == NoteKind::Result && !world.agent_is_active_for_stage(agent, i) {
                return Err(format!("{by} no longer runs the current stage of {issue}"));
            }
            if let Some(same) = world
                .notes
                .values()
                .find(|n| n.issue == *issue && n.by.as_ref() == Some(by) && n.text == text)
            {
                return Err(format!(
                    "{by} noted this text on {issue} already, as note {}; a note says \
                         something new",
                    same.id
                ));
            }
            let stage_round = agent
                .stage
                .as_deref()
                .and_then(|s| i.flow.as_ref()?.stage_rounds.get(s).copied())
                .or_else(|| (i.round > 0).then_some(i.round));
            (
                Some(Step::of(agent.role).name().to_string()),
                stage_round,
                agent.session_id.clone(),
            )
        }
    };
    Ok(Some(Note {
        id: id.clone(),
        issue: issue.clone(),
        kind,
        by: by.cloned(),
        stage,
        round,
        step: step.or_else(|| by.and_then(|a| world.agent_step(issue, a))),
        session,
        heads: i.heads.clone(),
        replaces: replaces.clone(),
        at: 0,
        at_ms: world.clock.now_ms,
        text,
    }))
}

/// Why a note on `issue` may not name its step `step`: the issue has no
/// such step, or an import can still number it again
/// ([`crate::steps::import_steps`]).
fn note_step_refusal(world: &World, issue: &IssueId, step: u32) -> Result<(), String> {
    let Some(named) = world.steps.get(&(issue.clone(), step)) else {
        return Err(format!(
            "there is no step {step} on {issue}: a note's step names a step of its issue"
        ));
    };
    if named.was.is_some() && world.steps_on(issue).all(|s| s.was.is_some()) {
        return Err(format!(
            "step {step} of {issue} was imported and no step was started on the daemon yet, \
                 so an import can number it again; leave step out"
        ));
    }
    Ok(())
}

/// The latest result note written by an eligible producer agent for `issue` and `role`
/// in the current stage execution, ignoring findings, handoffs and other roles' notes.
pub fn producer_result_note<'w>(
    world: &'w World,
    issue: &IssueId,
    by: Option<&AgentId>,
    role: Role,
    generation: Option<u32>,
) -> Option<&'w Note> {
    world.notes_on(issue).into_iter().rev().find(|note| {
        note.kind == NoteKind::Result
            && note.role() == Some(role)
            && by.is_none_or(|sender| note.by.as_ref() == Some(sender))
            && note
                .by
                .as_ref()
                .and_then(|id| world.agents.get(id))
                .is_some_and(|agent| agent.execution == generation && !world.before_move(agent))
    })
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
