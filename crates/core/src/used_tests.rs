//! What an issue's agents used, kept when each ends: the last reading logged
//! just before the end, what a resumed agent added over its predecessor, and the
//! sums by role.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use super::*;
use crate::effect::Effect;
use crate::host::Host;
use crate::ids::{GroupId, MachineId, ProjectId};
use crate::model::{Reading, Stage};
use crate::{Due, Outcome, Part};

fn ankh(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

fn agent(id: &str) -> AgentId {
    AgentId::new(id)
}

fn reading(total_tokens: u64, cost_cents: Option<u64>) -> Reading {
    Reading {
        context_tokens: 10_000,
        context_window: Some(200_000),
        total_tokens,
        cost_cents,
        requests: None,
    }
}

fn setup() -> Vec<Event> {
    vec![
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: ankh("1"),
            title: "The lamp on Treacle Mine Road".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    ]
}

fn started(id: &str, role: Role, runtime: &str, model: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent(id),
        group: GroupId::new("watch"),
        role,
        issue: Some(ankh("1")),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some(runtime.into()),
        model: Some(model.into()),
        session_id: None,
    }
}

fn ended(id: &str, lost: bool) -> Event {
    Event::AgentChanged {
        agent: agent(id),
        state: AgentState::Ended,
        lost,
    }
}

fn used(id: &str, tokens: u64, cost_cents: Option<u64>) -> Event {
    Event::AgentUsed {
        agent: agent(id),
        tokens,
        cost_cents,
        requests: None,
    }
}

/// A test part standing in for the runner: it reports `script[n]` at its nth
/// `due`, and gives the readings in `readings`, which the test changes.
struct Meter {
    script: Vec<Vec<Event>>,
    readings: Arc<Mutex<BTreeMap<AgentId, Reading>>>,
}

impl Part for Meter {
    fn id(&self) -> &'static str {
        "meter"
    }

    fn due(&mut self, _world: &World, _now_ms: u64) -> Due {
        let events = if self.script.is_empty() {
            Vec::new()
        } else {
            self.script.remove(0)
        };
        Due {
            events,
            ..Due::nothing()
        }
    }

    fn carry_out(&mut self, _effect: &Effect, _world: &World, _now_ms: u64) -> Outcome {
        Outcome::NotMine
    }

    fn readings(&self) -> BTreeMap<AgentId, Reading> {
        self.readings.lock().expect("lock").clone()
    }
}

type Readings = Arc<Mutex<BTreeMap<AgentId, Reading>>>;

/// A host with the setup applied and the `Meter` part, and the readings the
/// part gives.
fn host(script: Vec<Vec<Event>>, given: &[(&str, Reading)]) -> (Host, Readings) {
    let readings: Readings = Arc::new(Mutex::new(
        given.iter().map(|(a, r)| (agent(a), *r)).collect(),
    ));
    let part = Meter {
        script,
        readings: readings.clone(),
    };
    let mut h = Host::new(World::default(), vec![Box::new(part)]);
    for e in setup() {
        h.handle(0, e).expect("setup");
    }
    (h, readings)
}

fn logged(h: &Host) -> Vec<Event> {
    h.logged().iter().map(|(_, e)| e.clone()).collect()
}

fn position(events: &[Event], wanted: &Event) -> usize {
    events
        .iter()
        .position(|e| e == wanted)
        .unwrap_or_else(|| panic!("{wanted:?} is not in {events:?}"))
}

