//! Rules on trial: a proposed rule ends the briefs of the next issues its
//! group starts, and is kept or reverted by how those issues compare with as
//! many the group merged before it.
//!
//! An issue's numbers are taken once, when it merges everywhere
//! ([`crate::model::Measured`]), and the group that started it is the one its
//! first logged agent was started for ([`crate::model::Start`]), so a replay
//! gives the same members and the same outcome whatever the configuration says
//! then.

use crate::event::Event;
use crate::ids::{GroupId, IssueId, RuleId};
use crate::model::{Measure, Rule, RuleState, Stage, Tally, Trial};
use crate::world::World;

/// The setting that says how many issues a trial takes.
pub const TRIAL_ISSUES: &str = "trial_issues";

impl World {
    /// How many decisions on `issue` a person has overturned. An experiment's
    /// outcome names a member issue but is not the issue's decision, so its
    /// overturn is not counted.
    pub(crate) fn overturned_on(&self, issue: &IssueId) -> u64 {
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
    /// is on trial in that group, the issue is neither compared against nor in
    /// it already, and the trial has room. The caller checks that the issue has
    /// not started before.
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

    /// The `n` issues `group` merged last, latest first: those a trial
    /// starting now in the group is measured against.
    pub fn trial_before(&self, group: &GroupId, n: u64) -> Vec<IssueId> {
        let mut merged: Vec<(u64, &IssueId)> = self
            .issues
            .values()
            .filter(|i| i.started_by.as_ref().is_some_and(|s| &s.group == group))
            .filter_map(|i| i.measured.as_ref().map(|m| (m.at, &i.id)))
            .collect();
        merged.sort_by(|a, b| b.cmp(a));
        merged
            .into_iter()
            .take(usize::try_from(n).unwrap_or(usize::MAX))
            .map(|(_, id)| id.clone())
            .collect()
    }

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
    /// members, each measured. The host logs them after every batch, so a
    /// trial ends in the batch of its last merge.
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

    /// The event that puts `rule` on trial, or why it cannot go on one: it must
    /// be proposed, its issue must have been started by a group, no other rule
    /// of that group may be on trial, and the group must have merged as many
    /// issues as the trial takes (`trial_issues`, read for the rule's issue).
    pub(crate) fn trial_start(&self, rule: RuleId) -> Result<Event, String> {
        let r = self
            .rules
            .get(&rule)
            .ok_or_else(|| format!("there is no rule {}", rule.0))?;
        if r.state != RuleState::Proposed {
            return Err(format!(
                "rule {} is {}, not proposed; only a proposed rule can be put on trial",
                rule.0,
                r.state.name()
            ));
        }
        let group = self
            .issues
            .get(&r.issue)
            .and_then(|i| i.started_by.as_ref())
            .map(|s| s.group.clone())
            .ok_or_else(|| {
                format!(
                    "rule {}'s issue {} was never started by a group here, so there is no group \
                     whose issues it could be tried on",
                    rule.0, r.issue
                )
            })?;
        if let Some(other) = self.rules.values().find(|o| {
            o.state == RuleState::OnTrial && o.trial.as_ref().is_some_and(|t| t.group == group)
        }) {
            return Err(format!(
                "rule {} is on trial in {group} already; a group tries one rule at a time",
                other.id.0
            ));
        }
        // One experiment at a time over a project's issues.
        self.trial_overlap(&group)?;
        let size = self.setting_number(&r.issue, None, "trial_issues");
        let before = self.trial_before(&group, size);
        if (before.len() as u64) < size {
            return Err(format!(
                "{group} has merged {} of the {size} issues a trial is measured against; set \
                 {TRIAL_ISSUES} lower, or wait for more to merge",
                before.len()
            ));
        }
        Ok(Event::RuleTrialStarted {
            rule,
            group,
            size,
            measure: Measure::OverturnsAndRounds,
            before,
        })
    }
}

#[cfg(test)]
#[path = "trial_tests.rs"]
mod tests;
