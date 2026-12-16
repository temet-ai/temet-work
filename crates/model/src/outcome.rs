//! What came of a review verdict or an arbiter's ruling once its issue settles
//! it ([`Outcome`]), set once on the verdict or ruling and counted on its issue
//! ([`Issue::outcomes`]) by role and by the `[[agent]]` the agent ran as.

use crate::model::{Issue, Outcome, OutcomeCount, Role};

/// Adds one to the count of `outcome` for `role` run as `ran_as`, or takes one
/// off it. The counts stay sorted, with no zero counts, so a replay writes the
/// same issue row.
pub fn count(
    counts: &mut Vec<OutcomeCount>,
    role: Role,
    ran_as: Option<&String>,
    outcome: Outcome,
    up: bool,
) {
    let key = |c: &OutcomeCount| (c.role, c.ran_as.clone(), c.outcome);
    let wanted = (role, ran_as.cloned(), outcome);
    match counts.binary_search_by(|c| key(c).cmp(&wanted)) {
        Ok(at) if up => counts[at].count += 1,
        Ok(at) => {
            counts[at].count = counts[at].count.saturating_sub(1);
            if counts[at].count == 0 {
                counts.remove(at);
            }
        }
        Err(at) if up => counts.insert(
            at,
            OutcomeCount {
                role,
                ran_as: wanted.1,
                outcome,
                count: 1,
            },
        ),
        Err(_) => {}
    }
}

impl Issue {
    /// Every approval not yet settled reads `to`.
    pub fn settle_approvals(&mut self, to: Outcome) {
        self.settle_reviews(true, to);
    }

    /// Every block not yet settled reads `to`.
    pub fn settle_blocks(&mut self, to: Outcome) {
        self.settle_reviews(false, to);
    }

    fn settle_reviews(&mut self, approve: bool, to: Outcome) {
        for r in self
            .reviews
            .iter_mut()
            .filter(|r| r.approve == approve && r.outcome.is_none())
        {
            r.outcome = Some(to);
            count(
                &mut self.outcomes,
                Role::Reviewer,
                r.ran_as.as_ref(),
                to,
                true,
            );
        }
    }
}
