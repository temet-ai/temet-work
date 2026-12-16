//! The daemon's health readings: counts over a sliding window of what it was asked
//! and did, each against a budget. A reading over its budget opens a problem, which
//! clears once the reading is back within it.

use serde::{Deserialize, Serialize};

/// What the key of each health problem starts with.
pub const KEY: &str = "health: ";

/// The key of each problem a client reports with `report_problem`.
pub const CLIENT_KEY: &str = "client: ";

/// One reading against its budget.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    /// What it counts.
    pub what: String,
    /// Where it comes from: a project and a command, a record, a lease; empty for the loop.
    pub source: String,
    /// Its value.
    pub value: u64,
    /// Its budget.
    pub budget: u64,
    /// The window it is over, in words.
    pub window: String,
    /// Whether it is over its budget.
    pub over: bool,
}
