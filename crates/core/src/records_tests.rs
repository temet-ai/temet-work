use crate::command::Commands as _;
use serde_json::json;

use super::{RECORD_BYTES, Record, TEXT_BYTES, Text};
use crate::claims::Claims;
use crate::command::Command;
use crate::event::Event;
use crate::host::Host;
use crate::ids::{AgentId, ProjectId};
use crate::objects::{Object, ObjectKey};
use crate::reply::{Reply, news};
use crate::stream::Stream;
use crate::world::World;

const T0: u64 = 1_764_770_000_000;

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

/// The projects ankh and quirm.
fn world() -> World {
    let events: Vec<Event> = ["ankh", "quirm"]
        .into_iter()
        .map(|p| Event::ProjectAdded {
            project: ProjectId::new(p),
            tracker: "fake".into(),
            name: format!("city/{p}"),
            code_host: None,
            repo: None,
        })
        .collect();
    let mut w = World::replay(&events).0;
    w.clock.now_ms = T0;
    w
}

fn set(key: &str, body: serde_json::Value, version: Option<u64>) -> Command {
    Command::SetRecord {
        project: ankh(),
        kind: "order".into(),
        key: key.into(),
        body,
        version,
    }
}

fn remove(key: &str, version: Option<u64>) -> Command {
    Command::RemoveRecord {
        project: ankh(),
        kind: "order".into(),
        key: key.into(),
        version,
    }
}

fn keep(key: &str, text: &str, version: Option<u64>) -> Command {
    Command::KeepText {
        project: ankh(),
        key: key.into(),
        text: text.into(),
        version,
    }
}

/// Runs `command` from a person on `w`, applying the event it makes.
fn run(w: &mut World, command: &Command) -> Result<Event, String> {
    let event = crate::records::record_event(w, None, command)?;
    w.apply(&event);
    Ok(event)
}

fn version(event: &Event) -> u64 {
    match event {
        Event::RecordSet { record } => record.version,
        Event::RecordRemoved { version, .. } | Event::TextKept { version, .. } => *version,
        other => panic!("not a record's event: {other:?}"),
    }
}

