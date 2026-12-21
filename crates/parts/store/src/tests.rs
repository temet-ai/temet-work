//! The contract every store runs: the same steps against the fake in this crate and against each
//! store service, with batches from the core's own host. [`check`] runs [`kept`], [`shared`],
//! [`history`], [`notes`] and [`experiments`]; only stores that keep bodies run [`records`].

use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use temet_work_core::event::{Event, Verdict};
use temet_work_core::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, ProjectId};
use temet_work_core::model::{AgentState, Channel, Check, Note, NoteKind, Plan, Role, Stage};
use temet_work_core::summary::{Reservation, Summary};
use temet_work_core::work::block_on;
use temet_work_core::{Batch, Host, Object, ObjectKey, Stream, World};

use crate::contract::{Claim, Cursor, Followed};
use crate::{Call, Store};

/// What a store's tests supply so the contract can drive it.
pub trait Harness {
    /// A store that holds nothing yet.
    fn empty(&mut self) -> Arc<dyn Store>;

    /// The store [`Harness::empty`] gave last, as a daemon that starts again
    /// finds it. The contract drops its own handle first.
    fn again(&mut self) -> Arc<dyn Store>;

    /// Makes the next commit of that store fail once it has begun.
    fn fail_next(&mut self);

    /// Another daemon's handle on the store [`Harness::empty`] gave last,
    /// holding no claim; none for a store one daemon keeps alone, which then
    /// skips the steps about claims and following.
    fn second(&mut self) -> Option<Arc<dyn Store>> {
        None
    }

    /// Makes the claim on `on` lapse now, as if its daemon stopped renewing.
    fn expire(&mut self, on: &Stream) {
        let _ = on;
    }

    /// Keeps an event of `kind` on `on` that this build cannot read, as a
    /// newer build's daemon would; false for a store one daemon keeps alone.
    fn write_unread(&mut self, on: &Stream, kind: &str) -> bool {
        let _ = (on, kind);
        false
    }

    /// Whether the store keeps everything it was given, so a prune deletes
    /// nothing: the JSONL log, which an import reads and no daemon runs on.
    fn keeps_everything(&self) -> bool {
        false
    }
}

fn ensure(ok: bool, what: &str) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_string()) }
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn twelve() -> IssueId {
    IssueId::new("ankh", "12")
}

/// The events of each batch: a project, its folder and group; an issue refined and
/// worked on; its pull request blocked in review; and the analyst offering a change for
/// the review that fell.
pub fn batches() -> Vec<Vec<Event>> {
    let started = |agent: &str, role, folder: Option<&str>| Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(twelve()),
        machine: MachineId::new("local"),
        folder: folder.map(FolderId::new),
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    };
    let ended = |agent: &str| Event::AgentChanged {
        agent: AgentId::new(agent),
        state: AgentState::Ended,
        lost: false,
    };
    vec![
        vec![
            Event::ProjectAdded {
                project: ankh(),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ankh(),
                machine: MachineId::new("local"),
                path: "/srv/watch".into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ankh()],
                areas: vec![],
                milestones: vec![],
                refining_at_once: 1,
                model: None,
                queue_low: Some(0),
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
        ],
        vec![
            Event::IssueSynced {
                labels: None,
                issue: twelve(),
                title: "Find who rang the bell".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            started("refiner-1", Role::Refiner, None),
        ],
        vec![
            Event::PlanWritten {
                issue: twelve(),
                plan: Plan {
                    checks: vec![Check::new("the bell names its ringer", "cargo test bell")],
                    ..Plan::default()
                },
            },
            ended("refiner-1"),
            started("author-1", Role::Author, Some("f1")),
        ],
        vec![
            Event::PullRequestReady {
                issue: twelve(),
                pull: None,
                pulls: [(ankh(), "57".to_string())].into(),
                replies: vec![],
                tests: None,
            },
            Event::PullHead {
                issue: twelve(),
                repo: ankh(),
                number: "57".into(),
                head: "f00d".into(),
            },
            started("reviewer-1", Role::Reviewer, None),
            Event::ReviewFinished {
                size: None,
                opened: None,
                took_ms: None,
                issue: twelve(),
                round: 1,
                verdict: Verdict::Block {
                    points: vec!["say which tower rang it".into()],
                },
                failed: Some(vec![1]),
                open: Some(vec![]),
            },
        ]
        .into_iter()
        .chain(analysed())
        .collect(),
    ]
}

/// The analyst's events, at the end of the last batch: a
/// trend read in which the review fell, so the fall is kept; the watch's
/// analysis of it; and the offering that analysis made.
fn analysed() -> Vec<Event> {
    use temet_work_core::ids::OfferingId;
    use temet_work_core::offering::{Change, Offering, OfferingState, Trigger};
    use temet_work_core::trend::{TrendGroup, TrendsRead};

    let fell = "review|brief|reviewer".to_string();
    vec![
        Event::TrendsRead {
            read: Box::new(TrendsRead {
                at_ms: 1_700_000_000_000,
                measure: "eval_main_score".into(),
                groups: vec![TrendGroup {
                    key: fell.clone(),
                    stage: "review".into(),
                    mean_milli: 610,
                    count: 40,
                    recent_milli: 420,
                    recent_count: 9,
                    low_milli: 560,
                    high_milli: 680,
                    fallen: true,
                }],
            }),
        },
        Event::AnalysisStarted {
            group: GroupId::new("watch"),
            agent: AgentId::new("analyst-1"),
            trigger: Trigger::Fell {
                score_group: fell.clone(),
            },
            score_group: fell.clone(),
            at_ms: 1_700_000_060_000,
        },
        Event::Offered {
            offering: Box::new(Offering {
                id: OfferingId(1),
                group: GroupId::new("watch"),
                analyst: AgentId::new("analyst-1"),
                project: ankh(),
                role: Role::Reviewer,
                stage: "review".into(),
                score_group: fell,
                measure: "eval_main_score".into(),
                pattern: "Carrot passes a change whose bell test never rang".into(),
                change: Change::Agent {
                    runtime: None,
                    model: Some("sonnet".into()),
                    effort: Some("high".into()),
                },
                expects_fix: vec!["12".into()],
                expects_break: vec![],
                offered_ms: 1_700_000_120_000,
                state: OfferingState::Checking,
                replays: vec![],
                working: None,
                working_cases: vec![],
                holdout: None,
                steps: vec![],
                experiment: None,
                filed: None,
                lesson: None,
                why: None,
            }),
        },
    ]
}

/// The batches a host makes of `events`, each event a second after the one
/// before, and the world they replay to.
pub fn made(events: Vec<Vec<Event>>) -> (Vec<Batch>, World) {
    let mut host = Host::new(World::default(), Vec::new());
    let mut at = 1_700_000_000_000;
    let mut out = Vec::new();
    for batch in events {
        for e in batch {
            at += 1_000;
            let _ = host.handle(at, e);
        }
        out.push(host.take_batch());
    }
    let all: Vec<(u64, Event)> = out.iter().flat_map(|b| b.events.clone()).collect();
    let (world, _) = World::default().replay_at(all.iter().map(|(t, e)| (*t, e)));
    (out, world)
}

/// The world `store` loads.
pub fn loaded(store: &dyn Store) -> Result<World, String> {
    let objects = block_on(store.load()).map_err(|e| format!("a load failed: {e}"))?;
    Ok(World::from_loaded(objects, Default::default()))
}

/// The tracker problem daemon `vimes` began to tell of.
fn clacks_down() -> Event {
    use temet_work_core::notice::{Change, Kind, Record, Source};
    let owner = Stream::Origin("vimes".into());
    Event::NoticeChanged {
        change: Box::new(Change::Began {
            begun: 1,
            source: Source::Problem {
                owner: owner.clone(),
                key: "tracker".into(),
            },
            notice: Record {
                id: "c0ffee-1".into(),
                kind: Kind::Problem,
                project: None,
                issue: None,
                text: "tracker: the clacks are down".into(),
                version: 1,
                began_ms: 5,
                ended_ms: None,
            },
        }),
        owner,
    }
}

/// Runs the contract. Returns the first step that failed, in words.
pub fn check(harness: &mut dyn Harness) -> Result<(), String> {
    kept(harness)?;
    shared(harness)?;
    history(harness)?;
    notes(harness)?;
    experiments(harness)
}

