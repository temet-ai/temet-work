//! The shared role demand used by launch, waiting and cleanup decisions.

use crate::model::{Issue, Role, Stage};

/// Whether a role has work now, may be needed later, or is finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Demand {
    Needed,
    Retained,
    Finished,
}

/// The role's demand at this stage, including questions outside arbitration.
pub fn demand(issue: &Issue, role: Role) -> Demand {
    let needed = if role == Role::Arbiter
        && issue.stage != Stage::Done
        && issue.open_question().is_some()
    {
        true
    } else {
        match (issue.stage, role) {
            (Stage::Refining, Role::Refiner)
            | (Stage::Working | Stage::Fixing { .. }, Role::Author) => true,
            (Stage::InReview { .. }, Role::Author) => issue.fixing_in_review(),
            (_, Role::Reviewer) if issue.accepts_reviews() && issue.active_review().is_some() => {
                issue
                    .active_reviews()
                    .any(|r| !r.arbitrating && (r.pre_worktree || !issue.in_session()))
            }
            (_, Role::Arbiter) if issue.in_session() => {
                issue.active_reviews().any(|r| r.arbitrating)
            }
            (Stage::InReview { .. }, Role::Reviewer)
            | (Stage::Arbitration { .. }, Role::Arbiter) => !issue.review_ok,
            _ => false,
        }
    };
    if needed {
        return Demand::Needed;
    }
    if matches!(
        issue.stage,
        Stage::Done | Stage::New | Stage::Ready | Stage::Refining
    ) || (role == Role::Refiner
        && issue.plan.is_some()
        && issue.stage != Stage::Refining
        && !issue.in_pre_worktree_review())
    {
        Demand::Finished
    } else {
        Demand::Retained
    }
}
