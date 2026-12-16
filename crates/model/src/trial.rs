//! Rules on trial: a proposed rule ends the briefs of the next issues its
//! group starts, and is kept or reverted by how those issues compare with as
//! many the group merged before it ([`crate::model::Measured`]).

/// The setting that says how many issues a trial takes.
pub const TRIAL_ISSUES: &str = "trial_issues";