#[test]
fn work_health_reports_and_clears_overages() {
    let mut w = World::default();
    for e in setup() {
        w.apply(&e);
    }
    let who = agent("author-1");
    w.apply(&started("author-1", Role::Author, "vimes", "watch"));
    let sample = |n| Reading {
        requests: Some(crate::model::SessionRequests {
            total: 255,
            hour: Some(n),
            step: None,
            at_ms: 5000,
        }),
        ..reading(120_000, None)
    };
    w.readings.insert(who.clone(), sample(201));
    let problems = w.work_problems(5100);
    assert_eq!(problems.len(), 1);
    let line = problems.values().next().unwrap();
    assert!(
        line.contains("ankh#1")
            && line.contains("author-1")
            && line.contains("201")
            && line.contains("200"),
        "{line}"
    );
    assert!(
        w.work_problems(425_000)
            .values()
            .next()
            .unwrap()
            .contains("7 minutes ago")
    );
    w.claims = Some(crate::Claims::default());
    assert!(w.work_problems(5100).is_empty());
    w.claims = None;
    w.readings.insert(who.clone(), sample(200));
    assert!(w.work_problems(5100).is_empty());
    let view = crate::View::new(&w, &BTreeMap::new());
    let item = view.issues[0].work_health.as_ref().unwrap();
    assert_eq!(item.sessions[0].requests.hour, Some(200));
    let snap = crate::follow::Snapshot::of(&view, 1);
    assert_eq!(snap.view().issues[0].work_health.as_ref(), Some(item));
    w.readings.insert(who.clone(), sample(255));
    let end = ended("author-1", false);
    let last = at_end(&w, &end).unwrap();
    let encoded = serde_json::to_string(&last).unwrap();
    w.apply(&serde_json::from_str(&encoded).unwrap());
    w.apply(&end);
    assert_eq!(w.agents[&who].used.unwrap().requests, sample(255).requests);
    assert!(!w.work_health()[&ankh("1")].sessions[0].live);
    assert!(w.work_problems(5200).is_empty());
    let old = used("author-1", 10, None);
    let json = serde_json::to_string(&old).unwrap();
    assert!(!json.contains("requests"));
    assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), old);
    let issue = ankh("1");
    let folder = crate::ids::FolderId::new("watch/1");
    w.apply(&Event::FolderAdded {
        folder: folder.clone(),
        project: issue.project.clone(),
        machine: MachineId::new("morpork"),
        path: "/srv/watch".into(),
        kind: crate::model::FolderKind::Worktree {
            checkout: "/srv/watch".into(),
        },
    });
    let f = w.folders.get_mut(&folder).unwrap();
    f.holder = Some(issue.clone());
    f.prepared = Some(issue.clone());
    f.work = Some("/srv/worktrees/watch/1".into());
    let i = w.issues.get_mut(&issue).unwrap();
    i.folder = Some(folder.clone());
    i.reviews = [1, 2, 2, 3, 4]
        .map(|round| crate::model::Review {
            round,
            size: None,
            opened: None,
            took_ms: None,
            reviewer: None,
            approve: true,
            points: Vec::new(),
            replies: Vec::new(),
            states: Vec::new(),
            outcome: None,
            ran_as: None,
            tests: None,
            heads: Default::default(),
        })
        .into();
    assert_eq!(w.work_health()[&issue].rounds["review"], 4);
    assert_eq!(w.work_problems(5200).len(), 1, "no disk reading yet");
    w.tree_sizes.insert(
        folder.clone(),
        crate::work_health::TreeSample {
            tree: w.held_tree(&folder).unwrap(),
            bytes: Some(50_000_000_001),
            at_ms: 5200,
        },
    );
    let problems = w.work_problems(5200);
    assert_eq!(problems.len(), 2);
    assert!(
        problems
            .values()
            .any(|line| line.contains("ankh#1 review has 4 review rounds"))
    );
    assert!(
        problems
            .values()
            .any(|line| line.contains("ankh#1 worktree watch/1 on morpork"))
    );
    w.tree_sizes.get_mut(&folder).unwrap().bytes = Some(50_000_000_000);
    assert_eq!(w.work_problems(5200).len(), 1);
    w.tree_sizes.get_mut(&folder).unwrap().bytes = Some(50_000_000_001);
    w.folders.get_mut(&folder).unwrap().holder = None;
    assert_eq!(w.work_problems(5200).len(), 1);
    w.issues.get_mut(&issue).unwrap().stage = Stage::Done;
    assert!(w.work_problems(5200).is_empty());
}

#[test]
fn an_ended_agent_logs_its_last_reading_and_a_replay_gives_the_same_totals() {
    let (mut h, _) = host(
        vec![Vec::new(), vec![ended("author-1", false)]],
        &[("author-1", reading(120_000, Some(450)))],
    );
    h.handle(1, started("author-1", Role::Author, "vimes", "sonnet"))
        .expect("started");
    h.advance(2).expect("a quiet advance");
    assert!(
        !logged(&h)
            .iter()
            .any(|e| matches!(e, Event::AgentUsed { .. })),
        "a live agent's reading is not logged"
    );
    h.advance(3).expect("the end");

    let events = logged(&h);
    let used_at = position(&events, &used("author-1", 120_000, Some(450)));
    assert_eq!(events[used_at + 1], ended("author-1", false));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::AgentUsed { .. }))
            .count(),
        1
    );

    let want = vec![RoleUse {
        role: "author".into(),
        runtime: Some("vimes".into()),
        model: Some("sonnet".into()),
        agents: 1,
        tokens: 120_000,
        cost_cents: Some(450),
    }];
    assert_eq!(by_role(h.world(), &ankh("1")), want);
    let (replayed, _) = World::replay(&events);
    assert_eq!(by_role(&replayed, &ankh("1")), want, "a replay");
}

