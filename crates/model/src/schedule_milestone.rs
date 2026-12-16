//! A schedule's run or pause of milestones, and its wait for other milestones to empty.

use crate::ids::MilestoneId;
use crate::schedule::{Catalog, Handover};
use std::collections::BTreeMap;

/// How many issues each milestone of a project had open in one whole read of its tracker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenIssues {
    /// When the read began.
    pub started_ms: u64,
    pub counts: BTreeMap<MilestoneId, usize>,
}

/// Whether a schedule may act on its milestones now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    Ready,
    /// No read of the tracker began since the run was due.
    Unconfirmed(String),
    Waits(String),
}

pub fn names(milestones: &[&MilestoneId]) -> String {
    milestones
        .iter()
        .map(|m| m.0.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

impl Handover {
    pub fn gate(&self, open: &Catalog, due_ms: u64, read: Option<&OpenIssues>) -> Gate {
        let Some(before) = &self.when_empty else {
            return Gate::Ready;
        };
        let Some(read) = read.filter(|r| r.started_ms >= due_ms) else {
            return Gate::Unconfirmed(format!(
                "waits for the tracker to be read, to see that {before} is empty"
            ));
        };
        let picked = match before.pick(open) {
            Ok(picked) if picked.is_empty() => {
                return Gate::Waits(format!("waits, as no open milestone matches {before}"));
            }
            Ok(picked) => picked,
            Err(why) => return Gate::Waits(format!("waits, as {why}")),
        };
        let busy: Vec<String> = picked
            .into_iter()
            .filter_map(|m| Some((m, *read.counts.get(m)?)))
            .filter(|(_, n)| *n > 0)
            .map(|(m, n)| format!("{m} has {n} open issue{}", if n == 1 { "" } else { "s" }))
            .collect();
        if busy.is_empty() {
            Gate::Ready
        } else {
            Gate::Waits(format!("waits, as {}", busy.join(", ")))
        }
    }
}
