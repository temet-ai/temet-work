use std::sync::Arc;

use serde_json::Value;
use temet_work_core::work::block_on;
use temet_work_core::write::{Progress, Write, Written};
use temet_work_core::{Command, Event, Outcome, Part, World};

use crate::contract::{self, Harness};
use crate::fake::FakeMirror;
use crate::{After, Failure, Mirrors, RETRY_MS, WriteContext};

const REPO: &str = "ankh-morpork/watch";

struct Fake(Arc<FakeMirror>);

impl Harness for Fake {
    fn repo(&self) -> String {
        REPO.into()
    }

    fn issue(&self) -> u64 {
        self.0.open(REPO, 100, "Sam Vimes's boots");
        100
    }

    fn milestone(&self) -> u64 {
        self.0.add_milestone(REPO, 1, "Night Watch");
        1
    }

    fn pull(&self) -> u64 {
        7
    }

    fn lose_next_answer(&mut self) {
        self.0.lose(1);
    }

    fn writes(&self) -> usize {
        self.0.made().len()
    }
}

#[test]
fn the_fake_passes_the_contract() {
    contract::check_fake_rows();
    let fake = Arc::new(FakeMirror::default());
    assert_eq!(contract::check(fake.clone(), &mut Fake(fake)), Ok(()));
}

fn kettle() -> Write {
    Write::Issue {
        title: "The Watch needs a new kettle".into(),
        body: "Nobby broke it.".into(),
        labels: vec!["area: watch".into()],
        milestone: Some(3),
    }
}

fn part() -> (Mirrors, Arc<FakeMirror>) {
    let fake = Arc::new(FakeMirror::default());
    let mut part = Mirrors::default();
    part.add(fake.clone());
    (part, fake)
}

/// Applies the events `command` becomes at `at_ms`.
fn send(world: &mut World, at_ms: u64, command: &Command) -> Result<usize, String> {
    let events = world.events(None, command)?;
    for e in &events {
        world.apply_at(at_ms, e);
    }
    Ok(events.len())
}

fn write(id: &str, write: Write) -> Command {
    Command::Write {
        guard: Default::default(),
        repo: REPO.into(),
        id: id.into(),
        write,
    }
}

/// Calls the part at `now_ms`, runs the work it asks for in place, applies
/// what each brings back, and returns the events, its own and the work's.
fn round(part: &mut Mirrors, world: &mut World, now_ms: u64) -> Vec<Event> {
    let due = part.due(world, now_ms);
    let mut events = due.events;
    for e in &events {
        world.apply_at(now_ms, e);
    }
    for work in due.work {
        let note = work.wait();
        match part.settled(note, world, now_ms) {
            Outcome::Done { events: more, .. } => {
                for e in &more {
                    world.apply_at(now_ms, e);
                }
                events.extend(more);
            }
            Outcome::NotMine => (),
            other => panic!("settled gave {other:?}"),
        }
    }
    events
}

#[test]
fn a_write_sent_twice_with_one_id_is_made_once() {
    let (mut part, fake) = part();
    let mut world = World::default();
    round(&mut part, &mut world, 1_000);
    assert_eq!(send(&mut world, 2_000, &write("omit-1", kettle())), Ok(1));
    assert_eq!(send(&mut world, 2_100, &write("omit-1", kettle())), Ok(0));
    let events = round(&mut part, &mut world, 2_200);
    assert_eq!(
        events,
        [Event::WriteDone {
            id: "omit-1".into(),
            repo: REPO.into(),
            done: Written::Issue {
                issue: 1,
                url: format!("https://example.com/{REPO}/issues/1"),
            },
        }]
    );
    assert_eq!(send(&mut world, 2_300, &write("omit-1", kettle())), Ok(0));
    assert_eq!(round(&mut part, &mut world, 2_400), []);
    assert_eq!(fake.made().len(), 1);
    assert_eq!(world.writes["omit-1"].asked_ms, 2_000);
    assert_eq!(world.writes["omit-1"].finished_ms, Some(2_200));
}

#[test]
fn an_id_sent_with_another_write_is_refused() {
    let mut world = World::default();
    assert_eq!(send(&mut world, 1, &write("omit-1", kettle())), Ok(1));
    let other = Write::Labels {
        issue: 2,
        labels: Vec::new(),
    };
    let refused = send(&mut world, 2, &write("omit-1", other)).expect_err("refused");
    assert!(refused.contains("another write"), "{refused}");
    assert!(send(&mut world, 3, &write("a b", kettle())).is_err());
}

