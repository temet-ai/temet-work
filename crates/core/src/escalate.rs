//! The escalation ladder (#310): what an issue's author steps up to when the
//! issue keeps going back to be fixed. Retrying with the same agent at the same
//! effort tends to give the same result, so from the second send-back on, each
//! one takes one step:
//!
//! 1. the effort, one step along the author's runtime's efforts, up to the
//!    `effort_cap` setting (`high` when none is set; a runtime that
//!    lacks it stops at its highest effort below `max`);
//! 2. once the effort is at that cap, or the runtime takes no effort, the agent
//!    the author's agent escalates to (`[[agent]] escalate_to`), which may run
//!    another model or runtime. A plan's lighter model gives way to that agent
//!    too; where the group's agent names no `escalate_to`, the author goes back
//!    to the group's agent itself.
//!
//! Where the ladder ends, nothing changes: the author fixes the issue as it
//! runs. The first send-back never escalates, nor does a send-back the change
//! did not earn: a conflict with the branch it merges into, a pull request a
//! person closed, a merge the code host refused. A value a person set for the
//! issue holds: an effort a person set stops step 1, and a runtime, model or
//! effort a person set stops step 2.
//!
//! A step is kept on the issue ([`crate::model::Issue::escalations`]) as the
//! loop applies the event that sent the issue back, so a replay of the log
//! takes the same steps. An author started before the last step runs what it
//! replaced: it is stopped, without counting toward `starts`, and a fresh one
//! starts as the step says once it has ended.

use crate::ids::IssueId;
use crate::model::{Agent, AgentSpec, Escalation, Issue, Role, Step};
use crate::world::World;

/// The effort cap when no `effort_cap` is set.
const DEFAULT_CAP: &str = "high";

impl World {
    /// The step `issue`'s author takes now that a change failed again, for a
    /// send-back of round `round` for `reason`: none on its first send-back
    /// unless an arbiter or a person sent it (`judged`), and none where the
    /// ladder ends.
    pub(crate) fn escalation(
        &self,
        issue: &IssueId,
        round: u8,
        reason: &str,
        judged: bool,
    ) -> Option<Escalation> {
        let i = self.issues.get(issue)?;
        if i.send_backs == 0 && !judged && i.round < 2 {
            return None;
        }
        self.ladder_step(i, round, reason)
    }

    /// The next step up the ladder for `i`'s author, whatever sent it back.
    fn ladder_step(&self, i: &Issue, round: u8, reason: &str) -> Option<Escalation> {
        let group = self
            .stage_group(i, Step::Author)
            .or_else(|| i.group.clone())?;
        let now = self.chosen(&group, Role::Author, Some(&i.id));
        let runs = now
            .runtime
            .clone()
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()));
        // A person's value for the issue holds only where the author runs it.
        let by_person = |key: &str| {
            self.task_setting(&i.id, Role::Author, key)
                .is_some_and(|(_, person)| person)
        };
        let carried = i.escalations.last().and_then(|e| e.agent.clone());
        let step = |effort: Option<String>, agent: Option<AgentSpec>| Escalation {
            round,
            at: self.applied,
            reason: reason.to_string(),
            effort,
            agent,
        };
        // Step 1: the effort, one step along the runtime's own.
        let efforts = runs
            .as_ref()
            .and_then(|r| self.catalog.get("runtime")?.takes.get(r))
            .map(|t| t.efforts.as_slice())
            .unwrap_or_default();
        if !by_person("effort") && !efforts.is_empty() {
            let cap = self
                .setting_text(&i.id, None, "effort_cap")
                .unwrap_or_else(|| DEFAULT_CAP.into());
            let top = efforts
                .iter()
                .position(|e| *e == cap)
                .or_else(|| efforts.iter().rposition(|e| e != "max"))
                .unwrap_or(efforts.len() - 1);
            let at = now
                .effort
                .as_ref()
                .and_then(|e| efforts.iter().position(|x| x == e));
            // An agent that names no effort runs its runtime's own, whose place
            // on the ladder is not known: it steps to the cap.
            let next = match at {
                Some(at) if at < top => Some(at + 1),
                Some(_) => None,
                None => Some(top),
            };
            if let Some(next) = next {
                return Some(step(Some(efforts[next].clone()), carried));
            }
        }
        // Step 2: another agent.
        let pinned = ["runtime", "model", "effort"]
            .into_iter()
            .map(String::from)
            .chain(runs.iter().map(|r| format!("model.{r}")))
            .any(|k| by_person(&k));
        if pinned {
            return None;
        }
        let active = now.agent?;
        if let Some(next) = active.escalate_to.as_deref() {
            return Some(step(next.effort.clone(), Some(next.clone())));
        }
        // With no agent to escalate to, a plan's lighter model gives way to
        // the group's agent itself.
        let lighter = now.runtime.as_ref() != Some(&active.runtime)
            || now.model.as_ref() != Some(&active.model);
        (carried.is_none() && lighter).then(|| step(active.effort.clone(), Some(active)))
    }

    /// Whether `agent`, an author, runs what a later step up the ladder of its
    /// issue replaced: it started, or a person put it on the issue, before
    /// that step.
    pub fn escalated_past(&self, agent: &Agent) -> bool {
        agent.role == Role::Author
            && agent
                .issue
                .as_ref()
                .and_then(|id| self.issues.get(id))
                .and_then(|i| i.escalations.last())
                .is_some_and(|e| agent.assigned_at.unwrap_or(agent.started) < e.at)
    }

    /// Whether `agent`, an author, held its issue when a review round last went
    /// to a fresh author because of its context ([`crate::Event::AuthorRenewed`]):
    /// it started, or a person put it on the issue, before that.
    pub fn renewed_past(&self, agent: &Agent) -> bool {
        agent.role == Role::Author
            && agent
                .issue
                .as_ref()
                .and_then(|id| self.issues.get(id))
                .and_then(|i| i.renewed_at)
                .is_some_and(|at| agent.assigned_at.unwrap_or(agent.started) < at)
    }

    /// Whether a later author replaces `agent`: a step up the ladder
    /// ([`Self::escalated_past`]) or a fresh author for a review round
    /// ([`Self::renewed_past`]). It is being stopped, and is told nothing more.
    pub fn replaced(&self, agent: &Agent) -> bool {
        self.escalated_past(agent) || self.renewed_past(agent)
    }
}
