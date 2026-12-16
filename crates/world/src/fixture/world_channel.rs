use crate::event::Event;
use crate::ids::ProjectId;
use crate::model::Channel;

pub fn added(project: &str) -> Event {
    Event::ProjectAdded {
        project: ProjectId::new(project),
        tracker: "fake".into(),
        name: format!("ankh-morpork/{project}"),
        code_host: None,
        repo: None,
    }
}

pub fn channel(project: &str, channel: Channel) -> Event {
    Event::ChannelChanged {
        project: ProjectId::new(project),
        channel,
    }
}
