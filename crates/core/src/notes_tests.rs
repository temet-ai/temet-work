use crate::command::Commands as _;
use std::collections::BTreeMap;
pub(crate) use temet_work_command::fixture::notes::{note, send};
pub(crate) use temet_work_world::fixture::notes::{ankh, id, in_review, review_events, written};

use crate::brief;
use crate::command::Command;
use crate::event::Event;
use crate::ids::{AgentId, MachineId};
use crate::model::{Note, NoteKind, Plan, Role, Stage};
use crate::world::World;

fn synced(key: &str, closed: bool) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: ankh(key),
        title: format!("The lamp on Treacle Mine Road {key}"),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed,
    }
}

#[test]
fn a_world_loaded_without_a_done_issues_rows_waits_for_them_before_its_notes_and_numbers_on_past_them()
 {
    let mut world = in_review();
    let finding = Note {
        issue: ankh("2"),
        ..written(
            1,
            "refiner-2",
            Role::Refiner,
            NoteKind::Finding,
            1,
            "The lamp needs oil",
        )
    };
    world.notes.insert(finding.id.clone(), finding);
    world.apply(&synced("2", true));
    assert_eq!(world.issues[&ankh("2")].stage, Stage::Done);
    let kept = world.objects();
    let loaded = World::from_loaded(kept.clone().without_done_plans(), BTreeMap::new());
    let mut host = crate::host::Host::new(loaded, Vec::new());
    host.rows_left_in_store();
    assert!(host.world().notes_on(&ankh("2")).is_empty());

    host.handle(1, synced("2", false)).expect("handled");
    assert_eq!(host.world().issues[&ankh("2")].stage, Stage::Done);
    assert_eq!(
        host.wanted_rows(),
        std::collections::BTreeSet::from([ankh("2")])
    );
    host.rows_read(2, &ankh("2"), Some(kept)).expect("read");
    assert!(host.wanted_rows().is_empty());
    let w = host.world();
    let issue = &w.issues[&ankh("2")];
    assert_ne!(issue.stage, Stage::Done, "worked again");
    assert!(issue.plan.is_none(), "its old plan is gone");
    let texts: Vec<_> = w
        .notes_on(&ankh("2"))
        .iter()
        .map(|n| n.text.clone())
        .collect();
    assert_eq!(texts, ["The lamp needs oil"]);
    let brief: Vec<_> = w
        .brief_notes_for(&ankh("2"), Role::Refiner)
        .iter()
        .map(|n| n.text.clone())
        .collect();
    assert_eq!(brief, ["The lamp needs oil"]);

    let mut host = crate::host::Host::new(world, Vec::new());
    host.handle(1, synced("2", false)).expect("handled");
    assert!(host.wanted_rows().is_empty());
    assert_ne!(host.world().issues[&ankh("2")].stage, Stage::Done);

    let mut world = in_review();
    let first = note("2", 1, "finding", "The lamp needs oil");
    send(&mut world, None, &first).expect("recorded");
    world.apply(&synced("2", true));
    let kept = world.objects();
    let loaded = World::from_loaded(kept.clone().without_done_plans(), BTreeMap::new());
    let mut host = crate::host::Host::new(loaded, Vec::new());
    host.rows_left_in_store();
    assert!(host.world().notes_on(&ankh("2")).is_empty());

    assert_eq!(
        host.rows_wait(Some(&AgentId::new("author-2")), &first),
        None
    );
    assert!(host.wanted_rows().is_empty());
    let why = host.rows_wait(None, &first).expect("waits");
    assert!(why.contains("wait for its rows"), "{why}");
    assert_eq!(
        host.wanted_rows(),
        std::collections::BTreeSet::from([ankh("2")])
    );
    host.rows_read(2, &ankh("2"), Some(kept)).expect("read");
    assert!(host.wanted_rows().is_empty());
    assert_eq!(host.rows_wait(None, &first), None);
    let flushed = host.flush(3).expect("flushed");
    assert!(
        !flushed
            .batch
            .changes
            .put
            .keys()
            .any(|k| matches!(k, crate::objects::ObjectKey::Note(_))),
        "{:?}",
        flushed.batch.changes
    );

    assert_eq!(crate::notes::note(host.world(), None, &first), Ok(None));
    let second = note("2", 2, "finding", "The oil came from the Ankh");
    assert!(matches!(
        crate::notes::note(host.world(), None, &second),
        Ok(Some(_))
    ));

    let mut world = in_review();
    world.apply(&Event::DecisionMade {
        decision: crate::model::Decision {
            id: crate::ids::DecisionId(7),
            issue: ankh("2"),
            by: AgentId::new("author-2"),
            kind: crate::model::DecisionKind::Choice,
            question: "Oil or gas?".into(),
            options: vec!["oil".into(), "gas".into()],
            chosen: 0,
            reason: "cheaper".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: None,
            point: None,
        },
    });
    world.apply(&Event::AgentChanged {
        agent: AgentId::new("author-2"),
        state: crate::model::AgentState::Ended,
        lost: false,
    });
    world.issues.get_mut(&ankh("2")).expect("issue 2").stage = Stage::Done;
    let loaded = World::from_loaded(world.objects().without_done_plans(), BTreeMap::new());
    assert!(!loaded.agents.contains_key(&AgentId::new("author-2")));
    assert!(loaded.decisions.is_empty());
    assert_eq!(loaded.counters.agents.get(&Role::Author), Some(&2));
    assert_eq!(crate::world::next_decision(&loaded), 8);
    let status = crate::text::text(&loaded, &BTreeMap::new());
    assert!(!status.contains("author-2"), "{status}");
}

