use crate::command::Command;
use crate::event::Event;
pub(crate) use crate::fixture::notes::{note, send};
use crate::ids::{AgentId, ProjectId};
use crate::model::{NOTE_BYTES, Note, NoteKind, Role, Stage};
use crate::world::World;
use std::collections::BTreeMap;
pub(crate) use temet_work_world::fixture::notes::SESSION;
pub use temet_work_world::fixture::notes::{ankh, id, in_review, written};

#[test]
fn a_note_is_recorded_once_with_its_session_and_heads_and_one_it_cannot_keep_is_refused_with_the_reason()
 {
    let mut world = in_review();
    let raw = format!(
        "The lamp oil is watered down ghp_{} sk-ant-{}",
        "a".repeat(36),
        "b".repeat(20)
    );
    let sent = note("1", 1, "finding", &raw);
    let events = send(&mut world, Some("author-1"), &sent).expect("recorded");
    let [Event::NoteWritten { note: kept }] = events.as_slice() else {
        panic!("{events:?}");
    };
    let safe = crate::redact::EXAMPLES["note"];
    assert_eq!(kept.text, safe);
    assert_eq!(world.notes_on(&ankh("1"))[0].text, safe);
    let note_kept = kept.clone();
    assert_eq!(note_kept.by, Some(AgentId::new("author-1")));
    assert_eq!(note_kept.kind, NoteKind::Finding);
    assert_eq!(note_kept.stage.as_deref(), Some("author"));
    assert_eq!(note_kept.session.as_deref(), Some(SESSION));
    assert_eq!(
        note_kept.heads,
        BTreeMap::from([(ProjectId::new("ankh"), "c0ffee".to_string())])
    );
    assert_eq!(send(&mut world, Some("author-1"), &sent), Ok(Vec::new()));
    assert_eq!(world.notes_on(&ankh("1")).len(), 1);
    let other = note("1", 1, "finding", "The lamp oil is fine");
    assert!(send(&mut world, Some("author-1"), &other).is_err());

    let mut world = in_review();
    send(
        &mut world,
        Some("author-1"),
        &note("1", 1, "tried", "Refilling from the Ankh"),
    )
    .expect("recorded");
    let long = "x".repeat(NOTE_BYTES + 1);
    for (by, command, says) in [
        (
            "author-2",
            note("1", 2, "finding", "Not my lamp"),
            "author-2 works on ankh#2",
        ),
        (
            "author-1",
            note("1", 3, "tried", "Refilling from the Ankh"),
            "noted this text on ankh#1 already",
        ),
        (
            "author-1",
            note("1", 4, "finding", &long),
            "at most 1000000 bytes",
        ),
        (
            "author-1",
            note("1", 5, "gossip", "The Patrician"),
            "no note kind gossip",
        ),
        (
            "author-1",
            Command::Note {
                issue: ankh("1"),
                id: "WATCH-12".into(),
                kind: "finding".into(),
                text: "Nobby".into(),
                replaces: None,
                step: None,
            },
            "is not one",
        ),
    ] {
        let why = send(&mut world, Some(by), &command).expect_err(says);
        assert!(why.contains(says), "{says}: {why}");
    }
    world.issues.get_mut(&ankh("2")).expect("issue 2").stage = Stage::Done;
    let why = send(
        &mut world,
        Some("author-2"),
        &note("2", 6, "finding", "Closed"),
    )
    .expect_err("done");
    assert!(why.contains("is done"), "{why}");
    let kept = send(&mut world, None, &note("2", 7, "finding", "Closed")).expect("history");
    assert_eq!(kept.len(), 1, "{kept:?}");
}

fn with_notes(notes: &[Note]) -> World {
    let mut world = in_review();
    for n in notes {
        world.notes.insert(n.id.clone(), n.clone());
    }
    world
}

#[test]
fn each_role_reads_the_notes_it_needs_without_replaced_ones_and_hears_those_others_wrote_since() {
    let world = with_notes(&[
        written(1, "refiner-1", Role::Refiner, NoteKind::Result, 1, "plan"),
        written(
            2,
            "author-1",
            Role::Author,
            NoteKind::Handoff,
            2,
            "first handoff",
        ),
        written(
            3,
            "author-1",
            Role::Author,
            NoteKind::Finding,
            3,
            "dry lamp",
        ),
        written(
            4,
            "author-1",
            Role::Author,
            NoteKind::Handoff,
            4,
            "last handoff",
        ),
        written(
            5,
            "reviewer-1",
            Role::Reviewer,
            NoteKind::Result,
            5,
            "blocked",
        ),
    ]);
    let texts = |role| -> Vec<String> {
        world
            .brief_notes_for(&ankh("1"), role)
            .iter()
            .map(|n| n.text.clone())
            .collect()
    };
    assert_eq!(texts(Role::Author), ["last handoff"]);
    assert_eq!(
        texts(Role::Reviewer),
        ["first handoff", "dry lamp", "last handoff"]
    );
    assert_eq!(
        texts(Role::Arbiter),
        ["first handoff", "dry lamp", "last handoff", "blocked"]
    );
    assert_eq!(texts(Role::Refiner), ["plan"]);

    let mut world = in_review();
    send(
        &mut world,
        None,
        &note("1", 1, "finding", "The oil is watered"),
    )
    .expect("recorded");
    let mut again = note("1", 2, "finding", "The oil is fine; the wick was short");
    if let Command::Note { replaces, .. } = &mut again {
        *replaces = Some(id(1));
    }
    send(&mut world, None, &again).expect("recorded");
    let texts: Vec<&str> = world
        .notes_on(&ankh("1"))
        .iter()
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(texts, ["The oil is fine; the wick was short"]);

    let mut world = in_review();
    send(
        &mut world,
        Some("author-1"),
        &note("1", 1, "finding", "The oil is watered down"),
    )
    .expect("recorded");
    send(
        &mut world,
        Some("reviewer-1"),
        &note("1", 2, "finding", "The wick is short"),
    )
    .expect("recorded");
    let heard = |world: &World, agent: &str| -> Vec<String> {
        world
            .notes_since(&AgentId::new(agent))
            .iter()
            .map(|n| n.text.clone())
            .collect()
    };
    assert_eq!(heard(&world, "reviewer-1"), ["The oil is watered down"]);
    assert_eq!(heard(&world, "author-1"), ["The wick is short"]);
}
