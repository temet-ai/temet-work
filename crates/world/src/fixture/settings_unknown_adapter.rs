use crate::fixture::settings_level::base;
use crate::fixture::settings_level::world;
use crate::world::World;
use temet_work_model::settings::Choice;

pub fn with_catalog() -> World {
    let mut w = world(&base());
    w.catalog.insert(
        "runtime".into(),
        Choice {
            key: "runtime".into(),
            allowed: vec!["alpha".into(), "beta".into()],
            default: Some("alpha".into()),
            takes: Default::default(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        },
    );
    w
}