#[test]
fn a_write_at_a_stale_or_missing_version_over_its_cap_or_with_a_bad_key_or_body_is_refused_with_why()
 {
    let mut w = world();
    let first = run(
        &mut w,
        &set("milestones", json!({"m": ["Hogswatch"]}), Some(0)),
    )
    .expect("set");
    assert_eq!(version(&first), 1);
    let second = run(
        &mut w,
        &set("milestones", json!({"m": ["Soul Cake"]}), Some(1)),
    )
    .expect("set");
    assert_eq!(version(&second), 2);
    let why = crate::records::record_event(&w, None, &set("milestones", json!({"m": []}), Some(1)))
        .expect_err("stale");
    assert_eq!(
        why,
        "the record order/milestones of ankh is at version 2, not 1"
    );
    let why = crate::records::record_event(&w, None, &set("milestones", json!({"m": []}), Some(0)))
        .expect_err("stale");
    assert_eq!(
        why,
        "the record order/milestones of ankh is at version 2, not 0"
    );
    let why =
        crate::records::record_event(&w, None, &remove("milestones", Some(1))).expect_err("stale");
    assert_eq!(
        why,
        "the record order/milestones of ankh is at version 2, not 1"
    );
    run(&mut w, &keep("step/6/1/gathered", "the bell rang", Some(0))).expect("kept");
    let why = crate::records::record_event(&w, None, &keep("step/6/1/gathered", "again", Some(0)))
        .expect_err("stale");
    assert_eq!(
        why,
        "the text step/6/1/gathered of ankh is at version 1, not 0"
    );

    let mut w = world();
    let why = crate::records::record_event(&w, None, &set("milestones", json!({"m": []}), None))
        .expect_err("no version");
    assert!(
        why.starts_with("set_record needs the version it read"),
        "{why}"
    );
    run(&mut w, &set("milestones", json!({"m": []}), Some(0))).expect("set");
    let why = crate::records::record_event(&w, None, &remove("milestones", None))
        .expect_err("no version");
    assert!(
        why.starts_with("remove_record needs the version it read"),
        "{why}"
    );
    assert!(why.ends_with("is at version 1"), "{why}");
    let why = crate::records::record_event(&w, None, &keep("notes", "Sam Vimes", None))
        .expect_err("no version");
    assert!(
        why.starts_with("keep_text needs the version it read"),
        "{why}"
    );

    let w = world();
    let at_cap = "x".repeat(RECORD_BYTES - 2);
    assert!(crate::records::record_event(&w, None, &set("big", json!(at_cap), Some(0))).is_ok());
    let over = "x".repeat(RECORD_BYTES - 1);
    let why = crate::records::record_event(&w, None, &set("big", json!(over), Some(0)))
        .expect_err("over");
    assert_eq!(
        why,
        format!(
            "a record's body takes at most {RECORD_BYTES} bytes as JSON, and this one takes {}",
            RECORD_BYTES + 1
        )
    );
    let long = "x".repeat(TEXT_BYTES + 1);
    let why =
        crate::records::record_event(&w, None, &keep("long", &long, Some(0))).expect_err("over");
    assert_eq!(
        why,
        format!(
            "a text takes at most {TEXT_BYTES} bytes, and this one takes {}",
            TEXT_BYTES + 1
        )
    );
    assert!(crate::records::record_event(&w, None, &keep("long", &long[1..], Some(0))).is_ok());

    let w = world();
    for (key, ok) in [
        ("step/6/1:gathered@vimes-2.txt", true),
        ("", false),
        ("a b", false),
        ("ünicode", false),
    ] {
        assert_eq!(
            crate::records::record_event(&w, None, &set(key, json!({}), Some(0))).is_ok(),
            ok,
            "{key:?}"
        );
    }
    let long = "k".repeat(101);
    assert!(crate::records::record_event(&w, None, &set(&long, json!({}), Some(0))).is_err());
    assert!(crate::records::record_event(&w, None, &set(&long[1..], json!({}), Some(0))).is_ok());
    let why = crate::records::record_event(
        &w,
        None,
        &set("milestones", serde_json::Value::Null, Some(0)),
    )
    .expect_err("null");
    assert!(why.starts_with("set_record needs a body"), "{why}");
    let lancre = Command::SetRecord {
        project: ProjectId::new("lancre"),
        kind: "order".into(),
        key: "milestones".into(),
        body: json!({}),
        version: Some(0),
    };
    assert_eq!(
        crate::records::record_event(&w, None, &lancre).expect_err("unknown"),
        "there is no project lancre"
    );
    let own = Command::SetRecord {
        project: ProjectId::new(""),
        kind: "machine".into(),
        key: "tabs".into(),
        body: json!({"open": 3}),
        version: Some(0),
    };
    let event = crate::records::record_event(&w, None, &own).expect("the machine's own");
    assert_eq!(w.stream(&event), Stream::Global);

    let w = world();
    for command in [
        set("milestones", json!({}), Some(0)),
        remove("milestones", Some(1)),
        keep("step/6/1/gathered", "the bell rang", Some(0)),
    ] {
        let why = w.events(None, &command).expect_err("refused");
        assert!(why.contains("is kept by the daemon's host"), "{why}");
    }

    let w = world();
    let key = crate::records::text_key("Sam Vimes");
    let why = crate::records::record_event(
        &w,
        None,
        &keep(&key, "Another text under its hash", Some(0)),
    )
    .expect_err("refused");
    assert!(
        why.contains("sha256:") && why.contains("the daemon's own"),
        "{why}"
    );
    crate::records::record_event(&w, None, &keep("sha256", "ok", Some(0))).expect("kept");
    crate::records::record_event(&w, None, &keep("not-sha256:abc", "ok", Some(0))).expect("kept");
}

