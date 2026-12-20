use crate::command::Commands as _;
use std::sync::{Arc, Mutex};

use crate::host::Host;
use crate::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId};
use crate::launch::{Launch, ScheduleProgram, WarmBuilders};
use crate::model::{AgentSpec, FolderKind, Role, Step};
use crate::settings::{Choice, FILE, Scope, Value};
use crate::version::{Guard, Version};
use crate::warm::{Phase, Session, State, WARM, WARM_LIFE};
use crate::{Command, Effect, Event, Outcome, Part, View, World};

const MINUTE: u64 = 60_000;
const START: u64 = 1_000 * MINUTE;

/// What the fake runtime and runner were asked to start, in order.
#[derive(Default)]
struct Seen {
    warms: Vec<Session>,
    agents: Vec<Launch>,
    /// Whether a warm session fails.
    fails: bool,
    /// Whether a warm session stays in its first phase.
    slow: bool,
    /// How an agent's fork goes wrong: its check fails, or its terminal ends at once.
    broken: Option<&'static str>,
}

impl Seen {
    fn warmed(&self, stage: &str) -> usize {
        self.warms.iter().filter(|s| s.spec.stage == stage).count()
    }

    /// For each agent of `stage`, the warm session it forked.
    fn forks(&self, stage: &str) -> Vec<Option<String>> {
        self.agents
            .iter()
            .filter(|l| l.stage.as_deref() == Some(stage))
            .map(|l| l.fork.as_ref().map(|f| f.session.clone()))
            .collect()
    }
}

/// A runtime `hex` that can fork and a runtime `imp` that cannot, on a runner that starts
/// nothing.
struct Yard(Arc<Mutex<Seen>>);

impl Part for Yard {
    fn id(&self) -> &'static str {
        "yard"
    }

    fn choices(&self) -> Vec<Choice> {
        vec![Choice {
            key: "runtime".into(),
            allowed: vec!["hex".into(), "imp".into()],
            default: Some("hex".into()),
            takes: Default::default(),
            accounts: vec![],
            resumes: vec![],
        }]
    }

    fn warm_builders(&self) -> WarmBuilders {
        let build = |_: &crate::launch::WarmBrief| {
            Ok(ScheduleProgram {
                readiness: None,
                program: Default::default(),
                trust: None,
            })
        };
        [("hex".to_string(), Arc::new(build) as _)].into()
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, now: u64) -> Outcome {
        let mut seen = self.0.lock().unwrap();
        let events = match effect {
            Effect::Warm { spec } => {
                let start = world.warm_start(spec).expect("a start");
                let session = Session {
                    spec: (**spec).clone(),
                    id: format!("warm-{}", seen.warms.len() + 1),
                    runner: start.runner,
                    folder: start.folder,
                    started_ms: now,
                    terminal: None,
                    phase: Phase::Starting,
                };
                seen.warms.push(session.clone());
                let end = if seen.fails {
                    session.failed("the clacks are down", now)
                } else {
                    ready(&session)
                };
                let end = (!seen.slow).then_some(end);
                std::iter::once(session)
                    .chain(end)
                    .map(Session::event)
                    .collect()
            }
            Effect::StartAgent {
                group,
                role,
                issue,
                folder,
            } => {
                let Some(l) = world.launch(group, *role, issue, folder.as_ref()) else {
                    return Outcome::Failed("no launch".into());
                };
                seen.agents.push(l.clone());
                let agent = l.agent.clone();
                let broken = seen.broken;
                let fork = l.fork.map(|f| match broken {
                    Some("check") => Event::SessionNotForked {
                        agent: agent.clone(),
                        warm: f.session,
                        why: "no transcript".into(),
                    },
                    _ => Event::SessionForked {
                        agent: agent.clone(),
                        warm: f.session,
                    },
                });
                let ended =
                    (broken == Some("at once") && fork.is_some()).then(|| Event::AgentNotStarted {
                        agent: agent.clone(),
                        why: "no transcript".into(),
                    });
                [Event::AgentStarted {
                    agent: agent.clone(),
                    group: l.group,
                    role: *role,
                    issue: l.brief.issue,
                    machine: l.machine,
                    folder: l.folder,
                    secret_digest: None,
                    fresh: l.fresh,
                    runtime: l.brief.runtime.or(Some("hex".into())),
                    model: l.brief.model,
                    session_id: Some(agent.to_string()),
                    effort: None,
                    brief: None,
                    base: None,
                    issue_text: None,
                }]
                .into_iter()
                .chain(fork)
                .chain([
                    Event::LaunchPending {
                        agent: agent.clone(),
                    },
                    Event::LaunchSettled { agent, up: true },
                ])
                .chain(ended)
                .collect()
            }
            _ => return Outcome::NotMine,
        };
        Outcome::Done {
            events,
            effects: vec![],
        }
    }
}