#[test]
fn a_resumed_agent_counts_only_what_it_added_and_never_below_zero() {
    let (mut h, _) = host(
        vec![
            vec![ended("author-1", true)],
            vec![
                started("author-2", Role::Author, "vimes", "sonnet"),
                Event::SessionResumed {
                    agent: agent("author-2"),
                    from: agent("author-1"),
                    session_id: "1b4e28ba-2fa1-41d2-883f-0016d3cca427".into(),
                },
            ],
            vec![ended("author-2", false)],
        ],
        &[
            ("author-1", reading(120_000, None)),
            ("author-2", reading(200_000, Some(900))),
        ],
    );
    h.handle(1, started("author-1", Role::Author, "vimes", "sonnet"))
        .expect("started");
    for at in 2..5 {
        h.advance(at).expect("advance");
    }
    let w = h.world();
    let first = w.agents[&agent("author-1")].used.expect("used");
    assert_eq!((first.tokens, first.added_tokens), (120_000, 120_000));
    let second = w.agents[&agent("author-2")].used.expect("used");
    assert_eq!(second.tokens, 200_000);
    assert_eq!(second.added_tokens, 80_000);
    assert_eq!(second.added_cents, Some(900));
    assert_eq!(
        by_role(w, &ankh("1")),
        vec![RoleUse {
            role: "author".into(),
            runtime: Some("vimes".into()),
            model: Some("sonnet".into()),
            agents: 2,
            tokens: 200_000,
            cost_cents: Some(900),
        }]
    );

    let mut events: Vec<Event> = setup();
    events.push(started("author-1", Role::Author, "vimes", "sonnet"));
    events.push(used("author-1", 120_000, Some(450)));
    events.push(ended("author-1", true));
    events.push(started("author-2", Role::Author, "vimes", "sonnet"));
    events.push(Event::SessionResumed {
        agent: agent("author-2"),
        from: agent("author-1"),
        session_id: "1b4e28ba-2fa1-41d2-883f-0016d3cca427".into(),
    });
    events.push(used("author-2", 100_000, Some(1_000)));
    let (w, _) = World::replay(&events);
    let second = w.agents[&agent("author-2")].used.expect("used");
    assert_eq!(second.added_tokens, 0, "saturating");
    assert_eq!(second.added_cents, Some(550));
    let mut again = events.clone();
    again.push(used("author-2", 130_000, None));
    let (w, _) = World::replay(&again);
    let second = w.agents[&agent("author-2")].used.expect("used");
    assert_eq!((second.tokens, second.added_tokens), (130_000, 10_000));
    assert_eq!(second.added_cents, None, "the cost is not known now");
    assert_eq!(by_role(&w, &ankh("1"))[0].tokens, 130_000);
}

