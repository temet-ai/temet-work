//! Accounts: the `account` setting's list, the first listed account taken for a
//! start whatever an older log recorded on it, and the same state from a replay
//! and from a store's objects.

pub(crate) use temet_work_world::fixture::accounts::{
    AT_1640, account, declared, launched_under, replayed, started, work_limited, world,
};

use std::collections::BTreeMap;

use super::*;
use crate::event::Event;
use crate::ids::AgentId;
use crate::objects::{Object, ObjectKey, Snapshot};
use crate::world::LOCAL;

#[test]
fn an_agent_keeps_the_account_and_folder_it_started_with_through_a_replay_and_a_stores_objects() {
    let mut events = world();
    events.extend(started(AT_1640, "refiner-1", Some("home")));
    events.push((
        AT_1640,
        Event::AccountSet {
            account: "home".into(),
            runtime: "hex".into(),
            machine: MachineId::new(LOCAL),
            folder: "/srv/vimes/hex-home".into(),
        },
    ));
    let w = replayed(&events);
    let agent = &w.agents[&AgentId::new("refiner-1")];
    assert_eq!(
        agent.account.as_ref().map(|a| a.folder.as_str()),
        Some("/home/vimes/.hex-home")
    );
    events.push((
        AT_1640,
        Event::AccountRemoved {
            account: "home".into(),
        },
    ));
    let w = replayed(&events);
    assert!(!w.account_folders.contains_key("home"));
    let agent = &w.agents[&AgentId::new("refiner-1")];
    assert_eq!(w.account_of(agent), Some(account("home")));

    let events = work_limited();
    let mut live = World::default();
    let mut snapshot = Snapshot::of(&live);
    for (at, e) in &events {
        live.apply_at(*at, e);
    }
    let changes = snapshot.diff(&live);
    assert_eq!(
        changes.put.get(&ObjectKey::Account("home".into())),
        Some(&Object::Account(live.account_folders["home"].clone()))
    );
    assert_eq!(replayed(&events).account_folders, live.account_folders);
    let restarted = World::from_loaded(live.objects(), BTreeMap::new());
    assert_eq!(restarted.account_folders, live.account_folders);
    assert_eq!(
        launched_under(&restarted).map(|a| a.name),
        Some("work".into())
    );

    let older = serde_json::json!({"AgentStarted": {
        "agent": "refiner-9", "group": "watch", "role": "Refiner", "issue": null,
        "machine": "local", "folder": null, "secret_digest": null
    }});
    let older: Event = serde_json::from_value(older).expect("an older line reads");
    let w = replayed(&[(AT_1640, older)]);
    assert_eq!(w.agents[&AgentId::new("refiner-9")].account, None);
}

#[test]
fn only_accounts_the_machine_file_declares_may_be_listed_and_the_project_file_refuses_one() {
    let mut events = world();
    events.push((AT_1640, declared("vetinari", "omnian", LOCAL)));
    let w = replayed(&events);
    assert_eq!(
        crate::accounts::check_accounts(&w, ACCOUNT, "work,home"),
        Ok(())
    );
    let undeclared = crate::accounts::check_accounts(&w, ACCOUNT, "work, rincewind").unwrap_err();
    assert!(
        undeclared.contains("rincewind, which the machine file does not declare"),
        "{undeclared}"
    );
    let other = crate::accounts::check_accounts(&w, "account.hex", "vetinari").unwrap_err();
    assert!(other.contains("an account of omnian, not hex"), "{other}");
    assert_eq!(
        crate::accounts::check_accounts(&w, "model", "rincewind"),
        Ok(())
    );

    let table = crate::files::parse_project(
        "[[account]]\nid = \"work\"\nruntime = \"hex\"\nfolder = \"/home/vimes/.hex-work\"\n",
    );
    assert!(table.is_err(), "{table:?}");
    let setting =
        crate::files::parse_project("[settings]\naccount = \"work\"\n").expect_err("refused");
    assert!(setting.contains("machine file"), "{setting}");
}

#[test]
fn status_names_each_agents_account_and_neither_its_text_nor_its_json_holds_a_folder_limits_or_usage()
 {
    let mut events = world();
    events.extend(started(AT_1640, "refiner-1", Some("home")));
    let w = replayed(&events);
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(text.contains("(on local, account home)"), "{text}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let json = serde_json::to_string(&view).expect("json");
    assert!(json.contains("\"account\":\"home\""), "{json}");
    assert!(!json.contains("hex-home"), "no folder in the view: {json}");

    let w = replayed(&work_limited());
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(!text.contains("Accounts"), "{text}");
    assert!(!text.contains("held until"), "{text}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let json = serde_json::to_value(&view).expect("json");
    assert!(json.get("limits").is_none(), "{json}");
    assert!(json.get("usage").is_none(), "{json}");
}
