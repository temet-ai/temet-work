//! A person's move of an issue to another stage (`temet-work move`): which moves
//! the loop takes, what each does to the issue's agents, folders, pull requests
//! and review rounds, and what the reply says.

#[cfg(test)]
pub(crate) use temet_work_command::moves::stage_move;

#[cfg(test)]
use crate::model::Issue;
#[cfg(test)]
use crate::world::World;

#[cfg(test)]
pub(crate) fn may_move(world: &World, issue: &Issue, stage: &str) -> Result<(), String> {
    stage_move(world, issue, stage).map(|_| ())
}
