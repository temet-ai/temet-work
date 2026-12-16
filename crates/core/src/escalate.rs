//! The escalation ladder: from the second send-back on, an author steps up one effort to
//! `effort_cap`, then to its agent's `escalate_to`, else from a plan's model to its group's
//! agent. A conflict, a closed pull request and a refused merge never escalate.

use crate::ids::IssueId;
use crate::model::{Agent, AgentSpec, Escalation, Issue, Role, Step};
use crate::stages::Chosen;
use crate::world::World;

/// The effort cap when no `effort_cap` is set.
const DEFAULT_CAP: &str = "high";

impl World {
    /// The step `issue`'s author takes for a send-back of round `round` for
    /// `reason`: none on the first unless an arbiter or a person sent it
    /// (`judged`), and none past a value a person set.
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
        let selection = self.selection(&group, Role::Author, Some(&i.id));
        let gives_way = selection.model_changed || !self.counters.stage_models_kept;
        let now = Chosen::from(selection);
        let runs = now
            .runtime
            .clone()
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()));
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
            let next = match at {
                Some(at) if at < top => Some(at + 1),
                Some(_) => None,
                None => Some(top),
            };
            if let Some(next) = next {
                return Some(step(Some(efforts[next].clone()), carried));
            }
        }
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
        let differs = now.runtime.as_ref() != Some(&active.runtime)
            || now.model.as_ref() != Some(&active.model);
        (carried.is_none() && gives_way && differs)
            .then(|| step(active.effort.clone(), Some(active)))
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