#[test]
fn an_agents_write_and_one_to_a_stream_another_daemon_holds_are_refused_and_an_agents_read_is_not()
{
    let w = world();
    let carrot = AgentId::new("author-1");
    for command in [
        set("milestones", json!({}), Some(0)),
        remove("milestones", Some(1)),
        keep("notes", "", Some(0)),
    ] {
        let why = crate::records::record_event(&w, Some(&carrot), &command).expect_err("an agent");
        assert!(
            why.ends_with("is a person's or an outside client's: author-1 is an agent"),
            "{why}"
        );
    }
    for read in [
        Command::Records {
            project: ankh(),
            kind: "order".into(),
            prefix: None,
            after: None,
        },
        Command::Text {
            project: ankh(),
            key: "notes".into(),
        },
    ] {
        assert!(!read.changes());
        assert_eq!(w.events(Some(&carrot), &read), Ok(Vec::new()));
    }

    let mut w = world();
    w.claims = Some(Claims {
        daemon: "carrot".into(),
        others: [(Stream::Project(ankh()), "vimes".to_string())].into(),
        ..Claims::default()
    });
    let why = crate::records::record_event(&w, None, &set("milestones", json!({}), Some(0)))
        .expect_err("not ours");
    assert!(
        why.ends_with("is written by vimes, which holds its claim: send this to that daemon"),
        "{why}"
    );
    w.claims = Some(Claims {
        daemon: "carrot".into(),
        projects: [ankh()].into(),
        ..Claims::default()
    });
    assert!(crate::records::record_event(&w, None, &set("milestones", json!({}), Some(0))).is_ok());
    let own = Command::KeepText {
        project: ProjectId::new(""),
        key: "tabs".into(),
        text: String::new(),
        version: Some(0),
    };
    assert!(crate::records::record_event(&w, None, &own).is_err());
}

#[test]
fn a_key_set_again_after_its_removal_takes_a_higher_version_and_a_loaded_world_keeps_no_body() {
    let mut w = world();
    run(&mut w, &set("milestones", json!({"m": 1}), Some(0))).expect("set");
    run(&mut w, &set("issues/6", json!({"i": 6}), Some(0))).expect("set");
    let second = run(&mut w, &set("milestones", json!({"m": 2}), Some(1))).expect("set");
    assert_eq!(version(&second), 3);
    let removed = run(&mut w, &remove("milestones", Some(3))).expect("removed");
    assert_eq!(version(&removed), 3);
    assert!(crate::records::record(&w, &ankh(), "order", "milestones").is_none());
    let why =
        crate::records::record_event(&w, None, &remove("milestones", Some(0))).expect_err("gone");
    assert_eq!(
        why,
        "the record order/milestones of ankh is not kept, so there is nothing to remove"
    );
    let again = run(&mut w, &set("milestones", json!({"m": 3}), Some(0))).expect("set");
    assert_eq!(version(&again), 4);
    run(&mut w, &remove("milestones", Some(4))).expect("removed");
    let loaded = World::from_loaded(w.objects(), Default::default());
    assert_eq!(loaded.record_top(&ankh()), 4);
    let mut loaded = loaded;
    let after_load = run(&mut loaded, &set("milestones", json!({}), Some(0))).expect("set");
    assert_eq!(version(&after_load), 5);
    let quirm = Command::SetRecord {
        project: ProjectId::new("quirm"),
        kind: "order".into(),
        key: "milestones".into(),
        body: json!({}),
        version: Some(0),
    };
    assert_eq!(version(&run(&mut w, &quirm).expect("set")), 1);

    let mut kept = crate::objects::Loaded::default();
    let key = ObjectKey::Record(ankh(), "order".into(), "milestones".into());
    let full = Record {
        project: ankh(),
        kind: "order".into(),
        key: "milestones".into(),
        version: 1,
        at_ms: T0,
        body: Some(json!({"m": 1})),
    };
    let mut changes = crate::objects::Changes::default();
    changes
        .put
        .insert(key.clone(), Object::Record(full.clone()));
    kept.apply(&changes);
    changes.put.insert(
        key.clone(),
        Object::Record(Record {
            body: None,
            ..full.clone()
        }),
    );
    kept.apply(&changes);
    assert_eq!(kept.objects.get(&key), Some(&Object::Record(full.clone())));
    let w = World::from_loaded(kept, Default::default());
    assert_eq!(
        crate::records::record(&w, &ankh(), "order", "milestones"),
        Some(&Record { body: None, ..full })
    );
}

