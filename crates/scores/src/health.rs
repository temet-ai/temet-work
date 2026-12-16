//! The daemon's health readings: counts over a sliding window of what it was asked
//! and did, each against a budget. A reading over its budget opens a problem, which
//! clears once the reading is back within it.

pub use temet_work_view::health::Reading;
