use crate::command::Commands as _;
use temet_work_model::command::Command;
use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::DecisionId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Check;
use temet_work_model::model::Decision;
use temet_work_model::model::DecisionKind;
use temet_work_model::model::Plan;
use temet_work_model::model::Role;
use temet_work_model::settings::Value;
use temet_work_world::fixture::command_plan_settings::issue;
use temet_work_world::fixture::command_plan_settings::refining;
use temet_work_world::world::World;

/// Names, for each role in `agents`, the agent group watch starts it as: its
/// id, runtime and model, as the machine file's `[[agent]]`s do.
pub fn name_agents(w: &mut World, agents: &[(Role, &str, &str, &str)]) {
    w.apply(&Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: vec![],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: agents
            .iter()
            .map(|(role, id, runtime, model)| {
                (
                    *role,
                    crate::model::AgentSpec {
                        id: (*id).into(),
                        runtime: (*runtime).into(),
                        model: (*model).into(),
                        effort: None,
                        escalate_to: None,
                    },
                )
            })
            .collect(),
    });
}

pub fn plan(settings: &[(&str, Value)]) -> Command {
    Command::Plan {
        issue: issue(),
        plan: Plan {
            repos: Vec::new(),
            settings: settings
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            checks: vec![Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: None,
            }],
            ..Default::default()
        },
    }
}

pub fn apply_all(w: &mut World, events: &[Event]) {
    for e in events {
        w.apply(e);
    }
}

/// Runs `command` as `by` and applies what it becomes.
pub fn run(w: &mut World, by: Option<&str>, command: &Command) -> Vec<Event> {
    let by = by.map(AgentId::new);
    let events = w.events(by.as_ref(), command).expect("accepted");
    apply_all(w, &events);
    events
}

/// The value `role` reads for ankh#1 and where it comes from.
pub fn read(w: &World, role: Role, key: &str) -> Option<(String, String)> {
    w.setting(&issue(), Some(role), key)
        .map(|r| (r.value.to_string(), r.source()))
}

pub fn is(value: &str, source: &str) -> Option<(String, String)> {
    Some((value.to_string(), source.to_string()))
}

/// A world with decision 1: refiner-1 chose option 2 of 3 for ankh#1.
pub fn decided() -> World {
    let mut w = refining();
    w.apply(&Event::DecisionMade {
        decision: Decision {
            id: DecisionId(1),
            issue: issue(),
            by: AgentId::new("refiner-1"),
            kind: DecisionKind::Choice,
            question: "Which connection?".into(),
            options: vec!["second".into(), "legacy".into(), "none".into()],
            chosen: 1,
            reason: "easiest to undo".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: None,
            point: None,
        },
    });
    w
}

pub fn overturn(decision: u64, option: usize, reason: &str) -> Command {
    Command::Overturn {
        decision: DecisionId(decision),
        option,
        reason: reason.into(),
    }
}
