use super::*;
use crate::ids::{MachineId, ProjectId};
use crate::model::{AgentAccount, AgentSpec, Stage};
use crate::objects::Snapshot;
use crate::{Host, Object, ObjectKey, Outcome, Part};

const MINUTE: u64 = 60_000;
const AT: u64 = 1_800_000_000_000;
const ERROR: &str = "API Error: 529 overloaded";

#[test]
fn launches_respect_quota_claims_and_existing_sessions() {
    quota_pauses_every_machine_preserves_one_probe_and_reopens_only_after_its_success();
    every_launch_counts_across_roles_cancellation_replay_and_machine_or_account_bursts();
    the_final_launch_gate_rechecks_demand_claims_and_existing_sessions();
    shared_daemons_use_the_single_globally_admitted_issue();
    starts_that_wait_take_no_slot_until_the_wait_ends();
}

fn quota_pauses_every_machine_preserves_one_probe_and_reopens_only_after_its_success() {
    let mut w = world(&events());
    let key = crate::quota::Key::new("hex", None);
    let limit = changed(
        "refiner-1",
        AgentState::Errored {
            line: "Usage limit reached".into(),
            limit: true,
        },
    );
    w.apply_at(AT, &limit);
    w.apply_at(AT + 1, &limit);
    assert_eq!(
        w.quotas[&key].failures, 1,
        "duplicate readings are not new attempts"
    );
    let mut launch = w
        .launch(&GroupId::new("watch"), Role::Refiner, &issue("2"), None)
        .unwrap();
    launch.machine = MachineId::new("sto-lat");
    assert!(
        w.launch_wait(&launch, "hex", AT)
            .unwrap()
            .reason
            .contains("quota exhausted")
    );
    launch.account = Some(AgentAccount {
        name: "night".into(),
        folder: "/home/vimes/night".into(),
    });
    assert!(
        w.launch_wait(&launch, "hex", AT).is_none(),
        "a separately named account stays available"
    );
    assert!(w.quota_events(AT + 15 * MINUTE - 1).is_empty());
    let due = AT + 15 * MINUTE;
    let mut fresh = w.clone();
    end(&mut fresh, "refiner-1");
    for e in fresh.quota_events(due) {
        fresh.apply_at(due, &e);
    }
    let pending = fresh.quotas[&key].clone();
    let named = |id: &str| Event::AgentAccount {
        agent: AgentId::new(id),
        account: launch.account.clone().unwrap(),
    };
    fresh.apply_at(due, &started("refiner-3", "1"));
    assert!(fresh.quota_recovering(&AgentId::new("refiner-3")));
    fresh.apply_at(due, &named("refiner-3"));
    assert_eq!(fresh.quotas[&key], pending);
    fresh.apply_at(due, &working("refiner-3"));
    fresh.apply_at(due, &changed("refiner-3", AgentState::Idle));
    assert_eq!(fresh.quotas[&key], pending, "a named account succeeded");
    fresh.apply_at(due, &changed("refiner-3", AgentState::Ended));
    fresh.apply_at(due, &started("refiner-4", "1"));
    fresh.apply_at(due, &named("refiner-2"));
    assert!(fresh.quota_recovering(&AgentId::new("refiner-4")));
    let probes = w.quota_events(due);
    assert_eq!(probes.len(), 1);
    attempts_an_older_log_selected_keep_their_waits(&w, &probes[0], due);
    w.apply_at(due, &probes[0]);
    assert_eq!(
        w.quota_continue_ms(&w.agents[&AgentId::new("refiner-1")]),
        Some(due)
    );
    assert_eq!(
        w.quota_continue_ms(&w.agents[&AgentId::new("refiner-2")]),
        None
    );
    let mut w = World::from_loaded(w.objects(), BTreeMap::new());
    assert!(
        w.quota_events(due).is_empty(),
        "the selected probe survives a restart"
    );
    w.apply_at(
        due,
        &Event::Continued {
            agent: AgentId::new("refiner-1"),
            due_ms: due,
        },
    );
    assert!(
        w.quota_events(due + MINUTE).is_empty(),
        "no second probe while this one runs"
    );
    let mut ran = w.clone();
    end(&mut ran, "refiner-2");
    ran.apply_at(due + 1, &working("refiner-1"));
    let mut ran = World::from_loaded(ran.objects(), BTreeMap::new());
    ran.claims = Some(crate::Claims {
        global: true,
        ..Default::default()
    });
    let mut host = Host::new(ran.clone(), vec![Box::new(Starter)]);
    for at in [due + 1 + 3 * MINUTE, due + 180 * MINUTE] {
        let flushed = host.flush(at).unwrap();
        let admitted: Vec<&Event> = flushed
            .batch
            .events
            .iter()
            .map(|(_, e)| e)
            .filter(|e| {
                matches!(
                    e,
                    Event::QuotaProbe { .. }
                        | Event::QuotaTurnRan { .. }
                        | Event::LaunchPending { .. }
                        | Event::AgentStarted { .. }
                        | Event::Continued { .. }
                )
            })
            .collect();
        assert!(
            admitted.is_empty(),
            "admitted {} min after the continue: {admitted:?} of {:?}",
            (at - due) / MINUTE,
            flushed.batch.events
        );
        assert_eq!(flushed.jobs.len(), 0);
        let held = host.world();
        assert_eq!(held.agents.len(), 2);
        assert!(held.quota_events(at).is_empty());
        assert!(held.quota_launch_wait(&launch, &key).is_some());
        assert_eq!(
            held.quota_continue_ms(&held.agents[&AgentId::new("refiner-1")]),
            None
        );
        assert_eq!(
            host.problems()[&format!("quota {key}")],
            "probe outcome unknown for refiner-1 on local"
        );
    }
    let turn_ran = |id: &str| Event::QuotaTurnRan {
        agent: AgentId::new(id),
    };
    assert_eq!(
        ran.stream(&turn_ran("refiner-1")),
        crate::Stream::Issue(issue("1"))
    );
    ran.apply_at(due + 4 * MINUTE, &turn_ran("refiner-2"));
    assert!(ran.quotas.contains_key(&key), "another session's turn");
    ran.apply_at(due + 4 * MINUTE, &turn_ran("refiner-1"));
    assert!(ran.quotas.is_empty(), "a turn that runs is no limit");
    let mut lost = w.clone();
    end(&mut lost, "refiner-2");
    lost.apply_at(due + 1, &changed("refiner-1", AgentState::Ended));
    let q = lost.quotas[&key].clone();
    assert_eq!(
        (q.failures, q.retry_ms, q.agent),
        (1, due + 1 + MINUTE, None),
        "an end that names no limit is not another limit"
    );
    lost.apply_at(due + 2, &turn_ran("refiner-1"));
    assert!(lost.quota_problems(due + MINUTE).len() == 1);
    assert!(
        lost.quota_problems(due + 2 * MINUTE).is_empty(),
        "a wait that is over is no problem"
    );
    let mut w = World::from_loaded(w.objects(), BTreeMap::new());
    launch.account = None;
    let wait = w.launch_wait(&launch, "hex", due + MINUTE).unwrap();
    assert_eq!(wait.until_ms, None);
    assert!(
        wait.reason
            .contains("probe outcome unknown for refiner-1 on local")
    );
    assert_eq!(w.quota_due_ms(due + MINUTE), None);
    w.apply_at(due + 1, &limit);
    assert_eq!(w.quotas[&key].failures, 2);
    assert_eq!(w.quotas[&key].retry_ms, due + 1 + 30 * MINUTE);
    w.apply_at(due + 2, &probes[0]);
    assert!(
        w.quotas[&key].probe.is_none(),
        "a stale admission is ignored"
    );
    let due = w.quotas[&key].retry_ms;
    for e in w.quota_events(due) {
        w.apply_at(due, &e);
    }
    w.apply_at(
        due,
        &Event::Continued {
            agent: AgentId::new("refiner-1"),
            due_ms: due,
        },
    );
    w.apply_at(due + 1, &changed("refiner-2", AgentState::Idle));
    assert!(
        w.quotas.contains_key(&key),
        "another session does not open the account"
    );
    w.apply_at(due + 2, &changed("refiner-1", AgentState::Idle));
    assert!(w.quotas.is_empty());
}

