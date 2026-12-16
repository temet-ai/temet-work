use crate::event::Event;
use crate::ids::IssueId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::Role;
use crate::world::World;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Value;

pub fn set(scope: Scope, role: Option<Role>, key: &str, value: &str, by: &str) -> Event {
    Event::SettingSet {
        scope,
        role,
        key: key.into(),
        value: Value::Text(value.into()),
        by: by.into(),
    }
}

pub fn world(events: &[Event]) -> World {
    let (mut w, _) = World::replay(events);
    w.catalog.clear();
    w
}

/// radar#44 in milestone "Sign-in" of radar, which is in the area guild.
pub fn base() -> Vec<Event> {
    vec![
        Event::ProjectAdded {
            project: ProjectId::new("radar"),
            tracker: "t".into(),
            name: "city/radar".into(),
            code_host: None,
            repo: None,
        },
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Guild".into(),
            projects: vec![ProjectId::new("radar")],
            tracker: String::new(),
            tracker_name: String::new(),
        },
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("radar", "44"),
            title: "t".into(),
            milestone: Some(MilestoneId::new("Sign-in")),
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
    ]
}
