//! The contract every store runs: the same steps against the fake in this
//! crate and against each store service in this repository. The batches come
//! from the core's own host, so their changes are the ones the daemon commits.
//! [`check`] runs its five parts in turn: [`kept`], [`shared`], [`history`],
//! [`notes`] and [`experiments`]. [`records`] is run apart, by the stores that keep bodies. A store whose parts take long, as one on a server does, runs
//! each as a test of its own, so they run side by side.

use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, Instant};

use temet_work_core::event::{Event, Verdict};
use temet_work_core::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, ProjectId};
use temet_work_core::model::{AgentState, Channel, Check, Note, NoteKind, Plan, Role, Stage};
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

/// The events of each batch: a project, its folder and group; an issue
/// refined and worked on; its pull request blocked in review. A service's
/// own tests cut them into batches of their own.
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
                issue: twelve(),
                title: "Find who rang the bell".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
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
            started("reviewer-1", Role::Reviewer, None),
            Event::ReviewFinished {
                issue: twelve(),
                round: 1,
                verdict: Verdict::Block {
                    points: vec!["say which tower rang it".into()],
                },
                failed: Some(vec![1]),
                open: Some(vec![]),
            },
        ],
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
            // No part takes an effect here: what the events lead to is not
            // carried out, and the batch holds the events alone.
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
        loaded(store.as_ref())? == World::default(),
        "an empty store loads something",
    )?;
    let events = batches();
    let (_, before_last) = made(events[..events.len() - 1].to_vec());
    let (mut first, whole) = made(events);
    let last = first.pop().expect("a last batch");
    // The first batch alone, then the next two in one commit, in order.
    let mut rest = first.split_off(1);
    block_on(store.commit(first)).map_err(|e| format!("a commit failed: {e}"))?;
    let second = rest.remove(0);
    block_on(store.commit(vec![second, rest.remove(0)]))
        .map_err(|e| format!("a commit of two batches failed: {e}"))?;
    ensure(
        loaded(store.as_ref())? == before_last,
        "the loaded world is not the one the committed events replay to",
    )?;
    // A commit that fails keeps nothing of it.
    harness.fail_next();
    ensure(
        block_on(store.commit(vec![last.clone()])).is_err(),
        "a commit the harness made fail returned Ok",
    )?;
    ensure(
        loaded(store.as_ref())? == before_last,
        "a load after a failed commit does not give the state before it",
    )?;
    // The same batch again, decided anew after the failure, is kept.
    block_on(store.commit(vec![last])).map_err(|e| format!("a commit failed: {e}"))?;
    ensure(
        loaded(store.as_ref())? == whole,
        "the loaded world is not the one every committed event replays to",
    )?;
    // A daemon that starts again finds the same.
    drop(store);
    let again = harness.again();
    ensure(
        loaded(again.as_ref())? == whole,
        "the store opened again loads another world",
    )?;
    // An empty batch keeps nothing and fails nothing.
    block_on(again.commit(vec![Batch::default()]))
        .map_err(|e| format!("an empty commit failed: {e}"))?;
    ensure(
        loaded(again.as_ref())? == whole,
        "an empty batch changed what is kept",
    )?;
    reads(again.as_ref())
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
    events.extend((0..60).map(lamp_note));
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
    block_on(store.decisions(twelve(), None)).map_err(|e| format!("decisions: {e}"))?;
    Ok(())
}

/// The events of [`done_history`], then two experiments on the project
/// (temet-work#390): the first still running, with watch#12 in its variant
/// arm and watch#13 in its control arm; the second ended kept, with its
/// outcome decision (number 40) on watch#12, which is done by then.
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

/// Experiments (temet-work#390): a running one's members in both arms, an
/// ended one's outcome decision on a done issue, and the issue's first start
/// on the wall clock all load as they were committed, and again when the
/// store is opened anew. The decision is the global stream's, so it loads
/// although its issue is done.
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