/// What a store keeps: the batches it was given, in order; nothing of a
/// failed commit; the same when it is opened again; and its events read back
/// a page at a time.
pub fn kept(harness: &mut dyn Harness) -> Result<(), String> {
    let store = harness.empty();
    ensure(
        block_on(store.ping()).is_ok(),
        "a store that answers did not answer a ping",
    )?;
    ensure(
        loaded(store.as_ref())? == World::default(),
        "an empty store loads something",
    )?;
    let mut events = batches();
    use temet_work_core::settings::{Scope, Value};
    let set = Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: "sync_every".into(),
        value: Value::Number(30),
        by: "person".into(),
    };
    events[2].push(set.clone());
    events.last_mut().expect("the last batch").extend([
        Event::SettingUnset {
            scope: Scope::Global,
            role: None,
            key: "sync_every".into(),
            by: "person".into(),
        },
        set,
        clacks_down(),
        Event::NoticeChanged {
            owner: Stream::Origin("vimes".into()),
            change: Box::new(temet_work_core::notice::Change::Dismissed {
                id: "c0ffee-1".into(),
                version: 2,
            }),
        },
        Event::WriteAsked {
            repo: "fake:ankh-morpork/watch".into(),
            id: "vimes-12".into(),
            write: temet_work_core::write::Write::Labels {
                issue: 12,
                labels: vec!["watch".into()],
            },
        },
    ]);
    let (_, before_last) = made(events[..events.len() - 1].to_vec());
    let (mut first, whole) = made(events.clone());
    let last = first.pop().expect("a last batch");
    let mut rest = first.split_off(1);
    block_on(store.commit(first)).map_err(|e| format!("a commit failed: {e}"))?;
    let second = rest.remove(0);
    block_on(store.commit(vec![second, rest.remove(0)]))
        .map_err(|e| format!("a commit of two batches failed: {e}"))?;
    ensure(
        loaded(store.as_ref())? == before_last,
        "the loaded world is not the one the committed events replay to",
    )?;
    harness.fail_next();
    ensure(
        block_on(store.commit(vec![last.clone()])).is_err(),
        "a commit the harness made fail returned Ok",
    )?;
    ensure(
        loaded(store.as_ref())? == before_last,
        "a load after a failed commit does not give the state before it",
    )?;
    block_on(store.commit(vec![last])).map_err(|e| format!("a commit failed: {e}"))?;
    ensure(
        loaded(store.as_ref())? == whole,
        "the loaded world is not the one every committed event replays to",
    )?;
    drop(store);
    let again = harness.again();
    ensure(
        loaded(again.as_ref())? == whole,
        "the store opened again loads another world",
    )?;
    block_on(again.commit(vec![Batch::default()]))
        .map_err(|e| format!("an empty commit failed: {e}"))?;
    ensure(
        loaded(again.as_ref())? == whole,
        "an empty batch changed what is kept",
    )?;
    reads(again.as_ref(), events)
}

/// Note `n` on watch#12, by a person: the first says the oil is watered, the
/// rest are numbered lamps; even ones are findings and odd ones tried.
fn lamp_note(n: u32) -> Event {
    let text = if n == 0 {
        "The lamp oil on Treacle Mine Road is watered down".to_string()
    } else {
        format!("Lamp {n} checked")
    };
    Event::NoteWritten {
        note: Note {
            id: format!("0193a1b2-7c3d-4e4f-8a5b-{n:012x}"),
            issue: twelve(),
            kind: if n.is_multiple_of(2) {
                NoteKind::Finding
            } else {
                NoteKind::Tried
            },
            by: None,
            stage: None,
            round: None,
            step: None,
            session: None,
            heads: Default::default(),
            replaces: None,
            at: 0,
            at_ms: 0,
            text,
        },
    }
}

/// Notes on an issue that is then done: the load leaves them out, and the
/// history reads give them back a page at a time, by kind and by their words,
/// with the issue's timeline and decisions.
pub fn notes(harness: &mut dyn Harness) -> Result<(), String> {
    let store = harness.empty();
    let mut events: Vec<Event> = done_history(1_700_000_000_000)
        .into_iter()
        .map(|(_, e)| e)
        .collect();
    let closed = events.pop().expect("the close");
    let ends = events.split_off(events.len() - 4);
    let changed = |state| Event::AgentChanged {
        agent: AgentId::new("author-1"),
        state,
        lost: false,
    };
    let quiet = |n: u32| {
        changed(if n.is_multiple_of(2) {
            AgentState::Idle
        } else {
            AgentState::Working {
                doing: format!("Trimming lamp {n}"),
            }
        })
    };
    events.extend((0..10).map(quiet));
    events.extend((0..60).map(lamp_note));
    events.extend((0..50).map(quiet));
    events.push(changed(AgentState::Blocked {
        reason: "the ladder is too short".into(),
    }));
    events.push(changed(AgentState::Errored {
        line: "no oil".into(),
        limit: false,
    }));
    events.extend(ends);
    let (batches, _) = made(vec![events, vec![closed]]);
    block_on(store.commit(batches)).map_err(|e| format!("a commit failed: {e}"))?;
    ensure(
        harness.keeps_everything() || loaded(store.as_ref())?.notes.is_empty(),
        "a done issue's notes are loaded",
    )?;
    let read = |kind, after| {
        block_on(store.notes(twelve(), kind, None, after)).map_err(|e| format!("notes: {e}"))
    };
    let first = read(None, None)?;
    ensure(
        first.rows.len() == crate::contract::PAGE_ROWS && first.next.is_some(),
        "the first page of 60 notes is not 50 rows with more to follow",
    )?;
    ensure(
        first.rows[0].text.starts_with("The lamp oil"),
        "the notes are not oldest first",
    )?;
    let second = read(None, first.next)?;
    ensure(
        second.rows.len() == 10 && second.next.is_none(),
        "the second page is not the last 10 notes",
    )?;
    ensure(
        second
            .rows
            .last()
            .is_some_and(|n| n.text == "Lamp 59 checked"),
        "the last note read is not the last written",
    )?;
    let tried = read(Some(NoteKind::Tried), None)?;
    ensure(
        tried.rows.len() == 30 && tried.rows.iter().all(|n| n.kind == NoteKind::Tried),
        "the notes of one kind are not the 30 tried",
    )?;
    let found = block_on(store.search_notes("watered".into(), None, None, None))
        .map_err(|e| format!("a search: {e}"))?;
    ensure(
        found.rows.len() == 1 && found.rows[0].text.contains("watered"),
        "a search for a word in one note does not find that note alone",
    )?;
    let elsewhere =
        block_on(store.search_notes("watered".into(), Some(ProjectId::new("clacks")), None, None))
            .map_err(|e| format!("a search: {e}"))?;
    ensure(
        elsewhere.rows.is_empty(),
        "a search on another project finds this one's note",
    )?;
    let timeline = block_on(store.timeline(twelve(), None)).map_err(|e| format!("{e}"))?;
    ensure(
        timeline
            .rows
            .iter()
            .any(|h| matches!(h.event, Event::NoteWritten { .. })),
        "the issue's timeline holds no note",
    )?;
    let newest = block_on(store.timeline_before(twelve(), None, 48)).map_err(|e| e.to_string())?;
    ensure(
        newest.entries.len() == 48 && newest.earlier >= 12,
        "newest activity has 48 entries and counts earlier events",
    )?;
    let quiet = |e: &temet_work_core::pane::Entry| {
        e.words.contains(": working") || e.words.contains(": idle")
    };
    ensure(
        !newest.entries.iter().any(quiet)
            && newest
                .entries
                .iter()
                .any(|e| e.words.ends_with("blocked: the ladder is too short"))
            && newest
                .entries
                .iter()
                .any(|e| e.words.ends_with("error: no oil")),
        "activity leaves out an agent working or idle and keeps it blocked or on an error",
    )?;
    ensure(
        newest
            .entries
            .iter()
            .find(|e| e.kind == "NoteWritten")
            .is_some_and(|e| e.words.contains("Lamp 59 checked")),
        "activity is newest first",
    )?;
    let cursor = newest.before.as_deref().and_then(|v| v.parse().ok());
    let older = block_on(store.timeline_before(twelve(), cursor, 48)).map_err(|e| e.to_string())?;
    ensure(
        older.entries.len() == newest.earlier
            && older.before.is_none()
            && !older.entries.iter().any(quiet),
        "the cursor returns the remaining activity, and earlier counts only what is shown",
    )?;
    block_on(store.decisions(twelve(), None)).map_err(|e| format!("decisions: {e}"))?;
    Ok(())
}