#[test]
fn a_write_whose_answer_was_lost_is_found_and_not_made_again() {
    let (mut part, fake) = part();
    let mut world = World::default();
    round(&mut part, &mut world, 1_000);
    send(&mut world, 2_000, &write("omit-2", kettle())).expect("asked");
    fake.lose(1);
    assert_eq!(round(&mut part, &mut world, 2_000), []);
    let due = part.due(&world, 2_001);
    assert!(due.work.is_empty());
    assert_eq!(due.next_ms, Some(2_000 + RETRY_MS));
    let events = round(&mut part, &mut world, 2_000 + RETRY_MS);
    assert!(
        matches!(
            &events[..],
            [Event::WriteDone {
                done: Written::Issue { issue: 1, .. },
                ..
            }]
        ),
        "{events:?}"
    );
    assert_eq!(fake.made().len(), 1);
}

#[test]
fn a_write_from_an_earlier_process_is_looked_for_first() {
    let (mut part, fake) = part();
    let mut world = World::default();
    send(&mut world, 500, &write("omit-3", kettle())).expect("asked");
    use crate::Mirror;
    block_on(fake.write(
        REPO,
        &kettle(),
        &WriteContext {
            id: "omit-3".into(),
            image_branch: None,
        },
    ))
    .expect("made");
    let events = round(&mut part, &mut world, 1_000);
    assert!(
        matches!(
            &events[..],
            [Event::WriteDone {
                done: Written::Issue { issue: 1, .. },
                ..
            }]
        ),
        "{events:?}"
    );
    assert_eq!(fake.made().len(), 1, "made only by the earlier process");
}

#[test]
fn a_refused_write_fails_and_a_rate_limit_waits() {
    let (mut part, fake) = part();
    let mut world = World::default();
    round(&mut part, &mut world, 1_000);
    send(&mut world, 2_000, &write("omit-4", kettle())).expect("asked");
    fake.fail(Failure::new(
        After::Wait(Some(90_000)),
        "API rate limit exceeded",
        Some(429),
    ));
    assert_eq!(round(&mut part, &mut world, 2_000), []);
    assert_eq!(part.due(&world, 3_000).next_ms, Some(90_000));
    fake.fail(Failure::new(After::Refused, "Validation Failed", Some(422)));
    let events = round(&mut part, &mut world, 90_000);
    assert_eq!(
        events,
        [Event::WriteFailed {
            id: "omit-4".into(),
            repo: REPO.into(),
            kind: "issue".into(),
            why: "Validation Failed".into(),
            status: Some(422),
        }]
    );
    assert!(matches!(
        world.writes["omit-4"].progress,
        Progress::Failed { .. }
    ));
    assert!(fake.made().is_empty());
}

#[test]
fn a_write_with_no_answer_fails_after_its_tries() {
    let (mut part, fake) = part();
    let mut world = World::default();
    round(&mut part, &mut world, 1_000);
    let labels = Write::Labels {
        issue: 9,
        labels: vec!["plan".into()],
    };
    let mut command = write("omit-5", labels);
    command
        .set_guard(temet_work_core::version::Guard::FORCE)
        .unwrap();
    send(&mut world, 2_000, &command).expect("asked");
    let mut now = 2_000;
    let mut last = Vec::new();
    for _ in 0..crate::MOST_TRIES {
        fake.fail(Failure::new(After::Unknown, "timed out", None));
        last = round(&mut part, &mut world, now);
        now += 60_000;
    }
    assert!(
        matches!(&last[..], [Event::WriteFailed { why, status: None, .. }] if why.contains("no answer after 3 tries")),
        "{last:?}"
    );
}

#[test]
fn a_pull_request_page_is_asked_of_the_service_that_holds_the_repository() {
    let (mut part, fake) = part();
    let world = World::default();
    let ask = |part: &mut Mirrors, repo: &str| {
        part.read(
            &world,
            &Command::Pull {
                repo: repo.into(),
                number: 12,
                sha: "c0ffee1".into(),
            },
        )
        .expect("the part answers pull")
        .and_then(|a| a.wait())
    };
    let page: Value = serde_json::from_str(&ask(&mut part, REPO).expect("a page")).expect("JSON");
    assert_eq!(page["number"], 12);
    assert_eq!(page["sha"], "c0ffee1");
    assert_eq!(page["files"][0]["filename"], "src/bell.rs");
    assert_eq!(fake.pulls(), 1);
    assert_eq!(fake.reads(), 0, "no state read for a page");
    let other = ask(&mut part, "nowhere:ankh-morpork/watch").expect_err("no such service");
    assert!(other.contains("no service"), "{other}");
}

#[test]
fn a_service_without_pages_refuses_a_pull_request_page() {
    struct Bare;
    impl crate::Mirror for Bare {
        fn id(&self) -> &'static str {
            "bare"
        }
        fn state<'a>(&'a self, _: &'a str) -> crate::Call<'a, Value> {
            Box::pin(async { Ok(Value::Null) })
        }
        fn write<'a>(
            &'a self,
            _: &'a str,
            _: &'a Write,
            _: &'a WriteContext,
        ) -> crate::Call<'a, Written> {
            Box::pin(async { Err(Failure::new(After::Refused, "no", None)) })
        }
        fn find<'a>(
            &'a self,
            _: &'a str,
            _: &'a Write,
            _: u64,
            _: &'a WriteContext,
        ) -> crate::Call<'a, Option<Written>> {
            Box::pin(async { Ok(None) })
        }
    }
    let refused = block_on(crate::Mirror::pull(&Bare, REPO, 12, "c0ffee1")).expect_err("refused");
    assert_eq!(refused.after, After::Refused);
    assert!(refused.why.contains("bare service"), "{}", refused.why);
}

