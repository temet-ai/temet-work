use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_world::fixture::notes::ankh;
use temet_work_world::fixture::notes::id;
use temet_work_world::world::World;

pub fn note(issue: &str, n: u32, kind: &str, text: &str) -> Command {
    Command::Note {
        issue: ankh(issue),
        id: id(n),
        kind: kind.into(),
        text: text.into(),
        replaces: None,
        step: None,
    }
}

/// What `by` sending `command` records, applied to `world`.
pub fn send(world: &mut World, by: Option<&str>, command: &Command) -> Result<Vec<Event>, String> {
    let by = by.map(AgentId::new);
    let events = world.events(by.as_ref(), command)?;
    for e in &events {
        world.apply(e);
    }
    Ok(events)
}