fn ready(s: &Session) -> Session {
    Session {
        phase: Phase::Ready,
        ..s.clone()
    }
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn set(key: &str, value: Value) -> Event {
    Event::SettingSet {
        scope: Scope::Project(ankh()),
        role: None,
        key: key.into(),
        value,
        by: FILE.into(),
    }
}

fn issue(n: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", n.to_string()),
        title: format!("Mend clock {n}"),
        milestone: None,
        depends_on: vec![],
        order: n,
        from_outside: false,
        closed: false,
    }
}

fn group(runtime: &str) -> Event {
    let spec = AgentSpec {
        id: "vimes".into(),
        runtime: runtime.into(),
        model: "opus".into(),
        effort: None,
        escalate_to: None,
    };
    Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ankh()],
        areas: vec![],
        milestones: vec![],
        refining_at_once: 9,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: Some([Step::Refine, Step::Author].into()),
        agents: [(Role::Refiner, spec.clone()), (Role::Author, spec)].into(),
    }
}

/// A host whose project keeps warm sessions when `warm`, at [`START`].
fn host(warm: bool, seen: &Arc<Mutex<Seen>>) -> Host {
    let mut h = Host::new(
        World {
            readers: Some("/srv/readers".into()),
            ..World::default()
        },
        vec![Box::new(Yard(seen.clone()))],
    );
    let mut events = vec![
        Event::IssueFlowsEnabled,
        Event::ProjectAdded {
            project: ankh(),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ankh(),
            machine: MachineId::new("local"),
            path: "/srv/slots/f1".into(),
            kind: FolderKind::Worktree {
                checkout: "/srv/ankh".into(),
            },
        },
        group("hex"),
    ];
    events.extend(warm.then(|| set(WARM, Value::Flag(true))));
    for e in events {
        h.handle(START, e).expect("setup");
    }
    h.advance(START).expect("setup");
    h
}

fn line(h: &Host, stage: &str) -> crate::warm::Line {
    let mut view = View::new(h.world(), &Default::default());
    let lines = view.projects.remove(0).warm;
    lines
        .into_iter()
        .find(|l| l.stage == stage)
        .expect("a line")
}

#[test]
fn three_starts_fork_one_warm_session_and_the_next_fresh_start_after_its_life_makes_another() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let mut h = host(true, &seen);
    let life = 60 * MINUTE;
    for n in 1..=3 {
        let at = START + n * MINUTE;
        h.handle(at, issue(n)).unwrap();
        h.advance(at).unwrap();
    }
    let one = Some("warm-1".to_string());
    assert_eq!(seen.lock().unwrap().warms[0].spec.stage, "plan");
    assert_eq!(seen.lock().unwrap().warmed("plan"), 1);
    assert_eq!(seen.lock().unwrap().forks("plan"), vec![one.clone(); 3]);
    assert!(h.world().agents.values().all(|a| a.forked_from == one));
    let l = line(&h, "plan");
    assert_eq!((l.state, l.cold_at_ms), (State::Ready, Some(START + life)));

    let late = START + life;
    for at in [late, late + 1, late + MINUTE] {
        h.advance(at).unwrap();
    }
    let l = line(&h, "plan");
    assert_eq!((l.state, l.cold_at_ms), (State::Cold, Some(late)));
    assert_eq!(seen.lock().unwrap().warms.len(), 2, "age alone makes none");
    let text = crate::text::text(h.world(), &Default::default());
    assert!(
        text.contains("Warm sessions\n  ankh plan: cold since"),
        "{text}"
    );

    let at = late + 2 * MINUTE;
    h.handle(at, issue(4)).unwrap();
    h.advance(at).unwrap();
    h.advance(at + 1).unwrap();
    assert_eq!(seen.lock().unwrap().warmed("plan"), 2);
    assert_eq!(seen.lock().unwrap().forks("plan")[3], None);
    assert_eq!(
        seen.lock().unwrap().warmed("implement"),
        1,
        "no author started"
    );
    h.handle(at + 2, issue(5)).unwrap();
    assert!(seen.lock().unwrap().forks("plan")[4].is_some());

    h.handle(at + 3, set(WARM_LIFE, Value::Number(1))).unwrap();
    h.handle(at + MINUTE, issue(6)).unwrap();
    assert_eq!(
        seen.lock().unwrap().forks("plan")[5],
        None,
        "a saved life counts at once"
    );
    h.handle(at + MINUTE + 1, set(WARM, Value::Flag(false)))
        .unwrap();
    h.advance(at + MINUTE + 2).unwrap();
    assert_eq!(seen.lock().unwrap().warmed("plan"), 2);
    assert!(
        View::new(h.world(), &Default::default()).projects[0]
            .warm
            .is_empty()
    );
}

