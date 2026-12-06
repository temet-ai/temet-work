//! What an issue's agents used, kept when each ends: the last reading logged
//! just before the end, what a resumed agent added over its predecessor, the
//! reading an end that waits for its issue's rows had when it waited, and the
//! sums by role. The names are made up (Discworld).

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
            issue: ankh("1"),
            title: "The lamp on Treacle Mine Road".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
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
fn a_resumed_agent_counts_only_what_it_added() {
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
    // The predecessor gave no cost: the whole of the resumed agent's counts.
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
}

#[test]
fn the_cost_a_resumed_agent_added_is_taken_only_when_both_are_known_and_never_below_zero() {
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
    // A reading of the same agent replaces the first, and is not added to it.
    let mut again = events.clone();
    again.push(used("author-2", 130_000, None));
    let (w, _) = World::replay(&again);
    let second = w.agents[&agent("author-2")].used.expect("used");
    assert_eq!((second.tokens, second.added_tokens), (130_000, 10_000));
    assert_eq!(second.added_cents, None, "the cost is not known now");
    assert_eq!(by_role(&w, &ankh("1"))[0].tokens, 130_000);
}

#[test]
fn a_parked_end_logs_the_reading_it_had_when_parked() {
    // Issue 1 done, its rows left in the store, and a live author on it.
    let mut events = setup();
    events.push(started("author-1", Role::Author, "vimes", "sonnet"));
    events.push(Event::IssueSynced {
        issue: ankh("1"),
        title: "The lamp on Treacle Mine Road".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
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

    // Reopened in its tracker, it waits for its rows; the end comes after, and
    // waits behind it.
    h.handle(
        1,
        Event::IssueSynced {
            issue: ankh("1"),
            title: "The lamp on Treacle Mine Road".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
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
    // The reading is gone by the time the rows come back.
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
}

#[test]
fn an_end_with_no_reading_logs_no_used_event() {
    let (mut h, _) = host(vec![vec![ended("author-1", false)]], &[]);
    h.handle(1, started("author-1", Role::Author, "vimes", "sonnet"))
        .expect("started");
    h.advance(2).expect("the end");
    let events = logged(&h);
    assert!(events.contains(&ended("author-1", false)));
    assert!(!events.iter().any(|e| matches!(e, Event::AgentUsed { .. })));
    assert!(by_role(h.world(), &ankh("1")).is_empty());
}

#[test]
fn an_agent_that_already_ended_or_already_has_used_logs_no_second_one() {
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
    // Its reading was already logged: the end builds no second.
    h.handle(1, used("reviewer-1", 40_000, None)).expect("used");
    h.advance(2).expect("the end");
    // It ended already: another end of it builds none.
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