/// `w`'s account is due, and `probe` selects refiner-1 to try it.
fn attempts_an_older_log_selected_keep_their_waits(w: &World, probe: &Event, due: u64) {
    let key = crate::quota::Key::new("hex", None);
    let id = AgentId::new("refiner-1");
    let mut old = serde_json::to_value(probe).unwrap();
    let selected = old["QuotaProbe"].as_object_mut().unwrap();
    assert_eq!(selected.remove("limit_only"), Some(true.into()));
    let old: Event = serde_json::from_value(old).unwrap();
    for (case, failed, again) in [
        ("ended", changed("refiner-1", AgentState::Ended), MINUTE),
        ("another error", error("refiner-1"), 15 * MINUTE),
    ] {
        let mut w = w.clone();
        let mut at = due;
        for (select, failures, wait) in [(Some(&old), 2, 30 * MINUTE), (None, 2, again)] {
            let next = w.quota_events(at);
            w.apply_at(at, select.unwrap_or_else(|| &next[0]));
            let quota = serde_json::to_value(&w.quotas[&key]).unwrap();
            let flag = select.is_none().then_some(&serde_json::Value::Bool(true));
            assert_eq!(quota.get("limit_only"), flag, "{case}");
            w.quotas
                .insert(key.clone(), serde_json::from_value(quota).unwrap());
            let mut failed = failed.clone();
            if w.quotas[&key].agent.is_none() {
                w.apply_at(at, &started("refiner-5", "1"));
                failed = changed("refiner-5", AgentState::Ended);
            } else {
                let agent = id.clone();
                w.apply_at(at, &Event::Continued { agent, due_ms: at });
            }
            assert!(w.quotas[&key].sent, "{case}");
            w.apply_at(at + 1, &failed);
            w = World::from_loaded(w.objects(), BTreeMap::new());
            let q = &w.quotas[&key];
            assert_eq!(
                (q.failures, q.retry_ms, q.sent, q.limit_only),
                (failures, at + 1 + wait, false, false),
                "{case}, {select:?}"
            );
            at = q.retry_ms;
        }
    }
}

