//! An issue's steps, each one run of a stage, numbered by the daemon that decides for the issue
//! ([`World::decides`]). A start is refused while a step of that stage, seat and kind is open
//! under a lease, or within a minute of its last start unless a person asked to run it again.

pub use temet_work_command::steps::{
    Changed, change_step, end_step, import_steps, not_deciding, read_refusal, seat_refusal,
    start_step, writer_refusal,
};
pub use temet_work_model::steps::Leases;

#[cfg(test)]
#[path = "steps_tests.rs"]
pub(crate) mod tests;
