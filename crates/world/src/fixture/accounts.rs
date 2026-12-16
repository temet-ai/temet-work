use crate::event::Event;
use crate::ids::AgentId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::ids::MilestoneId;
use crate::ids::ProjectId;
use crate::model::Account;
use crate::model::AgentAccount;
use crate::model::AgentSpec;
use crate::model::AgentState;
use crate::model::Role;
use crate::settings::Scope;
use crate::settings::Value;
use crate::world::LOCAL;
use crate::world::World;
use temet_work_model::accounts::ACCOUNT;

pub const MINUTE: u64 = 60_000;

/// A day at 16:40 UTC, in milliseconds since the Unix epoch.
pub const AT_1640: u64 = 1_795_797_600_000;

pub const AT_1740: u64 = AT_1640 + 60 * MINUTE;

pub fn ankh(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub fn spec(runtime: &str) -> AgentSpec {
    AgentSpec {
        id: runtime.into(),
        runtime: runtime.into(),
        model: "hex".into(),
        effort: None,
        escalate_to: None,
    }
}

/// The watch takes ankh's issues in milestone m1, every role on `runtime`.
pub fn group(runtime: &str) -> Event {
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

pub fn declared(name: &str, runtime: &str, machine: &str) -> Event {
    Event::AccountSet {
        account: name.into(),
        runtime: runtime.into(),
        machine: MachineId::new(machine),
        folder: format!("/home/vimes/.{runtime}-{name}"),
    }
}

pub fn set(scope: Scope, role: Option<Role>, key: &str, value: &str) -> Event {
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
pub fn world() -> Vec<(u64, Event)> {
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
                labels: None,
                issue: ankh("1"),
                title: "Wind the clock of the Tower of Art".into(),
                milestone: Some(MilestoneId::new("m1")),
                depends_on: Vec::new(),
                order: 1,
                from_outside: false,
                closed: false,
            },
        ),
        (AT_1640, declared("work", "hex", LOCAL)),
        (AT_1640, declared("home", "hex", LOCAL)),
        (AT_1640, set(Scope::Global, None, ACCOUNT, "work, home")),
    ]
}

pub fn replayed(events: &[(u64, Event)]) -> World {
    World::default()
        .replay_at(events.iter().map(|(at, e)| (*at, e)))
        .0
}

/// `agent`'s start at `at`, under `account` when one is given.
pub fn started(at: u64, agent: &str, account: Option<&str>) -> Vec<(u64, Event)> {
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
        fresh: None,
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
pub fn logged(json: serde_json::Value) -> Event {
    serde_json::from_value(json).expect("an older build's event reads")
}

/// The account `work` as an older build logged it.
pub fn work_json() -> serde_json::Value {
    serde_json::json!({"runtime": "hex", "machine": LOCAL, "name": "work"})
}

/// What an older build logged for `work` at its limit until 17:40: its
/// refiner's turn ended on the limit, with the reset time its line gave, and
/// the runtime said the five-hour window was full. The limit has not reset.
pub fn work_limited() -> Vec<(u64, Event)> {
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

pub fn account(name: &str) -> Account {
    Account {
        runtime: "hex".into(),
        machine: MachineId::new(LOCAL),
        name: Some(name.into()),
    }
}

pub fn launched_under(w: &World) -> Option<AgentAccount> {
    w.launch(&GroupId::new("watch"), Role::Refiner, &ankh("1"), None)
        .expect("launch")
        .account
}
