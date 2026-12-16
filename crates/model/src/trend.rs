//! The analyst's daily trend read: the step scores of the last 37 days by score group
//! (`STAGE|BRIEF|AGENT`, [`group_key`]), each marked fallen when its last 7 days' mean
//! lies below the 95% interval of the 30 days before them, in thousandths.

/// A day, in milliseconds.
pub const DAY_MS: u64 = 86_400_000;

/// One score group's figures in a trend read.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrendGroup {
    /// Its key, `STAGE|BRIEF|AGENT`.
    pub key: String,
    /// Its stage: the workflow's stage name, or a loop agent's role.
    pub stage: String,
    /// The main score's mean over the last 30 days, in thousandths.
    pub mean_milli: i64,
    /// How many steps that mean is over.
    pub count: u64,
    /// The mean of the last 7 days, in thousandths.
    pub recent_milli: i64,
    /// How many steps that mean is over.
    pub recent_count: u64,
    /// The low end of the 95% interval of the 30 days before the last 7, in
    /// thousandths.
    pub low_milli: i64,
    /// Its high end, in thousandths.
    pub high_milli: i64,
    /// Whether the last 7 days lie outside that interval on the worse side.
    pub fallen: bool,
}

/// One trend read: every score group with steps in the last 37 days.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrendsRead {
    /// When it was read, in milliseconds since 1970.
    pub at_ms: u64,
    /// The measure it read (`eval_main_score`).
    pub measure: String,
    /// The groups, in key order.
    pub groups: Vec<TrendGroup>,
}

impl TrendsRead {
    /// The group `key`, when the read has it.
    pub fn group(&self, key: &str) -> Option<&TrendGroup> {
        self.groups.iter().find(|g| g.key == key)
    }

    /// The group with the worst main score over the last 30 days among those
    /// `take` keeps; a tie goes to the group with more steps.
    pub fn worst(&self, take: impl Fn(&TrendGroup) -> bool) -> Option<&TrendGroup> {
        let lower = lower_is_better(&self.measure);
        self.groups
            .iter()
            .filter(|g| g.count > 0 && take(g))
            .max_by(|a, b| {
                let by_score = if lower {
                    a.mean_milli.cmp(&b.mean_milli)
                } else {
                    b.mean_milli.cmp(&a.mean_milli)
                };
                by_score.then(a.count.cmp(&b.count))
            })
    }
}

/// The stage part of a score group key.
pub fn stage_of(key: &str) -> &str {
    key.split('|').next().unwrap_or(key)
}

/// Whether a lower value of `measure` is better: true for every main score but
/// `accepted_first`.
pub fn lower_is_better(measure: &str) -> bool {
    measure != "accepted_first"
}
