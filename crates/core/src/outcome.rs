//! What came of a review verdict or an arbiter's ruling, once its issue settles
//! it: [`Outcome`]. The outcome is set on the verdict or ruling and counted on
//! its issue ([`Issue::outcomes`]) by role and by the `[[agent]]` the agent ran
//! as, so a load that holds out a done issue's rounds and decisions still
//! counts them. Nothing here picks an agent, a step or a round: the counts are
//! only read by the status view.
//!
//! Every rule acts on an outcome that is still none, so a verdict or ruling is
//! counted once. The arms of [`World::change`] that call these name when each
//! outcome is set:
//!
//! - an approval reads sent back when CI fails, an arbiter rules to fix, a
//!   person's block, overturn, move or refine with send takes it back, or a
//!   later block does; it reads merged when the issue merges with no later
//!   send-back;
//! - a block reads borne out at a later approval, and overruled at the merge;
//! - a ruling reads overturned when a person overturns it, and kept at the
//!   merge.
//!
//! A conflict, a closed pull request and a refused merge say nothing about the
//! change and settle nothing.

use crate::ids::{AgentId, DecisionId, IssueId};
use crate::model::{DecisionKind, Issue, Outcome, OutcomeCount, Role};
use crate::world::World;

/// Adds one to the count of `outcome` for `role` run as `ran_as`, or takes one
/// off it. The counts stay sorted, with no zero counts, so a replay writes the
/// same issue row.
fn count(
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
    pub(crate) fn settle_approvals(&mut self, to: Outcome) {
        self.settle_reviews(true, to);
    }

    /// Every block not yet settled reads `to`.
    pub(crate) fn settle_blocks(&mut self, to: Outcome) {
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

impl World {
    /// The `[[agent]]` id `agent` runs as: its group's agent for its role
    /// ([`World::chosen`]), when the runtime and model the agent started with
    /// are that agent's. A person's id, an agent from an older log, and an
    /// agent a person's or plan's setting made run something else have none.
    pub(crate) fn ran_as(&self, agent: &AgentId) -> Option<String> {
        let a = self.agents.get(agent)?;
        let spec = self.chosen(&a.group, a.role, a.issue.as_ref()).agent?;
        (a.runtime.as_deref() == Some(spec.runtime.as_str())
            && a.model.as_deref() == Some(spec.model.as_str()))
        .then_some(spec.id)
    }

    /// Sets the outcome of `decision` when it is a ruling not yet settled, and
    /// counts it on its issue.
    pub(crate) fn settle_ruling(&mut self, decision: DecisionId, to: Outcome) {
        let Self {
            issues, decisions, ..
        } = self;
        if let Some(d) = decisions.get_mut(&decision)
            && matches!(d.kind, DecisionKind::Ruling { .. })
            && d.outcome.is_none()
            && let Some(i) = issues.get_mut(&d.issue)
        {
            d.outcome = Some(to);
            count(&mut i.outcomes, Role::Arbiter, d.ran_as.as_ref(), to, true);
        }
    }

    /// Every ruling on `issue` not yet settled stood: it reads kept.
    pub(crate) fn settle_rulings_kept(&mut self, issue: &IssueId) {
        let open: Vec<DecisionId> = self
            .decisions
            .values()
            .filter(|d| d.issue == *issue && d.outcome.is_none())
            .map(|d| d.id)
            .collect();
        for id in open {
            self.settle_ruling(id, Outcome::Kept);
        }
    }

    /// A person overturned `decision`: when it is a ruling, it reads
    /// overturned, whether it was settled as kept or not yet.
    pub(crate) fn ruling_overturned(&mut self, decision: DecisionId) {
        let Self {
            issues, decisions, ..
        } = self;
        if let Some(d) = decisions.get_mut(&decision)
            && matches!(d.kind, DecisionKind::Ruling { .. })
            && matches!(d.outcome, None | Some(Outcome::Kept))
            && let Some(i) = issues.get_mut(&d.issue)
        {
            if d.outcome == Some(Outcome::Kept) {
                count(
                    &mut i.outcomes,
                    Role::Arbiter,
                    d.ran_as.as_ref(),
                    Outcome::Kept,
                    false,
                );
            }
            d.outcome = Some(Outcome::Overturned);
            count(
                &mut i.outcomes,
                Role::Arbiter,
                d.ran_as.as_ref(),
                Outcome::Overturned,
                true,
            );
        }
    }

    /// A person moved `issue` back, or sent it to a refiner, and its rounds go:
    /// its unsettled approvals read sent back, a ruling to merge reads
    /// overturned, and a ruling to fix reads kept. A block left unsettled was
    /// neither borne out by an approval after a fix nor merged past, so it stays
    /// out of the counts.
    pub(crate) fn settle_taken_back(&mut self, issue: &IssueId) {
        if let Some(i) = self.issues.get_mut(issue) {
            i.settle_approvals(Outcome::SentBack);
        }
        let open: Vec<(DecisionId, bool)> = self
            .decisions
            .values()
            .filter(|d| d.issue == *issue && d.outcome.is_none())
            .filter_map(|d| match d.kind {
                DecisionKind::Ruling { approve } => Some((d.id, approve)),
                DecisionKind::Choice | DecisionKind::Experiment { .. } => None,
            })
            .collect();
        for (id, approve) in open {
            if approve {
                self.ruling_overturned(id);
            } else {
                self.settle_ruling(id, Outcome::Kept);
            }
        }
    }
}

#[cfg(test)]
#[path = "outcome_tests.rs"]
mod tests;
