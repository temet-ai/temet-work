//! One request for a verdict when a review round passes its budget.

use crate::ids::{AgentId, IssueId};
use crate::model::{AgentState, ReviewMeter, Role, SessionRequests, Stage, StepStart};
use crate::{Effect, Event, Stream, World};

/// The start time passed to a continued review's session reader.
pub const REVIEW_STARTED_MS: &str = "TEMET_WORK_REVIEW_STARTED_MS";

/// The review step that owned a usage read when it began.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewRead {
    pub stage: String,
    pub seat: Option<String>,
    pub generation: Option<u32>,
    /// The issue under review.
    pub issue: IssueId,
    /// The agent doing the review.
    pub agent: AgentId,
    /// The round of the review.
    pub round: u8,
    /// The open step of that reviewer.
    pub step: u32,
}

impl World {
    /// Captures the live review step so a late read cannot charge a later step.
    pub fn review_read(&self, agent: &AgentId) -> Option<ReviewRead> {
        let a = self.agents.get(agent)?;
        if a.role != Role::Reviewer
            || a.state == AgentState::Ended
            || a.unassigned
            || self.before_move(a)
            || self.replaced(a)
            || self.person_stopped(agent).is_some()
            || a.awaits_brief()
        {
            return None;
        }
        let issue = a.issue.as_ref()?;
        let i = self.issues.get(issue)?;
        if !self.needs(i, Role::Reviewer) || !self.holds_claim(&Stream::Issue(issue.clone())) {
            return None;
        }
        let step = self.agent_step(issue, agent)?;
        let current = self.steps.get(&(issue.clone(), step))?;
        let l = current.by_loop.as_ref()?;
        if l.role != Some(Role::Reviewer) || l.verdict.is_some() {
            return None;
        }
        let stage = a.stage.clone().unwrap_or_else(|| current.stage.clone());
        let seat = a.seat.clone().or_else(|| current.seat.clone());
        let round = if i.active_review().is_some() {
            let review = i.review_for(Some(&stage))?;
            let name = seat.as_ref()?;
            if review.arbitrating
                || a.execution != Some(review.generation)
                || !review.seats.contains(name)
                || review.seat_done(name)
            {
                return None;
            }
            review.round
        } else {
            let Stage::InReview { round } = i.stage else {
                return None;
            };
            if i.review_ok || i.fixing_in_review() || l.phase != i.stage {
                return None;
            }
            round
        };
        Some(ReviewRead {
            stage,
            seat,
            generation: a.execution,
            agent: agent.clone(),
            issue: issue.clone(),
            round,
            step,
        })
    }

    /// The boundary for counting requests in a continued reviewer session.
    pub fn continued_review_start(&self, read: &ReviewRead) -> Option<u64> {
        let step = self.steps.get(&(read.issue.clone(), read.step))?;
        if !matches!(step.by_loop.as_ref()?.start, StepStart::Continued) {
            return None;
        }
        self.setting_count(&read.issue, Some(Role::Reviewer), "review_requests")?;
        Some(step.started_ms)
    }

    /// Only an accepted reading can establish a continued session's baseline
    /// or spend the round's single request.
    pub fn review_sample(
        &self,
        read: &ReviewRead,
        previous: Option<SessionRequests>,
        sample: SessionRequests,
    ) -> Option<Event> {
        let issue = &read.issue;
        let i = self.issues.get(issue)?;
        if self.review_read(&read.agent).as_ref() != Some(read) || self.paused(i) {
            return None;
        }
        let limit = self.setting_count(issue, Some(Role::Reviewer), "review_requests")?;
        let step = self.steps.get(&(issue.clone(), read.step))?;
        if sample.at_ms < step.started_ms || previous.is_some_and(|p| sample.at_ms < p.at_ms) {
            return None;
        }
        let prior = i
            .review_meters
            .iter()
            .find(|m| m.round == read.round && m.stage == read.stage && m.seat == read.seat);
        if prior.is_some_and(|m| m.requested) {
            return None;
        }
        let saved = prior.filter(|m| m.agent == read.agent);
        let baseline = match (&step.by_loop.as_ref()?.start, saved) {
            (StepStart::Continued, _) => sample.total.checked_sub(sample.step?)?,
            (_, Some(m)) => m.baseline,
            (StepStart::Resumed { from, .. }, None) => self
                .agents
                .get(from)
                .and_then(|a| a.used?.requests)
                .map_or(sample.total, |p| p.total),
            _ => 0,
        };
        let requested = sample.total.saturating_sub(baseline) > limit;
        if !requested
            && (saved.is_some()
                || !matches!(
                    step.by_loop.as_ref()?.start,
                    StepStart::Continued | StepStart::Resumed { .. }
                ))
        {
            return None;
        }
        Some(Event::ReviewMetered {
            issue: issue.clone(),
            meter: ReviewMeter {
                round: read.round,
                agent: read.agent.clone(),
                step: read.step,
                stage: read.stage.clone(),
                seat: read.seat.clone(),
                baseline,
                requested,
            },
        })
    }

    pub(crate) fn record_review_meter(
        &mut self,
        issue: &IssueId,
        meter: &ReviewMeter,
        out: &mut Vec<Effect>,
    ) {
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        let generation = if i.active_review().is_some() {
            let Some(review) = i.review_for(Some(&meter.stage)) else {
                return;
            };
            if review.round != meter.round
                || review.arbitrating
                || meter
                    .seat
                    .as_ref()
                    .is_none_or(|s| !review.seats.contains(s) || review.seat_done(s))
            {
                return;
            }
            Some(review.generation)
        } else {
            if i.stage != (Stage::InReview { round: meter.round }) {
                return;
            }
            self.agents.get(&meter.agent).and_then(|a| a.execution)
        };
        let matches = |m: &ReviewMeter| m.stage == meter.stage && m.seat == meter.seat;
        if i.review_meters
            .iter()
            .any(|m| matches(m) && m.round == meter.round && m.requested)
        {
            return;
        }
        i.review_meters.retain(|m| !matches(m));
        i.review_meters.push(meter.clone());
        if meter.requested {
            out.push(Effect::RequestVerdict {
                read: ReviewRead {
                    stage: meter.stage.clone(),
                    seat: meter.seat.clone(),
                    generation,
                    issue: issue.clone(),
                    agent: meter.agent.clone(),
                    step: meter.step,
                    round: meter.round,
                },
            });
        }
    }

    /// Whether a pending prompt still belongs to the reviewer about to hear it.
    pub fn verdict_due(&self, read: &ReviewRead) -> bool {
        self.review_read(&read.agent).as_ref() == Some(read)
            && self
                .issues
                .get(&read.issue)
                .and_then(|i| {
                    i.review_meters
                        .iter()
                        .find(|m| m.stage == read.stage && m.seat == read.seat)
                })
                .is_some_and(|m| {
                    m.requested
                        && m.step == read.step
                        && m.round == read.round
                        && m.agent == read.agent
                })
    }
}
