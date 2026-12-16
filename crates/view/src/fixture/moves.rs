use temet_work_command::moves::stage_move;
use temet_work_model::model::Issue;
use temet_work_world::world::World;

pub fn may_move(world: &World, issue: &Issue, stage: &str) -> Result<(), String> {
    stage_move(world, issue, stage).map(|_| ())
}