/// ankh#1 of `in_review` with the clock set and steps 1 to 3 started on the
/// daemon, one a stage.
fn with_steps() -> World {
    let mut world = review_events(false);
    world.clock.now_ms = 1_764_770_000_000;
    for stage in ["plan", "implement", "review"] {
        let start = Command::StartStep {
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            agent: None,
            base: None,
            issue: ankh("1"),
            stage: stage.into(),
            seat: None,
            kind: crate::model::StepKind::Session,
            machine: MachineId::new("morpork"),
            body: serde_json::Map::new(),
            again: false,
            expect: None,
        };
        send(&mut world, None, &start).expect("started");
    }
    world
}

fn note_of_step(n: u32, step: u32, text: &str) -> Command {
    let mut c = note("1", n, "result", text);
    if let Command::Note { step: s, .. } = &mut c {
        *s = Some(step);
    }
    c
}

#[test]
fn a_note_names_the_step_that_wrote_it_and_one_naming_a_missing_or_imported_step_is_refused() {
    let mut world = with_steps();
    let events = send(
        &mut world,
        None,
        &note_of_step(1, 3, "Vimes approves the patrol"),
    )
    .expect("recorded");
    let [Event::NoteWritten { note: sent }] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(sent.step, Some(3));
    let on = world.notes_on(&ankh("1"));
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].step, Some(3));
    let notes: Vec<Note> = on.into_iter().cloned().collect();
    let page = crate::text::notes_page(&notes, "notes ankh#1", None);
    assert!(page.contains(", step 3"), "{page}");
    let why = send(
        &mut world,
        None,
        &note_of_step(1, 2, "Vimes approves the patrol"),
    )
    .expect_err("refused");
    assert!(why.contains("step"), "{why}");

    let mut world = with_steps();
    let notes = world.notes.clone();
    let why = send(&mut world, None, &note_of_step(1, 4, "Carrot's report")).expect_err("refused");
    assert_eq!(
        why,
        "there is no step 4 on ankh#1: a note's step names a step of its issue"
    );
    let why = send(&mut world, None, &{
        let mut c = note("2", 2, "result", "Carrot's report");
        if let Command::Note { step, .. } = &mut c {
            *step = Some(1);
        }
        c
    })
    .expect_err("refused");
    assert!(why.contains("there is no step 1 on ankh#2"), "{why}");
    assert_eq!(world.notes, notes, "a refused note changes nothing");

    let mut world = review_events(false);
    world.clock.now_ms = 1_764_770_000_000;
    let imported = |step: u32, stage: &str, started_ms: u64| crate::model::ImportedStep {
        step,
        stage: stage.into(),
        seat: None,
        kind: crate::model::StepKind::Session,
        started_ms,
        ended_ms: Some(started_ms + 1_000),
        result: Some(crate::model::StepResult::Stopped(())),
        body: serde_json::Map::new(),
    };
    send(
        &mut world,
        None,
        &Command::ImportSteps {
            issue: ankh("1"),
            machine: MachineId::new("morpork"),
            steps: vec![imported(1, "plan", 100), imported(2, "implement", 200)],
        },
    )
    .expect("imported");
    let why = send(&mut world, None, &note_of_step(1, 1, "Planned by Angua")).expect_err("refused");
    assert!(why.contains("an import can number it again"), "{why}");
    send(
        &mut world,
        None,
        &Command::StartStep {
            brief: None,
            runtime: None,
            model: None,
            effort: None,
            session: None,
            agent: None,
            base: None,
            issue: ankh("1"),
            stage: "review".into(),
            seat: None,
            kind: crate::model::StepKind::Session,
            machine: MachineId::new("morpork"),
            body: serde_json::Map::new(),
            again: false,
            expect: None,
        },
    )
    .expect("started");
    send(&mut world, None, &note_of_step(1, 1, "Planned by Angua")).expect("recorded");
    assert_eq!(world.notes_on(&ankh("1"))[0].step, Some(1));
}