/// An issue's runs: the rows they are built from leave out an agent's state changes
/// that are not an end or an error, and give the stages the issue went through.
pub fn runs(harness: &mut dyn Harness) -> Result<(), String> {
    use temet_work_core::runs::{self, RunEnd};
    let store = harness.empty();
    let working = |doing: &str| Event::AgentChanged {
        agent: AgentId::new("author-1"),
        state: AgentState::Working {
            doing: doing.into(),
        },
        lost: false,
    };
    let mut events = batches();
    events.push(vec![
        working("Reading the bell"),
        working("Ringing the bell"),
        Event::AgentChanged {
            agent: AgentId::new("reviewer-1"),
            state: AgentState::Errored {
                line: "The tower is down".into(),
                limit: false,
            },
            lost: false,
        },
        Event::AgentChanged {
            agent: AgentId::new("reviewer-1"),
            state: AgentState::Ended,
            lost: false,
        },
    ]);
    let (batches, _) = made(events);
    let expected: Vec<_> = batches
        .iter()
        .flat_map(|b| {
            b.events
                .iter()
                .enumerate()
                .filter(|(n, (_, event))| {
                    b.stream_of(*n) == Stream::Issue(twelve()) && runs::is_read(event)
                })
                .map(|(_, (at, event))| (*at, event.clone()))
        })
        .collect();
    block_on(store.commit(batches)).map_err(|e| format!("a commit failed: {e}"))?;
    let rows = block_on(store.runs(twelve())).map_err(|e| format!("runs: {e}"))?;
    ensure(
        rows.iter().all(|h| runs::is_read(&h.event)),
        "the rows of runs hold an agent state change that is not an end or an error",
    )?;
    let changes = rows
        .iter()
        .filter(|h| matches!(h.event, Event::AgentChanged { .. }))
        .count();
    ensure(
        changes == 3,
        &format!("runs gave {changes} agent changes, not the 3 that end or err"),
    )?;
    let other = block_on(store.runs(IssueId::new("ankh", "99"))).map_err(|e| format!("{e}"))?;
    ensure(other.is_empty(), "runs of an unknown issue gave rows")?;
    let read: Vec<(u64, Event)> = rows.into_iter().map(|h| (h.at_ms, h.event)).collect();
    ensure(read == expected, "runs changed or omitted an event's data")?;
    ensure(
        runs::runs(&read) == runs::runs(&expected),
        "runs differ from the committed history",
    )?;
    let stages: Vec<Stage> = runs::runs(&read).iter().map(|s| s.stage).collect();
    ensure(
        stages
            == [
                Stage::Refining,
                Stage::Working,
                Stage::Fixing { round: 1 },
                Stage::InReview { round: 1 },
            ],
        &format!("the stages read were {stages:?}"),
    )?;
    let reviewer = runs::runs(&read)
        .into_iter()
        .flat_map(|s| s.runs)
        .find(|r| r.role == Some(Role::Reviewer))
        .map(|r| r.end);
    ensure(
        reviewer == Some(RunEnd::Finished),
        "the reviewer's run did not end with its verdict",
    )
}

/// The events of [`done_history`], then two experiments on the project: the
/// first running, with watch#12 in its variant arm and watch#13 in its control
/// arm; the second ended kept, with outcome decision 40 on done watch#12.
pub fn experimented() -> Vec<Vec<Event>> {
    use temet_work_core::experiment::{
        Arm, ArmResult, Better, Budget, Experiment, ExperimentRef, ExperimentResult, Judge,
        OPTIONS, Origin, State, Variant,
    };
    use temet_work_core::ids::{DecisionId, ExperimentId};
    use temet_work_core::model::{Cost, Decision, DecisionKind};
    let started = |id: u64| Event::ExperimentStarted {
        experiment: Box::new(Experiment {
            id: ExperimentId(id),
            project: ankh(),
            variant: Variant::Brief {
                role: Role::Author,
                text: "Lock the gate at dusk.".into(),
            },
            share: 50,
            judge: Judge {
                score: "rounds".into(),
                better: Better::Lower,
            },
            size: 5,
            budget: Budget::default(),
            origin: Origin::Person("Sam Vimes".into()),
            replay: Vec::new(),
            started_ms: 0,
            members: Vec::new(),
            spent_cents: 0,
            state: State::Running,
            result: None,
            decision: None,
            ended_ms: None,
        }),
    };
    let assigned = |id: u64, issue: IssueId, arm| Event::ExperimentAssigned {
        experiment: ExperimentId(id),
        issue,
        arm,
    };
    let second = ExperimentRef::Split(ExperimentId(2));
    let history: Vec<Event> = done_history(1_700_000_000_000)
        .into_iter()
        .map(|(_, e)| e)
        .collect();
    vec![
        history,
        vec![
            started(1),
            started(2),
            assigned(1, twelve(), Arm::Variant),
            assigned(1, IssueId::new("ankh", "13"), Arm::Control),
            assigned(2, twelve(), Arm::Variant),
        ],
        vec![
            Event::ExperimentEnded {
                experiment: ExperimentId(2),
                result: Box::new(ExperimentResult {
                    control: ArmResult::default(),
                    variant: ArmResult::default(),
                    difference: Some(800),
                    interval: Some((300, 1300)),
                    spent_cents: 120,
                    kept: true,
                    why: "fewer rounds at the gate".into(),
                }),
            },
            Event::DecisionMade {
                decision: Decision {
                    id: DecisionId(40),
                    issue: twelve(),
                    by: second.by(),
                    kind: DecisionKind::Experiment { experiment: second },
                    question: "whether experiment 2 keeps its variant".into(),
                    options: OPTIONS.iter().map(|o| (*o).to_string()).collect(),
                    chosen: 0,
                    reason: "fewer rounds at the gate".into(),
                    overturned_to: None,
                    overturn_reason: String::new(),
                    cost: Some(Cost::Low),
                    point: None,
                    outcome: None,
                    ran_as: None,
                },
            },
        ],
    ]
}

/// Experiments: a running one's members in both arms, an ended one's outcome
/// decision on a done issue, and the issue's first start on the wall clock all
/// load as they were committed, and again when the store is opened anew.
pub fn experiments(harness: &mut dyn Harness) -> Result<(), String> {
    use temet_work_core::experiment::{Arm, State};
    use temet_work_core::ids::{DecisionId, ExperimentId};
    let store = harness.empty();
    let (batches, world) = made(experimented());
    let running = &world.experiments[&ExperimentId(1)];
    ensure(
        running.state == State::Running
            && running.arm(Arm::Variant).count() == 1
            && running.arm(Arm::Control).count() == 1,
        "the running experiment has no member in each arm",
    )?;
    ensure(
        world.issues[&twelve()].stage == Stage::Done,
        "the experiments' issue is not done",
    )?;
    let start = world.issues[&twelve()].started_by.clone();
    ensure(
        start.as_ref().is_some_and(|s| s.at_ms != 0),
        "the issue's start has no wall-clock time",
    )?;
    block_on(store.commit(batches)).map_err(|e| format!("a commit failed: {e}"))?;
    let check = |store: &dyn Store| -> Result<(), String> {
        let got = loaded(store)?;
        ensure(
            got.experiments == world.experiments,
            &format!(
                "the experiments loaded are not those committed: {:?}",
                got.experiments
            ),
        )?;
        ensure(
            got.decisions.get(&DecisionId(40)) == world.decisions.get(&DecisionId(40)),
            "an experiment's decision on a done issue did not load as it was",
        )?;
        ensure(
            got.issues.get(&twelve()).map(|i| &i.started_by) == Some(&start),
            "the issue's start did not load with its wall-clock time",
        )
    };
    check(store.as_ref())?;
    drop(store);
    check(harness.again().as_ref())
}