#[test]
fn no_warm_session_starts_while_off_held_paused_full_or_unable_to_fork() {
    for case in [
        "off",
        "held",
        "paused",
        "runtime",
        "no checkout",
        "account",
        "full",
        "leaving",
    ] {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let mut h = host(false, &seen);
        let on = set(WARM, Value::Flag(true));
        let runtime = |h: &mut Host, name: &str| {
            let g = GroupId::new("watch");
            let agents = &mut h.world_mut().groups.get_mut(&g).unwrap().agents;
            agents.values_mut().for_each(|a| a.runtime = name.into());
        };
        let account = crate::model::Account {
            runtime: "hex".into(),
            machine: MachineId::new("local"),
            name: None,
        };
        match case {
            "off" => {}
            "held" => h.handle(START, Event::Held).unwrap(),
            "paused" => h
                .handle(
                    START,
                    Event::ProjectPaused {
                        project: ProjectId::new("ankh"),
                    },
                )
                .unwrap(),
            "runtime" => runtime(&mut h, "imp"),
            "no checkout" => h
                .world_mut()
                .folders
                .values_mut()
                .for_each(|f| f.leaving = true),
            "account" => {
                let health = crate::outage::Health {
                    retry_ms: Some(START + MINUTE),
                    ..Default::default()
                };
                h.world_mut().health.insert(account.clone(), health);
            }
            "full" => {
                let limits = crate::machine::Limits::sessions(Some(0));
                h.world_mut().slots.insert(MachineId::new("local"), limits);
            }
            _ => h
                .world_mut()
                .projects
                .values_mut()
                .for_each(|p| p.leaving = true),
        }
        if case != "off" {
            h.handle(START, on).unwrap();
        }
        h.advance(START).unwrap();
        h.handle(START, issue(1)).unwrap();
        h.advance(START + 1).unwrap();
        assert!(seen.lock().unwrap().warms.is_empty(), "{case}");
        let fresh = seen.lock().unwrap().forks("plan");
        assert!(fresh.iter().all(Option::is_none), "{case}");
        match case {
            "held" => h.handle(START + 2, Event::Resumed).unwrap(),
            "paused" => h
                .handle(
                    START + 2,
                    Event::ProjectStarted {
                        project: ProjectId::new("ankh"),
                    },
                )
                .unwrap(),
            "runtime" => {
                assert_eq!(fresh.len(), 1, "agents start fresh");
                runtime(&mut h, "hex");
            }
            "account" => drop(h.world_mut().health.remove(&account)),
            "full" => h.world_mut().slots.clear(),
            _ => continue,
        }
        h.advance(START + 3).unwrap();
        assert_eq!(seen.lock().unwrap().warms.len(), 2, "{case}");
    }
}