fn every_launch_counts_across_roles_cancellation_replay_and_machine_or_account_bursts() {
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

fn the_final_launch_gate_rechecks_demand_claims_and_existing_sessions() {
    use crate::launch::Program;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    struct Count(Arc<AtomicUsize>);
    impl Part for Count {
        fn id(&self) -> &'static str {
            "count"
        }
        fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
            if matches!(effect, Effect::Run { .. }) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
            Outcome::done()
        }
    }
    let mut w = world(&events());
    end(&mut w, "refiner-1");
    let launch = w
        .launch(&GroupId::new("watch"), Role::Refiner, &issue("1"), None)
        .unwrap();
    let run = Effect::Run {
        launch: Box::new(launch),
        runtime: "hex".into(),
        before: None,
        resume: None,
        program: Program {
            argv: vec!["cat".into()],
            env: vec![],
        },
    };
    for case in ["needed", "done", "held", "claim lost", "already live"] {
        let mut w = w.clone();
        match case {
            "done" => w.issues.get_mut(&issue("1")).unwrap().stage = Stage::Done,
            "held" => w.held = true,
            "claim lost" => w.claims = Some(crate::Claims::default()),
            "already live" => {
                w.apply_at(AT, &started("refiner-3", "1"));
            }
            _ => {}
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let mut h = Host::new(w, vec![Box::new(Count(calls.clone()))]);
        h.run_effects(AT, vec![run.clone()]).unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            usize::from(case == "needed"),
            "{case}"
        );
    }
    for stage in [
        Stage::New,
        Stage::Refining,
        Stage::Ready,
        Stage::Working,
        Stage::InReview { round: 1 },
        Stage::Fixing { round: 1 },
        Stage::Arbitration { round: 1 },
        Stage::Done,
    ] {
        w.issues.get_mut(&issue("1")).unwrap().stage = stage;
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let mut a = w.agents[&AgentId::new("refiner-1")].clone();
            a.role = role;
            a.state = AgentState::Idle;
            assert!(
                !(w.needs(&w.issues[&issue("1")], role) && w.over_for_good(&a)),
                "{stage:?} {role:?}"
            );
        }
    }
}