/// A client's records and texts, kept with their bodies: read by key prefix, newest first, a page
/// at a time; a removed record gone; a text read back whole; and all of it the same when the store
/// is opened again. A store that replays its events, as the JSONL log does, does not run it.
pub fn records(harness: &mut dyn Harness) -> Result<(), String> {
    use serde_json::json;
    use temet_work_core::Command;
    use temet_work_core::records::{RECORDS_PAGE, Record};

    let store = harness.empty();
    let ankh = ProjectId::new("ankh");
    let mut host = Host::new(World::default(), Vec::new());
    host.handle(
        1_700_000_000_000,
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
    )?;
    let run = |host: &mut Host, command: Command| -> Result<(), String> {
        match host.record_command(1_700_000_001_000, None, &command) {
            Some(Ok(temet_work_core::Reply::Refused { why, .. })) => Err(why),
            Some(Ok(_)) => Ok(()),
            Some(Err(why)) => Err(why),
            None => Err("not a record command".into()),
        }
    };
    let set = |key: String, body: serde_json::Value, version: u64| Command::SetRecord {
        project: ankh.clone(),
        kind: "order".into(),
        key,
        body,
        version: Some(version),
    };
    for n in 0..RECORDS_PAGE + 2 {
        run(&mut host, set(format!("issues/{n}"), json!({"n": n}), 0))?;
    }
    run(
        &mut host,
        set("milestones".into(), json!({"m": ["Hogswatch"]}), 0),
    )?;
    run(
        &mut host,
        Command::SetRecord {
            project: ankh.clone(),
            kind: "tabs".into(),
            key: "issues/0".into(),
            body: json!({}),
            version: Some(0),
        },
    )?;
    let mut batches = vec![host.take_batch()];
    run(&mut host, set("issues/0".into(), json!({"n": "again"}), 1))?;
    run(
        &mut host,
        Command::RemoveRecord {
            project: ankh.clone(),
            kind: "order".into(),
            key: "issues/1".into(),
            version: Some(2),
        },
    )?;
    let words = "The lamp on Treacle Mine Road was lit at dusk. ".repeat(20_000);
    run(
        &mut host,
        Command::KeepText {
            project: ankh.clone(),
            key: "step/6/1/gathered".into(),
            text: words.clone(),
            version: Some(0),
        },
    )?;
    batches.push(host.take_batch());
    block_on(store.commit(batches)).map_err(|e| format!("a commit failed: {e}"))?;
    let mut bare = host.take_batch();
    let record = temet_work_core::records::record(host.world(), &ankh, "order", "issues/0")
        .cloned()
        .ok_or("issues/0 is not in the world")?;
    let text = host
        .world()
        .text_mark(&ankh, "step/6/1/gathered")
        .cloned()
        .ok_or("the text is not in the world")?;
    ensure(
        record.body.is_none() && text.text.is_none(),
        "the world holds a body or a text",
    )?;
    bare.changes.put.insert(
        ObjectKey::Record(ankh.clone(), "order".into(), "issues/0".into()),
        Object::Record(record),
    );
    bare.changes.put.insert(
        ObjectKey::Text(ankh.clone(), "step/6/1/gathered".into()),
        Object::Text(text),
    );
    block_on(store.commit(vec![bare])).map_err(|e| format!("a bare commit failed: {e}"))?;

    let check = |store: &dyn Store, when: &str| -> Result<(), String> {
        let read = |prefix: Option<&str>, after| {
            block_on(store.records(
                ankh.clone(),
                "order".into(),
                prefix.map(str::to_string),
                after,
            ))
            .map_err(|e| format!("records {when}: {e}"))
        };
        let first = read(Some("issues/"), None)?;
        ensure(
            first.records.len() == RECORDS_PAGE && first.next.is_some(),
            &format!("the first of a page and one more records is not a page {when}"),
        )?;
        ensure(
            first.records[0].key == "issues/0"
                && first.records[0].body == Some(json!({"n": "again"})),
            &format!("the newest write is not first, with its body, {when}"),
        )?;
        ensure(
            first
                .records
                .windows(2)
                .all(|w| w[0].version > w[1].version),
            &format!("the records are not newest write first {when}"),
        )?;
        ensure(
            first.records.iter().all(|r| {
                r.key.starts_with("issues/")
                    && r.kind == "order"
                    && r.key != "issues/1"
                    && r.body.is_some()
            }),
            &format!("a record of another prefix or kind, a removed one or no body {when}"),
        )?;
        let second = read(Some("issues/"), first.next)?;
        let keys: Vec<&str> = second.records.iter().map(|r| r.key.as_str()).collect();
        ensure(
            second.next.is_none() && keys == ["issues/2"],
            &format!("the second page is not the one record left, issues/2, {when}: {keys:?}"),
        )?;
        let all = read(None, None)?;
        ensure(
            all.records.iter().any(|r| r.key == "milestones"),
            &format!("a read with no prefix leaves a key out {when}"),
        )?;
        let text = block_on(store.text(ankh.clone(), "step/6/1/gathered".into()))
            .map_err(|e| format!("text {when}: {e}"))?;
        ensure(
            text.as_ref()
                .is_some_and(|t| t.version == 1 && t.text.as_deref() == Some(words.as_str())),
            &format!("the text is not read back whole {when}"),
        )?;
        let none = block_on(store.text(ankh.clone(), "nothing".into()))
            .map_err(|e| format!("text {when}: {e}"))?;
        ensure(none.is_none(), &format!("a text never kept is read {when}"))?;
        let world = loaded(store)?;
        ensure(
            world.records.values().all(|r: &Record| r.body.is_none())
                && world.texts.values().all(|t| t.text.is_none()),
            &format!("a loaded world holds a body or a text {when}"),
        )?;
        ensure(
            world.record_top(&ankh) == RECORDS_PAGE as u64 + 5
                && temet_work_core::records::record(&world, &ankh, "order", "issues/1").is_none()
                && world
                    .text_mark(&ankh, "step/6/1/gathered")
                    .map(|t| t.version)
                    == Some(1),
            &format!("the loaded world's records are not the ones written {when}"),
        )?;
        Ok(())
    };
    check(store.as_ref(), "after the commit")?;
    drop(store);
    let again = harness.again();
    check(again.as_ref(), "after the store is opened again")
}