#[test]
fn the_same_body_set_again_logs_nothing_and_keeps_its_version() {
    let mut host = Host::new(world(), Vec::new());
    let mut versions = Vec::new();
    let mut read = 0;
    let summary = json!({"open": 12, "by": "Sam Vimes"});
    for body in [
        summary.clone(),
        summary.clone(),
        summary,
        json!({"open": 13}),
    ] {
        let reply = host
            .record_command(T0, None, &set("summary/watch", body.clone(), Some(read)))
            .expect("a record command")
            .expect("answered");
        let Reply::Records { records, .. } = &reply else {
            panic!("{reply:?}");
        };
        assert_eq!(records[0].body.as_ref(), Some(&body));
        read = records[0].version;
        versions.push(read);
    }
    assert_eq!(versions, [1, 1, 1, 2]);
    let batch = host.flush(T0).expect("flushed").batch;
    let sets = batch
        .events
        .iter()
        .filter(|(_, e)| matches!(e, Event::RecordSet { .. }))
        .count();
    assert_eq!(sets, 2, "{:?}", batch.events);
    let stale = host
        .record_command(
            T0,
            None,
            &set("summary/watch", json!({"open": 13}), Some(1)),
        )
        .expect("a record command")
        .expect("answered");
    assert!(matches!(stale, Reply::Refused { .. }), "{stale:?}");
    let world = host.world().clone();
    host.reload(world);
    let after_reload = host
        .record_command(
            T0,
            None,
            &set("summary/watch", json!({"open": 13}), Some(2)),
        )
        .expect("a record command")
        .expect("answered");
    let Reply::Records { records, .. } = &after_reload else {
        panic!("{after_reload:?}");
    };
    assert_eq!(records[0].version, 3, "a set after a reload is written");
}

#[test]
fn the_batch_carries_a_writes_body_and_text_and_the_world_keeps_neither() {
    let mut host = Host::new(world(), Vec::new());
    let body = json!({"milestones": ["Hogswatch"]});
    let reply = host
        .record_command(T0, None, &set("milestones", body.clone(), Some(0)))
        .expect("a record command")
        .expect("logged");
    let Reply::Records { records, next } = &reply else {
        panic!("{reply:?}");
    };
    assert_eq!(next, &None);
    assert_eq!(records[0].body.as_ref(), Some(&body));
    assert_eq!(records[0].version, 1);
    assert_eq!(records[0].at_ms, T0);
    let reply = host
        .record_command(
            T0,
            None,
            &keep("step/6/1/gathered", "the bell rang", Some(0)),
        )
        .expect("a record command")
        .expect("logged");
    assert!(
        matches!(&reply, Reply::Text { version: 1, text: Some(t), .. } if t == "the bell rang"),
        "{reply:?}"
    );
    let refused = host
        .record_command(T0, None, &set("milestones", json!({}), Some(0)))
        .expect("a record command")
        .expect("answered");
    assert!(matches!(refused, Reply::Refused { .. }), "{refused:?}");
    assert!(
        crate::records::record(host.world(), &ankh(), "order", "milestones")
            .unwrap()
            .body
            .is_none()
    );
    assert!(
        host.world()
            .text_mark(&ankh(), "step/6/1/gathered")
            .unwrap()
            .text
            .is_none()
    );

    let batch = host.flush(T0).expect("flushed").batch;
    let put = &batch.changes.put;
    let record = ObjectKey::Record(ankh(), "order".into(), "milestones".into());
    assert!(
        matches!(put.get(&record), Some(Object::Record(Record { body: Some(b), .. })) if *b == body),
        "{put:?}"
    );
    let text = ObjectKey::Text(ankh(), "step/6/1/gathered".into());
    assert!(
        matches!(put.get(&text), Some(Object::Text(Text { text: Some(t), .. })) if t == "the bell rang"),
        "{put:?}"
    );
    assert_eq!(
        put.get(&ObjectKey::RecordTop(ankh())),
        Some(&Object::RecordTop(1))
    );
    let kept = batch
        .events
        .iter()
        .find(|(_, e)| matches!(e, Event::TextKept { .. }))
        .expect("kept");
    assert!(!serde_json::to_string(&kept.1).unwrap().contains("bell"));

    host.record_command(T0, None, &set("issues/6", json!({"i": 6}), Some(0)))
        .expect("a record command")
        .expect("logged");
    host.record_command(T0, None, &remove("issues/6", Some(2)))
        .expect("a record command")
        .expect("logged");
    let batch = host.flush(T0).expect("flushed").batch;
    let six = ObjectKey::Record(ankh(), "order".into(), "issues/6".into());
    assert!(!batch.changes.put.contains_key(&six), "{:?}", batch.changes);
    assert!(batch.changes.removed.contains(&six), "{:?}", batch.changes);

    host.record_command(T0, None, &remove("milestones", Some(1)))
        .expect("a record command")
        .expect("logged");
    let batch = host.flush(T0).expect("flushed").batch;
    assert_eq!(
        batch.changes.removed,
        std::collections::BTreeSet::from([record.clone()])
    );
    assert!(
        !batch
            .changes
            .put
            .keys()
            .any(|k| matches!(k, ObjectKey::Record(..))),
        "{:?}",
        batch.changes
    );
    let batch = host.flush(T0).expect("flushed").batch;
    assert!(
        !batch.changes.put.keys().any(|k| matches!(
            k,
            ObjectKey::Record(..) | ObjectKey::RecordTop(_) | ObjectKey::Text(..)
        )),
        "{:?}",
        batch.changes
    );

    let reply = host
        .record_command(T0, None, &set("issues/7", json!({"i": 7}), Some(0)))
        .expect("a record command")
        .expect("logged");
    let Reply::Records { records, .. } = &reply else {
        panic!("{reply:?}");
    };
    let first = records[0].version;
    host.flush(T0).expect("flushed");
    host.record_command(T0, None, &remove("issues/7", Some(first)))
        .expect("a record command")
        .expect("logged");
    let again = json!({"i": 77});
    host.record_command(T0, None, &set("issues/7", again.clone(), Some(0)))
        .expect("a record command")
        .expect("logged");
    let batch = host.flush(T0).expect("flushed").batch;
    let seven = ObjectKey::Record(ankh(), "order".into(), "issues/7".into());
    assert!(
        matches!(batch.changes.put.get(&seven), Some(Object::Record(Record { body: Some(b), version, .. })) if *b == again && *version > first),
        "{:?}",
        batch.changes
    );
    assert!(
        !batch.changes.removed.contains(&seven),
        "{:?}",
        batch.changes
    );
}

