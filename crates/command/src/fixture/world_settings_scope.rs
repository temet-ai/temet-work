use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::MachineId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Role;
use temet_work_model::model::Stage;
use temet_work_model::settings::Target;
use temet_work_model::settings::Value;
use temet_work_world::fixture::world_settings_scope::id;
use temet_work_world::world::World;

/// ankh#44 in milestone "Clocks" of ankh, which is in the area guild, being
/// refined by refiner-1.
pub fn refining() -> World {
    let ankh = ProjectId::new("ankh");
    let mut w = World::default();
    for event in [
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "t".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Guild".into(),
            projects: vec![ankh.clone()],
            tracker: String::new(),
            tracker_name: String::new(),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ankh],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: id("ankh", "44"),
            title: "Mend the clock".into(),
            milestone: Some(crate::ids::MilestoneId::new("Clocks")),
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("refiner-1"),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(id("ankh", "44")),
            machine: MachineId::new("morpork"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        },
    ] {
        w.apply(&event);
    }
    assert_eq!(w.issues[&id("ankh", "44")].stage, Stage::Refining);
    w
}

/// A change as an older daemon logged it.
pub fn logged(target: &str, key: &str, value: Value, by: &str) -> Event {
    Event::SettingSet {
        scope: crate::settings::scope_of(&refining(), &Target::parse(target)).expect("known"),
        role: None,
        key: key.into(),
        value,
        by: by.into(),
    }
}
