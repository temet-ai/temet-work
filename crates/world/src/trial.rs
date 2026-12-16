//! Rules on trial: a proposed rule ends the briefs of the next issues its
//! group starts, and is kept or reverted by how those issues compare with as
//! many the group merged before it ([`crate::model::Measured`]).

pub use temet_work_model::trial::TRIAL_ISSUES;

use crate::event::Event;
use crate::ids::{GroupId, IssueId};
use crate::model::{Rule, RuleState, Stage, Tally, Trial};
use crate::world::World;

impl World {
    /// How many decisions on `issue` a person has overturned. An experiment's
    /// outcome names a member issue but is not the issue's decision, so its
    /// overturn is not counted.
    pub fn overturned_on(&self, issue: &IssueId) -> u64 {
        self.decisions
            .values()
            .filter(|d| &d.issue == issue && d.overturned_to.is_some())
            .filter(|d| !matches!(d.kind, crate::model::DecisionKind::Experiment { .. }))
            .count() as u64
    }

    /// The issues of `trial` that still count toward it, in the order they
    /// joined: not one closed without a merge, which gave up its place, nor
    /// one the world no longer holds.
    pub fn trial_members<'a>(&self, trial: &'a Trial) -> Vec<&'a IssueId> {
        trial
            .issues
            .iter()
            .filter(|id| {
                self.issues
                    .get(*id)
                    .is_some_and(|i| i.stage != Stage::Done || i.measured.is_some())
            })
            .collect()
    }

    /// Whether `issue`, starting now for `group`, joins `rule`'s trial: the rule
    /// is on trial in that group, the issue is not already compared against or
    /// in it, and the trial has room. The caller checks that the issue has not started before.
    pub(crate) fn joins(&self, rule: &Rule, issue: &IssueId, group: &GroupId) -> bool {
        let Some(t) = rule
            .trial
            .as_ref()
            .filter(|_| rule.state == RuleState::OnTrial)
        else {
            return false;
        };
        &t.group == group
            && !t.before.contains(issue)
            && !t.issues.contains(issue)
            && (self.trial_members(t).len() as u64) < t.size
    }

    /// The rules that end a brief for an agent of `group` on `issue`, in the
    /// order they were proposed: every kept rule, and each rule on trial that
    /// the issue is in, or that it joins as this agent starts it.
    pub fn rules_for(&self, issue: &IssueId, group: &GroupId) -> Vec<String> {
        let unstarted = self
            .issues
            .get(issue)
            .is_some_and(|i| i.started_by.is_none());
        self.rules
            .values()
            .filter(|r| match r.state {
                RuleState::Kept => true,
                RuleState::OnTrial => {
                    r.trial.as_ref().is_some_and(|t| t.issues.contains(issue))
                        || (unstarted && self.joins(r, issue, group))
                }
                _ => false,
            })
            .map(|r| r.text.clone())
            .collect()
    }
}

impl World {
    /// What `issues` came to together, from the numbers each took when it
    /// merged; one not measured, as one reopened since, is left out.
    pub fn tally<'a>(&self, issues: impl IntoIterator<Item = &'a IssueId>) -> Tally {
        let mut t = Tally::default();
        for m in issues
            .into_iter()
            .filter_map(|id| self.issues.get(id)?.measured.as_ref())
        {
            t.issues += 1;
            t.overturned += m.overturned;
            t.rounds += m.rounds;
        }
        t
    }

    /// The end of each trial whose issues have all merged: its first `size`
    /// members, each measured.
    pub fn trial_events(&self) -> Vec<Event> {
        self.rules
            .values()
            .filter(|r| r.state == RuleState::OnTrial)
            .filter_map(|r| {
                let t = r.trial.as_ref()?;
                let members: Vec<&IssueId> = self
                    .trial_members(t)
                    .into_iter()
                    .take(usize::try_from(t.size).unwrap_or(usize::MAX))
                    .collect();
                let merged =
                    |id: &&IssueId| self.issues.get(*id).is_some_and(|i| i.measured.is_some());
                if (members.len() as u64) < t.size || !members.iter().all(merged) {
                    return None;
                }
                let before = self.tally(&t.before);
                let during = self.tally(members.iter().copied());
                Some(Event::RuleTrialEnded {
                    rule: r.id,
                    issues: members.into_iter().cloned().collect(),
                    before,
                    during,
                    kept: during.not_worse(&before),
                })
            })
            .collect()
    }
}
