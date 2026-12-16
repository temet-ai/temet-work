use crate::model::{Issue, Stage};
use crate::selection::{Deferred, StageStart};

impl StageStart {
    pub fn merge(&self) -> bool {
        self.role.is_none() && self.command.is_none() && self.discussion.is_none()
    }
}

impl Issue {
    pub fn merge_request(&self) -> Option<&StageStart> {
        self.selection.start.as_ref().filter(|r| r.merge())
    }

    /// The merge execution and the accepted request a merge runs under.
    pub fn merge_attempt(&self) -> (u32, Option<u64>) {
        (
            self.selection.merge_execution,
            self.merge_request().map(|_| self.selection.requests),
        )
    }

    pub fn waits_to_merge(&self) -> bool {
        matches!(
            self.selection.deferred.as_deref(),
            Some(Deferred::Resume(Stage::Merging))
        )
    }

    /// Puts an issue that waits after its review back where the review left it
    /// ([`World::waits_after_review`]).
    pub fn reopen_approval(&mut self) {
        let stage = match self.selection.deferred.as_deref() {
            Some(Deferred::Resume(Stage::Merging)) => Stage::Merging,
            Some(Deferred::Advance {
                phase: phase @ (Stage::InReview { .. } | Stage::Arbitration { .. }),
                ..
            }) => *phase,
            _ => return,
        };
        self.selection.deferred = None;
        self.stage = stage;
    }
}