fn issue(n: &str) -> IssueId {
    IssueId::new("watch", n)
}
fn account() -> Account {
    Account::of("hex", MachineId::new("local"))
}
fn started(id: &str, on: &str) -> Event {
    Event::AgentStarted {
        agent: AgentId::new(id),
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: Some(issue(on)),
        machine: MachineId::new("local"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("hex".into()),
        model: None,
        session_id: None,
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
    }
}
fn changed(id: &str, state: AgentState) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(id),
        state,
        lost: false,
    }
}
fn working(id: &str) -> Event {
    changed(
        id,
        AgentState::Working {
            doing: "Inspecting the watch rota".into(),
        },
    )
}
fn error(id: &str) -> Event {
    changed(
        id,
        AgentState::Errored {
            line: ERROR.into(),
            limit: false,
        },
    )
}
fn events() -> Vec<Event> {
    let mut events = vec![Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "The Watch".into(),
        projects: vec![ProjectId::new("watch")],
        areas: vec![],
        milestones: vec![],
        refining_at_once: 4,
        model: None,
        queue_low: Some(0),
        investigate_every: None,
        does: None,
        agents: [(
            Role::Refiner,
            AgentSpec {
                id: "ponder".into(),
                runtime: "hex".into(),
                model: "hex".into(),
                effort: None,
                escalate_to: None,
            },
        )]
        .into(),
    }];
    for n in ["1", "2"] {
        events.push(Event::IssueSynced {
            labels: None,
            issue: issue(n),
            title: format!("Check watch rota {n}"),
            milestone: None,
            depends_on: vec![],
            order: n.parse().unwrap(),
            from_outside: false,
            closed: false,
        });
    }
    events.extend([started("refiner-1", "1"), started("refiner-2", "2")]);
    events
}
fn outage_events() -> Vec<Event> {
    let mut all = events();
    all.extend([
        error("refiner-1"),
        error("refiner-2"),
        working("refiner-1"),
        error("refiner-1"),
    ]);
    all
}
fn world(events: &[Event]) -> World {
    World::default().replay_at(events.iter().map(|e| (AT, e))).0
}
fn end(w: &mut World, id: &str) {
    w.apply_at(AT, &changed(id, AgentState::Ended));
}

#[test]
fn account_failures_pause_once_and_recover_through_a_single_probe() {
    failures_across_issues_or_in_one_pause_the_account_and_duplicates_or_working_updates_are_no_turns();
    replay_and_object_reload_keep_failures_and_the_recovery_attempt();
    cooldown_admits_one_probe_that_a_failure_or_a_lost_start_releases();
    declared_accounts_keep_their_own_streaks_and_a_named_accounts_probe_keeps_it();
}

