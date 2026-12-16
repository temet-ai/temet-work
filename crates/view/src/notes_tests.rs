use crate::command::Command;
use crate::event::Event;
use crate::ids::MachineId;
use crate::model::Note;
use crate::world::World;
pub use temet_work_command::fixture::notes::{note, send};
pub use temet_work_world::fixture::notes::ankh;
pub(crate) use temet_work_world::fixture::notes::review_events;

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
