//! Questions an agent puts to the arbiter (`temet-work arbitrate`) and the arbiter's
//! rulings on them (`temet-work rule --question`). A question is a record on its
//! issue; while one is open the issue needs an arbiter.

pub use temet_work_model::question::stalled_text;

use crate::ids::IssueId;
use crate::model::{DecisionKind, Role};
use crate::world::World;
use std::hash::{Hash, Hasher};

impl World {
    /// The number the next question on `issue` takes.
    pub fn question_number(&self, issue: &IssueId) -> u32 {
        self.issues.get(issue).map_or(0, |i| {
            u32::try_from(i.questions.len()).unwrap_or(u32::MAX - 1) + 1
        })
    }
}

impl World {
    /// Whether `agent` has a question open on its issue, so its reminders wait for the ruling.
    pub fn asked_arbiter(&self, agent: &crate::model::Agent) -> bool {
        agent
            .issue
            .as_ref()
            .and_then(|id| self.issues.get(id))
            .is_some_and(|i| {
                i.questions
                    .iter()
                    .any(|q| q.ruled.is_none() && q.from_role == agent.role)
            })
    }

    /// A number that changes when something of `issue` moves: a note, a message that is not a
    /// ruling, a decision, a question an agent asked and the head of a pull request. A question
    /// the runner raised for a stalled agent, and its ruling, are not movement.
    pub fn movement(&self, issue: &IssueId) -> u64 {
        let Some(i) = self.issues.get(issue) else {
            return 0;
        };
        let stalled = |n: u32| i.questions.iter().any(|q| q.n == n && q.stall);
        let notes = self.notes.values().filter(|n| &n.issue == issue).count();
        let messages = i
            .messages
            .iter()
            .filter(|m| !m.text.starts_with(crate::brief::RULING))
            .count();
        let decisions = self
            .decisions
            .values()
            .filter(|d| &d.issue == issue)
            .filter(|d| !matches!(d.kind, DecisionKind::Question { n } if stalled(n)))
            .count();
        let questions = i.questions.iter().filter(|q| !q.stall).count();
        let heads: Vec<(&str, &str)> = i
            .heads
            .iter()
            .map(|(p, h)| (p.0.as_str(), h.as_str()))
            .collect();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (notes, messages, decisions, questions, heads).hash(&mut hasher);
        hasher.finish()
    }

    /// Whether the runner already raised a question for `role` of `issue` in the stretch of no
    /// movement that `moved` ends.
    pub fn stall_asked(&self, issue: &IssueId, role: Role, moved: u64) -> bool {
        self.issues.get(issue).is_some_and(|i| {
            i.questions
                .iter()
                .any(|q| q.stall && q.from_role == role && q.moved == moved)
        })
    }
}
