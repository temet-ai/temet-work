//! Pure selection of one milestone's recently closed issues over a bounded
//! 24-hour day window ending at the daemon's request time.

pub use temet_work_model::closed::{
    Candidate, ClosedRow, DAY_MS, DEFAULT_DAYS, cutoff_ms, parse_rfc3339_ms, select,
};