#[test]
fn a_watcher_hears_a_set_a_removal_and_a_keep_without_its_text_in_the_contracts_wire_forms() {
    let mut w = world();
    let set = run(&mut w, &set("milestones", json!({"m": 1}), Some(0))).expect("set");
    let heard = news(&set).expect("news");
    assert_eq!(
        serde_json::to_value(&heard).unwrap(),
        json!({"reply":"records","records":[{"project":"ankh","kind":"order","key":"milestones",
            "version":1,"at_ms":T0,"body":{"m":1}}],"next":null})
    );
    let removed = run(&mut w, &remove("milestones", Some(1))).expect("removed");
    let Some(Reply::Records { records, .. }) = news(&removed) else {
        panic!("no records");
    };
    assert_eq!((records[0].version, records[0].body.as_ref()), (1, None));
    let kept = run(&mut w, &keep("step/6/1/gathered", "the bell rang", Some(0))).expect("kept");
    assert_eq!(
        serde_json::to_value(news(&kept).expect("news")).unwrap(),
        json!({"reply":"text","project":"ankh","key":"step/6/1/gathered","version":1,
            "at_ms":T0,"text":null})
    );

    for line in [
        r#"{"command":"set_record","project":"ankh","kind":"order","key":"milestones","body":{"milestones":["Hogswatch"]},"version":0}"#,
        r#"{"command":"remove_record","project":"ankh","kind":"order","key":"milestones","version":1}"#,
        r#"{"command":"records","project":"ankh","kind":"order","prefix":"issues/"}"#,
        r#"{"command":"keep_text","project":"ankh","key":"step/6/1/gathered","text":"…","version":0}"#,
        r#"{"command":"text","project":"ankh","key":"step/6/1/gathered"}"#,
    ] {
        let command: Command = serde_json::from_str(line).expect(line);
        assert_eq!(serde_json::to_string(&command).unwrap(), line);
    }
    let first: Command = serde_json::from_str(
        r#"{"command":"records","project":"ankh","kind":"order","prefix":"issues/","after":null}"#,
    )
    .unwrap();
    assert!(matches!(first, Command::Records { after: None, .. }));
    for line in [
        r#"{"reply":"records","records":[{"project":"ankh","kind":"order","key":"milestones","version":1,"at_ms":1764770000000,"body":{"milestones":["Hogswatch"]}}],"next":null}"#,
        r#"{"reply":"text","project":"ankh","key":"step/6/1/gathered","version":1,"at_ms":1764770000000,"text":"…"}"#,
        r#"{"reply":"text","project":"ankh","key":"nothing","version":0,"at_ms":0,"text":null}"#,
    ] {
        let reply: Reply = serde_json::from_str(line).expect(line);
        assert_eq!(serde_json::to_string(&reply).unwrap(), line);
    }
}

