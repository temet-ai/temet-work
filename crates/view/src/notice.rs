//! What the loop tells people outside it. [`Notice`] is said once and not kept: an issue
//! that changed stage, a decision an agent recorded. [`Record`] is a condition that waits on
//! a person, kept in its owner's stream under one id from when it began until it clears.

pub use temet_work_command::notice::shown_notice;

pub use temet_work_model::notice::{
    Change, Kind, Live, Notice, Owned, Record, RunOutcome, Source, TEXT, bounded, listing,
};
pub use temet_work_model::notice::{Observed, told_otherwise};
