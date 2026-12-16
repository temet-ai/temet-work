#[cfg(test)]
#[cfg(test)]
pub use temet_work_model::schedule_run::prompt;
pub use temet_work_model::schedule_run::{Execution, Key, Phase, Read, Target, Verdict, Window};

use crate::World;

pub fn live_result<'w>(world: &'w World, id: &str) -> Result<&'w Execution, String> {
    world
        .schedule_runs
        .values()
        .find(|e| {
            e.id == id
                && e.session()
                && e.result.is_none()
                && matches!(e.phase, Phase::Launching | Phase::Running)
                && world.decides(&e.slot.owner)
        })
        .ok_or_else(|| "no live session accepts this result".into())
}