fn failures_across_issues_or_in_one_pause_the_account_and_duplicates_or_working_updates_are_no_turns()
 {
    let mut w = world(&outage_events());
    assert!(w.account_failing(&account()));
    assert_eq!(w.health[&account()].failures, 3);
    end(&mut w, "refiner-1");
    end(&mut w, "refiner-2");
    assert!(w.missing().start.is_empty());
    assert!(w.missing().given_up.is_empty());
    assert!(
        w.agents
            .values()
            .all(|a| !a.ended_waited_on && !a.lost_waited_on)
    );
    let mut host = Host::new(w, vec![]);
    let flushed = host.flush(AT).unwrap();
    assert_eq!(flushed.next_ms, Some(AT + 10 * MINUTE));
    assert_eq!(
        host.problems()
            .get("failing account hex on local")
            .map(String::as_str),
        Some(ERROR)
    );
    host.handle(AT + MINUTE, started("refiner-3", "1")).unwrap();
    host.handle(AT + MINUTE, working("refiner-3")).unwrap();
    assert!(
        host.world().account_failing(&account()),
        "working is not success yet"
    );
    host.handle(AT + MINUTE, changed("refiner-3", AgentState::Idle))
        .unwrap();
    host.flush(AT + MINUTE).unwrap();
    assert!(!host.world().account_failing(&account()));
    assert!(!host.problems().keys().any(|k| of_outage(k)));
    assert!(host.world().missing().start.iter().any(|e| matches!(e,
        Effect::StartAgent { issue: i, .. } if *i == issue("2"))));

    let mut w = world(&events());
    for id in ["refiner-1", "refiner-3", "refiner-4"] {
        if id != "refiner-1" {
            w.apply_at(AT, &started(id, "1"));
        }
        w.apply_at(AT, &error(id));
        end(&mut w, id);
    }
    assert!(!w.account_failing(&account()));
    assert_eq!(w.health[&account()].issues.len(), 1);
    assert_eq!(w.missing().given_up.len(), 1);
    assert!(w.missing().given_up[0].contains("watch#1: 3 refiners"));
    assert_eq!(w.agents[&AgentId::new("refiner-2")].state, AgentState::Idle);

    let mut w = world(&events());
    w.apply_at(AT, &error("refiner-1"));
    w.apply_at(AT, &error("refiner-1"));
    w.apply_at(
        AT,
        &changed(
            "refiner-1",
            AgentState::Errored {
                line: "Still overloaded".into(),
                limit: false,
            },
        ),
    );
    assert_eq!(w.health[&account()].failures, 1);
    w.apply_at(AT, &working("refiner-2"));
    assert_eq!(w.health[&account()].failures, 1);
    w.apply_at(AT, &changed("refiner-2", AgentState::Idle));
    assert!(w.health.is_empty());
    w.apply_at(AT, &working("refiner-1"));
    w.apply_at(AT, &error("refiner-1"));
    assert_eq!(w.health[&account()].failures, 1);
}

fn replay_and_object_reload_keep_failures_and_the_recovery_attempt() {
    let all = outage_events();
    let mut live = World::default();
    let mut snapshot = Snapshot::of(&live);
    for e in &all {
        live.apply_at(AT, e);
    }
    let key = ObjectKey::Health(account());
    assert_eq!(
        snapshot.diff(&live).put.get(&key),
        Some(&Object::Health(live.health[&account()].clone()))
    );
    assert_eq!(world(&all).health, live.health);
    let mut restarted = World::from_loaded(live.objects(), BTreeMap::new());
    assert_eq!(restarted.health, live.health);
    end(&mut restarted, "refiner-1");
    end(&mut restarted, "refiner-2");
    let admitted = restarted.outage_events(AT + 10 * MINUTE);
    assert_eq!(admitted.len(), 1);
    restarted.apply_at(AT + 10 * MINUTE, &admitted[0]);
    restarted.apply_at(AT + 10 * MINUTE, &started("refiner-3", "1"));
    let loaded = World::from_loaded(restarted.objects(), BTreeMap::new());
    assert_eq!(loaded.health, restarted.health);
    assert!(loaded.missing().start.is_empty());
}

/// A synchronous starter lets the host consume a whole list of eligible starts.
struct Starter;
impl Part for Starter {
    fn id(&self) -> &'static str {
        "ponder"
    }
    fn carry_out(&mut self, effect: &Effect, w: &World, _: u64) -> Outcome {
        let Effect::StartAgent { issue, .. } = effect else {
            return Outcome::NotMine;
        };
        let id = format!("refiner-{}", w.agents.len() + 1);
        Outcome::Done {
            events: vec![started(&id, &issue.key)],
            effects: vec![],
        }
    }
}

