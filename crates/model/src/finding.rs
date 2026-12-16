//! Closing an issue in its tracker with its plan's finding that nothing changes, with no branch.

use crate::flow::{Flow, Kind, Stage as Node};
use crate::model::{FlowState, Issue, Plan, Stage, Step};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The most bytes a finding holds: what every tracker takes as one comment.
pub const FINDING_BYTES: usize = 32_000;

/// What a plan says its issue changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Change {
    /// Nothing: the plan's finding says why.
    #[serde(rename = "none")]
    Nothing,
}

/// How far the close of an issue with its finding has come.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Closing {
    /// The plan's revision.
    pub plan: u64,
    /// The merge execution that admitted it.
    pub execution: u32,
    pub comment: Comment,
    /// Why the last write did not go through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// When the next write may go, in milliseconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_ms: Option<u64>,
}

/// Where the comment holding the finding stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Comment {
    /// Not posted.
    #[default]
    Due,
    /// On its way, with no answer yet.
    Sent,
    /// The tracker took it.
    Posted,
    /// The answer was lost: it may be on the tracker, and is never sent again.
    Unsure,
}

impl Closing {
    /// Whether `other` is the same close.
    pub fn is(&self, other: &Self) -> bool {
        self.plan == other.plan && self.execution == other.execution
    }

    pub fn follows(&self, next: &Self) -> bool {
        self.is(next)
            && match self.comment {
                Comment::Due | Comment::Sent => true,
                Comment::Posted => next.comment == Comment::Posted,
                Comment::Unsure => matches!(next.comment, Comment::Posted | Comment::Unsure),
            }
    }
}

impl Plan {
    /// Why nothing changes, for a plan that changes nothing.
    pub fn finding(&self) -> Option<&str> {
        self.change.and(self.finding.as_deref())
    }
}

impl Issue {
    /// Why nothing changes, when its plan changes nothing.
    pub fn finding(&self) -> Option<&str> {
        self.plan.as_ref()?.finding()
    }

    /// Whether nobody knows if its tracker took the finding.
    pub fn unsure_close(&self) -> bool {
        self.stage == Stage::Merging
            && self
                .selection
                .closing
                .as_ref()
                .is_some_and(|c| c.comment == Comment::Unsure)
    }

    /// Whether it may reach its merge past stages that never ran.
    pub fn skips_stages(&self) -> bool {
        self.move_serial().is_some() || self.finding().is_some()
    }
}

impl Flow {
    /// The stages that need a branch or a merge commit, which a finding skips.
    pub(crate) fn branch_stages(&self) -> BTreeSet<&str> {
        let mut found = BTreeSet::new();
        if let Some(author) = self.stage_of(Step::Author) {
            found.insert(author.name.as_str());
            found.extend(self.descendants(&author.name));
        }
        if let Some(merge) = self.merge_stage() {
            found.extend(self.descendants(&merge.name));
            found.remove(merge.name.as_str());
        }
        found
    }

    /// The reviews a finding passes before its issue closes.
    pub fn finding_reviews(&self) -> impl Iterator<Item = &Node> {
        let before = self
            .merge_stage()
            .map(|m| self.ancestors(&m.name))
            .unwrap_or_default();
        let plan = self.stage_of(Step::Refine).map(|s| s.name.as_str());
        self.stages.iter().filter(move |s| {
            s.kind == Kind::Review
                && before.contains(s.name.as_str())
                && self.is_pre_worktree(&s.name)
                && plan.is_some_and(|p| self.ancestors(&s.name).contains(p))
        })
    }

    /// Why this flow cannot close an issue with a finding.
    pub fn finding_refusal(&self) -> Option<String> {
        if self.merge_stage().is_none() {
            return Some("a plan with change: none needs a merge stage to close the issue".into());
        }
        self.finding_reviews().next().is_none().then(|| {
            "a plan with change: none needs a review stage between the plan and the first \
             worktree stage"
                .into()
        })
    }

    /// Skips the branch stages once the stages before them are complete.
    pub fn skip_branch(&self, state: &mut FlowState) {
        let Some(merge) = self.merge_stage() else {
            return;
        };
        let branch = self.branch_stages();
        if !self
            .ancestors(&merge.name)
            .iter()
            .all(|s| branch.contains(s) || state.completed.contains(*s))
        {
            return;
        }
        for name in branch {
            if state.completed.insert(name.to_owned()) {
                let round = state.stage_rounds.entry(name.to_owned()).or_default();
                *round = round.saturating_add(1);
                state
                    .skipped
                    .entry(name.to_owned())
                    .or_default()
                    .push(*round);
            }
        }
    }

    /// Whether each review of the finding completed and none was skipped.
    pub fn finding_approved(&self, state: &FlowState) -> bool {
        self.finding_reviews()
            .all(|s| state.completed.contains(&s.name) && !state.skipped_current(&s.name))
    }
}

/// Why a move to `target` past `skipped` does not go with a finding.
pub fn finding_move_refusal(
    i: &Issue,
    flow: &Flow,
    target: &Node,
    skipped: &BTreeMap<String, u8>,
) -> Option<String> {
    i.finding()?;
    let plan = flow.stage_of(Step::Refine).map_or("plan", |s| &s.name);
    if flow.branch_stages().contains(target.name.as_str()) {
        return Some(format!(
            "the plan of {} changes nothing, so it has no work for {}: move it to {plan} for \
             another plan",
            i.id, target.name
        ));
    }
    let review = flow
        .finding_reviews()
        .find(|s| skipped.contains_key(&s.name))?;
    Some(format!(
        "the finding of {} has not passed {}, so nothing closes it",
        i.id, review.name
    ))
}

/// The start of the key of each problem of [`World::finding_problems`].
pub const PROBLEM: &str = "finding of ";
