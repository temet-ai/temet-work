//! Scores of issues and of the steps that worked on them, read from what people
//! decided: merges, overturns, moves, re-runs, corrections and reverts. They are
//! a fold over the timed log ([`Scorer::apply`]) through a private [`World`].

pub use temet_work_command::scores::{ISSUE_KEYS, since_ms};
pub use temet_work_world::scores::{ruling_of, verdict_of};

pub use temet_work_model::scores::{By, IssueScore, Judged, Kind, StepKey, StepScore};

/// One issue's value of the score `key` ([`ISSUE_KEYS`]): a rate's is 1 or
/// 0, read as the rate reads it. None when the issue has none: a rate whose
/// outcome is not known, or a mean whose value was not recorded.
pub fn issue_value(i: &IssueScore, key: &str) -> Option<f64> {
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    match key {
        "merged" => i.merged.filter(|m| i.done || *m).map(flag),
        "reverted" => i.merged.filter(|m| *m).and(i.reverted).map(flag),
        "rounds" => Some(f64::from(i.rounds.values().sum::<u32>())),
        "ci_failures" => Some(f64::from(i.ci_failures)),
        "escalations" => Some(f64::from(i.escalations)),
        "overturns" => Some(f64::from(i.overturns)),
        "moves" => Some(f64::from(i.moves)),
        "again" => Some(f64::from(i.again)),
        "corrections" => i.corrections.map(f64::from),
        "wall_hours" => i.wall_ms.map(|w| w as f64 / 3_600_000.0),
        "tokens" => i.tokens.map(|t| t as f64),
        "cost_cents" => i.cost_cents.map(|c| c as f64),
        _ => None,
    }
}
