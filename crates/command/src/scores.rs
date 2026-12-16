//! Scores of issues and of the steps that worked on them, read from what people
//! decided: merges, overturns, moves, re-runs, corrections and reverts. They are
//! a fold over the timed log ([`Scorer::apply`]) through a private [`World`].

pub use temet_work_world::scores::{ruling_of, verdict_of};

pub use temet_work_model::scores::{By, IssueScore, Judged, Kind, StepKey, StepScore};

/// The per-issue score keys an experiment can be judged by: the issue
/// measures [`group`] gives, each as one issue's value.
pub const ISSUE_KEYS: [&str; 12] = [
    "merged",
    "reverted",
    "rounds",
    "ci_failures",
    "escalations",
    "overturns",
    "moves",
    "again",
    "corrections",
    "wall_hours",
    "tokens",
    "cost_cents",
];

/// The start of `date`, `YYYY-MM-DD`, in a time zone `offset_s` seconds east
/// of UTC, in milliseconds since 1970.
pub fn since_ms(date: &str, offset_s: i32) -> Result<u64, String> {
    let bad = || format!("--since takes a date as YYYY-MM-DD, not {date}");
    let parts: Vec<&str> = date.split('-').collect();
    let [y, m, d] = parts.as_slice() else {
        return Err(bad());
    };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return Err(bad());
    }
    let num = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_digit())
            .then(|| s.parse::<i64>().ok())
            .flatten()
            .ok_or_else(bad)
    };
    let (y, m, d) = (num(y)?, num(m)?, num(d)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days_in = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1970..=9999).contains(&y)
        || !(1..=12).contains(&m)
        || d < 1
        || d > days_in[(m - 1) as usize]
    {
        return Err(bad());
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let ms = days * 86_400_000 - i64::from(offset_s) * 1000;
    u64::try_from(ms).map_err(|_| bad())
}