#[test]
fn a_failed_warm_session_is_made_again_only_by_a_later_fresh_start_or_a_person() {
    let seen = Arc::new(Mutex::new(Seen {
        fails: true,
        ..Default::default()
    }));
    let mut h = host(true, &seen);
    for at in START..START + 20 {
        h.advance(at).unwrap();
    }
    assert_eq!(seen.lock().unwrap().warmed("plan"), 1, "no loop");
    let l = line(&h, "plan");
    assert_eq!(l.state, State::Cold);
    assert_eq!(l.why.as_deref(), Some("the clacks are down"));
    h.handle(START + MINUTE, issue(1)).unwrap();
    for at in 0..20 {
        h.advance(START + MINUTE + at).unwrap();
    }
    assert_eq!(seen.lock().unwrap().warmed("plan"), 2);
    assert_eq!(seen.lock().unwrap().forks("plan"), [None]);

    seen.lock().unwrap().fails = false;
    seen.lock().unwrap().slow = true;
    let ask = |stage: &str, guard| Command::Warm {
        project: ankh(),
        stage: stage.into(),
        guard,
    };
    let guard = |n| Guard {
        expect: Some(Version::Revision(n)),
        force: false,
    };
    let version = line(&h, "plan").version;
    let target = ask("plan", guard(0)).version_target().expect("a target");
    assert_eq!(
        crate::version::version(h.world(), None, &target),
        Ok(Version::Revision(version))
    );
    let check = |h: &Host, c: &Command| {
        let w = h.world();
        crate::version::check_version(w, None, c)
            .map_err(|r| r.why)
            .and_then(|()| w.events(None, c))
    };
    let stale = check(&h, &ask("plan", guard(version - 1))).unwrap_err();
    assert!(stale.contains("changed since"), "{stale}");
    let none = check(&h, &ask("review", Guard::FORCE)).unwrap_err();
    assert!(
        none.contains("its session stages are: plan, implement"),
        "{none}"
    );
    let agent = crate::ids::AgentId::new("refiner-1");
    let by_agent = h.world().events(Some(&agent), &ask("plan", guard(version)));
    assert!(by_agent.unwrap_err().contains("person"));
    let at = START + 2 * MINUTE;
    for e in check(&h, &ask("plan", guard(version))).unwrap() {
        h.handle(at, e).unwrap();
    }
    h.advance(at).unwrap();
    h.advance(at + 1).unwrap();
    assert_eq!(seen.lock().unwrap().warmed("plan"), 3);
    assert_eq!(line(&h, "plan").state, State::Warming);
    let twice = check(&h, &ask("plan", Guard::FORCE)).unwrap_err();
    assert!(twice.contains("warming already"), "{twice}");
    h.handle(at + 2, issue(2)).unwrap();
    assert_eq!(
        seen.lock().unwrap().forks("plan")[1],
        None,
        "nothing waits for it"
    );
    h.handle(at + 3, set(WARM, Value::Flag(false))).unwrap();
    let off = check(&h, &ask("plan", Guard::FORCE)).unwrap_err();
    assert!(off.contains("temet-work set ankh warm true"), "{off}");
    let live = seen.lock().unwrap().warms.last().unwrap().clone();
    assert!(h.world().warm_unwanted(&live));
    assert!(h.world().warm_refused(&live).is_some());
}

#[test]
fn a_warm_session_no_agent_can_fork_is_tried_once_and_one_out_of_date_is_not_started() {
    for broken in ["check", "at once"] {
        let seen = Arc::new(Mutex::new(Seen {
            broken: Some(broken),
            ..Default::default()
        }));
        let mut h = host(true, &seen);
        seen.lock().unwrap().slow = true;
        for n in 1..=4 {
            h.handle(START + n * MINUTE, issue(n)).unwrap();
            h.advance(START + n * MINUTE).unwrap();
        }
        let forks = seen.lock().unwrap().forks("plan");
        assert_eq!(forks.iter().flatten().count(), 1, "{broken}: {forks:?}");
        assert!(
            forks.len() >= 4,
            "{broken}: every issue still gets its agent"
        );
        assert_eq!(seen.lock().unwrap().warmed("plan"), 2, "{broken}");
    }
    let seen = Arc::new(Mutex::new(Seen {
        slow: true,
        ..Default::default()
    }));
    let h = host(true, &seen);
    let s = seen.lock().unwrap().warms[0].clone();
    assert_eq!(h.world().warm_refused(&s), None);
    let local = MachineId::new("local");
    type Change = fn(&mut World);
    let cases: [(&str, Change); 5] = [
        ("held", |w| w.held = true),
        ("off", |w| drop(w.apply(&set(WARM, Value::Flag(false))))),
        ("account", |w| {
            for e in [
                Event::AccountSet {
                    account: "night".into(),
                    runtime: "hex".into(),
                    machine: MachineId::new("local"),
                    folder: "/srv/night".into(),
                },
                set("account", Value::Text("night".into())),
            ] {
                w.apply(&e);
            }
        }),
        ("checkout", |w| {
            let moved = FolderKind::Worktree {
                checkout: "/srv/elsewhere".into(),
            };
            w.folders.values_mut().for_each(|f| f.kind = moved.clone());
        }),
        ("model", |w| {
            let groups = w.groups.values_mut();
            groups
                .flat_map(|g| g.agents.values_mut())
                .for_each(|a| a.model = "sonnet".into());
        }),
    ];
    for (case, change) in cases {
        let mut w = h.world().clone();
        change(&mut w);
        assert!(w.warm_refused(&s).is_some(), "{case}");
        assert!(w.readers_folder(&ankh(), &local).is_some());
    }
}