/// The third run of a schedule that keeps two takes the oldest run away with its log and
/// report in one commit, and a commit that fails takes nothing away.
pub fn pruned(harness: &mut dyn Harness) -> Result<(), String> {
    use temet_work_core::records::Text;
    use temet_work_core::schedule::{Cause, Change, ResultOfRun};
    use temet_work_core::schedule_report::fake::{Bells, begin, changed, end};

    let store = harness.empty();
    let ankh = ankh();
    let mut host = Host::new(World::default(), vec![Box::new(Bells)]);
    host.handle(
        1,
        Event::ProjectAdded {
            project: ankh.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
    )?;
    let bell = "[[schedule]]\nname='bell'\non='closed'\nrun='ring'\nkeep=2\nreport_on='issue:12'";
    host.handle(
        1,
        Event::ProjectFileRead {
            project: ankh.clone(),
            commit: "abc123def4567890".into(),
            text: None,
            briefs: [(temet_work_core::flow::FILE.into(), bell.into())].into(),
        },
    )?;
    let mut runs = Vec::new();
    let mut last = Batch::default();
    for at in 2..=4 {
        let cause = Cause::Signal(format!("yard-{at}"));
        host.handle(at, changed(&ankh, "bell", Change::Triggered { cause }))?;
        let run = begin(&mut host, &ankh, "bell", at)?;
        let mut batch = host.take_batch();
        batch.changes.put.insert(
            ObjectKey::Text(ankh.clone(), run.log_key()),
            Object::Text(Text {
                project: ankh.clone(),
                key: run.log_key(),
                version: 1,
                at_ms: at,
                text: Some(format!("{at} lamps")),
            }),
        );
        block_on(store.commit(vec![batch])).map_err(|e| format!("a commit failed: {e}"))?;
        runs.push(end(&mut host, run, ResultOfRun::Passed, at)?);
        last = host.take_batch();
        if at < 4 {
            block_on(store.commit(vec![std::mem::take(&mut last)]))
                .map_err(|e| format!("a commit failed: {e}"))?;
        }
    }
    let kept = |store: &dyn Store| -> Result<Vec<(bool, bool, bool)>, String> {
        let world = loaded(store)?;
        let text = |key| {
            block_on(store.text(ankh.clone(), key))
                .map(|t| t.is_some())
                .map_err(|e| format!("a text: {e}"))
        };
        let ended = |r: &temet_work_core::schedule_run::Execution| {
            let row = world.schedule_runs.get(&r.key());
            Ok((
                row.is_some_and(|row| row.result.is_some()),
                text(r.log_key())?,
                text(r.report_key())?,
            ))
        };
        runs.iter().map(ended).collect()
    };
    let (whole, running, gone) = (
        (true, true, true),
        (false, true, false),
        (false, false, false),
    );
    harness.fail_next();
    ensure(
        block_on(store.commit(vec![last.clone()])).is_err(),
        "a commit the harness made fail returned Ok",
    )?;
    ensure(
        kept(store.as_ref())? == [whole, whole, running],
        "a commit that failed took a run, a log or a report away",
    )?;
    block_on(store.commit(vec![last])).map_err(|e| format!("a commit failed: {e}"))?;
    drop(store);
    let again = harness.again();
    ensure(
        kept(again.as_ref())? == [gone, whole, whole],
        "the oldest of three runs is not gone with its log and report",
    )?;
    let world = loaded(again.as_ref())?;
    ensure(
        world.schedule_reports == host.world().schedule_reports
            && world.schedule_reports.len() == 1
            && world.schedule_queues == host.world().schedule_queues,
        "the schedule's comment and queue are not read back as they were",
    )
}

/// A project's eval cases read back through `cases` and `case` with their issue's plan,
/// rounds, rulings and notes; a load restores each case's state and slot; a diff or text
/// put alone keeps the other; and all of it holds when the store is opened again.
pub fn cases(harness: &mut dyn Harness) -> Result<(), String> {
    use temet_work_core::cases::{Case, CaseBody, CaseProject, CaseState};
    use temet_work_core::ids::DecisionId;
    use temet_work_core::model::{Decision, DecisionKind};
    use temet_work_core::records::Text;

    let store = harness.empty();
    let from_ms = 1_700_000_000_000;
    let (history, _) = crate::history::import_batches(&done_history(from_ms), Default::default());
    block_on(store.import(history)).map_err(|e| format!("an import failed: {e}"))?;

    let ankh = ankh();
    let sto_lat = MachineId::new("sto-lat");
    let diff = "+ the bell in the Tower of Art rings at dusk\n".repeat(1_000);
    let text = "Find who rang the bell on Treacle Mine Road.";
    let canary_text = "The issue as it stood when the work began.";
    let case_of = |key: &str| Case::listed(&ankh, key, Some("57".into()), from_ms);
    let found = Case {
        state: CaseState::Found,
        slot: Some(sto_lat.clone()),
        base: Some("abc".into()),
        head: Some("def".into()),
        tests: vec!["tests/bell.rs".into()],
        ..case_of("12")
    };
    let canary = Case {
        canary_of: Some("12".into()),
        text_key: Some("case/12/text".into()),
        ..case_of("canary-1")
    };
    let body = |diff: Option<&str>, text: Option<&str>| {
        Object::CaseBody(CaseBody {
            diff: diff.map(str::to_string),
            text: text.map(str::to_string),
        })
    };
    let note = |n: u64, stage: &str| Note {
        id: format!("6f1c1b9e-0000-4000-8000-00000000000{n}"),
        issue: twelve(),
        kind: NoteKind::Finding,
        by: Some(AgentId::new("reviewer-1")),
        stage: Some(stage.into()),
        round: Some(1),
        step: None,
        session: None,
        heads: Default::default(),
        replaces: None,
        at: 900 + n,
        at_ms: from_ms,
        text: format!("note {n} from {stage}"),
    };
    let decision = |id: u64, kind: DecisionKind| Decision {
        id: DecisionId(id),
        issue: twelve(),
        by: AgentId::new("arbiter-1"),
        kind,
        question: "merge?".into(),
        options: vec!["merge".into(), "fix first".into()],
        chosen: 0,
        reason: "the bell is found".into(),
        overturned_to: None,
        overturn_reason: String::new(),
        cost: None,
        point: None,
        outcome: None,
        ran_as: None,
    };
    let review_note = note(1, "review");
    let ruling = decision(901, DecisionKind::Ruling { approve: true });
    let mut first = Batch::default();
    let put = &mut first.changes.put;
    put.insert(
        ObjectKey::CaseProject(ankh.clone()),
        Object::CaseProject(CaseProject {
            pass: 1,
            listed_ms: Some(from_ms),
            since_ms: None,
        }),
    );
    put.insert(
        ObjectKey::Case(ankh.clone(), "12".into()),
        Object::Case(found.clone()),
    );
    put.insert(
        ObjectKey::CaseBody(ankh.clone(), "12".into()),
        body(Some(&diff), None),
    );
    put.insert(
        ObjectKey::Case(ankh.clone(), "canary-1".into()),
        Object::Case(canary.clone()),
    );
    put.insert(
        ObjectKey::Text(ankh.clone(), "case/12/text".into()),
        Object::Text(Text {
            project: ankh.clone(),
            key: "case/12/text".into(),
            version: 1,
            at_ms: from_ms,
            text: Some(canary_text.into()),
        }),
    );
    put.insert(
        ObjectKey::CaseBody(ankh.clone(), "13".into()),
        body(None, Some("thirteen")),
    );
    put.insert(
        ObjectKey::Note(review_note.id.clone()),
        Object::Note(review_note.clone()),
    );
    let other = note(2, "implement");
    put.insert(ObjectKey::Note(other.id.clone()), Object::Note(other));
    put.insert(
        ObjectKey::Decision(ruling.id),
        Object::Decision(ruling.clone()),
    );
    let choice = decision(902, DecisionKind::Choice);
    put.insert(ObjectKey::Decision(choice.id), Object::Decision(choice));
    block_on(store.commit(vec![first])).map_err(|e| format!("a commit failed: {e}"))?;

    let mut second = Batch::default();
    let put = &mut second.changes.put;
    put.insert(
        ObjectKey::CaseBody(ankh.clone(), "12".into()),
        body(None, Some(text)),
    );
    put.insert(
        ObjectKey::Case(ankh.clone(), "13".into()),
        Object::Case(case_of("13")),
    );
    put.insert(
        ObjectKey::CaseBody(ankh.clone(), "13".into()),
        body(Some("thirteen's diff"), None),
    );
    put.insert(
        ObjectKey::Case(ankh.clone(), "14".into()),
        Object::Case(case_of("14")),
    );
    put.insert(
        ObjectKey::CaseBody(ankh.clone(), "14".into()),
        body(Some("fourteen's diff"), None),
    );
    let mut third = Batch::default();
    third.changes.put.insert(
        ObjectKey::CaseBody(ankh.clone(), "14".into()),
        body(None, Some("fourteen")),
    );
    block_on(store.commit(vec![second, third]))
        .map_err(|e| format!("a second commit failed: {e}"))?;

    let check = |store: &dyn Store, when: &str| -> Result<(), String> {
        let rows = block_on(store.cases(ankh.clone())).map_err(|e| format!("cases {when}: {e}"))?;
        let seen: Vec<(&str, bool, bool, bool)> = rows
            .iter()
            .map(|r| (r.case.key.as_str(), r.has_diff, r.has_text, r.review))
            .collect();
        ensure(
            seen == [
                ("12", true, true, true),
                ("13", true, true, false),
                ("14", true, true, false),
                ("canary-1", false, true, true),
            ],
            &format!("the cases read back {when} as {seen:?}"),
        )?;
        ensure(
            rows[0].case == found,
            &format!("case 12 is not read back as put {when}"),
        )?;
        let none = block_on(store.cases(ProjectId::new("lancre")))
            .map_err(|e| format!("cases {when}: {e}"))?;
        ensure(
            none.is_empty(),
            &format!("another project's cases read {when}"),
        )?;

        let whole = block_on(store.case(ankh.clone(), "12".into()))
            .map_err(|e| format!("case {when}: {e}"))?
            .ok_or_else(|| format!("case 12 is not read {when}"))?;
        ensure(
            whole.case == found
                && whole.diff.as_deref() == Some(diff.as_str())
                && whole.text.as_deref() == Some(text),
            &format!("case 12 is not read whole with its diff and later text {when}"),
        )?;
        ensure(
            whole.plan.is_some()
                && whole.rounds.len() == 1
                && whole.rounds[0].points == ["say which tower rang it"],
            &format!("case 12's done issue's plan and round are not read {when}"),
        )?;
        ensure(
            whole.rulings == [ruling.clone()] && whole.notes == [review_note.clone()],
            &format!(
                "case 12's rulings and review notes {when}: {:?} {:?}",
                whole.rulings, whole.notes
            ),
        )?;
        let copy = block_on(store.case(ankh.clone(), "canary-1".into()))
            .map_err(|e| format!("case {when}: {e}"))?
            .ok_or_else(|| format!("the canary is not read {when}"))?;
        ensure(
            copy.diff.is_none()
                && copy.text.as_deref() == Some(canary_text)
                && copy.plan.is_some()
                && copy.notes == [review_note.clone()],
            &format!("the canary is not read with its text and its source's issue {when}"),
        )?;
        let fourteen = block_on(store.case(ankh.clone(), "14".into()))
            .map_err(|e| format!("case {when}: {e}"))?
            .ok_or_else(|| format!("case 14 is not read {when}"))?;
        ensure(
            fourteen.diff.as_deref() == Some("fourteen's diff")
                && fourteen.text.as_deref() == Some("fourteen")
                && fourteen.plan.is_none()
                && fourteen.rounds.is_empty(),
            &format!("case 14's diff and text, put in one commit, are not both kept {when}"),
        )?;
        let missing = block_on(store.case(ankh.clone(), "99".into()))
            .map_err(|e| format!("case {when}: {e}"))?;
        ensure(
            missing.is_none(),
            &format!("a case never kept is read {when}"),
        )?;

        let world = loaded(store)?;
        let twelve_case = world.cases.get(&(ankh.clone(), "12".into()));
        ensure(
            twelve_case
                .is_some_and(|c| c.state == CaseState::Found && c.slot == Some(sto_lat.clone()))
                && world.cases.len() == 4
                && world.case_projects.get(&ankh).map(|p| p.pass) == Some(1),
            &format!("the loaded world's cases are not the ones written {when}"),
        )?;
        Ok(())
    };
    check(store.as_ref(), "after the commits")?;
    drop(store);
    let again = harness.again();
    check(again.as_ref(), "after the store is opened again")
}

/// The events of [`batches`], then the agents ending, a write failing and the
/// issue closed in its tracker, a second apart from `from_ms`: a done issue
/// with a plan, a review round and its agents' state changes.
pub fn done_history(from_ms: u64) -> Vec<(u64, Event)> {
    let ended = |agent: &str| Event::AgentChanged {
        agent: AgentId::new(agent),
        state: AgentState::Ended,
        lost: false,
    };
    let mut all: Vec<Event> = batches().into_iter().flatten().collect();
    all.extend([
        ended("author-1"),
        ended("reviewer-1"),
        Event::WriteAsked {
            id: "clacks-1".into(),
            repo: "ankh-morpork/watch".into(),
            write: temet_work_core::write::Write::Labels {
                issue: 12,
                labels: vec!["area: watch".into()],
            },
        },
        Event::WriteFailed {
            id: "clacks-1".into(),
            repo: "ankh-morpork/watch".into(),
            kind: "refused".into(),
            why: "the tower is down".into(),
            status: Some(503),
        },
        Event::IssueSynced {
            labels: None,
            issue: twelve(),
            title: "Find who rang the bell".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: true,
        },
    ]);
    all.into_iter()
        .enumerate()
        .map(|(n, e)| (from_ms + 1_000 * n as u64, e))
        .collect()
}

/// An older history moved in whole, checked against its events, read an
/// issue at a time, and pruned.
pub fn history(harness: &mut dyn Harness) -> Result<(), String> {
    let store = harness.empty();
    let from_ms = 1_700_000_000_000;
    use temet_work_core::repository_change::{Change, Detail, Kind, PAGE, Source};
    let mut events = done_history(from_ms);
    let at_ms = events.last().expect("history").0 + 1;
    for n in 0..=PAGE + 1 {
        let number = n.to_string();
        let project = if n == 1 {
            ProjectId::new("morpork")
        } else {
            ankh()
        };
        let detail = if n == PAGE + 1 {
            Detail::Merged {
                number,
                branch: Some("release/4".into()),
            }
        } else {
            Detail::PullOpened { number }
        };
        let change = Change {
            project,
            id: format!("delivery-{n}"),
            at_ms,
            source: Source::Channel,
            detail,
        };
        events.push((
            at_ms,
            Event::RepositoryChanged {
                change: Box::new(change),
            },
        ));
    }
    let last_ms = events.last().map_or(from_ms, |(t, _)| *t);
    let (batches, world) = crate::history::import_batches(&events, Default::default());
    ensure(
        world.issues[&twelve()].stage == Stage::Done,
        "the history's issue is not done",
    )?;
    block_on(store.import(batches.clone())).map_err(|e| format!("an import failed: {e}"))?;
    ensure(
        block_on(store.import(batches)).is_err(),
        "a second import into a store that holds events was not refused",
    )?;
    let whole = block_on(crate::contract::whole(store.as_ref()))
        .map_err(|e| format!("a load failed: {e}"))?;
    ensure(
        World::from_loaded(whole, Default::default()) == world,
        "the imported store does not hold the world its events replay to",
    )?;
    let page = |after: Option<&str>, kind| {
        block_on(store.repository_changes(ankh(), after.map(str::to_owned), kind))
            .map_err(|e| format!("a changes read failed: {e}"))
    };
    let first = page(None, None)?;
    let cursor = format!("delivery-{PAGE}");
    ensure(
        first.changes.len() == PAGE
            && first.changes[0].id == "delivery-0"
            && first.changes[1].id == "delivery-2"
            && first.next.as_deref() == Some(&cursor),
        "a changes page crossed projects or lost commit order",
    )?;
    let last = page(first.next.as_deref(), Some(Kind::Merged))?;
    ensure(
        last.changes.len() == 1
            && last.changes[0].id == format!("delivery-{}", PAGE + 1)
            && last.next.is_none()
            && page(Some(&last.changes[0].id), None)?.changes.is_empty(),
        "a kind filter lost its cursor or repeated a change",
    )?;
    let recent = |kind, limit| {
        block_on(store.recent_changes(ankh(), kind, limit))
            .map_err(|e| format!("a recent changes read failed: {e}"))
    };
    let newest: Vec<String> = recent(Kind::PullOpened, PAGE)?
        .into_iter()
        .map(|change| change.id)
        .collect();
    let wanted: Vec<String> = (2..=PAGE)
        .rev()
        .chain([0])
        .map(|n| format!("delivery-{n}"))
        .collect();
    ensure(
        newest == wanted && recent(Kind::PullOpened, 2)?.len() == 2,
        "recent changes crossed projects, passed their limit or were not newest first",
    )?;
    ensure(
        recent(Kind::Merged, 2)? == last.changes && recent(Kind::Closed, 2)?.is_empty(),
        "recent changes crossed kinds or lost a field",
    )?;
    ensure(
        page(Some("delivery-1"), None).is_err(),
        "another project's cursor was accepted",
    )?;
    let started = loaded(store.as_ref())?;
    ensure(
        temet_work_core::text::text(&started, &Default::default())
            == temet_work_core::text::text(&world, &Default::default()),
        "the loaded world's status is not the whole world's",
    )?;
    let one = block_on(store.issue(twelve())).map_err(|e| format!("an issue read failed: {e}"))?;
    let keys: Vec<ObjectKey> = one
        .objects
        .keys()
        .filter(|k| !matches!(k, ObjectKey::Agent(_) | ObjectKey::Decision(_)))
        .cloned()
        .collect();
    ensure(
        keys == [
            ObjectKey::Issue(twelve()),
            ObjectKey::Plan(twelve()),
            ObjectKey::Round(twelve(), 0),
        ] && one.objects.keys().any(|k| matches!(k, ObjectKey::Agent(_))),
        &format!("an issue read gave {keys:?}"),
    )?;
    let none = block_on(store.issue(IssueId::new("ankh", "99")))
        .map_err(|e| format!("an issue read failed: {e}"))?;
    ensure(none.objects.is_empty(), "an unknown issue read gave rows")?;
    let checked = block_on(crate::history::verify(store.as_ref(), Default::default()))
        .map_err(|e| format!("a verify failed: {e}"))?;
    ensure(
        checked.agrees() && checked.retained.is_empty() && checked.events == events.len(),
        &format!("verify after an import found {checked:?}"),
    )?;
    let soon = crate::contract::Retention::days(last_ms + crate::contract::DAY_MS, 30, 30);
    let kept = block_on(store.prune(soon)).map_err(|e| format!("a prune failed: {e}"))?;
    ensure(
        kept == crate::contract::Pruned::default(),
        &format!("a prune inside the windows let go of {kept:?}"),
    )?;
    let later = crate::contract::Retention::days(last_ms + 31 * crate::contract::DAY_MS, 30, 30);
    let gone = block_on(store.prune(later)).map_err(|e| format!("a prune failed: {e}"))?;
    if harness.keeps_everything() {
        return ensure(
            gone == crate::contract::Pruned::default(),
            "a store that keeps everything let something go",
        );
    }
    ensure(
        gone.agent_changes == 3 && gone.writes == 1,
        &format!("a prune past the windows let go of {gone:?}"),
    )?;
    let after = loaded(store.as_ref())?;
    ensure(after.writes.is_empty(), "a pruned write is still loaded")?;
    ensure(
        after.steps == world.steps
            && after.runs_of(&twelve()) == world.runs_of(&twelve())
            && [1, 4].iter().all(|n| {
                after
                    .steps
                    .get(&(twelve(), *n))
                    .is_some_and(|s| s.ended_ms.is_some() && !s.is_open())
            }),
        "pruning changed saved steps or lost agent ends from runs",
    )?;
    ensure(
        temet_work_core::text::text(&after, &Default::default())
            == temet_work_core::text::text(&started, &Default::default()),
        "the status after a prune is not the one before it",
    )?;
    let checked = block_on(crate::history::verify(store.as_ref(), Default::default()))
        .map_err(|e| format!("a verify failed: {e}"))?;
    let retained_steps: Vec<_> = checked
        .retained
        .iter()
        .filter(|s| s.starts_with("Step("))
        .cloned()
        .collect();
    ensure(
        checked.agrees()
            && checked.pruned.len() == 1
            && retained_steps == [1, 4].map(|n| format!("{:?}", ObjectKey::Step(twelve(), n))),
        &format!("verify after a prune found {checked:?}"),
    )?;

    let mut wrong_stage = after.steps[&(twelve(), 1)].clone();
    wrong_stage.stage = "review".into();
    let mut wrong_end = after.steps[&(twelve(), 4)].clone();
    wrong_end.result = Some(temet_work_core::model::StepResult::Replaced(AgentId::new(
        "carrot",
    )));
    let mut changed = Batch::default();
    for step in [wrong_stage, wrong_end] {
        changed
            .changes
            .put
            .insert(ObjectKey::Step(twelve(), step.step), Object::Step(step));
    }
    let ahead = Object::Applied(events.len() as u64 + 1);
    changed.changes.put.insert(ObjectKey::Applied, ahead);
    block_on(store.commit(vec![changed])).map_err(|e| format!("a step write failed: {e}"))?;
    let checked = block_on(crate::history::verify(store.as_ref(), Default::default()))
        .map_err(|e| format!("a verify failed: {e}"))?;
    ensure(
        checked.differs.first().is_some_and(|d| d == "Applied")
            && checked.differs[1..] == retained_steps,
        &format!(
            "verify missed a count past every event, a wrong stage or an impossible agent end: \
             {checked:?}"
        ),
    )?;

    let key = ObjectKey::Round(twelve(), 0);
    let round = &world.issues[&twelve()].reviews[0];
    ensure(
        round.heads.get(&ankh()).is_some_and(|r| r.head == "f00d"),
        "a replayed round does not name the commit it judged",
    )?;
    let mut older = round.clone();
    older.heads.clear();
    let mut edited = older.clone();
    edited.points[0].push_str(", and when");
    let mut moved = round.clone();
    moved.heads.get_mut(&ankh()).expect("a head").head = "beef".into();
    let all = events.len() as u64;
    for (case, stored, agrees, count) in [
        ("without its commits", older, true, all - 1),
        (
            "without its commits, with another point",
            edited,
            false,
            all - gone.agent_changes,
        ),
        ("with another commit", moved, false, all + 1),
    ] {
        let mut changed = Batch::default();
        changed.changes.put.extend([
            (key.clone(), Object::Round(stored)),
            (ObjectKey::Applied, Object::Applied(count)),
            (ObjectKey::AsOf, Object::AsOf(Some(last_ms + 1))),
        ]);
        block_on(store.commit(vec![changed])).map_err(|e| format!("a round {case}: {e}"))?;
        let checked = block_on(crate::history::verify(store.as_ref(), Default::default()))
            .map_err(|e| format!("a verify failed: {e}"))?;
        ensure(
            checked.differs.contains(&format!("{key:?}")) != agrees
                && ["Applied", "AsOf"]
                    .iter()
                    .all(|k| checked.differs.iter().any(|d| d == k)),
            &format!(
                "verify of a round stored {case}, with the count {count} of {all} and a time no \
                 event has, found {checked:?}"
            ),
        )?;
    }
    Ok(())
}

/// Every event after `after`, of `kinds`, read a page of `limit` at a time.
fn all_after(
    store: &dyn Store,
    mut after: Cursor,
    kinds: &[&str],
    limit: usize,
) -> Result<Vec<Followed>, String> {
    let kinds: Vec<String> = kinds.iter().map(|k| k.to_string()).collect();
    let mut out = Vec::new();
    loop {
        let page = block_on(store.events_after(after, kinds.clone(), limit))
            .map_err(|e| format!("a read of events failed: {e}"))?;
        ensure(
            page.events.len() <= limit,
            "a page held more than its limit",
        )?;
        if page.events.is_empty() {
            ensure(!page.more, "an empty page says more follow")?;
            return Ok(out);
        }
        ensure(page.next > after, "a page's next cursor did not move on")?;
        after = page.next;
        out.extend(page.events);
    }
}

/// The reads of kept events, on a store that holds every batch of
/// [`batches`].
fn reads(store: &dyn Store, events: Vec<Vec<Event>>) -> Result<(), String> {
    let (made, _) = made(events);
    let want: Vec<(u64, Event, Stream)> = made
        .iter()
        .flat_map(|b| {
            b.events
                .iter()
                .enumerate()
                .map(|(n, (at, e))| (*at, e.clone(), b.stream_of(n)))
        })
        .collect();
    let until = Instant::now() + Duration::from_secs(2);
    let mut got = all_after(store, Cursor::default(), &[], 2)?;
    while got.len() < want.len() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
        got = all_after(store, Cursor::default(), &[], 2)?;
    }
    let as_read: Vec<(u64, Event, Stream)> = got
        .iter()
        .map(|f| (f.at_ms, f.event.clone(), f.stream.clone()))
        .collect();
    ensure(
        as_read == want,
        "the events read back, two to a page, are not those committed, in order, with their streams",
    )?;
    let mut seqs: std::collections::BTreeMap<Stream, u64> = Default::default();
    for f in &got {
        let last = seqs.entry(f.stream.clone()).or_default();
        ensure(
            f.seq == *last + 1,
            "a stream's events are not numbered 1, 2, 3 with no gap",
        )?;
        *last = f.seq;
    }
    let kinds = ["PlanWritten", "ReviewFinished"];
    let some = all_after(store, Cursor::default(), &kinds, 100)?;
    let picked: Vec<&Event> = some.iter().map(|f| &f.event).collect();
    let wanted: Vec<&Event> = want
        .iter()
        .map(|(_, e, _)| e)
        .filter(|e| kinds.contains(&e.kind()))
        .collect();
    ensure(
        picked == wanted,
        "a read of some kinds did not give exactly the events of those kinds",
    )?;
    let end = got.last().map(|f| f.cursor).unwrap_or_default();
    ensure(
        all_after(store, end, &[], 10)?.is_empty(),
        "a read after the last event gave something",
    )
}