#[test]
fn result_edits_reach_each_reader_once() {
    use crate::steps::tests::texts_put;
    use crate::tell::tests::{agent, ended, started, watch_12};
    let issue = watch_12();
    let edit = |n: u32, previous: Option<u32>, text: &str| Command::Note {
        issue: issue.clone(),
        id: id(n),
        kind: "result".into(),
        text: text.into(),
        step: None,
        replaces: previous.map(id),
    };
    for before in [false, true] {
        let mut w = crate::runs::tests::world();
        let mut log = vec![started("vimes", Role::Refiner)];
        w.apply(&log[0]);
        log.extend(send(&mut w, Some("vimes"), &edit(1, None, "Plan A")).unwrap());
        for e in [
            Event::PlanWritten {
                issue: issue.clone(),
                plan: Plan::default(),
            },
            ended("vimes"),
        ] {
            w.apply(&e);
            log.push(e);
        }
        let b = edit(2, Some(1), "Plan B");
        if before {
            let events = send(&mut w, None, &b).unwrap();
            assert!(matches!(events.as_slice(), [Event::NoteWritten { .. }]));
            assert!(w.messages_on(&issue).is_empty() && w.deliveries(&issue).is_empty());
            log.extend(events);
        }
        let prompt = crate::fit::layout(
            w.evidence(&w.issues[&issue], Role::Author, None, &[]),
            crate::fit::LIMIT,
        );
        let mut texts = vec![];
        let receipt = w.receipt(&issue, None, &prompt, None, true, &mut texts);
        let mut host = crate::Host::new(w, vec![]);
        host.put_texts(&issue.project, texts, 0);
        for e in [
            started("carrot", Role::Author),
            Event::PromptRecorded {
                agent: agent("carrot"),
                issue: issue.clone(),
                receipt: Box::new(receipt),
            },
        ] {
            host.handle(0, e.clone()).unwrap();
            log.push(e);
        }
        let stored = texts_put(&mut host);
        let step = host.world().steps_on(&issue).next_back().unwrap();
        let (key, read) = step.first_reads().next().unwrap();
        assert_eq!(read.note, id(if before { 2 } else { 1 }));
        assert_eq!(
            &stored[key][read.bytes.clone()],
            if before { "Plan B" } else { "Plan A" }
        );
        assert!(!step.by_loop.as_ref().unwrap().stale);
        if before {
            continue;
        }
        let original = (key.to_owned(), read.clone());
        let stage = host.world().issues[&issue].stage;
        let mut stale = 0;
        for cmd in [
            edit(4, None, "Plan A"),
            edit(5, Some(4), "unrelated"),
            b.clone(),
            b,
            edit(3, Some(2), "Plan C"),
            edit(6, Some(3), "Plan C"),
        ] {
            for e in host.world().events(None, &cmd).unwrap() {
                stale += usize::from(matches!(e, Event::StepChanged { .. }));
                host.handle(0, e.clone()).unwrap();
                log.push(e);
            }
        }
        assert!(texts_put(&mut host).is_empty());
        assert_eq!(stale, 1);
        let w = host.world_mut();
        assert_eq!(w.issues[&issue].stage, stage);
        let step = w.steps_on(&issue).next_back().unwrap();
        assert!(step.by_loop.as_ref().unwrap().stale);
        assert_eq!(
            step.first_reads().next(),
            Some((original.0.as_str(), &original.1))
        );
        let messages = w.messages_on(&issue);
        assert_eq!(messages.len(), 2);
        for (m, new) in messages.iter().zip(["Plan B", "Plan C"]) {
            assert_eq!(m.change.as_ref().unwrap().reader, agent("carrot"));
            assert!(m.text.contains(new));
        }
        let mut sent = vec![];
        for effect in w.deliveries(&issue) {
            let crate::Effect::Tell {
                agent,
                issue,
                message,
            } = effect
            else {
                panic!("{effect:?}")
            };
            sent.push((agent.clone(), message));
            let ack = Event::MessageHeard {
                agent,
                issue,
                message,
                resumed: false,
            };
            w.apply(&ack);
            log.push(ack);
        }
        assert_eq!(sent, [(agent("carrot"), 1), (agent("carrot"), 2)]);
        let mut replay = crate::runs::tests::world();
        for e in log {
            replay.apply(&e);
        }
        for again in [replay, World::from_loaded(w.objects(), Default::default())] {
            assert_eq!(again.steps, w.steps);
            assert_eq!(again.messages_on(&issue), w.messages_on(&issue));
            assert!(again.deliveries(&issue).is_empty());
        }
    }
    for (kind, role) in [
        (NoteKind::Finding, Role::Reviewer),
        (NoteKind::Result, Role::Arbiter),
    ] {
        let mut w = crate::runs::tests::world();
        let mut n = written(8, "angua", role, kind, 0, "Night shift");
        n.issue = issue.clone();
        w.apply(&Event::NoteWritten { note: n.clone() });
        for (name, role) in [
            ("author-1", Role::Author),
            ("reviewer-1", Role::Reviewer),
            ("other", Role::Arbiter),
            ("omitted", Role::Refiner),
        ] {
            w.apply(&started(name, role));
        }
        for (reader, limit, delivered) in [
            ("author-1", 1000, true),
            ("reviewer-1", 1000, true),
            ("omitted", 0, true),
            ("other", 1000, false),
        ] {
            let prompt = crate::fit::layout(
                brief::issue_notes_part(&issue, std::slice::from_ref(&n), "Notes"),
                limit,
            );
            let receipt = w.receipt(&issue, None, &prompt, None, delivered, &mut vec![]);
            assert_eq!(
                receipt.parts.iter().map(|p| p.results.len()).sum::<usize>(),
                usize::from(limit > 0)
            );
            w.apply(&Event::PromptRecorded {
                agent: agent(reader),
                issue: issue.clone(),
                receipt: Box::new(receipt),
            });
        }
        let events = send(&mut w, None, &edit(9, Some(8), "Day shift")).unwrap();
        let readers: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                Event::MessageSent { message } => {
                    Some(message.change.as_ref().unwrap().reader.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            readers,
            [agent("author-1"), agent("reviewer-1")],
            "{kind:?}"
        );
        assert_eq!(
            w.steps_on(&issue)
                .filter(|s| s.by_loop.as_ref().is_some_and(|l| l.stale))
                .count(),
            2
        );
    }
}
