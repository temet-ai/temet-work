use super::*;
pub(crate) use crate::fixture::outage::{
    AT, MINUTE, account, changed, end, error, events, issue, started, working, world,
};
use crate::ids::MachineId;
use crate::model::AgentAccount;

#[test]
fn launches_respect_quota_claims_and_existing_sessions() {
    every_launch_counts_across_roles_cancellation_replay_and_machine_or_account_bursts();
}

pub fn every_launch_counts_across_roles_cancellation_replay_and_machine_or_account_bursts() {
    use crate::admission::{BURST, BURST_MS, Key, Phase, STARTS, WINDOW_MS};
    for role in [
        Role::Refiner,
        Role::Author,
        Role::Reviewer,
        Role::Arbiter,
        Role::Investigator,
        Role::Analyst,
    ] {
        let mut w = world(&events());
        w.launches.clear();
        let mut launch = w
            .launch(&GroupId::new("watch"), Role::Refiner, &issue("1"), None)
            .unwrap();
        launch.brief.role = role;
        if matches!(role, Role::Investigator | Role::Analyst) {
            launch.brief.issue = None;
        }
        let key = Key::new(&launch.group, launch.brief.issue.as_ref(), role);
        let mut log = Vec::new();
        for n in 0..STARTS {
            let id = AgentId::new(format!("{}-watch-{}", role.name(), n + 10));
            let mut e = started(&id.0, "1");
            if let Event::AgentStarted {
                role: r, issue: i, ..
            } = &mut e
            {
                *r = role;
                *i = launch.brief.issue.clone();
            }
            for e in [
                e,
                Event::LaunchPending { agent: id.clone() },
                Event::AgentNotStarted {
                    agent: id.clone(),
                    why: "cancelled before a turn".into(),
                },
            ] {
                w.apply_at(AT + n as u64, &e);
                log.push((AT + n as u64, e));
            }
            assert!(
                w.launch_pending(&id),
                "{role:?}: ending does not release an unresolved start"
            );
            assert!(
                w.launch_wait(&launch, "hex", AT + n as u64)
                    .unwrap()
                    .reason
                    .contains("unresolved")
            );
            let settled = Event::LaunchSettled {
                agent: id.clone(),
                up: true,
            };
            w.apply_at(AT + n as u64, &settled);
            log.push((AT + n as u64, settled));
            w.apply_at(AT + n as u64, &Event::LaunchPending { agent: id });
            assert_eq!(
                w.launches[&key][n].phase,
                Phase::Settled,
                "duplicate reservation does not reopen it"
            );
        }
        let resumed = World::from_loaded(w.objects(), BTreeMap::new());
        let replayed = World::default()
            .replay_at(log.iter().map(|(at, e)| (*at, e)))
            .0;
        assert_eq!(resumed.launches[&key], replayed.launches[&key]);
        for w in [&w, &resumed, &replayed] {
            let wait = w.launch_wait(&launch, "hex", AT + 3).unwrap();
            assert_eq!(wait.until_ms, Some(AT + WINDOW_MS), "{role:?}");
            assert!(w.launch_wait(&launch, "hex", AT + WINDOW_MS).is_none());
        }
    }
    let mut w = world(&events());
    w.launches.clear();
    for n in 0..BURST {
        w.apply_at(
            AT,
            &started(&format!("refiner-watch-{}", n + 20), &format!("{}", n + 20)),
        );
    }
    let mut launch = w
        .launch(&GroupId::new("watch"), Role::Refiner, &issue("1"), None)
        .unwrap();
    assert_eq!(
        w.launch_wait(&launch, "other", AT).unwrap().until_ms,
        Some(AT + BURST_MS),
        "machine limit crosses runtimes"
    );
    launch.machine = MachineId::new("sto-lat");
    assert_eq!(
        w.launch_wait(&launch, "hex", AT).unwrap().until_ms,
        Some(AT + BURST_MS),
        "account limit crosses machines"
    );
    assert!(w.launch_wait(&launch, "hex", AT + BURST_MS).is_none());
}

#[test]
fn account_failures_pause_once_and_recover_through_a_single_probe() {
    declared_accounts_keep_their_own_streaks_and_a_named_accounts_probe_keeps_it();
}