fn cooldown_admits_one_probe_that_a_failure_or_a_lost_start_releases() {
    let mut w = world(&outage_events());
    end(&mut w, "refiner-1");
    end(&mut w, "refiner-2");
    let mut host = Host::new(w, vec![Box::new(Starter)]);
    host.flush(AT + 10 * MINUTE - 1).unwrap();
    assert_eq!(host.world().agents.len(), 2);
    host.flush(AT + 10 * MINUTE).unwrap();
    assert_eq!(host.world().agents.len(), 3, "only one recovery agent");
    assert_eq!(
        host.world().health[&account()].agent,
        Some(AgentId::new("refiner-3"))
    );
    host.handle(AT + 11 * MINUTE, error("refiner-3")).unwrap();
    let next = host.flush(AT + 11 * MINUTE).unwrap();
    assert_eq!(next.next_ms, Some(AT + 21 * MINUTE));
    host.flush(AT + 21 * MINUTE - 1).unwrap();
    assert_eq!(host.world().agents.len(), 3);
    host.flush(AT + 21 * MINUTE).unwrap();
    assert_eq!(host.world().agents.len(), 4);
    host.handle(AT + 22 * MINUTE, working("refiner-4")).unwrap();
    host.handle(AT + 22 * MINUTE, changed("refiner-4", AgentState::Idle))
        .unwrap();
    assert!(!host.world().account_failing(&account()));

    for end in [
        Event::AgentNotStarted {
            agent: AgentId::new("refiner-3"),
            why: "The terminal could not start".into(),
        },
        Event::AgentChanged {
            agent: AgentId::new("refiner-3"),
            state: AgentState::Ended,
            lost: true,
        },
    ] {
        let mut w = world(&outage_events());
        self::end(&mut w, "refiner-1");
        self::end(&mut w, "refiner-2");
        let mut host = Host::new(w, vec![Box::new(Starter)]);
        host.flush(AT + 10 * MINUTE).unwrap();
        host.handle(AT + 11 * MINUTE, end).unwrap();
        assert!(host.world().health[&account()].agent.is_none());
        let a = &host.world().agents[&AgentId::new("refiner-3")];
        assert!(!a.ended_waited_on && !a.lost_waited_on);
        assert_eq!(
            host.flush(AT + 11 * MINUTE).unwrap().next_ms,
            Some(AT + 21 * MINUTE)
        );
        host.flush(AT + 21 * MINUTE).unwrap();
        assert_eq!(host.world().agents.len(), 4);
    }
}

fn declared_accounts_keep_their_own_streaks_and_a_named_accounts_probe_keeps_it() {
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

fn shared_daemons_use_the_single_globally_admitted_issue() {
    let mut w = world(&outage_events());
    end(&mut w, "refiner-1");
    end(&mut w, "refiner-2");
    let admitted = w.outage_events(AT + 10 * MINUTE);
    assert_eq!(admitted.len(), 1);
    assert_eq!(w.stream(&admitted[0]), crate::Stream::Global);
    w.apply_at(AT + 10 * MINUTE, &admitted[0]);
    for (daemon, on, expected) in [("ankh", "1", 3), ("sto-lat", "2", 2)] {
        let mut host = Host::new(w.clone(), vec![Box::new(Starter)]);
        host.set_claims(Some(crate::Claims {
            daemon: daemon.into(),
            issues: [issue(on)].into(),
            ..crate::Claims::default()
        }));
        host.flush(AT + 10 * MINUTE).unwrap();
        assert_eq!(host.world().agents.len(), expected, "{daemon}");
    }
}

/// Starts refiners, refusing one whose launch waits and, while `shut`, every one:
/// itself, or with `stale` by a launch the host refuses.
#[derive(Clone, Default)]
struct Gated {
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    shut: std::sync::Arc<std::sync::atomic::AtomicBool>,
    stale: bool,
}
impl Part for Gated {
    fn id(&self) -> &'static str {
        "gated"
    }
    fn carry_out(&mut self, effect: &Effect, w: &World, now: u64) -> Outcome {
        use std::sync::atomic::Ordering::SeqCst;
        let Effect::StartAgent { group, issue, .. } = effect else {
            return Outcome::NotMine;
        };
        self.calls.fetch_add(1, SeqCst);
        let mut launch = w.launch(group, Role::Refiner, issue, None).unwrap();
        if let Some(wait) = w.launch_wait(&launch, "hex", now) {
            return Outcome::Failed(wait.reason);
        }
        if self.shut.load(SeqCst) {
            launch.execution = Some(9);
            let run = Effect::Run {
                launch: Box::new(launch),
                runtime: "hex".into(),
                program: Default::default(),
                before: None,
                resume: None,
            };
            return Outcome::Done {
                events: vec![],
                effects: Vec::from_iter(self.stale.then_some(run)),
            };
        }
        Outcome::Done {
            events: vec![started(&launch.agent.0, &issue.key)],
            effects: vec![],
        }
    }
}