#[test]
fn only_the_current_warm_session_changes_and_its_state_survives_a_restart() {
    let seen = Arc::new(Mutex::new(Seen {
        slow: true,
        ..Default::default()
    }));
    let mut h = host(true, &seen);
    let first = seen.lock().unwrap().warms[0].clone();
    let key = first.spec.key();
    let mut w = h.world().clone();
    assert_eq!(w.slots_in_use(&MachineId::new("local")), 2);
    assert!(w.readers_folder_in_use(&ankh(), &MachineId::new("local"), None));
    let other = Session {
        id: "stolen".into(),
        ..first.clone()
    };
    let before = w.warm[&key].clone();
    for stale in [ready(&other), other.clone(), other.failed("gone", START)] {
        w.apply(&stale.event());
        assert_eq!(w.warm[&key], before);
    }
    w.apply(&ready(&first).event());
    assert_eq!(w.warm[&key].session, Some(ready(&first)));
    assert_eq!(w.slots_in_use(&MachineId::new("local")), 1);
    let done = w.warm[&key].clone();
    w.apply(&first.failed("late", START).event());
    assert_eq!(w.warm[&key], done, "a finished session stays as it ended");

    let batch = h.flush(START + 1).unwrap().batch;
    let keys: Vec<_> = batch.changes.put.keys().collect();
    let kept = crate::ObjectKey::Warm(ankh(), "plan".into());
    assert!(keys.contains(&&kept), "{keys:?}");
    let loaded = World::from_loaded(w.objects(), Default::default());
    assert_eq!(loaded.warm, w.warm);
    let log: Vec<Event> = batch.events.iter().map(|(_, e)| e.clone()).collect();
    assert_eq!(World::replay(&log).0.warm, h.world().warm);
    let wire = serde_json::to_string(&first.clone().event()).unwrap();
    assert_eq!(serde_json::from_str::<Event>(&wire).unwrap(), first.event());
}

#[test]
fn an_agent_forks_only_for_its_own_project_machine_runtime_account_and_model() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let mut h = host(true, &seen);
    h.handle(START + 1, issue(1)).unwrap();
    let (id, at) = (IssueId::new("ankh", "1"), Scope::Project(ankh()));
    let fork = |w: &World| {
        let l = w.launch(&GroupId::new("watch"), Role::Refiner, &id, None);
        l.expect("a launch").fork
    };
    let mut base = h.world().clone();
    base.agents.clear();
    base.launches.clear();
    let found = fork(&base).expect("a fork");
    assert_eq!(found.session, "warm-1");
    assert_eq!(
        found.folder,
        base.readers_folder(&ankh(), &MachineId::new("local"))
            .unwrap()
    );
    let task = |key: &str, value: &str| Event::SettingSet {
        scope: Scope::Task(id.clone()),
        role: None,
        key: key.into(),
        value: Value::Text(value.into()),
        by: crate::command::PERSON.into(),
    };
    let account = Event::AccountSet {
        account: "night".into(),
        runtime: "hex".into(),
        machine: MachineId::new("local"),
        folder: "/srv/night".into(),
    };
    let variant = Event::VariantSet {
        id: "terse".into(),
        variant: crate::variants::Variant {
            id: "terse".into(),
            pieces: vec![],
        },
    };
    let stages = Event::ProjectFileRead {
        project: ankh(),
        commit: "c0ffee".into(),
        text: None,
        briefs: [(
            crate::flow::FILE.to_string(),
            "[[stage]]\nname='plan'\n[[stage]]\nname='implement'\ncheckout='worktree'\n".into(),
        )]
        .into(),
    };
    let cases: [(&str, Vec<Event>); 6] = [
        ("model", vec![task("model.hex", "sonnet")]),
        ("runtime", vec![task("runtime", "imp")]),
        ("machine", vec![task("machine", "pseudopolis")]),
        ("account", vec![account, task("account", "night")]),
        ("variant", vec![variant, task("variant", "terse")]),
        ("stage file", vec![stages]),
    ];
    for (case, events) in cases {
        let mut w = base.clone();
        for e in &events {
            w.apply(e);
        }
        assert_eq!(fork(&w), None, "{case}");
    }
    let mut w = base.clone();
    w.apply(&task("effort", "high"));
    assert!(fork(&w).is_some(), "an agent keeps its own effort");
    w.clone_addresses
        .insert(ankh(), "https://example.com/other.git".into());
    assert_eq!(fork(&w), None, "another repository");
    let mut w = base.clone();
    let checkout = FolderKind::Main;
    w.folders
        .values_mut()
        .for_each(|f| f.kind = checkout.clone());
    assert_eq!(fork(&w), None, "another checkout");
    assert_eq!(w.number_at(&at, None, WARM_LIFE), 60);
}
