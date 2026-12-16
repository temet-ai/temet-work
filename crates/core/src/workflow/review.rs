use super::Pass;
use crate::admission::{Key, Phase};
use crate::flow::{Flow, Stage as Node};
use crate::ids::{IssueId, ProjectId};
use crate::model::{Issue, Role, Stage};
use crate::selection::{Deferred, StageStart};
use crate::{Effect, Event, World};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum PullChecks {
    Unknown,
    Pending,
    Passed,
    Failed,
    None,
    MainRed,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct PullReadiness {
    pub number: String,
    pub head: String,
    pub draft: bool,
    pub conflicting: bool,
    pub checks: PullChecks,
}

impl Flow {
    pub(crate) fn complete_submission(&self, flow: &mut crate::model::FlowState, author: &Node) {
        if flow.stage != author.name {
            flow.enter(&author.name);
        }
        let downstream = self.descendants(&author.name);
        flow.completed
            .retain(|name| !downstream.contains(name.as_str()));
        flow.retain_reviews(|r| !downstream.contains(r.stage.as_str()));
        flow.completed
            .extend(self.ancestors(&author.name).into_iter().map(str::to_owned));
        flow.completed.insert(author.name.clone());
        flow.revised_by = None;
    }
}

impl StageStart {
    pub(crate) fn review(&self) -> bool {
        matches!(self.role, Some(Role::Reviewer | Role::Arbiter))
    }

    pub(crate) fn targets(&self, stage: &str, generation: u32, seat: Option<&str>) -> bool {
        self.stage == stage
            && self.execution == generation
            && match seat {
                Some(s) => self.role == Some(Role::Reviewer) && self.seats.iter().any(|n| n == s),
                None => self.role == Some(Role::Arbiter),
            }
    }
}

impl Issue {
    pub fn waiting_for_review(&self) -> bool {
        matches!(
            self.selection.deferred.as_deref(),
            Some(
                Deferred::Submit { .. }
                    | Deferred::Advance {
                        phase: Stage::InReview { .. } | Stage::Arbitration { .. },
                        ..
                    }
                    | Deferred::Resume(Stage::Arbitration { .. })
            )
        ) || self.preparation.session()
    }

    pub(crate) fn review_request(&self) -> Option<&StageStart> {
        self.selection.start.as_ref().filter(|r| r.review())
    }

    pub(crate) fn forget_obsolete_pulls(&mut self) {
        let current = |repo: &ProjectId, head: &String| {
            self.stage != Stage::Done
                && !self.merged.contains(repo)
                && self.heads.get(repo) == Some(head)
        };
        self.selection.readiness.retain(|repo, obs| {
            current(repo, &obs.head) && self.pulls.get(repo) == Some(&obs.number)
        });
        if self
            .selection
            .failed_check
            .as_ref()
            .is_some_and(|(repo, head, _)| !current(repo, head))
        {
            self.selection.failed_check = None;
        }
    }
}

impl World {
    pub fn observes_waiting_review(&self, i: &Issue) -> bool {
        i.waiting_for_review()
            && (!i.preparation.session()
                || (self.controlled(&i.id)
                    && i.review_request().is_none()
                    && self.issue_flow(&i.id).blocked_after_author(i).is_some()))
    }

    pub(super) fn review_inputs(
        &self,
        i: &Issue,
    ) -> Result<BTreeMap<ProjectId, (String, String)>, String> {
        let repos = self.repos_of(i);
        let mut inputs = BTreeMap::new();
        for repo in repos.iter().filter(|p| !i.merged.contains(*p)) {
            let number = i
                .pulls
                .get(repo)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("missing pull request for {repo}"))?;
            inputs.insert(
                repo.clone(),
                (
                    number.clone(),
                    i.heads.get(repo).cloned().unwrap_or_default(),
                ),
            );
        }
        if inputs.is_empty() {
            return Err("there is no unmerged pull request".into());
        }
        if let Some((repo, _, stage)) = &i.selection.failed_check {
            return Err(format!("{stage} check failed in {repo}"));
        }
        if !i.main_red.is_empty() {
            return Err("main is red".into());
        }
        for repo in &repos {
            let Some((number, head)) = inputs.get(repo) else {
                continue;
            };
            let label = || format!("{repo} pull request {number}");
            let Some(obs) = i
                .selection
                .readiness
                .get(repo)
                .filter(|o| !head.is_empty() && o.head == *head && o.number == *number)
            else {
                return Err(format!("{} readiness is unknown", label()));
            };
            if obs.draft {
                return Err(format!("{} is a draft", label()));
            }
            if obs.conflicting {
                return Err(format!("{} conflicts with its base", label()));
            }
            let why = match obs.checks {
                PullChecks::None if !self.repo_flag(&i.id, repo, "ci") => continue,
                PullChecks::Passed => continue,
                PullChecks::MainRed => "main is red",
                PullChecks::Failed => "CI failed",
                PullChecks::Pending => "CI is pending",
                PullChecks::Unknown | PullChecks::None => "CI is unknown",
            };
            return Err(format!("{} {why}", label()));
        }
        Ok(inputs)
    }

    pub(crate) fn review_busy(
        &self,
        id: &IssueId,
        stage: &str,
        execution: u32,
        seat: Option<&str>,
    ) -> bool {
        let role = if seat.is_some() {
            Role::Reviewer
        } else {
            Role::Arbiter
        };
        let key = Key::Seat {
            issue: id.clone(),
            stage: stage.into(),
            seat: seat.map(str::to_owned),
            role,
        };
        self.running_for(id, role, Some(stage), seat).is_some()
            || self.stopping_for(id, role, Some(stage), seat)
            || seat.is_some_and(|seat| self.reviewer_stopping(id, stage, seat))
            || self
                .checking
                .values()
                .flatten()
                .any(|(k, g)| k == &key && *g == Some(execution))
            || self
                .launches
                .get(&key)
                .is_some_and(|a| a.iter().any(|a| a.phase == Phase::Pending))
            || self.readiness_waits.iter().any(|w| {
                w.key == key && w.execution == Some(execution) && w.until_ms > self.clock.now_ms
            })
    }

    pub(super) fn review_start(
        &self,
        i: &Issue,
        flow: &Flow,
        stage: &Node,
    ) -> Result<StageStart, String> {
        let name = &stage.name;
        let plan = flow.is_pre_worktree(name);
        let inputs = if plan {
            BTreeMap::new()
        } else {
            self.review_inputs(i)?
        };
        let state = i.flow.as_ref().ok_or("this review is not due")?;
        let submit = matches!(
            i.selection.deferred.as_deref(),
            Some(Deferred::Submit { .. })
        ) || i.preparation.session();
        let advancing = matches!(
            i.selection.deferred.as_deref(),
            Some(Deferred::Advance { .. })
        );
        if !submit
            && !advancing
            && (i.review_ok
                || !i.accepts_reviews()
                || i.fixing_in_review()
                || matches!(
                    i.selection.deferred.as_deref(),
                    Some(
                        Deferred::Revise { .. }
                            | Deferred::Resume(Stage::Fixing { .. } | Stage::InReview { .. })
                    )
                ))
        {
            return Err("this review is not due".into());
        }
        let projected;
        let rev = if let Some(rev) = state.review_for(name).filter(|_| !submit) {
            rev
        } else {
            if !submit && !advancing && i.active_review().is_none() {
                return Err("this review is not due".into());
            }
            let mut next = state.clone();
            if submit {
                let author = flow
                    .stage_of(crate::model::Step::Author)
                    .ok_or("no submitted work")?;
                if plan || i.review_waived {
                    return Err("this review is not due".into());
                }
                flow.complete_submission(&mut next, author);
            }
            let mut def = flow.clone();
            def.control.requested = Some(name.clone());
            def.activate_reviews(&mut next, true);
            projected = next;
            projected.review_for(name).ok_or("this review is not due")?
        };
        let role = if rev.arbitrating {
            Role::Arbiter
        } else {
            Role::Reviewer
        };
        let phase = if rev.arbitrating {
            Stage::Arbitration { round: rev.round }
        } else {
            Stage::InReview { round: rev.round }
        };
        if flow.control.beyond_milestone(name)
            || self.milestone_blocks(i)
            || i.milestone
                .as_ref()
                .and_then(|m| self.milestone_runs.get(&(i.id.project.clone(), m.clone())))
                .is_some_and(|run| run.blocks(phase))
        {
            return Err("the milestone blocks this review".into());
        }
        if i.open_question().is_some() {
            return Err("an open question needs a ruling".into());
        }
        let group = self.start_group(i, role)?;
        let mut seats = Vec::new();
        if rev.arbitrating {
            if self.review_busy(&i.id, name, rev.generation, None) {
                return Err("the arbiter is live or pending".into());
            }
            self.seat_starts_ok(&i.id, role, Some(name), None)?;
        } else {
            let mut why = "all reviewers have voted".to_string();
            for seat in &rev.seats {
                if rev.seat_done(seat) {
                    continue;
                }
                if self.review_busy(&i.id, name, rev.generation, Some(seat)) {
                    why = "all remaining reviewers are busy or pending".into();
                } else if let Err(reason) = self.seat_starts_ok(&i.id, role, Some(name), Some(seat))
                {
                    why = reason;
                } else {
                    seats.push(seat.clone());
                }
            }
            if seats.is_empty() {
                return Err(why);
            }
        }
        self.check_room(&Effect::StartAgent {
            group: group.id.clone(),
            issue: i.id.clone(),
            role,
            folder: None,
        })?;
        Ok(StageStart {
            discussion: None,
            stage: name.clone(),
            role: Some(role),
            command: None,
            seats,
            inputs,
            round: rev.round,
            execution: rev.generation,
            fix: i.selection.fixes,
            recipient: None,
        })
    }

    pub(super) fn offer_review_request(&self, i: &Issue, out: &mut Vec<Effect>) {
        let Some(r) = i.review_request() else { return };
        out.retain(|e| match e {
            Effect::StartAgent {
                issue,
                role: Role::Reviewer | Role::Arbiter,
                ..
            }
            | Effect::StartReview { issue, .. } => *issue != i.id,
            _ => true,
        });
        if let Some(e) = i.prepare_effect() {
            if !out.contains(&e) {
                out.push(e)
            }
            return;
        }
        if let Some(round) = self.bug_test_due(i) {
            let e = Effect::RunBugTest {
                issue: i.id.clone(),
                round,
            };
            if !out.contains(&e) {
                out.push(e)
            }
            return;
        }
        let Some(role) = r.role else { return };
        let Some(group) = self.stage_group(i, crate::model::Step::of(role)) else {
            return;
        };
        let offer = || Effect::StartAgent {
            issue: i.id.clone(),
            group: group.clone(),
            role,
            folder: None,
        };
        if role == Role::Arbiter {
            if !self.review_busy(&i.id, &r.stage, r.execution, None) {
                out.push(offer())
            }
        } else {
            for seat in &r.seats {
                if !self.review_busy(&i.id, &r.stage, r.execution, Some(seat)) {
                    out.push(offer())
                }
            }
        }
    }

    pub(super) fn review_permits(&self, i: &Issue, r: &StageStart, e: &Effect) -> bool {
        let Some(target) = r.role else { return false };
        if self.paused(i)
            || self.stopped_by(&i.id).is_some()
            || i.open_question().is_some()
            || self.start_group(i, target).is_err()
        {
            return false;
        }
        match e {
            Effect::PrepareReview { .. } => !r.inputs.is_empty(),
            Effect::RunBugTest { .. } => !r.inputs.is_empty() && self.bug_test_due(i).is_some(),
            Effect::StartAgent { role, .. } if *role == target => {
                i.review_for(Some(&r.stage)).is_some_and(|rev| {
                    rev.generation == r.execution
                        && rev.round == r.round
                        && rev.arbitrating == (*role == Role::Arbiter)
                }) && i.preparing().is_none()
                    && self.bug_test_due(i).is_none()
                    && (r.inputs.is_empty()
                        || (i.checks_ok == Some(true)
                            && self.review_inputs(i).as_ref() == Ok(&r.inputs)))
            }
            _ => false,
        }
    }

    pub(super) fn update_review_request(&mut self, id: &IssueId, event: &Event, pass: &mut Pass) {
        let i = &self.issues[id];
        let mut r = i.review_request().unwrap().clone();
        let mut expired = self.stopped_by(id).is_some()
            || matches!(i.stage, Stage::Done | Stage::New | Stage::Merging)
            || matches!(
                event,
                Event::Moved { .. }
                    | Event::PullRequestReady { .. }
                    | Event::PullClosed { .. }
                    | Event::Merged { .. }
            )
            || i.selection.fixes != r.fix;
        if let Event::PullReadiness {
            repo,
            withdrawn: true,
            ..
        } = event
        {
            expired |= r.inputs.contains_key(repo) && !i.selection.readiness.contains_key(repo);
        }
        if let Event::ReviewWorkFinished {
            repo,
            result,
            sequence,
            ..
        } = event
            && let crate::stage_check::ResultOf::Updated(update) = result.as_ref()
            && i.preparation.sequence > *sequence
            && i.preparation.updates.get(repo) == Some(update)
            && let Some((_, head)) = r.inputs.get_mut(repo)
            && *head == update.previous
            && i.heads.get(repo) == Some(&update.head)
        {
            head.clone_from(&update.head);
        }
        expired |= r
            .inputs
            .iter()
            .any(|(repo, (n, h))| i.pulls.get(repo) != Some(n) || i.heads.get(repo) != Some(h));
        if let Some(rev) = i.review_for(Some(&r.stage)) {
            expired |= rev.round != r.round
                || rev.generation != r.execution
                || rev.arbitrating != (r.role == Some(Role::Arbiter));
            r.seats.retain(|s| !rev.seat_done(s));
            if let Event::AgentStage {
                stage,
                execution,
                seat,
                agent,
                ..
            } = event
                && self
                    .agents
                    .get(agent)
                    .is_some_and(|a| Some(a.role) == r.role)
                && r.targets(stage, *execution, seat.as_deref())
            {
                if let Some(seat) = seat {
                    r.seats.retain(|s| s != seat)
                } else {
                    expired = true
                }
            }
            expired |= r.role == Some(Role::Reviewer) && r.seats.is_empty();
        } else {
            expired |= !i.preparation.session();
        }
        let i = self.issues.get_mut(id).unwrap();
        i.selection.start = (!expired).then_some(r);
        if expired {
            pass.reopened(id)
        }
    }
}
