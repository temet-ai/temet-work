//! Accounts: the `account` setting's list, the first listed account taken for a
//! start whatever an older log recorded on it, and the same state from a replay
//! and from a store's objects.

use std::collections::BTreeMap;

use super::*;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::{AgentId, GroupId, IssueId, MilestoneId, ProjectId};
use crate::model::{AgentSpec, AgentState};
use crate::objects::{Object, ObjectKey, Snapshot};
use crate::settings::Value;
use crate::world::LOCAL;

const MINUTE: u64 = 60_000;
/// 27 November 2026 at 16:40 UTC, in milliseconds since 1970.
const AT_1640: u64 = 1_795_797_600_000;
const AT_1740: u64 = AT_1640 + 60 * MINUTE;

fn ankh(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

fn spec(runtime: &str) -> AgentSpec {
    AgentSpec {
        id: runtime.into(),
        runtime: runtime.into(),
        model: "hex".into(),
        effort: None,
        escalate_to: None,
    }
}

/// The watch takes ankh's issues in milestone m1, every role on `runtime`.
fn group(runtime: &str) -> Event {
    Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "The watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 3,
        model: None,
        queue_low: Some(0),
        investigate_every: None,
        does: None,
        agents: [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
            .into_iter()
            .map(|r| (r, spec(runtime)))
            .collect(),
    }
}

fn declared(name: &str, runtime: &str, machine: &str) -> Event {
    Event::AccountSet {
        account: name.into(),
        runtime: runtime.into(),
        machine: MachineId::new(machine),
        folder: format!("/home/vimes/.{runtime}-{name}"),
    }
}

fn set(scope: Scope, role: Option<Role>, key: &str, value: &str) -> Event {
    Event::SettingSet {
        scope,
        role,
        key: key.into(),
        value: Value::Text(value.into()),
        by: "person".into(),
    }
}

/// ankh#1 in m1, the watch on hex, and the accounts work and home of hex on
/// this machine, listed in that order for every role.
fn world() -> Vec<(u64, Event)> {
    vec![
        (
            AT_1640,
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
        ),
        (AT_1640, group("hex")),
        (
            AT_1640,
            Event::IssueSynced {
                issue: ankh("1"),
                title: "Wind the clock of the Tower of Art".into(),
                milestone: Some(MilestoneId::new("m1")),
                depends_on: Vec::new(),
                order: 1,
                closed: false,
            },
        ),
        (AT_1640, declared("work", "hex", LOCAL)),
        (AT_1640, declared("home", "hex", LOCAL)),
        (AT_1640, set(Scope::Global, None, ACCOUNT, "work, home")),
    ]
}

fn replayed(events: &[(u64, Event)]) -> World {
    World::default()
        .replay_at(events.iter().map(|(at, e)| (*at, e)))
        .0
}

/// `agent`'s start at `at`, under `account` when one is given.
fn started(at: u64, agent: &str, account: Option<&str>) -> Vec<(u64, Event)> {
    let start = Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: Some(ankh("1")),
        machine: MachineId::new(LOCAL),
        folder: None,
        secret_digest: None,
        runtime: Some("hex".into()),
        model: None,
        session_id: None,
    };
    let under = account.map(|name| Event::AgentAccount {
        agent: AgentId::new(agent),
        account: AgentAccount {
            name: name.into(),
            folder: format!("/home/vimes/.hex-{name}"),
        },
    });
    std::iter::once(start)
        .chain(under)
        .map(|e| (at, e))
        .collect()
}

/// An event as an older build logged it, read back from its JSON.
fn logged(json: serde_json::Value) -> Event {
    serde_json::from_value(json).expect("an older build's event reads")
}

/// The account `work` as an older build logged it.
fn work_json() -> serde_json::Value {
    serde_json::json!({"runtime": "hex", "machine": LOCAL, "name": "work"})
}