#[test]
fn the_state_carries_the_repositorys_writes() {
    let (mut part, fake) = part();
    let mut world = World::default();
    fake.open(REPO, 4, "Vimes's cigars");
    round(&mut part, &mut world, 1_000);
    send(&mut world, 2_000, &write("omit-6", kettle())).expect("asked");
    let state = |part: &mut Mirrors, world: &World| -> Value {
        let answer = part
            .read(world, &Command::Repo { repo: REPO.into() })
            .expect("the part answers repo")
            .expect("an answer");
        serde_json::from_str(&answer.wait().expect("a state")).expect("JSON")
    };
    let pending = state(&mut part, &world)["pending"].clone();
    assert_eq!(pending[0]["id"], "omit-6");
    assert_eq!(pending[0]["kind"], "issue");
    assert_eq!(pending[0]["state"], "pending");
    assert_eq!(pending[0]["sent_ms"], 2_000);
    assert_eq!(pending[0]["title"], "The Watch needs a new kettle");
    assert_eq!(pending[0]["milestone"], 3);
    assert_eq!(pending[0]["issue"], Value::Null);
    round(&mut part, &mut world, 3_000);
    let s = state(&mut part, &world);
    assert_eq!(s["pending"][0]["state"], "done");
    assert_eq!(s["pending"][0]["issue"], 5);
    assert!(
        s["issues"]
            .as_array()
            .expect("issues")
            .iter()
            .any(|i| i["number"] == 5)
    );
    round(&mut part, &mut world, 3_000 + crate::KEPT_MS);
    assert_eq!(
        state(&mut part, &world)["pending"],
        Value::Array(Vec::new())
    );
    let other = part
        .read(
            &world,
            &Command::Repo {
                repo: "ankh-morpork/guild".into(),
            },
        )
        .expect("answers")
        .expect("an answer")
        .wait()
        .expect("a state");
    assert!(other.contains(r#""pending":[]"#), "{other}");
}

#[test]
fn delayed_reads_keep_their_revision_and_forced_writes_run_in_acceptance_order() {
    use temet_work_core::version::{Guard, MirrorObject};
    let (mut part, fake) = part();
    let mut world = World::default();
    fake.open(REPO, 12, "Mend the clock");
    round(&mut part, &mut world, 1);
    let repo = Command::Repo { repo: REPO.into() };
    let delayed = part.read(&world, &repo).unwrap().unwrap();
    for (id, title) in [
        ("vimes-last", "Mend the lamps"),
        ("carrot-first", "Mend the gate"),
    ] {
        let command = Command::Write {
            repo: format!("fake:{REPO}"),
            id: id.into(),
            write: Write::IssueEdit {
                issue: 12,
                title: Some(title.into()),
                body: None,
            },
            guard: Guard::FORCE,
        };
        send(&mut world, 2, &command).unwrap();
    }
    assert!(matches!(round(&mut part, &mut world, 2).as_slice(),
        [Event::WriteDone { id, .. }] if id == "vimes-last"));
    assert_eq!(fake.made().len(), 1);
    assert!(matches!(round(&mut part, &mut world, 2).as_slice(),
        [Event::WriteDone { id, .. }] if id == "carrot-first"));
    assert_eq!(fake.made().len(), 2);

    let read = |answer: temet_work_core::Answer| {
        let state: Value = serde_json::from_str(&answer.wait().unwrap()).unwrap();
        state["issues"][0]["version"].clone()
    };
    let current = read(part.read(&world, &repo).unwrap().unwrap());
    let earlier = read(delayed);
    assert_ne!(current, earlier);
    let (repo, mark) = part
        .mirror_mark(&world, REPO, MirrorObject::Issue(12))
        .unwrap();
    let key = temet_work_core::version::mirror_key(&repo, MirrorObject::Issue(12));
    world.mirror_marks.insert(key, mark.unwrap());
    let command = Command::Write {
        repo,
        id: "vimes-retry".into(),
        write: Write::IssueEdit {
            issue: 12,
            title: Some("Mend the clock".into()),
            body: None,
        },
        guard: Guard {
            expect: Some(serde_json::from_value(earlier).unwrap()),
            force: false,
        },
    };
    assert_eq!(
        serde_json::to_value(
            world
                .versioned_events(None, &command)
                .unwrap_err()
                .current
                .unwrap()
        )
        .unwrap(),
        current
    );
    assert_eq!(fake.reads(), 2);
    assert_eq!(fake.made().len(), 2);
}
