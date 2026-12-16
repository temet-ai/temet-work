//! Notes: what an agent, a person or an outside client learned on an issue,
//! kept on it for the agents that come after. `temet-work note` records one;
//! the same id again records nothing.

use crate::ids::{AgentId, IssueId};
use crate::model::{Note, NoteKind, Role};
use crate::world::World;
pub use temet_work_model::notes::is_uuid;

impl World {
    pub fn note_chain<'a>(&'a self, note: &'a Note) -> std::collections::BTreeSet<&'a str> {
        let mut seen = std::collections::BTreeSet::new();
        let mut current = Some(note);
        while let Some(n) = current {
            if n.issue != note.issue || !seen.insert(n.id.as_str()) {
                break;
            }
            current = n.replaces.as_ref().and_then(|id| self.notes.get(id));
        }
        seen
    }
}

impl World {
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
}

impl World {
    /// The notes on `issue` that a fresh agent of `role` there starts with: the
    /// latest `handoff` of its role, then the notes of the roles it judges or
    /// follows, oldest first.
    pub fn brief_notes_for(&self, issue: &IssueId, role: Role) -> Vec<&Note> {
        let on = self.notes_on(issue);
        let handoff = on
            .iter()
            .rev()
            .find(|n| n.kind == NoteKind::Handoff && n.role() == Some(role))
            .copied();
        let pre_worktree = self
            .issues
            .get(issue)
            .is_some_and(crate::model::Issue::in_pre_worktree_review);
        let source_note = self
            .issues
            .get(issue)
            .and_then(|i| i.active_review())
            .and_then(|r| r.source_note.as_deref());
        let read: &[Role] = match role {
            Role::Reviewer if pre_worktree => &[Role::Refiner],
            Role::Reviewer => &[Role::Author],
            Role::Arbiter if pre_worktree => &[Role::Refiner, Role::Reviewer],
            Role::Arbiter => &[Role::Author, Role::Reviewer],
            Role::Refiner => &[Role::Refiner],
            Role::Author | Role::Investigator | Role::Analyst => &[],
        };
        handoff
            .into_iter()
            .chain(on.into_iter().filter(|n| {
                Some(n.id.as_str()) != handoff.map(|h| h.id.as_str())
                    && if n.kind == NoteKind::Result
                        && ((pre_worktree && n.role() == Some(Role::Refiner))
                            || (source_note.is_some() && n.role() == Some(Role::Author)))
                    {
                        source_note == Some(n.id.as_str())
                    } else {
                        n.role().is_some_and(|r| read.contains(&r))
                    }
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