#[test]
fn a_parked_end_logs_its_parked_reading_and_an_end_with_none_or_a_second_end_logs_no_used() {
    let mut events = setup();
    events.push(started("author-1", Role::Author, "vimes", "sonnet"));
    events.push(Event::IssueSynced {
        labels: None,
        issue: ankh("1"),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: true,
    });
    let (before, _) = World::replay(&events);
    assert_eq!(before.issues[&ankh("1")].stage, Stage::Done);
    let kept = before.objects();
    let loaded = World::from_loaded(kept.clone().without_done_plans(), BTreeMap::new());
    assert!(loaded.agents.contains_key(&agent("author-1")));

    let readings: Readings = Arc::new(Mutex::new(BTreeMap::from([(
        agent("author-1"),
        reading(120_000, Some(450)),
    )])));
    let part = Meter {
        script: vec![vec![ended("author-1", false)]],
        readings: readings.clone(),
    };
    let mut h = Host::new(loaded, vec![Box::new(part)]);
    h.rows_left_in_store();

    h.handle(
        1,
        Event::IssueSynced {
            labels: None,
            issue: ankh("1"),
            title: "The lamp on Treacle Mine Road".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    )
    .expect("handled");
    assert_eq!(h.world().issues[&ankh("1")].stage, Stage::Done);
    h.advance(2).expect("the end is reported and parks");
    assert!(
        !logged(&h).contains(&ended("author-1", false)),
        "it waits for the rows"
    );
    readings.lock().expect("lock").clear();
    h.advance(3).expect("advance");
    assert!(h.world().readings.is_empty());

    h.rows_read(4, &ankh("1"), Some(kept)).expect("read");
    let events = logged(&h);
    let at = position(&events, &used("author-1", 120_000, Some(450)));
    assert_eq!(events[at + 1], ended("author-1", false));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::AgentUsed { .. }))
            .count(),
        1
    );
    let u = h.world().agents[&agent("author-1")].used.expect("used");
    assert_eq!((u.tokens, u.cost_cents), (120_000, Some(450)));

    let (mut h, _) = host(vec![vec![ended("author-1", false)]], &[]);
    h.handle(1, started("author-1", Role::Author, "vimes", "sonnet"))
        .expect("started");
    h.advance(2).expect("the end");
    let events = logged(&h);
    assert!(events.contains(&ended("author-1", false)));
    assert!(!events.iter().any(|e| matches!(e, Event::AgentUsed { .. })));
    assert!(by_role(h.world(), &ankh("1")).is_empty());

    let (mut h, _) = host(
        vec![
            vec![ended("author-1", false)],
            vec![ended("author-1", false)],
            vec![ended("reviewer-1", false)],
        ],
        &[
            ("author-1", reading(120_000, Some(450))),
            ("reviewer-1", reading(50_000, None)),
        ],
    );
    h.handle(1, started("author-1", Role::Author, "vimes", "sonnet"))
        .expect("started");
    h.handle(1, started("reviewer-1", Role::Reviewer, "carrot", "gpt-5"))
        .expect("started");
    h.handle(1, used("reviewer-1", 40_000, None)).expect("used");
    h.advance(2).expect("the end");
    h.advance(3).expect("the end again");
    h.advance(4).expect("the reviewer's end");
    let counts = |who: &str| {
        logged(&h)
            .iter()
            .filter(|e| matches!(e, Event::AgentUsed { agent: a, .. } if a == &agent(who)))
            .count()
    };
    assert_eq!(counts("author-1"), 1);
    assert_eq!(counts("reviewer-1"), 1);
    let u = h.world().agents[&agent("reviewer-1")].used.expect("used");
    assert_eq!(u.tokens, 40_000, "the one logged first stays");
}

#[test]
fn the_sums_are_by_role_then_runtime_and_model_and_leave_out_agents_with_no_reading() {
    let (w, _) = World::replay(&sums());
    assert_eq!(
        by_role(&w, &ankh("1")),
        vec![
            RoleUse {
                role: "author".into(),
                runtime: Some("vimes".into()),
                model: Some("sonnet".into()),
                agents: 2,
                tokens: 180_000,
                cost_cents: Some(300),
            },
            RoleUse {
                role: "reviewer".into(),
                runtime: Some("carrot".into()),
                model: Some("gpt-5".into()),
                agents: 1,
                tokens: 50_000,
                cost_cents: None,
            },
        ]
    );
    assert!(by_role(&w, &ankh("2")).is_empty());
}

/// The events of issue 1 of ankh with two ended authors on vimes/sonnet, one
/// of which reported a cost, a reviewer on carrot/gpt-5 that reported none, and
/// a refiner that ended with no reading.
pub(crate) fn sums() -> Vec<Event> {
    let mut events = setup();
    events.extend([
        started("refiner-1", Role::Refiner, "vimes", "sonnet"),
        ended("refiner-1", false),
        started("author-1", Role::Author, "vimes", "sonnet"),
        used("author-1", 100_000, Some(300)),
        ended("author-1", false),
        started("author-2", Role::Author, "vimes", "sonnet"),
        used("author-2", 80_000, None),
        ended("author-2", false),
        started("reviewer-1", Role::Reviewer, "carrot", "gpt-5"),
        used("reviewer-1", 50_000, None),
        ended("reviewer-1", false),
    ]);
    events
}