fn ordering(
    milestone: u64,
    issue: Option<u64>,
    position: super::Position,
    members: &[u64],
    expect: Option<u64>,
) -> Command {
    Command::Order {
        project: ankh(),
        edit: super::Order {
            milestone,
            issue,
            position,
            members: members.to_vec(),
        },
        expect,
    }
}

#[test]
fn order_preserves_unseen_entries_and_edits_each_key_at_its_own_version() {
    use super::Position::*;
    for (milestone, issue, key) in [(12, None, "milestones"), (2, Some(12), "issues/2")] {
        for (position, expected) in [
            (Before(9), json!([12, 9, 17])),
            (After(9), json!([9, 12, 17])),
            (End, json!([9, 17, 12])),
        ] {
            let mut w = world();
            let cmd = ordering(milestone, issue, position, &[9, 12, 17, 9], Some(0));
            let event = run(&mut w, &cmd).unwrap();
            let Some(Reply::Records {
                records,
                next: None,
            }) = news(&event)
            else {
                panic!("{key} {position:?}");
            };
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].key, key);
            assert_eq!(records[0].version, 1);
            assert_eq!(records[0].body, Some(expected), "{key} {position:?}");
        }
    }
    let mut w = world();
    run(
        &mut w,
        &set("issues/2", json!(["09", 50, 9, "12", 50]), Some(0)),
    )
    .unwrap();
    run(
        &mut w,
        &set(
            "milestones",
            json!(["none", "Hogswatch", "2", 2, "Hogswatch"]),
            Some(0),
        ),
    )
    .unwrap();
    let issue = ordering(2, Some(12), Before(9), &[9, 12, 17, 12], Some(1));
    assert!(issue.changes() && issue.person_only());
    let mut follower = w.clone();
    let event = run(&mut w, &issue).unwrap();
    let Some(Reply::Records { records, .. }) = news(&event) else {
        panic!()
    };
    assert_eq!(records[0].body, Some(json!([12, 9, 50, 17])));
    assert_eq!(records[0].key, "issues/2");
    follower.apply(&event);
    assert_eq!(follower.order_bodies, w.order_bodies);
    assert_eq!(follower.order_lists, w.order_lists);
    run(&mut w, &ordering(2, None, After(3), &[2, 3, 4], Some(2))).unwrap();
    run(&mut w, &ordering(2, Some(9), End, &[9, 12], Some(3))).unwrap();
    let list = |key: &str| w.order_bodies[&(ankh(), key.into())].clone();
    assert_eq!(
        list("milestones"),
        (4, json!(["none", "Hogswatch", 3, 2, 4]))
    );
    assert_eq!(list("issues/2"), (5, json!([12, 50, 17, 9])));
    assert_eq!(w.order_lists.len(), 1);
    let mut other = set("issues/2", json!(true), Some(0));
    if let Command::SetRecord { kind, .. } = &mut other {
        *kind = "view".into();
    }
    run(&mut w, &other).unwrap();
    w.apply(&Event::RecordRemoved {
        project: ankh(),
        kind: "view".into(),
        key: "issues/2".into(),
        version: 6,
        at_ms: T0,
    });
    assert_eq!(w.order_lists.len(), 1);
    assert_eq!(w.order_bodies.len(), 2);
    run(&mut w, &remove("issues/2", Some(5))).unwrap();
    assert!(w.order_lists.is_empty());
    assert_eq!(w.order_bodies.len(), 1);
    run(&mut w, &ordering(2, Some(9), After(12), &[9, 12], Some(0))).unwrap();
    assert_eq!(
        w.order_bodies[&(ankh(), "issues/2".into())].1,
        json!([12, 9])
    );
}

