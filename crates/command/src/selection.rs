//! The graph an issue runs, with started executions kept through their round.

#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_world::selection::RESOLUTIONS;

#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_model::selection::Deferred;

use crate::World;
use crate::flow::{Flow, Stage};
use crate::ids::IssueId;

pub(crate) fn selected_flow(world: &World, id: &IssueId) -> Flow {
    world.projected_flow(id).0
}

/// The issue's flow once `stages` are its own.
pub(crate) fn proposed_flow(world: &World, id: &IssueId, stages: &[Stage]) -> Flow {
    let mut flow = world.project_flow(&id.project);
    flow.use_stages(stages);
    world.pin_executions(id, &mut flow);
    flow
}
