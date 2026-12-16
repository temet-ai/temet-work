//! Accounts: the `account` setting's list, the first listed account taken for a
//! start whatever an older log recorded on it, and the same state from a replay
//! and from a store's objects.

pub(crate) use crate::fixture::accounts::{
    AT_1640, AT_1740, MINUTE, account, ankh, declared, launched_under, logged, replayed, set,
    work_json, work_limited, world,
};

use super::*;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, GroupId, ProjectId};
use crate::model::AgentState;
use crate::world::LOCAL;

fn refine() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: ankh("1"),
        folder: None,
    }
}

#[test]
fn an_agent_starts_under_the_first_listed_account_at_once_after_a_limit_and_otherwise_on_the_daemons_sign_in()
 {
    let w = replayed(&world());
    let first = launched_under(&w).expect("an account");
    assert_eq!(
        first,
        AgentAccount {
            name: "work".into(),
            folder: "/home/vimes/.hex-work".into(),
        }
    );
    assert_eq!(
        w.account_pick(
            &Scope::Task(ankh("1")),
            Role::Refiner,
            "hex",
            &MachineId::new(LOCAL)
        ),
        Pick::Take("work".into())
    );

    let mut events = work_limited();
    let limited = replayed(&events);
    assert_eq!(
        limited.agents[&AgentId::new("refiner-1")].state,
        AgentState::Ended
    );
    assert_eq!(
        launched_under(&limited).map(|a| a.name),
        Some("work".into())
    );
    assert_eq!(limited.account_of_start(&refine()), Some(account("work")));
    assert!(
        limited.missing().start.contains(&refine()),
        "the refiner starts at once, before the limit's reset"
    );

    events.push((
        AT_1740 + MINUTE,
        logged(serde_json::json!({"LimitReset": {
            "account": work_json(), "opens_ms": AT_1740 + MINUTE,
        }})),
    ));
    let reset = replayed(&events);
    assert_eq!(reset.agents, limited.agents, "the reset changes nothing");
    assert_eq!(reset.health, limited.health);

    let events: Vec<(u64, Event)> = world()
        .into_iter()
        .filter(|(_, e)| !matches!(e, Event::SettingSet { .. }))
        .collect();
    let w = replayed(&events);
    assert_eq!(launched_under(&w), None);
    assert_eq!(
        w.account_of_start(&refine()),
        Some(Account::of("hex", MachineId::new(LOCAL)))
    );

    let mut events = world();
    events.push((AT_1640, declared("vetinari", "omnian", LOCAL)));
    events.push((AT_1640, declared("mac-work", "hex", "mac")));
    events.push((
        AT_1640,
        set(Scope::Global, None, ACCOUNT, "vetinari, mac-work"),
    ));
    assert_eq!(launched_under(&replayed(&events)), None);
}

#[test]
fn the_nearest_level_wins_and_a_runtimes_own_list_comes_before_the_plain_one() {
    let mut events = world();
    events.push((AT_1640, declared("night", "hex", LOCAL)));
    events.push((
        AT_1640,
        set(
            Scope::Project(ProjectId::new("ankh")),
            None,
            ACCOUNT,
            "home",
        ),
    ));
    assert_eq!(
        launched_under(&replayed(&events)).map(|a| a.name),
        Some("home".into())
    );
    events.push((
        AT_1640,
        set(
            Scope::Project(ProjectId::new("ankh")),
            None,
            "account.hex",
            "night",
        ),
    ));
    assert_eq!(
        launched_under(&replayed(&events)).map(|a| a.name),
        Some("night".into())
    );
    events.push((
        AT_1640,
        set(Scope::Task(ankh("1")), Some(Role::Refiner), ACCOUNT, "work"),
    ));
    assert_eq!(
        launched_under(&replayed(&events)).map(|a| a.name),
        Some("work".into())
    );
}
