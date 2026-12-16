//! The work loop: state built from events, and the effects each event asks for.
//! [`World::apply`] takes one event, changes the state and returns what the daemon
//! must do. Nothing here reads a clock, a file or the network.

use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{IssueId, MachineId};
use crate::model::{Issue, Role};
use crate::settings::Scope;
use std::collections::{BTreeMap, BTreeSet};

/// What [`World::missing`] finds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// The agents to start.
    pub start: Vec<Effect>,
    /// Issues it gave up starting agents for, in a line each.
    pub given_up: Vec<String>,
    /// Pending messages whose last eligible session is no longer available.
    pub undeliverable: Vec<Event>,
}

/// The machine an agent runs on when its project has no work folder.
pub const LOCAL: &str = "local";

/// How many agents of one role whose programs were lost one issue may wait on,
/// for each start the `starts` setting allows, before [`World::missing`] gives
/// up on it. Lost programs do not use up `starts`.
pub const LOST_PER_START: u64 = 3;

/// How soon after its start, in milliseconds, an agent that resumed a lost
/// agent's session may itself be lost for its session to be started fresh
/// rather than resumed again.
pub const RESUME_LOST_WITHIN_MS: u64 = 5 * 60 * 1000;

/// The review rounds an issue gets before its arbiter rules, for the events
/// before [`Event::LoopRulesChanged`].
pub const OLD_REVIEW_ROUNDS: u64 = 3;

/// The points a Fix ruling of `reason` sends `i`'s author: each point of the
/// last block the ruling upholds, with the ruling's line; the whole reason when
/// it rules no point by number.
pub fn upheld_points(i: &Issue, reason: &str) -> Vec<String> {
    let rulings = crate::model::point_rulings(reason);
    if rulings.is_empty() {
        return vec![reason.to_string()];
    }
    let points: Option<&[String]> = i
        .active_review()
        .map(|r| r.block_points.as_slice())
        .filter(|p| !p.is_empty())
        .or_else(|| {
            i.reviews
                .iter()
                .rev()
                .find(|r| r.blocks())
                .map(|b| b.points.as_slice())
        });
    rulings
        .into_iter()
        .filter(|r| r.upheld)
        .map(
            |r| match points.and_then(|b| b.get(r.point.wrapping_sub(1))) {
                Some(point) => format!("{point}\nUpheld: {}", r.why),
                None => format!("Upheld: {}", r.why),
            },
        )
        .collect()
}

/// What a world counts so the ids it hands out are never handed out twice.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Counters {
    /// How many agents of each role it has started.
    #[serde(default)]
    pub agents: BTreeMap<Role, u64>,
    /// The highest decision number made.
    #[serde(default)]
    pub last_decision: u64,
    /// The last acceptance number assigned to a client write.
    #[serde(default)]
    pub writes: u64,
    /// Whether [`Event::LoopRulesChanged`] has been applied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub one_round: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub issue_flows: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_merge_stages: bool,
    /// Whether [`Event::StageModelsKept`] has been applied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stage_models_kept: bool,
    /// The review rounds each scope was given before [`Event::LoopRulesChanged`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub old_rounds: Vec<(Scope, u64)>,
    /// The name of the machine older objects call `local`
    /// ([`crate::Event::LocalNamed`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<MachineId>,
}

/// When each issue last changed: the time of the last event after which its
/// record differed. Only events applied with a time ([`World::apply_at`]) set
/// one; a world replayed without times has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Updated {
    /// The time, in milliseconds since 1970, by issue.
    at: BTreeMap<IssueId, u64>,
    revisions: BTreeMap<IssueId, u64>,
    /// A mark of each issue's record after the last event, to tell whether the
    /// next one changed it ([`mark`]).
    marks: BTreeMap<IssueId, u64>,
}

impl Updated {
    /// When `issue` last changed, in milliseconds since 1970; none when no event
    /// with a time changed it.
    pub fn at(&self, issue: &IssueId) -> Option<u64> {
        self.at.get(issue).copied()
    }

    /// Sets when `issue` last changed, or forgets it: for the copy a
    /// [`crate::objects::Snapshot`] keeps, which compares times alone.
    pub fn set_at(&mut self, issue: &IssueId, at: Option<u64>) {
        match at {
            Some(at) => self.at.insert(issue.clone(), at),
            None => self.at.remove(issue),
        };
    }

