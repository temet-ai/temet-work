//! Messages between the agents of one issue (`temet-work tell`). A message moves
//! no stage; it is taken by a working recipient ([`crate::tell::hear`]), else typed once
//! its turn ends, or resumes the role's last session when none runs.

pub(crate) use temet_work_model::tell::PAGE;

#[cfg(test)]
#[path = "tell_tests.rs"]
pub(crate) mod tests;