/// A client's records and texts, kept with their bodies: one kind read
/// back from a key's prefix, newest write first, a page at a time; a removed
/// record gone and the counter past it; a text read back whole; and all of
/// it the same when the store is opened again. A store that replays its
/// events, as the JSONL log does, keeps no text and does not run this part.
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
            Some(Ok(temet_work_core::Reply::Refused { why })) => Err(why),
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
    // A page and two more under issues/, one other key, and one of another
    // kind under the same prefix.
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
    // issues/0 set again, then issues/1 removed.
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
    // A daemon that gains the project's claim puts its records and texts
    // again as its world holds them, without their bodies and texts: the
    // store keeps the ones it has.
    let mut bare = host.take_batch();
    let record = host
        .world()
        .record(&ankh, "order", "issues/0")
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
        // What a daemon loads holds every record's version, not its body.
        let world = loaded(store)?;
        ensure(
            world.records.values().all(|r: &Record| r.body.is_none())
                && world.texts.values().all(|t| t.text.is_none()),
            &format!("a loaded world holds a body or a text {when}"),
        )?;
        ensure(
            world.record_top(&ankh) == RECORDS_PAGE as u64 + 5
                && world.record(&ankh, "order", "issues/1").is_none()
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

/// The events of [`batches`], then the agents ending, a write asked for and
/// failed, and the issue closed in its tracker: a done issue with a plan, a
/// review round and agents' state changes. Each event a second after the one
/// before, from `from_ms`.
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
            issue: twelve(),
            title: "Find who rang the bell".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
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
    let events = done_history(from_ms);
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
    // What a daemon loads acts as the whole world, with or without the done
    // issue's plan and rounds.
    let started = loaded(store.as_ref())?;
    ensure(
        temet_work_core::text::text(&started, &Default::default())
            == temet_work_core::text::text(&world, &Default::default()),
        "the loaded world's status is not the whole world's",
    )?;
    let one = block_on(store.issue(twelve())).map_err(|e| format!("an issue read failed: {e}"))?;
    // The issue, its plan and round, and the agents and decisions on it.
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
    // Inside its window nothing goes.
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
        temet_work_core::text::text(&after, &Default::default())
            == temet_work_core::text::text(&started, &Default::default()),
        "the status after a prune is not the one before it",
    )?;
    let checked = block_on(crate::history::verify(store.as_ref(), Default::default()))
        .map_err(|e| format!("a verify failed: {e}"))?;
    ensure(
        checked.agrees() && !checked.retained.is_empty(),
        &format!("verify after a prune found {checked:?}"),
    )?;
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
fn reads(store: &dyn Store) -> Result<(), String> {
    let (made, _) = made(batches());
    let want: Vec<(u64, Event, Stream)> = made
        .iter()
        .flat_map(|b| {
            b.events
                .iter()
                .enumerate()
                .map(|(n, (at, e))| (*at, e.clone(), b.stream_of(n)))
        })
        .collect();
    // A store shared with other writers may give an event only once every
    // transaction that began before it has ended; wait for that, briefly.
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

    // One daemon holds a claim; the other cannot take it while it lasts.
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
    let kept = loaded(a.as_ref())?;

    // Once it lapses the other may not claim it as if it were free: it takes
    // it over from the lapse it saw, and only that one. The first one's
    // commit under the old epoch then keeps nothing and names the claim.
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

    // Two daemons claim the one ready issue at the same moment: neither
    // waits, and one gets it.
    let twelve = Stream::Issue(twelve());
    // With no work folder, nothing starts an author: the issue stays ready.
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
    // The other daemon took the project over without applying what the first
    // wrote on it: its commit expects the stream where it last saw it, so it
    // writes nothing and names the stream. Loaded again, as a daemon does
    // after any commit that fails, the same commit is kept.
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

    // A follower catches up from its cursor, then hears a commit made while
    // it waits, of the kinds it asked for only.
    let end = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?
        .last()
        .map(|f| f.cursor)
        .unwrap_or_default();
    let told = Event::Told {
        issue: self::twelve(),
        upto: 0,
    };
    let (mut made_c, _) = made(vec![vec![told.clone()]]);
    // The holder has followed every event of the issue, as its daemon's
    // follower would.
    let issue_seq = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?
        .iter()
        .filter(|f| f.stream == twelve)
        .map(|f| f.seq)
        .max()
        .unwrap_or_default();
    made_c[0].applied.insert(twelve.clone(), issue_seq);
    // The daemon that does not hold the issue may not write it.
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

    // Each event names the daemon that committed it.
    let all = all_after(b.as_ref(), Cursor::default(), &[], 1_000)?;
    let names: std::collections::BTreeSet<&str> = all.iter().map(|f| f.daemon.as_str()).collect();
    ensure(
        names.len() == 2 && !names.contains(""),
        &format!("the events do not name the two daemons that committed them: {names:?}"),
    )?;

    // An event a newer build wrote stops a reader in front of it.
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

    // A part's kept answer comes back at the next load, the newest one kept.
    let fact = |key: &str, body: Option<&str>| temet_work_core::Fact {
        kind: "tracker github".into(),
        key: format!("https://api.example.com/repos/ankh-morpork/watch/{key}"),
        body: body.map(str::to_string),
    };
    // Each answer is kept, then changed or dropped, in batches committed
    // together.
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
    Ok(())
}
