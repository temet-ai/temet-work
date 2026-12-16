use temet_work_command::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::fixture::tell::agent;
use temet_work_model::fixture::tell::watch_12;
use temet_work_world::world::World;

pub fn ask(role: &str, text: &str) -> Command {
    Command::Ask {
        issue: watch_12(),
        role: role.into(),
        text: text.into(),
    }
}

pub fn answer(question: u32, text: &str) -> Command {
    Command::Answer {
        issue: watch_12(),
        question,
        text: text.into(),
    }
}

pub fn send(w: &mut World, log: &mut Vec<Event>, by: &str, command: Command) -> Vec<Effect> {
    let events = w.events(Some(&agent(by)), &command).unwrap();
    assert_eq!(events.len(), 1, "{command:?}");
    assert_eq!(w.stream(&events[0]), crate::Stream::Issue(watch_12()));
    let effects = w.apply(&events[0]);
    log.extend(events);
    effects
}