/// What an older build logged for `work` at its limit until 17:40: its
/// refiner's turn ended on the limit, with the reset time its line gave, and
/// the runtime said the five-hour window was full. The limit has not reset.
fn work_limited() -> Vec<(u64, Event)> {
    let mut events = world();
    events.extend(started(AT_1640, "refiner-1", Some("work")));
    events.push((
        AT_1640,
        logged(serde_json::json!({"AgentChanged": {
            "agent": "refiner-1",
            "state": {"Errored": {
                "line": "You've hit your 5-hour limit · resets 5:40pm",
                "resets_ms": AT_1740,
            }},
            "lost": false,
        }})),
    ));
    events.push((
        AT_1640,
        logged(serde_json::json!({"UsageRead": {
            "account": work_json(),
            "window": {
                "window_mins": 300, "used": 100, "resets_ms": AT_1740, "seen_ms": AT_1640,
                "source": "statusline", "identity": null,
            },
        }})),
    ));
    events.push((
        AT_1640,
        Event::AgentChanged {
            agent: AgentId::new("refiner-1"),
            state: AgentState::Ended,
            lost: false,
        },
    ));
    events
}

fn refine() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: ankh("1"),
        folder: None,
    }
}

fn account(name: &str) -> Account {
    Account {
        runtime: "hex".into(),
        machine: MachineId::new(LOCAL),
        name: Some(name.into()),
    }
}

fn launched_under(w: &World) -> Option<AgentAccount> {
    w.launch(&GroupId::new("watch"), Role::Refiner, &ankh("1"), None)
        .expect("launch")
        .account
}

#[test]
fn an_agent_starts_under_the_first_listed_account() {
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
}

#[test]
fn a_log_with_a_limit_recorded_on_an_account_starts_agents_on_it_at_once() {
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
}

#[test]
fn with_no_account_set_an_agent_starts_on_the_daemons_own_sign_in() {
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

#[test]
fn a_list_of_another_runtimes_or_machines_accounts_leaves_the_daemons_own_sign_in() {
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
fn an_agent_keeps_the_account_and_folder_it_started_with() {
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
}

#[test]
fn a_replay_and_a_stores_objects_hold_the_same_accounts() {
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
fn a_person_may_list_only_accounts_the_machine_file_declares_for_that_runtime() {
    let mut events = world();
    events.push((AT_1640, declared("vetinari", "omnian", LOCAL)));
    let w = replayed(&events);
    assert_eq!(w.check_accounts(ACCOUNT, "work,home"), Ok(()));
    let undeclared = w.check_accounts(ACCOUNT, "work, rincewind").unwrap_err();
    assert!(
        undeclared.contains("rincewind, which the machine file does not declare"),
        "{undeclared}"
    );
    let other = w.check_accounts("account.hex", "vetinari").unwrap_err();
    assert!(other.contains("an account of omnian, not hex"), "{other}");
    assert_eq!(w.check_accounts("model", "rincewind"), Ok(()));
}

#[test]
fn status_names_each_agents_account_and_the_json_view_holds_no_folder() {
    let mut events = world();
    events.extend(started(AT_1640, "refiner-1", Some("home")));
    let w = replayed(&events);
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(text.contains("(on local, account home)"), "{text}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let json = serde_json::to_string(&view).expect("json");
    assert!(json.contains("\"account\":\"home\""), "{json}");
    assert!(!json.contains("hex-home"), "no folder in the view: {json}");
}

#[test]
fn status_has_no_accounts_section_and_its_json_no_limits_or_usage() {
    let w = replayed(&work_limited());
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(!text.contains("Accounts"), "{text}");
    assert!(!text.contains("held until"), "{text}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let json = serde_json::to_value(&view).expect("json");
    assert!(json.get("limits").is_none(), "{json}");
    assert!(json.get("usage").is_none(), "{json}");
}

#[test]
fn the_project_file_refuses_an_account_and_the_account_setting() {
    let table = crate::files::parse_project(
        "[[account]]\nid = \"work\"\nruntime = \"hex\"\nfolder = \"/home/vimes/.hex-work\"\n",
    );
    assert!(table.is_err(), "{table:?}");
    let setting =
        crate::files::parse_project("[settings]\naccount = \"work\"\n").expect_err("refused");
    assert!(setting.contains("machine file"), "{setting}");
}
