//! Messages between the agents of one issue (`temet-work tell`). A message moves
//! no stage; it is taken by a working recipient ([`crate::tell::hear`]), else typed once
//! its turn ends, or resumes the role's last session when none runs.

pub(crate) use temet_work_model::tell::PAGE;
use temet_work_model::tell::{HEAR_BYTES, MESSAGE_BYTES, SEPARATOR};

use crate::command::Command;
use crate::ids::AgentId;
use crate::model::{Agent, Message, PeerMessage, Role, Stage};
use crate::text::clean;
use crate::world::World;

/// The messages `agent` takes while its turn goes on, oldest first: those waiting for
/// its role, up to [`HEAR_BYTES`] of the text it would be typed. None for an agent a
/// person stopped, one not yet briefed, or one that no longer works on a live issue.
pub fn hear<'w>(world: &'w World, agent: &Agent) -> Vec<&'w Message> {
    let Some(issue) = agent.issue.as_ref() else {
        return Vec::new();
    };
    let Some(i) = world.issues.get(issue) else {
        return Vec::new();
    };
    let reaches = agent.discussion.is_none()
        && i.stage != Stage::Done
        && !world.paused(i)
        && !world.person_stops.contains_key(&agent.id)
        && !agent.awaits_brief()
        && crate::command::taken_off(agent, issue).is_none()
        && world
            .running(issue, agent.role)
            .is_some_and(|a| a.id == agent.id);
    if !reaches {
        return Vec::new();
    }
    let mut used = 0;
    let mut taken = Vec::new();
    for m in world.unheard(issue, agent.role) {
        if m.change.is_some() {
            continue;
        }
        used += crate::brief::told_on(i, m).len() + SEPARATOR.len();
        if used > HEAR_BYTES {
            break;
        }
        taken.push(m);
    }
    taken
}

/// The message a `tell` from `by` records, or why it is refused. Only an
/// agent working on the issue may tell another of its roles, and a tell
/// that needs a session it cannot resume is refused with the reason.
pub(crate) fn tell(
    world: &World,
    by: Option<&AgentId>,
    command: &Command,
) -> Result<Message, String> {
    let name = command.name();
    let (issue, text) = match command {
        Command::Tell { issue, text, .. }
        | Command::Ask { issue, text, .. }
        | Command::Answer { issue, text, .. } => (issue, text),
        _ => return Err(format!("{name} sends no message")),
    };
    let Some(by) = by else {
        return Err(format!(
            "{name} for {issue} is for the agents that work on it: a person reads and writes \
                 notes (temet-work notes, temet-work note) or types into an agent's terminal"
        ));
    };
    let Some(agent) = world.agents.get(by) else {
        return Err(format!(
            "{name} for {issue} is for the agents that work on it: {by} is not an agent this \
                 daemon started"
        ));
    };
    if let Some(why) = crate::command::taken_off(agent, issue) {
        return Err(format!(
            "{name} for {issue} is for the agents that work on it: {why}"
        ));
    }
    if agent.issue.as_ref() != Some(issue) {
        let holds = agent.issue.as_ref().map_or_else(
            || "works on no issue".to_string(),
            |i| format!("works on {i}"),
        );
        return Err(format!(
            "{name} for {issue} is for the agents that work on it: {by} {holds}, and a message \
                 reaches only the agents of the sender's own issue"
        ));
    }
    let Some(i) = world.issues.get(issue) else {
        return Err(format!("there is no issue {issue}"));
    };
    if i.stage == Stage::Done {
        return Err(format!(
            "{issue} is done, so its agents receive no new messages"
        ));
    }
    if let Some(why) = crate::moves::moved_past(world, agent, name) {
        return Err(why);
    }
    if !matches!(command, Command::Tell { .. })
        && (agent.awaits_brief()
            || !agent.works_on(issue)
            || !world.agent_is_active_for_stage(agent, i)
            || !matches!(
                agent.role,
                Role::Author | Role::Refiner | Role::Reviewer | Role::Arbiter
            ))
    {
        return Err(format!("{by} is not active on {issue}"));
    }
    let (to, peer) = match command {
        Command::Tell { role, .. } => (Role::parse(role)?, None),
        Command::Ask { role, .. } => {
            let role = Role::parse(role)?;
            if !matches!(role, Role::Author | Role::Refiner | Role::Reviewer) {
                return Err(format!(
                    "ask a refiner, author or reviewer on {issue}. For a ruling use temet-work arbitrate {issue} -"
                ));
            }
            let n = u32::try_from(i.peers.entries.len() + 1).map_err(|_| "too many questions")?;
            (role, Some(PeerMessage::Question(n)))
        }
        Command::Answer { question, .. } => {
            let q = question
                .checked_sub(1)
                .and_then(|n| i.peers.entries.get(n as usize))
                .ok_or_else(|| format!("no peer question {question} on {issue}"))?;
            if q.answer.is_some() || q.closed.is_some() {
                return Err(format!("question {question} on {issue} is closed"));
            }
            let asked = &i.messages[q.question];
            if asked.to != agent.role {
                return Err(format!(
                    "only the {} may answer question {question} on {issue}",
                    asked.to.name()
                ));
            }
            (asked.from_role, Some(PeerMessage::Answer(*question)))
        }
        _ => unreachable!(),
    };
    if to == Role::Investigator {
        return Err(format!(
            "tell reaches the refiner, author, reviewer or arbiter of {issue}; an \
                 investigator works on no issue"
        ));
    }
    if to == agent.role {
        return Err(format!(
            "{by} is the {} of {issue}: {name} another of its roles",
            to.name()
        ));
    }
    let text = clean(text).trim().to_string();
    if text.is_empty() {
        return Err(format!(
            "{name} for {issue} has no text: give the message on standard input"
        ));
    }
    let limit = if peer.is_some() {
        8 * 1024
    } else {
        MESSAGE_BYTES
    };
    if text.len() > limit {
        return Err(format!(
            "the message is {} bytes, over the {limit} a message may hold; write the full finding as a note and send a shorter message",
            text.len()
        ));
    }
    match world.running(issue, to) {
        Some(a) if world.person_stops.contains_key(&a.id) => {
            return Err(format!(
                "a person stopped {}, the {} of {issue}, so it is told nothing; write a note \
                     instead: temet-work note {issue} --kind finding -",
                a.id,
                to.name()
            ));
        }
        Some(_) => {}
        None if world.stopped_issues.contains_key(issue) => {
            return Err(format!(
                "a person stopped {issue}, so no {} starts to hear a message; write a note instead: temet-work note {issue} --kind finding -",
                to.name()
            ));
        }
        None if world.needs(i, to) => {}
        None => {
            world.call_of(issue, to)?;
        }
    }
    Ok(Message {
        n: u32::try_from(world.messages_on(issue).len()).unwrap_or(u32::MAX - 1) + 1,
        issue: issue.clone(),
        from: by.clone(),
        from_role: agent.role,
        to,
        text,
        at: 0,
        heard_by: None,
        change: None,
        not_heard: None,
        peer,
    })
}

#[cfg(test)]
#[path = "tell_tests.rs"]
pub(crate) mod tests;
