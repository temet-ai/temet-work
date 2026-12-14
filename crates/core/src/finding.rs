//! Closing an issue in its tracker with its plan's finding that nothing changes, with no branch.

use crate::flow::{Flow, Kind, Stage as Node};
use crate::ids::IssueId;
use crate::model::{FlowState, Issue, Outcome, Plan, Role, Stage, Step};
use crate::selection::{Deferred, StageStart};
use crate::workflow::Pass;
use crate::{Effect, World};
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

    fn follows(&self, next: &Self) -> bool {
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
    pub(crate) fn unsure_close(&self) -> bool {
        self.stage == Stage::Merging
            && self
                .selection
                .closing
                .as_ref()
                .is_some_and(|c| c.comment == Comment::Unsure)
    }

    /// Whether it may reach its merge past stages that never ran.
    pub(crate) fn skips_stages(&self) -> bool {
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
    pub(crate) fn finding_reviews(&self) -> impl Iterator<Item = &Node> {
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
    fn finding_refusal(&self) -> Option<String> {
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
    pub(crate) fn skip_branch(&self, state: &mut FlowState) {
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
    pub(crate) fn finding_approved(&self, state: &FlowState) -> bool {
        self.finding_reviews()
            .all(|s| state.completed.contains(&s.name) && !state.skipped_current(&s.name))
    }
}

/// Why a move to `target` past `skipped` does not go with a finding.
pub(crate) fn finding_move_refusal(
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

impl World {
    /// Takes `plan`'s change and finding in, or says why they do not go together or with `flow`.
    pub(crate) fn check_finding(
        &self,
        issue: &IssueId,
        plan: &mut Plan,
        flow: impl FnOnce() -> Result<Flow, String>,
    ) -> Result<(), String> {
        let finding = plan
            .finding
            .take()
            .map(|f| crate::text::clean(&f).trim().to_owned())
            .filter(|f| !f.is_empty());
        if plan.change.is_none() {
            return match finding {
                None => Ok(()),
                Some(_) => Err("a finding goes with change: none".into()),
            };
        }
        let Some(finding) = finding else {
            return Err("change: none needs a finding that says why nothing changes".into());
        };
        if finding.len() > FINDING_BYTES {
            return Err(format!(
                "a finding holds at most {FINDING_BYTES} bytes, and this one has {}",
                finding.len()
            ));
        }
        for (name, given) in [
            ("bug_test", plan.bug_test.is_some()),
            ("repos", !plan.repos.is_empty()),
        ] {
            if given {
                return Err(format!("change: none leaves no work for {name}"));
            }
        }
        if let Some(i) = self.issues.get(issue) {
            if !i.pieces.is_empty() {
                return Err(format!(
                    "{issue} is done in pieces, so its plan cannot say change: none"
                ));
            }
            if !i.pulls.is_empty() || !i.merged.is_empty() {
                return Err(format!(
                    "{issue} has a pull request, so its plan cannot say change: none"
                ));
            }
        }
        if let Some(why) = flow()?.finding_refusal() {
            return Err(why);
        }
        plan.finding = Some(finding);
        Ok(())
    }

    /// A person's start of the merge stage of an issue whose plan changes nothing.
    pub(crate) fn finding_start(
        &self,
        i: &Issue,
        flow: &Flow,
        stage: &Node,
    ) -> Result<StageStart, String> {
        if i.selection.closing.is_some() {
            return Err("the issue is already being closed with its finding".into());
        }
        if !i.review_ok {
            return Err("the finding is not approved".into());
        }
        let due = match i.selection.deferred.as_deref() {
            Some(Deferred::Advance { .. }) => i
                .flow
                .as_ref()
                .is_some_and(|f| flow.due_after(&f.completed).any(|s| s.name == stage.name)),
            Some(Deferred::Resume(Stage::Merging)) => true,
            Some(_) => false,
            None => i.stage == Stage::Merging,
        };
        if !due {
            return Err("this merge is not due".into());
        }
        if i.open_question().is_some() || !i.pieces.is_empty() {
            return Err("other work on this issue must finish first".into());
        }
        self.merge_allowed(i, flow, stage)?;
        Ok(StageStart {
            discussion: None,
            stage: stage.name.clone(),
            role: None,
            command: None,
            round: i.round,
            execution: i.flow.as_ref().map_or(0, |f| f.generation),
            fix: i.selection.fixes,
            recipient: None,
            seats: Vec::new(),
            inputs: Default::default(),
        })
    }

    /// The review a person's overturn of an approval undoes, while no comment has left.
    pub(crate) fn finding_undone(&mut self, id: &IssueId) -> Option<String> {
        let i = self.issues.get(id)?;
        i.finding()?;
        if !i.review_ok
            || i.selection
                .closing
                .as_ref()
                .is_some_and(|c| c.comment != Comment::Due)
        {
            return None;
        }
        let review = self.issue_flow(id).finding_reviews().last()?.name.clone();
        let i = self.issues.get_mut(id)?;
        i.selection.deferred = None;
        i.selection.closing = None;
        Some(review)
    }

    /// Whether an approved finding waits for its issue to be closed.
    pub(crate) fn awaits_close(&self, i: &Issue) -> bool {
        i.stage == Stage::Merging && i.selection.closing.is_none() && i.finding().is_some()
    }

    /// Admits the close of each issue whose finding is approved and that nothing holds.
    pub(crate) fn settle_findings(&mut self, out: &mut Vec<Effect>, pass: &mut Pass) {
        out.retain(|e| match e {
            Effect::Merge { issue } | Effect::RunMergeCheck { issue, .. } => {
                self.issues.get(issue).is_none_or(|i| i.finding().is_none())
            }
            _ => true,
        });
        let due: Vec<IssueId> = self
            .issues
            .values()
            .filter(|i| {
                self.awaits_close(i)
                    && i.review_ok
                    && i.pieces.is_empty()
                    && !pass.blocked(self, i)
                    && !self.move_blocked(i)
                    && !self.paused(i)
                    && !self.stopped_issues.contains_key(&i.id)
                    && self.command_dependencies_met(i)
            })
            .map(|i| i.id.clone())
            .collect();
        for id in due {
            let i = self.issues.get_mut(&id).expect("approved issue");
            i.selection.closing = Some(Closing {
                plan: i.publication.revision,
                execution: i.selection.merge_execution,
                ..Default::default()
            });
            i.selection.start = None;
            pass.reopened(&id);
            out.push(Effect::CloseFinding { issue: id });
        }
    }

    /// The tracker write still owed on an issue that closes with its finding.
    pub fn close_owed<'a>(&self, i: &'a Issue) -> Option<&'a Closing> {
        i.selection.closing.as_ref().filter(|c| {
            i.stage == Stage::Merging
                && c.comment != Comment::Unsure
                && !self.paused(i)
                && !self.move_blocked(i)
                && !self.stopped_issues.contains_key(&i.id)
        })
    }

    pub(crate) fn close_again(&self, i: &Issue) -> Option<Effect> {
        self.close_owed(i)
            .filter(|c| c.retry_ms.is_none_or(|at| at <= self.clock.now_ms))
            .map(|_| Effect::CloseFinding {
                issue: i.id.clone(),
            })
    }

    pub(crate) fn finding_progress(
        &mut self,
        id: &IssueId,
        closing: &Closing,
        out: &mut Vec<Effect>,
    ) {
        if let Some(i) = self.issues.get_mut(id)
            && i.stage == Stage::Merging
            && let Some(now) = &mut i.selection.closing
            && now.follows(closing)
        {
            let posted = now.comment != Comment::Posted && closing.comment == Comment::Posted;
            now.clone_from(closing);
            if posted {
                out.push(Effect::CloseFinding { issue: id.clone() });
            }
        }
    }

    /// The tracker closed the issue after its finding: it is done, with nothing merged.
    pub(crate) fn finding_closed(
        &mut self,
        id: &IssueId,
        plan: u64,
        execution: u32,
        out: &mut Vec<Effect>,
        pass: &mut Pass,
    ) {
        let done = Closing {
            plan,
            execution,
            ..Default::default()
        };
        if !self.issues.get(id).is_some_and(|i| {
            matches!(i.stage, Stage::Merging | Stage::Done)
                && i.selection.closing.as_ref().is_some_and(|c| c.is(&done))
        }) {
            return;
        }
        let open = self.issues[id].stage == Stage::Merging;
        if open {
            out.extend(self.stop(
                id,
                &[Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter],
            ));
        }
        let merge = pass
            .definition(self, id)
            .merge_stage()
            .map(|s| s.name.clone());
        let i = self.issues.get_mut(id).expect("closed issue");
        i.closed_by_loop = true;
        if let Some(c) = &mut i.selection.closing {
            c.problem = None;
            c.retry_ms = None;
        }
        if !open {
            return;
        }
        i.close_peers("issue closed");
        i.stage = Stage::Done;
        i.settle_approvals(Outcome::Merged);
        i.settle_blocks(Outcome::Overruled);
        if let (Some(flow), Some(merge)) = (&mut i.flow, merge) {
            flow.completed.insert(merge);
        }
        self.settle_rulings_kept(id);
    }

    /// Each close with a finding that did not go through, by what it is.
    pub fn finding_problems(&self) -> BTreeMap<String, String> {
        self.issues
            .values()
            .filter_map(|i| Some((format!("{PROBLEM}{}", i.id), self.finding_problem(i)?)))
            .collect()
    }

    /// Why the last tracker write of an issue's close with its finding did not go through.
    pub(crate) fn finding_problem(&self, i: &Issue) -> Option<String> {
        let c = i
            .selection
            .closing
            .as_ref()
            .filter(|_| i.stage == Stage::Merging)?;
        let why = c.problem.as_ref()?;
        Some(match c.comment {
            Comment::Unsure => format!(
                "the comment may be on the tracker and is not sent again: {why}; check that it is \
                 there, then close the issue there"
            ),
            Comment::Posted => {
                format!("the finding is posted and the issue did not close: {why}")
            }
            _ => format!("the tracker did not take the finding: {why}"),
        })
    }
}

/// The start of the key of each problem of [`World::finding_problems`].
pub(crate) const PROBLEM: &str = "finding of ";
