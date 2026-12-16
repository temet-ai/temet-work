//! Rules on trial: a proposed rule ends the briefs of the next issues its
//! group starts, and is kept or reverted by how those issues compare with as
//! many the group merged before it ([`crate::model::Measured`]).

pub use temet_work_model::trial::TRIAL_ISSUES;

use crate::event::Event;
use crate::ids::{GroupId, IssueId, RuleId};
use crate::model::{Measure, RuleState};
#[cfg(test)]
#[cfg(test)]
use crate::model::{Stage, Tally};
use crate::world::World;

/// The `n` issues `group` merged last, latest first: those a trial
/// starting now in the group is measured against.
pub fn trial_before(world: &World, group: &GroupId, n: u64) -> Vec<IssueId> {
    let mut merged: Vec<(u64, &IssueId)> = world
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

/// The event that puts `rule` on trial, or why it cannot: it must be proposed, its issue
/// started by a group, that group with no other rule on trial and as many issues merged as
/// the trial takes (`trial_issues`, read for the rule's issue).
pub(crate) fn trial_start(world: &World, rule: RuleId) -> Result<Event, String> {
    let r = world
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
    let group = world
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
    if let Some(other) = world.rules.values().find(|o| {
        o.state == RuleState::OnTrial && o.trial.as_ref().is_some_and(|t| t.group == group)
    }) {
        return Err(format!(
            "rule {} is on trial in {group} already; a group tries one rule at a time",
            other.id.0
        ));
    }
    crate::experiment::trial_overlap(world, &group)?;
    let size = world.setting_number(&r.issue, None, "trial_issues");
    let before = trial_before(world, &group, size);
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

#[cfg(test)]
#[path = "trial_tests.rs"]
mod tests;
