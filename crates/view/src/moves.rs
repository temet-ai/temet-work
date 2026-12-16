//! A person's move of an issue to another stage (`temet-work move`): which moves
//! the loop takes, what each does to the issue's agents, folders, pull requests
//! and review rounds, and what the reply says.

#[cfg(test)]
pub(crate) use crate::fixture::moves::may_move;

#[cfg(test)]
pub(crate) use temet_work_command::moves::stage_move;
