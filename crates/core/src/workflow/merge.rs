use super::Pass;
use crate::flow::{Flow, Kind, Stage as Node};
use crate::ids::{IssueId, ProjectId};
use crate::model::{Issue, Stage, Step};
use crate::selection::{Deferred, StageStart};
use crate::{Effect, Event, Stream, World};

impl StageStart {
    pub(crate) fn merge(&self) -> bool {
        self.role.is_none() && self.command.is_none() && self.discussion.is_none()
    }
}

impl Issue {
    pub(crate) fn merge_request(&self) -> Option<&StageStart> {
        self.selection.start.as_ref().filter(|r| r.merge())
    }

    /// The merge execution and the accepted request a merge runs under.
    pub fn merge_attempt(&self) -> (u32, Option<u64>) {
        (
            self.selection.merge_execution,
            self.merge_request().map(|_| self.selection.requests),
        )
    }

    fn waits_to_merge(&self) -> bool {
        matches!(
            self.selection.deferred.as_deref(),
            Some(Deferred::Resume(Stage::Merging))
        )
    }

    /// Puts an issue that waits after its review back where the review left it
    /// ([`World::waits_after_review`]).
    pub(crate) fn reopen_approval(&mut self) {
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

impl World {
    /// Whether the issue waits after a review of its author's work, at its merge or before it.
    pub(crate) fn waits_after_review(&self, id: &IssueId) -> bool {
        self.issues
            .get(id)
            .is_some_and(|i| match i.selection.deferred.as_deref() {
                Some(Deferred::Resume(Stage::Merging)) => true,
                Some(Deferred::Advance { last, .. }) => !self.issue_flow(id).is_pre_worktree(last),
                _ => false,
            })
    }

    /// Whether an approved issue waits for a person to start its merge.
    pub fn observes_waiting_merge(&self, i: &Issue) -> bool {
        i.selection.start.is_none()
            && i.finding().is_none()
            && self.controlled(&i.id)
            && (i.waits_to_merge()
                || (i.stage == Stage::Merging
                    && self.next_merge(i).is_some()
                    && self.issue_flow(&i.id).blocks_next(i)))
            && !self.person_merges(&i.id)
    }

    /// Whether this daemon may ask for the next merge of `i` now.
    pub fn can_merge(&self, i: &Issue) -> bool {
        self.decides(&Stream::Issue(i.id.clone()))
            && !self.paused(i)
            && !self.person_merges(&i.id)
            && i.merge_request().is_none_or(|r| self.merge_permits(i, r))
            && matches!(self.merge_action(i), Some(Effect::Merge { .. }))
    }

    pub(super) fn merge_start(
        &self,
        i: &Issue,
        flow: &Flow,
        stage: &Node,
    ) -> Result<StageStart, String> {
        if i.finding().is_some() {
            return self.finding_start(i, flow, stage);
        }
        if self.person_merges(&i.id) {
            return Err("a person merges this issue's pull requests on the code host".into());
        }
        let inputs = self.review_inputs(i)?;
        self.merge_due(i, flow, stage)?;
        self.merge_allowed(i, flow, stage)?;
        let repo = self
            .next_merge(i)
            .ok_or("there is no unmerged pull request")?;
        self.merge_check_place(i, stage, &repo)?;
        Ok(StageStart {
            discussion: None,
            stage: stage.name.clone(),
            role: None,
            command: None,
            recipient: None,
            seats: Vec::new(),
            inputs,
            round: i.round,
            execution: 0,
            fix: i.selection.fixes,
        })
    }

    /// Why the issue's milestone, group or dependencies keep its merge stage from starting.
    pub(crate) fn merge_allowed(&self, i: &Issue, flow: &Flow, stage: &Node) -> Result<(), String> {
        if flow.control.beyond_milestone(&stage.name)
            || self.milestone_blocks(i)
            || i.milestone
                .as_ref()
                .and_then(|m| self.milestone_runs.get(&(i.id.project.clone(), m.clone())))
                .is_some_and(|run| run.blocks(Stage::Merging))
        {
            return Err("the milestone blocks this merge".into());
        }
        if self.out_of_scope(i) {
            return Err("no group covers this merge".into());
        }
        if !self.command_dependencies_met(i) {
            return Err("waiting on a dependency".into());
        }
        Ok(())
    }

    fn merge_due(&self, i: &Issue, flow: &Flow, stage: &Node) -> Result<(), String> {
        let due = match i.selection.deferred.as_deref() {
            Some(Deferred::Resume(Stage::Merging)) => i.review_ok,
            Some(Deferred::Advance { .. }) => i
                .flow
                .as_ref()
                .is_some_and(|f| flow.due_after(&f.completed).any(|s| s == stage)),
            Some(d @ Deferred::Submit { .. }) => flow.pending_name(i, d) == Some(&stage.name),
            Some(_) => false,
            None if i.preparation.session() => flow.blocked_after_author(i) == Some(&stage.name),
            None if i.stage == Stage::Merging => {
                if !flow.blocks_next(i) {
                    return Err("the merge is already under way".into());
                }
                true
            }
            None => false,
        };
        let skipped = i.flow.as_ref().is_some_and(|f| {
            flow.ancestors(&stage.name).into_iter().any(|name| {
                f.skipped_current(name)
                    && flow
                        .stage_by_name(name)
                        .is_some_and(|s| s.kind == Kind::Review)
            })
        });
        if due && !skipped {
            match i.move_wait().filter(|_| i.stage == Stage::Merging) {
                Some(why) => Err(why.into()),
                None => Ok(()),
            }
        } else if skipped || (flow.has(Step::Review) && !i.review_ok && !i.review_waived) {
            Err("the review has not approved this merge".into())
        } else {
            Err("this merge is not due".into())
        }
    }

    fn merge_check_place(&self, i: &Issue, stage: &Node, repo: &ProjectId) -> Result<(), String> {
        let run = if !self.issue_flows_enabled() || !i.selection.merges.is_empty() {
            self.merge_command(&i.id, repo).cloned()
        } else if *repo == i.id.project {
            stage.check.clone()
        } else {
            self.latest_flow(&i.id, repo).merge_check()
        };
        let Some(run) = run else { return Ok(()) };
        if self.merge_check_runs(&i.id, repo) {
            return Err("the merge check is already running".into());
        }
        let passed = i.stage == Stage::Merging
            && self
                .projects
                .get(repo)
                .and_then(|p| p.merge_check.as_ref())
                .is_some_and(|c| {
                    c.issue == i.id
                        && c.execution == i.selection.merge_execution
                        && i.heads.get(repo) == Some(&c.head)
                        && c.main.is_some()
                });
        if passed {
            Ok(())
        } else {
            self.command_place(repo, &run.on)
        }
    }

    fn merge_target_holds(&self, i: &Issue, r: &StageStart) -> bool {
        self.repos_of(i)
            .iter()
            .filter(|repo| !i.merged.contains(*repo))
            .all(|repo| {
                r.inputs.get(repo).is_some_and(|(number, head)| {
                    i.pulls.get(repo) == Some(number) && i.heads.get(repo) == Some(head)
                })
            })
    }

    pub(super) fn merge_permits(&self, i: &Issue, r: &StageStart) -> bool {
        !self.paused(i)
            && self.stopped_by(&i.id).is_none()
            && !self.person_merges(&i.id)
            && self.merge_target_holds(i, r)
    }

    /// Takes a requested merge on once its submission is ready for it.
    pub(crate) fn admit_merge(&mut self, id: &IssueId, out: &mut Vec<Effect>) {
        let i = &self.issues[id];
        if let Some(r) = i.merge_request()
            && matches!(i.stage, Stage::InReview { .. })
            && i.review_ok
            && !i.preparation.pending()
            && self.review_inputs(i).as_ref() == Ok(&r.inputs)
        {
            let person = self.person_merges(id);
            let i = self.issues.get_mut(id).unwrap();
            i.checks_ok = Some(true);
            Self::try_merge(i, person, out);
        }
    }

    pub(super) fn offer_merge_request(&self, i: &Issue, out: &mut Vec<Effect>) {
        let next = i.prepare_effect().or_else(|| {
            (i.stage == Stage::Merging)
                .then(|| self.merge_action(i))
                .flatten()
        });
        if let Some(e) = next
            && !out.contains(&e)
        {
            out.push(e);
        }
    }

    pub(super) fn update_merge_request(&mut self, id: &IssueId, event: &Event, pass: &mut Pass) {
        let i = &self.issues[id];
        let Some(r) = i.merge_request() else { return };
        let due = match i.stage {
            Stage::Merging => {
                self.next_merge(i).is_some()
                    && (r.execution == 0 || r.execution == i.selection.merge_execution)
            }
            Stage::InReview { .. } => i.review_ok && i.pending_command().is_none(),
            Stage::Working | Stage::Fixing { .. } => i.preparation.session(),
            _ => false,
        };
        let keeps = due
            && i.selection.deferred.is_none()
            && i.selection.fixes == r.fix
            && self.stopped_by(id).is_none()
            && self.merge_target_holds(i, r)
            && match event {
                Event::Moved { .. }
                | Event::StageMoved { .. }
                | Event::PullRequestReady { .. }
                | Event::PullClosed { .. } => false,
                Event::PullReadiness { .. } => self.review_inputs(i).is_ok(),
                _ => true,
            };
        if !keeps {
            self.issues.get_mut(id).unwrap().selection.start = None;
            pass.reopened(id);
        }
    }

    /// Keeps a review a new head restarted due while the workflow waits.
    pub(crate) fn defer_restarted_review(&mut self, id: &IssueId, flow: &Flow) {
        let Some(i) = self.issues.get_mut(id) else {
            return;
        };
        if matches!(i.stage, Stage::InReview { .. })
            && !i.review_ok
            && i.selection.deferred.is_none()
            && i.pending_command().is_none()
            && i.active_review().is_none()
            && let Some(author) = flow.stage_of(Step::Author)
            && let Some(state) = &i.flow
            && state.completed.contains(&author.name)
            && flow.due_after(&state.completed).next().is_some()
            && !flow
                .due_after(&state.completed)
                .any(|s| flow.control.allows(&s.name))
        {
            i.defer(Deferred::Advance {
                last: author.name.clone(),
                phase: i.stage,
            });
        }
    }

    pub(crate) fn bind_merge_request(&mut self, id: &IssueId) {
        if let Some(i) = self.issues.get_mut(id)
            && i.stage == Stage::Merging
            && let Some(r) = i
                .selection
                .start
                .as_mut()
                .filter(|r| r.merge() && r.execution == 0)
        {
            r.execution = i.selection.merge_execution;
        }
    }
}
