//! What a change does to its tests, as the reviewer is told: the tests and
//! assertions a pull request removes or skips, and the plan's bug test run at the
//! merge base and the head (`World::waits_for_bug_test`).

pub use temet_work_model::tests_changed::{
    BugRun, ChangeSize, RUN_TAIL_BYTES, RUN_TAIL_LINES, ReadyTests, RunOutcome, TAIL_BYTES,
    TAIL_LINES, TEXT_CHARS, TestChange, TestChangeKind, TestReport, TestRun, cut_text,
    is_test_path, tail, tail_lines,
};

use crate::effect::Effect;
use crate::model::{Issue, Role, Stage};
use crate::world::World;

impl World {
    /// The review round of `issue` that waits on the plan's bug test: the issue
    /// is in review, not approved or waived, its plan names a bug test, and the
    /// round's report has no run yet.
    pub fn bug_test_due(&self, issue: &Issue) -> Option<u8> {
        let Stage::InReview { round } = issue.stage else {
            return None;
        };
        if issue.preparing().is_some()
            || issue.review_ok
            || issue.review_waived
            || issue.in_pre_worktree_review()
        {
            return None;
        }
        issue.plan.as_ref()?.bug_test.as_ref()?;
        let tests = issue.tests.as_ref()?;
        (tests.round == round && tests.bug.is_none()).then_some(round)
    }

    /// Whether `effect` starts or tells the reviewer of a round that waits on
    /// the plan's bug test ([`World::bug_test_due`]). The loop drops it; the
    /// [`crate::Event::BugTestRan`] that ends the wait asks for the round.
    pub(crate) fn waits_for_bug_test(&self, effect: &Effect) -> bool {
        let due = |issue| self.issues.get(issue).and_then(|i| self.bug_test_due(i));
        match effect {
            Effect::StartReview { issue, .. }
            | Effect::StartAgent {
                issue,
                role: Role::Reviewer,
                ..
            } => due(issue).is_some(),
            _ => false,
        }
    }
}
