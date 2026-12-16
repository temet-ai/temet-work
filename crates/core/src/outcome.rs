//! What came of a review verdict or an arbiter's ruling once its issue settles
//! it ([`Outcome`]), set once on the verdict or ruling and counted on its issue
//! ([`Issue::outcomes`]) by role and by the `[[agent]]` the agent ran as.

use temet_work_model::outcome::count;

use crate::ids::{AgentId, DecisionId, IssueId};
use crate::model::{DecisionKind, Outcome, Role};
use crate::world::World;

impl World {
    /// The `[[agent]]` id `agent` runs as: its group's agent for its role
    /// ([`World::chosen`]), when the runtime and model the agent started with
    /// are that agent's.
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
    /// overturned, and a ruling to fix reads kept.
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
                DecisionKind::Choice
                | DecisionKind::Question { .. }
                | DecisionKind::Experiment { .. } => None,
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
