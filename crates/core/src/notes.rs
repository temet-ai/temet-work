//! Notes: what an agent, a person or an outside client learned on an issue,
//! kept on it so the next agent of a stage, a reviewer or an arbiter reads it
//! instead of a file on one machine. `temet-work note` records one; the loop
//! refuses one it cannot keep with the reason, and the same id again records
//! nothing.

use crate::command::Command;
use crate::ids::{AgentId, IssueId};
use crate::model::{NOTE_BYTES, Note, NoteKind, Role, Stage, Step};
use crate::text::clean;
use crate::world::World;

/// Whether `id` is a UUID in its usual text form: 32 hex digits in groups of
/// 8, 4, 4, 4 and 12, split by hyphens.
pub fn is_uuid(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl World {
    /// The note a `note` command from `by` records: `Ok(None)` when a note with
    /// its id is on record already, as when a writer sends again after a lost
    /// answer, or why it is refused.
    ///
    /// An agent may note only on the open issue it works on, and not the same
    /// text twice; a person or an outside client on any issue, a done one
    /// too, as the history of its work (`temet move-state` sends the results
    /// TemeT kept in files so). A done issue's notes the daemon loaded
    /// without are read in before one is checked ([`crate::Host::rows_wait`]).
    pub fn note(&self, by: Option<&AgentId>, command: &Command) -> Result<Option<Note>, String> {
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
        let text = clean(text).trim().to_string();
        if let Some(known) = self.notes.get(id) {
            if known.issue == *issue
                && known.kind == kind
                && known.text == text
                && known.step == *step
            {
                return Ok(None);
            }
            return Err(format!(
                "note {id} was sent before with another issue, kind, step or text; an id names \
                 one note"
            ));
        }
        let Some(i) = self.issues.get(issue) else {
            return Err(format!("there is no issue {issue}"));
        };
        if let Some(n) = *step {
            self.note_step_refusal(issue, n)?;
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
            match self.notes.get(r) {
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
        let (stage, session) = match by {
            None => (None, None),
            Some(by) => {
                let Some(agent) = self.agents.get(by) else {
                    return Err(format!(
                        "note on {issue} is for the agents that work on it: {by} is not an agent \
                         this daemon started"
                    ));
                };
                if !agent.works_on(issue) {
                    let holds = match (&agent.issue, agent.unassigned) {
                        (Some(i), false) if i != issue => format!("works on {i}"),
                        (Some(_), true) => "was taken off it by a person".to_string(),
                        _ if agent.state == crate::model::AgentState::Ended => {
                            "has ended".to_string()
                        }
                        _ => "works on no issue".to_string(),
                    };
                    return Err(format!(
                        "note on {issue} is for the agents that work on it: {by} {holds}; note \
                         on the issue you work on"
                    ));
                }
                if let Some(same) = self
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
                (
                    Some(Step::of(agent.role).name().to_string()),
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
            round: (i.round > 0).then_some(i.round),
            step: *step,
            session,
            heads: i.heads.clone(),
            replaces: replaces.clone(),
            at: 0,
            at_ms: self.clock.now_ms,
            text,
        }))
    }

    /// Why a note on `issue` may not name its step `step`: the issue has no
    /// such step, or the step was imported and an import can still number it
    /// again, since no step of the issue was started on the daemon
    /// ([`World::import_steps`]).
    fn note_step_refusal(&self, issue: &IssueId, step: u32) -> Result<(), String> {
        let Some(named) = self.steps.get(&(issue.clone(), step)) else {
            return Err(format!(
                "there is no step {step} on {issue}: a note's step names a step of its issue"
            ));
        };
        if named.was.is_some() && self.steps_on(issue).all(|s| s.was.is_some()) {
            return Err(format!(
                "step {step} of {issue} was imported and no step was started on the daemon yet, \
                 so an import can number it again; leave step out"
            ));
        }
        Ok(())
    }

    /// The notes on `issue` this world holds, oldest first, without those a
    /// later note replaces.
    pub fn notes_on(&self, issue: &IssueId) -> Vec<&Note> {
        let on = || self.notes.values().filter(|n| n.issue == *issue);
        let replaced: std::collections::BTreeSet<&str> =
            on().filter_map(|n| n.replaces.as_deref()).collect();
        let mut out: Vec<&Note> = on().filter(|n| !replaced.contains(n.id.as_str())).collect();
        out.sort_by_key(|n| (n.at, n.id.clone()));
        out
    }

    /// The notes on `issue` that a fresh agent of `role` there starts with:
    /// for each role, the latest `handoff` of an agent of its role before it;
    /// a reviewer also every note of the authors, an arbiter those of the
    /// authors and the reviewers, and a refiner of an issue sent back those of
    /// the refiners before it. The handoff comes first, then the rest oldest
    /// first.
    pub fn brief_notes_for(&self, issue: &IssueId, role: Role) -> Vec<&Note> {
        let on = self.notes_on(issue);
        let handoff = on
            .iter()
            .rev()
            .find(|n| n.kind == NoteKind::Handoff && n.role() == Some(role))
            .copied();
        let read: &[Role] = match role {
            Role::Reviewer => &[Role::Author],
            Role::Arbiter => &[Role::Author, Role::Reviewer],
            Role::Refiner => &[Role::Refiner],
            Role::Author | Role::Investigator => &[],
        };
        handoff
            .into_iter()
            .chain(on.into_iter().filter(|n| {
                Some(n.id.as_str()) != handoff.map(|h| h.id.as_str())
                    && n.role().is_some_and(|r| read.contains(&r))
            }))
            .collect()
    }

    /// The notes on `agent`'s issue written by others since the last message
    /// reached it, or since it started: what its next message tells it.
    pub fn notes_since(&self, agent: &AgentId) -> Vec<&Note> {
        let Some(a) = self.agents.get(agent) else {
            return Vec::new();
        };
        let Some(issue) = &a.issue else {
            return Vec::new();
        };
        let since = a.started.max(a.heard);
        self.notes_on(issue)
            .into_iter()
            .filter(|n| n.at > since && n.by.as_ref() != Some(agent))
            .collect()
    }
}

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