#[test]
fn order_checks_the_read_before_the_digest_and_leaves_no_write_on_refusal() {
    use super::Position::*;
    use crate::version::Version;
    let mut host = Host::new(world(), Vec::new());
    let move_item = |position, expect| ordering(2, Some(12), position, &[9, 12], expect);
    let first = move_item(Before(9), Some(0));
    let target = first.version_target().unwrap();
    for _ in 0..2 {
        assert_eq!(
            crate::version::version(host.world(), None, &target),
            Ok(Version::Order {
                revision: 0,
                repo: "fake:city/ankh".into()
            })
        );
    }
    let send =
        |host: &mut Host, cmd: &Command| host.record_command(T0, None, cmd).unwrap().unwrap();
    let reply = send(&mut host, &first);
    assert!(matches!(&reply, Reply::Records{records, ..} if records[0].version == 1));
    assert_eq!(send(&mut host, &move_item(Before(9), Some(1))), reply);
    for stale in [first.clone(), move_item(End, Some(0))] {
        assert!(
            matches!(send(&mut host, &stale),Reply::Refused{conflict:Some(c),..} if c.current==Version::Revision(1))
        );
    }
    assert!(matches!(
        send(&mut host, &move_item(End, None)),
        Reply::Refused { why, conflict: None } if why == "order needs the list version it read"
    ));
    for bad in [
        move_item(Before(12), Some(1)),
        move_item(After(44), Some(1)),
        ordering(2, Some(88), End, &[9, 12], Some(1)),
        ordering(2, None, End, &[2, 0], Some(0)),
    ] {
        assert!(matches!(
            send(&mut host, &bad),
            Reply::Refused { conflict: None, .. }
        ));
    }
    let mut local = first.clone();
    if let Command::Order { project, .. } = &mut local {
        *project = ProjectId::new("");
    }
    assert!(matches!(
        send(&mut host, &local),
        Reply::Refused { conflict: None, .. }
    ));
    let commands = host.flush(T0).unwrap().batch.events.into_iter();
    assert_eq!(
        commands
            .filter(|(_, e)| matches!(e, Event::RecordSet { .. }))
            .count(),
        1
    );
    assert_eq!(
        host.world().order_bodies[&(ankh(), "issues/2".into())].1,
        json!([12, 9])
    );
    for body in [
        json!({}),
        json!(["Hogswatch"]),
        json!([null]),
        json!([true]),
        json!([0]),
        json!([4.5]),
        json!([-1]),
    ] {
        let mut w = world();
        run(&mut w, &set("issues/2", body.clone(), Some(0))).unwrap();
        assert!(
            crate::records::record_event(&w, None, &move_item(End, Some(1)))
                .unwrap_err()
                .contains("malformed")
        );
        assert_eq!(w.order_bodies[&(ankh(), "issues/2".into())].1, body);
    }
    let mut w = world();
    let too_many: Vec<u64> = (1..20000).collect();
    assert!(
        crate::records::record_event(&w, None, &ordering(2, None, End, &too_many, Some(0)))
            .unwrap_err()
            .contains("bytes")
    );
    w.claims = Some(Claims {
        daemon: "carrot".into(),
        others: [(Stream::Project(ankh()), "vimes".into())].into(),
        ..Claims::default()
    });
    assert!(
        crate::records::record_event(&w, None, &first)
            .unwrap_err()
            .contains("vimes")
    );
    assert!(
        crate::records::record_event(&w, Some(&AgentId::new("carrot")), &first)
            .unwrap_err()
            .contains("agent")
    );
    assert!(w.order_bodies.is_empty());
}
