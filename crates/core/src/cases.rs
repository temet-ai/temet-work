//! Eval cases: each merged issue of a project as a [`Case`] with its base, head, tests
//! and text, kept for implement when [`judge`] says so, on a [`side`] with canaries,
//! and read only by a person.

pub use temet_work_model::cases::{
    CANARIES_PER_SIDE, CANARY_COMMAND, CASE_TEST, CASE_WITHIN, Case, CaseBody, CaseProject,
    CaseRow, CaseState, CaseWhole, DIFF_BYTES, Found, Implement, Listed, Refusal, Side, TESTS_VAR,
    TRIES_PER_PASS, TextFrom, Tried, case_text, judge, list_text, listed, side,
};

#[cfg(test)]
#[cfg(test)]
use crate::effect::Effect;
#[cfg(test)]
#[cfg(test)]
use crate::ids::{MachineId, ProjectId};

#[cfg(test)]
#[path = "cases_tests.rs"]
mod tests;