/// Polls `a` and `b` together on this thread until both are done, so two
/// daemons' calls run at the same moment.
fn both<A, B>(mut a: Call<'_, A>, mut b: Call<'_, B>) -> (A, B) {
    let mut ra = None;
    let mut rb = None;
    block_on(std::future::poll_fn(|cx| {
        if ra.is_none()
            && let Poll::Ready(v) = a.as_mut().poll(cx)
        {
            ra = Some(v);
        }
        if rb.is_none()
            && let Poll::Ready(v) = b.as_mut().poll(cx)
        {
            rb = Some(v);
        }
        if ra.is_some() && rb.is_some() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }));
    (ra.expect("a is done"), rb.expect("b is done"))
}

/// Claims and following, on a store two daemons share. A store that no
/// second daemon opens ([`Harness::second`]) has none of it to keep.
pub fn shared(harness: &mut dyn Harness) -> Result<(), String> {
    let a = harness.empty();
    let Some(b) = harness.second() else {
        return Ok(());
    };
    let project = Stream::Project(ankh());
    let events = batches();
    let first = |e: &Event| e.clone();
    let setup: Vec<Event> = events[0].iter().map(first).collect();
    let channel = Event::ChannelChanged {
        project: ankh(),
        channel: Channel::Off,
    };
    let (made_a, _) = made(vec![setup.clone(), vec![channel]]);
    let (setup_batch, later) = (made_a[0].clone(), made_a[1].clone());

    let mine = block_on(a.claim(project.clone()))
        .map_err(|e| format!("a claim failed: {e}"))?
        .ok_or("a free claim was not granted")?;
    ensure(
        block_on(b.claim(project.clone()))
            .map_err(|e| format!("a claim failed: {e}"))?
            .is_none(),
        "a claim another daemon holds was granted",
    )?;
    block_on(a.commit(vec![setup_batch]))
        .map_err(|e| format!("a commit under a held claim failed: {e}"))?;
    let origin = Stream::Origin("vimes".into());
    let (told, _) = made(vec![vec![clacks_down()]]);
    block_on(a.claim(origin.clone()))
        .map_err(|e| format!("a claim failed: {e}"))?
        .ok_or("a daemon was not granted its own origin")?;
    match block_on(b.commit(told.clone())) {
        Ok(()) => return Err("a commit on another daemon's origin was kept".into()),
        Err(e) => ensure(
            e.0.contains(&origin.to_string()),
            &format!("the refusal does not name the origin: {e}"),
        )?,
    }
    block_on(a.commit(told)).map_err(|e| format!("a commit on its own origin failed: {e}"))?;
    let kept = loaded(a.as_ref())?;
    ensure(
        kept.notices.get(&origin).map(|o| (o.begun, o.live.len())) == Some((1, 1)),
        "the notice and its owner's count are not kept together",
    )?;

    harness.expire(&project);
    ensure(
        block_on(b.claim(project.clone()))
            .map_err(|e| format!("a claim failed: {e}"))?
            .is_none(),
        "a lapsed claim was granted as a free one",
    )?;
    let listed = block_on(b.claims()).map_err(|e| format!("the claims listing failed: {e}"))?;
    let seen = listed
        .held
        .iter()
        .find(|h| h.claim.on == project)
        .ok_or("the claims listing left out a held claim")?;
    ensure(
        seen.claim.until_ms <= listed.now_ms && seen.claim.epoch == mine.epoch,
        &format!(
            "the listing does not show the lapsed claim as it is: {seen:?} at {}",
            listed.now_ms
        ),
    )?;
    let other = Claim {
        epoch: seen.claim.epoch + 1,
        ..seen.claim.clone()
    };
    ensure(
        block_on(b.take_over(other))
            .map_err(|e| format!("a takeover failed: {e}"))?
            .is_none(),
        "a takeover of a claim not as seen was granted",
    )?;
    let theirs = block_on(b.take_over(seen.claim.clone()))
        .map_err(|e| format!("a takeover failed: {e}"))?
        .ok_or("a lapsed claim was not taken over")?;
    ensure(
        theirs.epoch > mine.epoch,
        "a claim taken over kept its epoch",
    )?;
    match block_on(a.commit(vec![later])) {
        Ok(()) => return Err("a commit under a claim taken over was kept".into()),
        Err(e) => ensure(
            e.0.contains(&project.to_string()),
            &format!("the refusal does not name the claim: {e}"),
        )?,
    }
    ensure(
        loaded(a.as_ref())? == kept,
        "a refused commit changed what is kept",
    )?;
    let still = block_on(a.renew()).map_err(|e| format!("a renewal failed: {e}"))?;
    ensure(
        still.iter().all(|c| c.on != project),
        "a renewal kept a claim another daemon took over",
    )?;
    ensure(
        block_on(b.renew())
            .map_err(|e| format!("a renewal failed: {e}"))?
            .iter()
            .any(|c| c.on == project),
        "a renewal lost a claim its daemon holds",
    )?;

    let post = Stream::Project(ProjectId::new("post"));
    let given = block_on(b.claim(post.clone()))
        .map_err(|e| format!("a claim failed: {e}"))?
        .ok_or("a free claim was not granted")?;
    block_on(b.release(vec![post.clone()])).map_err(|e| format!("a release failed: {e}"))?;
    let listed = block_on(a.claims()).map_err(|e| format!("the claims listing failed: {e}"))?;
    let seen = listed
        .held
        .iter()
        .find(|h| h.claim.on == post)
        .ok_or("the claims listing left out a released claim")?;
    ensure(
        seen.claim.until_ms <= listed.now_ms && seen.claim.epoch == given.epoch,
        &format!("a released claim is not listed as lapsed: {seen:?}"),
    )?;
    ensure(
        block_on(b.renew())
            .map_err(|e| format!("a renewal failed: {e}"))?
            .iter()
            .all(|c| c.on != post),
        "a renewal brought a released claim back",
    )?;
    ensure(
        block_on(a.claim(post.clone()))
            .map_err(|e| format!("a claim failed: {e}"))?
            .is_none(),
        "a released claim was granted as a free one",
    )?;
    block_on(a.take_over(seen.claim.clone()))
        .map_err(|e| format!("a takeover failed: {e}"))?
        .ok_or("a released claim was not taken over")?;

    let twelve = Stream::Issue(twelve());
    let no_folder: Vec<Event> = setup
        .into_iter()
        .filter(|e| !matches!(e, Event::FolderAdded { .. }))
        .collect();
    let (made_b, world) = made(vec![no_folder, events[1].clone(), events[2][..2].to_vec()]);
    ensure(
        world.issues.get(&self::twelve()).map(|i| i.stage) == Some(Stage::Ready),
        &format!(
            "the contract's issue is not ready after its plan: {:?}",
            world.issues.get(&self::twelve()).map(|i| i.stage)
        ),
    )?;
    let events_before = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?.len();
    match block_on(b.commit(made_b[1..].to_vec())) {
        Ok(()) => return Err("a commit that expected a stream behind where it is was kept".into()),
        Err(e) => ensure(
            e.0.contains(&project.to_string()) && e.0.contains("stale"),
            &format!("the refusal does not name the stale stream: {e}"),
        )?,
    }
    let events_after = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?.len();
    let reloaded = loaded(b.as_ref())?;
    ensure(
        events_after == events_before && reloaded == kept,
        "a stale commit kept something",
    )?;
    block_on(b.commit(made_b[1..].to_vec()))
        .map_err(|e| format!("a commit after a load failed: {e}"))?;
    let started = Instant::now();
    let (x, y) = both(a.claim_next(vec![ankh()]), b.claim_next(vec![ankh()]));
    let (x, y) = (
        x.map_err(|e| format!("claim_next failed: {e}"))?,
        y.map_err(|e| format!("claim_next failed: {e}"))?,
    );
    ensure(
        started.elapsed() < Duration::from_secs(2),
        "two daemons claiming at once waited on each other",
    )?;
    let (holder, other) = match (&x, &y) {
        (Some(_), None) => (&a, &b),
        _ => (&b, &a),
    };
    let got: Vec<_> = x.into_iter().chain(y).collect();
    ensure(
        got.len() == 1 && got[0].on == twelve,
        "two daemons claiming the one ready issue did not end with one of them holding it",
    )?;
    ensure(
        block_on(a.claim_next(vec![ankh()]))
            .map_err(|e| format!("claim_next failed: {e}"))?
            .is_none(),
        "an issue another daemon holds was claimed again",
    )?;

    let end = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?
        .last()
        .map(|f| f.cursor)
        .unwrap_or_default();
    let told = Event::Told {
        issue: self::twelve(),
        upto: 0,
    };
    let (mut made_c, _) = made(vec![vec![told.clone()]]);
    let issue_seq = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?
        .iter()
        .filter(|f| f.stream == twelve)
        .map(|f| f.seq)
        .max()
        .unwrap_or_default();
    made_c[0].applied.insert(twelve.clone(), issue_seq);
    match block_on(other.commit(made_c.clone())) {
        Ok(()) => return Err("a commit on an issue another daemon holds was kept".into()),
        Err(e) => ensure(
            e.0.contains(&twelve.to_string()),
            &format!("the refusal does not name the stream: {e}"),
        )?,
    }
    let mut follower = b
        .follow(end, vec!["Told".into()])
        .map_err(|e| format!("a follow failed: {e}"))?;
    let (page, kept) = both(follower.next(), holder.commit(made_c));
    kept.map_err(|e| format!("a commit failed: {e}"))?;
    let page = page.map_err(|e| format!("a follower failed: {e}"))?;
    ensure(
        page.events.len() == 1 && page.events[0].event == told && page.events[0].stream == twelve,
        "the follower did not hear the one event of its kind committed while it waited",
    )?;

    let all = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?;
    let names: std::collections::BTreeSet<&str> = all.iter().map(|f| f.daemon.as_str()).collect();
    ensure(
        names.len() == 2 && !names.contains(""),
        &format!("the events do not name the two daemons that committed them: {names:?}"),
    )?;

    let transitions = vec![temet_work_core::follow::CommandProgress::pending(
        "carrot-1".into(),
    )];
    block_on(holder.notify_progress(transitions.clone()))
        .map_err(|e| format!("progress relay failed: {e}"))?;
    let notice =
        block_on(follower.next_update()).map_err(|e| format!("following progress: {e}"))?;
    ensure(
        matches!(notice, crate::contract::Update::Progress { origin, transitions: got }
        if origin == holder.daemon() && got == transitions),
        "the notice lost its origin or transitions",
    )?;
    drop(follower);

    let end = page.next;
    if harness.write_unread(&twelve, "Boiled") {
        let page = block_on(b.events_after(end, Vec::new(), 1_000))
            .map_err(|e| format!("a read failed: {e}"))?;
        ensure(
            page.events.is_empty()
                && page.next == end
                && page
                    .unread
                    .as_ref()
                    .is_some_and(|u| u.kind == "Boiled" && u.stream == twelve),
            &format!("a reader passed an event it cannot read: {page:?}"),
        )?;
    }

    let fact = |key: &str, body: Option<&str>| temet_work_core::Fact {
        kind: "tracker github".into(),
        key: format!("https://api.example.com/repos/ankh-morpork/watch/{key}"),
        body: body.map(str::to_string),
    };
    let batch = |facts| Batch {
        facts,
        ..Batch::default()
    };
    let kept = vec![
        batch(vec![
            fact("issues", Some(r#"{"etag":"\"1\""}"#)),
            fact("milestones", Some(r#"{"etag":"\"1\""}"#)),
        ]),
        batch(vec![
            fact("issues", Some(r#"{"etag":"\"2\""}"#)),
            fact("milestones", None),
        ]),
    ];
    block_on(holder.commit(kept)).map_err(|e| format!("a commit failed: {e}"))?;
    let facts = block_on(b.load())
        .map_err(|e| format!("a load failed: {e}"))?
        .after
        .facts;
    ensure(
        facts.len() == 1
            && facts[0].key == fact("issues", None).key
            && facts[0].body.as_deref().is_some_and(|b| b.contains('2')),
        &format!("a load did not give back the newest kept answers, less the dropped: {facts:?}"),
    )?;

    block_on(other.claim(Stream::Global))
        .map_err(|e| format!("a claim failed: {e}"))?
        .ok_or("the free global claim was not granted")?;
    loaded(holder.as_ref())?;
    ensure(
        !loaded(other.as_ref())?.held,
        "the store was held before the hold",
    )?;
    let (retold, _) = made(vec![vec![told]]);
    block_on(holder.commit(retold)).map_err(|e| format!("the holder's commit failed: {e}"))?;
    let reservation = Reservation {
        issue: self::twelve(),
        fingerprint: "clock-1".into(),
        started_ms: 41,
        retry: false,
    };
    let summary = Summary {
        line: "Wind the clock".into(),
        sentences: vec!["The clock stopped.".into(), "Wind it.".into()],
        stages: Default::default(),
    };
    let (summarised, _) = made(vec![vec![
        Event::SummaryStarted {
            reservation: reservation.clone(),
        },
        Event::SummarySettled {
            reservation,
            outcome: Some(Ok(summary.clone())),
            said: None,
            unsent: false,
        },
        Event::Held,
    ]]);
    block_on(other.commit(summarised))
        .map_err(|e| format!("a summary of an issue another daemon wrote was refused: {e}"))?;
    let world = loaded(other.as_ref())?;
    let history = world.summaries.history.get(&self::twelve());
    ensure(
        world.held && history.and_then(|h| h.latest.as_ref()) == Some(&summary),
        &format!("a summary and the hold committed with it were not both kept: {history:?}"),
    )
}
