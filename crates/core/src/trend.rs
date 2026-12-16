//! The analyst's daily trend read: the step scores of the last 37 days by score group
//! (`STAGE|BRIEF|AGENT`, [`group_key`]), each marked fallen when its last 7 days' mean
//! lies below the 95% interval of the 30 days before them, in thousandths.

pub use temet_work_scores::trend::{
    BASE_DAYS, LEAST_STEPS, RECENT_DAYS, group_key, read, step_value,
};

pub use temet_work_model::trend::{DAY_MS, TrendGroup, TrendsRead, lower_is_better, stage_of};

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use temet_work_scores::fixture::trend::step;
}
