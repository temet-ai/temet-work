use std::collections::BTreeMap;
use temet_work_command::fixture::world_milestone::hog;
use temet_work_command::fixture::world_milestone::wi;
use temet_work_model::effect::Effect;
use temet_work_model::ids::GroupId;
use temet_work_model::model::Role;
use temet_work_world::world::World;

pub fn wrefiner(key: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: wi(key),
        folder: None,
    }
}

pub fn run_of(w: &World) -> crate::milestone_run::MilestoneRun {
    crate::view::View::new(w, &BTreeMap::new())
        .milestones
        .into_iter()
        .find(|m| m.id == hog())
        .map(|m| m.run)
        .expect("Hogswatch is listed")
}