    /// The revision an issue's current record carries.
    pub fn revision(&self, issue: &IssueId) -> u64 {
        self.revisions.get(issue).copied().unwrap_or(0)
    }

    pub fn set_revision(&mut self, issue: &IssueId, revision: u64) {
        if revision == 0 {
            self.revisions.remove(issue);
        } else {
            self.revisions.insert(issue.clone(), revision);
        }
    }

    /// The times a store kept, with each issue marked as it is now, as after
    /// the last event applied to it.
    pub fn restore(
        at: BTreeMap<IssueId, u64>,
        revisions: BTreeMap<IssueId, u64>,
        issues: &BTreeMap<IssueId, Issue>,
    ) -> Self {
        let marks = issues.iter().map(|(id, i)| (id.clone(), mark(i))).collect();
        Self {
            at,
            marks,
            revisions,
        }
    }

    pub fn remember(&mut self, issue: &Issue) {
        self.marks.insert(issue.id.clone(), mark(issue));
    }

    fn advance(&mut self, issue: &IssueId) {
        *self.revisions.entry(issue.clone()).or_default() += 1;
    }

    /// Marks every issue as it is now, and stamps `at_ms` on each whose mark
    /// changed, when there is a time.
    pub fn note(
        &mut self,
        issues: &BTreeMap<IssueId, Issue>,
        at_ms: Option<u64>,
    ) -> BTreeSet<IssueId> {
        let mut dirty = BTreeSet::new();
        for (id, issue) in issues {
            let m = mark(issue);
            let changed = match self.marks.get_mut(id) {
                Some(old) if *old == m => false,
                Some(old) => {
                    *old = m;
                    true
                }
                None => {
                    self.marks.insert(id.clone(), m);
                    true
                }
            };
            if changed {
                self.advance(id);
                dirty.insert(id.clone());
            }
            if let (true, Some(at)) = (changed, at_ms) {
                self.at.insert(id.clone(), at);
            }
        }
        dirty
    }
}

/// A mark of an issue's record: two records with different marks differ. Text
/// that changes only together with the issue's stage or a count is marked by
/// that count; the checks' and points' states are marked whole.
fn mark(i: &Issue) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    (
        &i.id,
        &i.title,
        &i.milestone,
        &i.depends_on,
        &i.publication,
        &i.pieces,
        i.order,
    )
        .hash(&mut h);
    (i.stage, &i.group, &i.folder, &i.other_folders).hash(&mut h);
    i.flow
        .as_ref()
        .map(|flow| (&flow.stage, flow.generation))
        .hash(&mut h);
    i.plan
        .as_ref()
        .map(|p| (p.checks.len(), p.repos.len(), p.settings.len()))
        .hash(&mut h);
    (i.finding(), &i.selection.closing).hash(&mut h);
    (i.review_ok, i.checks_ok, &i.pulls, &i.merged, i.fix.len()).hash(&mut h);
    (
        &i.branches,
        &i.fork_pulls,
        &i.branches_checked,
        &i.open_pull_branches,
        &i.linked_branches,
        &i.closed,
        i.main_red.len(),
    )
        .hash(&mut h);
    (
        i.told,
        i.fix_keeps_round,
        i.round,
        i.closed_by_loop,
        &i.after_merge,
    )
        .hash(&mut h);
    let replies: usize = i.reviews.iter().map(|r| r.replies.len()).sum();
    (
        i.selection.requests,
        i.selection.fixes,
        i.selection.start.is_some(),
    )
        .hash(&mut h);
    (
        &i.heads,
        &i.selection.readiness,
        &i.selection.failed_check,
        i.selection.start.as_ref().map(|s| &s.seats),
    )
        .hash(&mut h);
    i.preparation.sequence.hash(&mut h);
    i.pending_command()
        .map(|c| (&c.stage, c.step, &c.head, c.problem.is_some()))
        .hash(&mut h);
    (i.has_merged, i.review_waived, i.reviews.len(), replies).hash(&mut h);
    for c in i.plan.iter().flat_map(|p| &p.checks) {
        c.state.hash(&mut h);
    }
    for r in &i.reviews {
        r.states.hash(&mut h);
    }
    i.moved.hash(&mut h);
    if let Some(write) = &i.selection.issued {
        write.serial.hash(&mut h);
    }
    i.person_checks.hash(&mut h);
    (i.send_backs, &i.escalations).hash(&mut h);
    h.finish()
}

#[cfg(test)]
#[path = "world_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "world_one_round_tests.rs"]
mod one_round;