fn starts_that_wait_take_no_slot_until_the_wait_ends() {
    use std::sync::atomic::Ordering::SeqCst;
    for (case, tries, ends_ms) in [
        ("quota", 0, 15 * MINUTE),
        ("rate", 0, crate::admission::WINDOW_MS),
        ("pending", 0, MINUTE),
        ("part", 2, crate::host::PLACE_AGAIN_MS + 1),
        ("stale", 2, crate::host::PLACE_AGAIN_MS + 1),
    ] {
        let mut w = world(&events());
        if case == "quota" {
            let line = "Usage limit reached".into();
            w.apply_at(
                AT,
                &changed("refiner-1", AgentState::Errored { line, limit: true }),
            );
        }
        w.apply_at(
            AT,
            &Event::MachineSet {
                machine: MachineId::new("local"),
                limits: crate::machine::Limits::sessions(Some(3)),
            },
        );
        for id in ["refiner-1", "refiner-2"] {
            if case == "pending" {
                let agent = AgentId::new(id);
                w.apply_at(AT, &Event::LaunchPending { agent });
            }
            end(&mut w, id);
        }
        for attempts in w.launches.values_mut().filter(|_| case == "rate") {
            attempts.resize(crate::admission::STARTS, attempts[0].clone());
        }
        let part = Gated {
            stale: case == "stale",
            ..Default::default()
        };
        part.shut.store(tries > 0, SeqCst);
        let mut host = Host::new(w, vec![Box::new(part.clone())]);
        host.set_claims(Some(crate::Claims {
            global: true,
            issues: [issue("1"), issue("2")].into(),
            ..Default::default()
        }));
        let slots = |host: &mut Host, at: u64| {
            let events = host.flush(at).unwrap().batch.events;
            events
                .iter()
                .filter(|(_, e)| {
                    matches!(
                        e,
                        Event::SlotRequested { .. }
                            | Event::SlotGranted { .. }
                            | Event::SlotReleased { .. }
                    )
                })
                .count()
        };
        let first = slots(&mut host, AT + 1) + slots(&mut host, AT + 2);
        let later: usize = (3..=40).map(|n| slots(&mut host, AT + n)).sum();
        assert_eq!(later, 0, "{case}: slot events once the starts wait");
        assert_eq!(first, tries * 4, "{case}: slot events of the first tries");
        assert_eq!(part.calls.load(SeqCst), tries, "{case}: tries");
        assert!(
            host.world().requests.is_empty() && host.world().grants.is_empty(),
            "{case}"
        );
        part.shut.store(false, SeqCst);
        if case == "pending" {
            for id in ["refiner-1", "refiner-2"] {
                let agent = AgentId::new(id);
                host.handle(AT + MINUTE, Event::LaunchSettled { agent, up: true })
                    .unwrap();
            }
        }
        let wake = host.flush(AT + 41).unwrap().next_ms;
        let due = AT + ends_ms;
        if case != "pending" {
            assert!(wake.is_some_and(|at| at <= due), "{case}: {wake:?}");
        }
        host.flush(due).unwrap();
        if case == "quota" {
            assert_eq!(host.world().agents.len(), 3, "one recovery start");
            let probe = host.world().quotas.values().next().unwrap().agent.clone();
            let id = probe.unwrap().0;
            host.handle(due, working(&id)).unwrap();
            host.handle(due, changed(&id, AgentState::Idle)).unwrap();
            host.flush(due + 1).unwrap();
        }
        assert_eq!(host.world().agents.len(), 4, "{case}: both started");
    }
}
