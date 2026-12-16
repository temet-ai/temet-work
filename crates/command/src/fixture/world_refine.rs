use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::GroupId;
use temet_work_model::model::Check;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_world::fixture::world::issue;
use temet_work_world::fixture::world::started;
use temet_work_world::world::World;

pub fn refine(title: Option<&str>, checks: Option<&[(&str, &str)]>, send: bool) -> Command {
    Command::Refine {
        issue: issue("1"),
        title: title.map(Into::into),
        checks: checks.map(|list| list.iter().map(|(d, p)| Check::new(*d, *p)).collect()),
        send,
    }
}

/// Runs a person's `command` and applies what it becomes, returning the effects.
pub fn run(w: &mut World, command: &Command) -> Vec<Effect> {
    let events = w.events(None, command).expect("accepted");
    events.iter().flat_map(|e| w.apply(e)).collect()
}

pub fn refused(w: &World, command: &Command) -> String {
    w.events(None, command).expect_err("refused")
}

pub fn plan_with(done_when: &str) -> Event {
    Event::PlanWritten {
        issue: issue("1"),
        plan: Plan {
            checks: vec![Check {
                state: Some(crate::model::CheckState::Waiting),
                ..Check::new(done_when, "a test")
            }],
            ..Plan::default()
        },
    }
}

pub fn stop(agent: &str) -> Effect {
    Effect::StopAgent {
        agent: AgentId::new(agent),
    }
}

/// The task of the refiner a send starts on issue 1, which must be `agent`,
/// after it is recorded as started.
pub fn start_refiner(w: &mut World, agent: &str) -> String {
    let launch = w
        .launch(&GroupId::new("watch"), Role::Refiner, &issue("1"), None)
        .expect("launch");
    assert_eq!(launch.agent, AgentId::new(agent));
    w.apply(&started(agent, Role::Refiner, "1"));
    launch.brief.task
}