pub fn declared_accounts_keep_their_own_streaks_and_a_named_accounts_probe_keeps_it() {
    let mut w = world(&events());
    for (id, name) in [("refiner-1", "vimes"), ("refiner-2", "carrot")] {
        w.apply_at(
            AT,
            &Event::AgentAccount {
                agent: AgentId::new(id),
                account: AgentAccount {
                    name: name.into(),
                    folder: format!("/watch/{name}"),
                },
            },
        );
    }
    for id in ["refiner-1", "refiner-2", "refiner-1"] {
        w.apply_at(AT, &working(id));
        w.apply_at(AT, &error(id));
    }
    assert_eq!(w.health.len(), 2);
    assert!(w.health.values().all(|h| h.retry_ms.is_none()));

    use crate::settings::{Scope, Value};
    let mut all = events();
    for name in ["vimes", "carrot"] {
        all.push(Event::AccountSet {
            account: name.into(),
            runtime: "hex".into(),
            machine: MachineId::new("local"),
            folder: format!("/watch/{name}"),
        });
    }
    all.push(Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: "account".into(),
        value: Value::Text("vimes, carrot".into()),
        by: "person".into(),
    });
    for id in ["refiner-1", "refiner-2"] {
        all.push(Event::AgentAccount {
            agent: AgentId::new(id),
            account: AgentAccount {
                name: "vimes".into(),
                folder: "/watch/vimes".into(),
            },
        });
    }
    all.extend([
        error("refiner-1"),
        error("refiner-2"),
        working("refiner-1"),
        error("refiner-1"),
    ]);
    let mut w = world(&all);
    let named = Account {
        name: Some("vimes".into()),
        ..account()
    };
    assert!(w.account_failing(&named));
    assert_eq!(
        w.account_pick(
            &Scope::Global,
            Role::Refiner,
            "hex",
            &MachineId::new("local")
        ),
        crate::accounts::Pick::Take("vimes".into())
    );
    end(&mut w, "refiner-1");
    end(&mut w, "refiner-2");
    assert!(w.missing().start.is_empty());
    let admitted = w.outage_events(AT + 10 * MINUTE);
    assert_eq!(admitted.len(), 1);
    w.apply_at(AT + 10 * MINUTE, &admitted[0]);
    w.apply_at(AT + 10 * MINUTE, &started("refiner-3", "1"));
    w.apply_at(
        AT + 10 * MINUTE,
        &Event::AgentAccount {
            agent: AgentId::new("refiner-3"),
            account: AgentAccount {
                name: "vimes".into(),
                folder: "/watch/vimes".into(),
            },
        },
    );
    assert_eq!(w.health[&named].agent, Some(AgentId::new("refiner-3")));
    assert!(w.missing().start.is_empty());
    w.apply_at(AT + 11 * MINUTE, &working("refiner-3"));
    w.apply_at(AT + 11 * MINUTE, &changed("refiner-3", AgentState::Idle));
    assert!(!w.account_failing(&named));
}

#[test]
fn a_failed_turn_uses_its_roles_reminder_setting_and_a_usage_limit_error_breaks_the_streak() {
    use crate::settings::{Scope, Value};
    let mut w = world(&events());
    w.apply_at(AT, &error("refiner-1"));
    w.apply_at(AT, &error("refiner-2"));
    w.apply_at(AT, &working("refiner-1"));
    w.apply_at(
        AT,
        &changed(
            "refiner-1",
            AgentState::Errored {
                line: "Usage limit".into(),
                limit: true,
            },
        ),
    );
    assert!(w.health.is_empty());
    w.apply_at(
        AT,
        &Event::SettingSet {
            scope: Scope::Task(issue("1")),
            role: Some(Role::Refiner),
            key: "remind_after".into(),
            value: Value::Number(2),
            by: "person".into(),
        },
    );
    for id in ["refiner-1", "refiner-2", "refiner-1"] {
        w.apply_at(AT, &working(id));
        w.apply_at(AT, &error(id));
    }
    assert_eq!(w.health[&account()].retry_ms, Some(AT + 2 * MINUTE));
}
