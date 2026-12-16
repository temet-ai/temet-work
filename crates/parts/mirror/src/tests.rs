use std::collections::BTreeMap;
use std::sync::Arc;
use temet_work_core::Commands as _;

use serde_json::{Value, json};
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::ClosedPull;
use temet_work_core::work::block_on;
use temet_work_core::write::{Progress, Write, Written};
use temet_work_core::{Command, Event, Outcome, Part, World};

use crate::contract::{self, Harness};
use crate::fake::FakeMirror;
use crate::{
    After, CompactIssue, Failure, IssueKey, IssueRow, LinkedBranchHint, Mirrors, PullLinkHints,
    PullPage, PullRow, RETRY_MS, RowLabel, WriteContext,
};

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
        depends_on: Vec::new(),
        workflow: None,
        milestone_name: None,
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
    let mut issue = kettle();
    if let Write::Issue { depends_on, .. } = &mut issue {
        *depends_on = vec![1, 7, 7, 9]
    }
    let command = write("boots", issue);
    send(&mut world, 100000, &command).unwrap();
    round(&mut part, &mut world, 100000);
    round(&mut part, &mut world, 101000);
    assert_eq!(fake.block_calls(), 0, "self link");
    fake.fail(Failure::new(After::Wait(Some(120000)), "wait", Some(429)));
    round(&mut part, &mut world, 102000);
    let mut part = Mirrors::default();
    part.add(fake.clone());
    for (attempt, at) in [120000, 130000, 150000].into_iter().enumerate() {
        let waiting = part.due(&world, at - 1);
        assert!(waiting.work.is_empty());
        assert_eq!(waiting.next_ms, Some(at));
        fake.fail(Failure::new(After::Unknown, "timed out", None));
        round(&mut part, &mut world, at);
        assert_eq!(fake.block_calls(), attempt + 2);
    }
    round(&mut part, &mut world, 151000);
    round(&mut part, &mut world, 152000);
    let record = &world.writes["boots"];
    assert!(
        matches!(&record.progress,Progress::Failed{issue:Some(1),why,..} if why.contains("#1") && why.contains("#7") && why.contains("3 tries"))
    );
    let links = &record.creation.as_ref().unwrap().links;
    assert_eq!(links.len(), 3);
    assert_eq!(links[2].blocker, 9);
    assert!(links[2].error.is_none());
    assert_eq!(send(&mut world, 153000, &command), Ok(0));
    assert!(round(&mut part, &mut world, 154000).is_empty());
    assert_eq!(fake.block_calls(), 5);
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
                project: None,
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

#[test]
fn a_service_without_pages_refuses_a_pull_request_page() {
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

    let mut issue = kettle();
    if let Write::Issue { depends_on, .. } = &mut issue {
        *depends_on = vec![4, 4];
    }
    let mut command = write("watch-6", issue);
    if let Command::Write { repo, .. } = &mut command {
        *repo = format!("fake:{REPO}");
    }
    let at = 4000 + crate::KEPT_MS;
    send(&mut world, at, &command).unwrap();
    for now in [at, at + 1, at + 2] {
        round(&mut part, &mut world, now);
    }
    let links = |state: &Value| {
        state["issues"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["number"] == 6)
            .unwrap()["depends"]
            .clone()
    };
    let s = state(&mut part, &world);
    assert_eq!(s["pending"][0]["linked"], json!([4]));
    assert_eq!(links(&s), json!([4]));
    assert_eq!(
        crate::pending(&world, &format!("clacks:{REPO}"), at + 2),
        json!([])
    );
    assert!(crate::recent_writes(&world, &format!("clacks:{REPO}"), at + 2).is_empty());
    round(&mut part, &mut world, at + 2 + crate::RECENT_MS);
    let later = state(&mut part, &world);
    assert_eq!(later["pending"][0]["linked"], json!([4]));
    assert_eq!(links(&later), Value::Null);
    assert_eq!(fake.block_calls(), 1);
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

fn listing_fixture() -> (
    Arc<FakeMirror>,
    crate::global::GlobalWrites,
    ProjectId,
    World,
) {
    use crate::global::GlobalWrites;
    use temet_work_core::{Claims, ids::ProjectId};
    let fake = Arc::new(FakeMirror::default());
    let service = fake.clone();
    let part = GlobalWrites::new(move || {
        let mut mirrors = Mirrors::default();
        mirrors.add(service.clone());
        mirrors.add(Arc::new(Bare));
        mirrors
    });
    let project = ProjectId::new("watch");
    let mut world = World {
        claims: Some(Claims::default()),
        ..World::default()
    };
    world.apply(&Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: "Ankh-Morpork/Watch".into(),
        code_host: Some("bare".into()),
        repo: Some("ankh-morpork/clacks".into()),
    });
    (fake, part, project, world)
}

#[test]
fn list_uses_one_compact_lookup() {
    use crate::global::GlobalWrites;
    let (fake, mut part, project, mut world) = listing_fixture();
    let list = Command::List {
        project: project.clone(),
    };
    let check = |count| {
        assert_eq!(fake.row_reads(), (count, 0));
        assert_eq!((fake.reads(), fake.pulls(), fake.finds()), (0, 0, 0));
        assert!(fake.contexts().is_empty() && fake.made().is_empty());
    };
    let read = |part: &mut GlobalWrites, world: &World| {
        part.read(world, &list)
            .unwrap()
            .and_then(|answer| answer.wait())
            .map(|text| serde_json::from_str::<Value>(&text).unwrap())
    };
    assert!(part.due(&world, 1).work.is_empty());
    check(0);
    assert!(read(&mut part, &world).unwrap_err().contains("no complete"));
    check(1);
    fake.sync_rows(REPO, Ok((vec![], vec![]))).unwrap();
    assert_eq!(
        read(&mut part, &world).unwrap(),
        serde_json::json!({"milestones":[],"issues":[]})
    );
    check(2);
    let publish = |title: &str| {
        fake.sync_rows(
            REPO,
            Ok((
                vec![crate::IssueRow {
                    number: 12,
                    title: title.into(),
                    milestone: None,
                    labels: vec![],
                    state: "open".into(),
                    updated_at: None,
                    closed_at: None,
                    mark: title.into(),
                }],
                vec![],
            )),
        )
        .unwrap();
    };
    publish("Lamp");
    for (id, repo) in [
        ("vimes", REPO),
        ("carrot", "fake:ANKH-MORPORK/Watch"),
        ("guild", "bare:ankh-morpork/watch"),
        ("clacks", "ankh-morpork/clacks"),
    ] {
        world.apply_at(
            2,
            &Event::WriteAsked {
                id: id.into(),
                repo: repo.into(),
                write: Write::IssueEdit {
                    issue: 12,
                    title: Some(id.into()),
                    body: None,
                },
            },
        );
    }
    let pending = read(&mut part, &world).unwrap();
    assert_eq!(
        pending["issues"][0]["pending"],
        serde_json::json!(["vimes", "carrot"])
    );
    check(3);
    let delayed = part.read(&world, &list).unwrap().unwrap();
    for id in ["vimes", "carrot", "guild", "clacks"] {
        world.apply_at(
            3,
            &Event::WriteDone {
                id: id.into(),
                repo: REPO.into(),
                done: Written::IssueEdit {
                    issue: 12,
                    title: Some(id.into()),
                    body: None,
                    updated_at: None,
                },
            },
        );
    }
    let lag = read(&mut part, &world).unwrap();
    assert_eq!(lag["issues"][0]["title"], "carrot");
    assert_eq!(lag["issues"][0]["pending"], serde_json::json!([]));
    check(4);
    publish("carrot");
    assert_eq!(
        read(&mut part, &world).unwrap()["issues"][0]["title"],
        "carrot"
    );
    check(5);
    world.claims.as_mut().unwrap().global = true;
    assert!(part.due(&world, 4).work.is_empty());
    check(5);
    assert!(delayed.wait().unwrap_err().contains("newer"));
    check(6);
    publish("Bell");
    assert_eq!(
        read(&mut part, &world).unwrap()["issues"][0]["title"],
        "Bell"
    );
    check(7);
    world.projects.get_mut(&project).unwrap().tracker = "bare".into();
    assert!(
        read(&mut part, &world)
            .unwrap_err()
            .contains("does not support open listings")
    );
    for tracker in ["", "missing"] {
        world.projects.get_mut(&project).unwrap().tracker = tracker.into();
        assert!(
            read(&mut part, &world).is_err_and(|e| e.contains("tracker")),
            "{tracker}"
        );
    }
    check(7);
    world.projects.get_mut(&project).unwrap().tracker = "fake".into();
    let mut host = temet_work_core::Host::new(world, vec![Box::new(part)]);
    let followed = host.follow_listing(&project, 5).unwrap();
    let value = serde_json::to_value(followed).unwrap();
    assert_eq!(
        value["changes"][0]["put"]["list"]["row"]["issue"]["title"],
        "Bell"
    );
    check(8);
}

#[test]
fn follow_list_uses_the_local_compact_generation() {
    let (fake, mut part, project, mut world) = listing_fixture();
    let check = |count| {
        assert_eq!(fake.row_reads(), (count, 0));
        assert_eq!((fake.reads(), fake.pulls(), fake.finds()), (0, 0, 0));
        assert!(fake.contexts().is_empty() && fake.made().is_empty());
    };
    let alias = ProjectId::new("night");
    world.apply(&Event::ProjectAdded {
        project: alias.clone(),
        tracker: "fake".into(),
        name: REPO.into(),
        code_host: None,
        repo: None,
    });
    world.projects.get_mut(&project).unwrap().tracker = "bare".into();
    assert!(
        part.listing_source(&world, &project, true)
            .unwrap()
            .is_err_and(|e| e.contains("does not support"))
    );
    check(0);
    world.projects.get_mut(&project).unwrap().tracker = "fake".into();
    assert!(part.due(&world, 1).work.is_empty());
    let mut host = temet_work_core::Host::new(world, vec![Box::new(part)]);
    assert!(
        host.follow_listing(&project, 2)
            .unwrap_err()
            .contains("no complete")
    );
    check(1);
    fake.sync_rows(REPO, Ok((vec![], vec![]))).unwrap();
    assert!(
        matches!(host.follow_listing(&project, 3), Ok(temet_work_core::Reply::Changed { changes, .. }) if changes.is_empty())
    );
    check(2);
    let publish = |labels| {
        fake.sync_rows(
            REPO,
            Ok((
                vec![crate::IssueRow {
                    number: 12,
                    title: "Bell".into(),
                    milestone: None,
                    labels,
                    state: "open".into(),
                    updated_at: None,
                    closed_at: None,
                    mark: "Bell".into(),
                }],
                vec![],
            )),
        )
        .unwrap()
    };
    publish(vec![]);
    host.refresh_listing(&project, 4).unwrap();
    assert_eq!(host.take_listing_changes().len(), 1);
    assert_eq!(host.listing_source(&alias, false).unwrap().generation, 2);
    publish(vec![]);
    let hear = |host: &mut temet_work_core::Host| {
        let temet_work_core::Reply::Changed { changes, .. } =
            host.follow_listing(&project, 1_000_000).unwrap()
        else {
            panic!()
        };
        assert_eq!(changes.len(), 1);
        changes
    };
    let first = hear(&mut host);
    assert_eq!(hear(&mut host), first);
    check(3);
    assert!(host.changed_listings(|_| true).is_empty());
    check(3);
    assert_eq!(fake.generation_reads(), 2);
    publish(vec![RowLabel {
        name: "night".into(),
        color: "#223344".into(),
    }]);
    assert_eq!(
        host.changed_listings(|_| true),
        std::slice::from_ref(&project)
    );
    check(3);
    host.refresh_listing(&project, 1_000_001).unwrap();
    let kept = host.take_listing_changes();
    assert_eq!(kept.len(), 1);
    let changes = kept[0].changes.as_ref().unwrap();
    assert_eq!(changes.len(), 1);
    assert_ne!(**changes, first);
    assert_eq!(**changes, hear(&mut host));
    assert!(host.changed_listings(|_| true).is_empty());
    assert!(host.changed_listings(|_| false).is_empty());
    check(4);
    assert_eq!(**changes, hear(&mut host));
    check(5);
    assert_eq!(fake.generation_reads(), 4);
}

fn compact_issue(number: u64, title: &str, state: &str) -> CompactIssue {
    CompactIssue {
        number,
        title: title.into(),
        milestone: Some(1),
        labels: vec![RowLabel {
            name: "area: watch".into(),
            color: "#d94fb0".into(),
        }],
        state: state.into(),
        updated_at: Some("2026-12-10T10:00:00Z".into()),
        closed_at: (state == "closed").then(|| "2026-12-10T10:00:00Z".into()),
    }
}

fn pull_row(number: u64, branch: &str, hints: PullLinkHints) -> PullRow {
    PullRow {
        number,
        title: format!("PR #{number}"),
        state: "open".into(),
        sha: format!("sha{number:04}"),
        branch: branch.into(),
        draft: false,
        checks: "passed".into(),
        hints,
    }
}

fn pull_page_value(repo: &str, number: u64, sha: &str, branch: &str, body: &str) -> Value {
    json!({
        "repo": repo,
        "number": number,
        "sha": sha,
        "state": "open",
        "branch": branch,
        "body": body,
        "files": [{"filename": "src/bell.rs", "status": "modified", "patch": "+ring"}],
        "commits": [],
        "reviews": [],
        "review_comments": [],
        "comments": [],
        "compare": {"ahead_by": 1, "behind_by": 0, "status": "ahead"},
        "failed": [],
    })
}

fn add_project(
    world: &mut World,
    project: &str,
    tracker: &str,
    tracker_name: &str,
    code_host: &str,
    repo: &str,
) {
    world.apply_at(
        100,
        &Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: tracker.into(),
            name: tracker_name.into(),
            code_host: Some(code_host.into()),
            repo: Some(repo.into()),
        },
    );
}

fn associate_pull(
    world: &mut World,
    project: &str,
    issue_key: &str,
    pr_number: &str,
    closed: bool,
) {
    let issue = IssueId::new(project, issue_key);
    world.apply_at(
        200,
        &Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: format!("Issue {issue_key}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    );
    world.apply_at(
        300,
        &Event::PullRequestReady {
            issue: issue.clone(),
            pull: Some(pr_number.into()),
            pulls: BTreeMap::new(),
            replies: Vec::new(),
            tests: None,
        },
    );
    if closed {
        world
            .issues
            .get_mut(&issue)
            .expect("issue")
            .pulls
            .remove(&ProjectId::new(project));
        world.issues.get_mut(&issue).expect("issue").closed.insert(
            ProjectId::new(project),
            ClosedPull {
                number: pr_number.into(),
                branch: Some("old-branch".into()),
            },
        );
    }
}

fn list(part: &mut Mirrors, world: &World, project: &str) -> Result<Vec<Value>, String> {
    let raw = part
        .read(
            world,
            &Command::Pulls {
                project: ProjectId::new(project),
            },
        )
        .expect("answers pulls")?
        .wait()?;
    Ok(serde_json::from_str(&raw).expect("JSON array"))
}

#[test]
fn collection_and_pull_page_resolve_identical_issues_and_reflect_issue_changes() {
    let (mut part, fake) = part();
    let mut world = World::default();
    add_project(&mut world, "watch", "fake", REPO, "fake", REPO);
    add_project(
        &mut world,
        "klatch",
        "fake",
        "klatch/watch",
        "fake",
        "klatch/watch",
    );
    associate_pull(&mut world, "watch", "7", "10", false);
    associate_pull(&mut world, "klatch", "99", "10", false);
    associate_pull(&mut world, "watch", "8", "15", true);

    fake.sync_rows(
        REPO,
        Ok((
            vec![
                IssueRow {
                    number: 1,
                    title: "Watch issue 1".into(),
                    milestone: Some(1),
                    labels: vec![RowLabel {
                        name: "watch".into(),
                        color: "#112233".into(),
                    }],
                    state: "open".into(),
                    updated_at: Some("2026-12-10T00:00:00Z".into()),
                    closed_at: None,
                    mark: "m1".into(),
                },
                IssueRow {
                    number: 2,
                    title: "Watch issue 2".into(),
                    milestone: None,
                    labels: Vec::new(),
                    state: "open".into(),
                    updated_at: Some("2026-12-10T00:00:00Z".into()),
                    closed_at: None,
                    mark: "m2".into(),
                },
                IssueRow {
                    number: 3,
                    title: "Linked branch issue 3".into(),
                    milestone: None,
                    labels: Vec::new(),
                    state: "open".into(),
                    updated_at: Some("2026-12-10T00:00:00Z".into()),
                    closed_at: None,
                    mark: "m3".into(),
                },
                IssueRow {
                    number: 7,
                    title: "Explicit issue 7 v1".into(),
                    milestone: Some(2),
                    labels: Vec::new(),
                    state: "open".into(),
                    updated_at: Some("2026-12-10T01:00:00Z".into()),
                    closed_at: None,
                    mark: "m7".into(),
                },
                IssueRow {
                    number: 8,
                    title: "Closed-PR explicit issue 8".into(),
                    milestone: None,
                    labels: Vec::new(),
                    state: "open".into(),
                    updated_at: Some("2026-12-10T02:00:00Z".into()),
                    closed_at: None,
                    mark: "m8".into(),
                },
            ],
            Vec::new(),
        )),
    )
    .unwrap();
    fake.set_compact_issue(
        "klatch/watch",
        "1",
        Some(compact_issue(1, "Klatch issue 1", "open")),
    );
    fake.set_compact_issue(
        "klatch/watch",
        "99",
        Some(compact_issue(99, "Klatch issue 99", "open")),
    );
    fake.set_linked_branches(REPO, Ok(BTreeMap::from([("misc".into(), 3)])));

    let hints_10 = PullLinkHints {
        branch_issue: Some(1),
        body_issue: Some(2),
        linked_branch: LinkedBranchHint::Issue(3),
        branch: "issue-1".into(),
    };
    let hints_11 = PullLinkHints {
        branch_issue: Some(1),
        body_issue: Some(2),
        linked_branch: LinkedBranchHint::None,
        branch: "issue-1-fix".into(),
    };
    let hints_12 = PullLinkHints {
        branch_issue: None,
        body_issue: Some(2),
        linked_branch: LinkedBranchHint::Issue(3),
        branch: "misc".into(),
    };
    let hints_13 = PullLinkHints {
        branch_issue: None,
        body_issue: None,
        linked_branch: LinkedBranchHint::Issue(3),
        branch: "misc".into(),
    };
    let hints_14 = PullLinkHints {
        branch_issue: None,
        body_issue: Some(404),
        linked_branch: LinkedBranchHint::None,
        branch: "missing-issue".into(),
    };
    let hints_15 = PullLinkHints {
        branch_issue: None,
        body_issue: None,
        linked_branch: LinkedBranchHint::None,
        branch: "closed-pr".into(),
    };
    let hints_16 = PullLinkHints {
        branch_issue: None,
        body_issue: None,
        linked_branch: LinkedBranchHint::None,
        branch: "unlinked".into(),
    };

    let mut draft = pull_row(11, "issue-1-fix", hints_11.clone());
    draft.draft = true;
    draft.checks = "running".into();
    let closed = |number, state: &str| PullRow {
        state: state.into(),
        ..pull_row(number, "closed-pr", hints_15.clone())
    };
    let cutoff = 1_000_000_000;
    fake.set_dated_pulls(
        REPO,
        cutoff + 604_800_000,
        vec![
            (pull_row(10, "issue-1", hints_10.clone()), None, None),
            (draft, None, None),
            (pull_row(12, "misc", hints_12.clone()), None, None),
            (pull_row(13, "misc", hints_13.clone()), None, None),
            (pull_row(14, "missing-issue", hints_14.clone()), None, None),
            (closed(15, "merged"), Some(cutoff), Some(cutoff - 1)),
            (pull_row(16, "unlinked", hints_16.clone()), None, None),
            (closed(17, "closed"), None, Some(cutoff)),
            (closed(18, "merged"), Some(cutoff - 1), Some(cutoff)),
            (closed(19, "closed"), None, Some(cutoff - 1)),
            (closed(20, "closed"), None, None),
        ],
    );
    for (number, hints, body) in [
        (10, hints_10, "Closes #2"),
        (11, hints_11, "Closes #2"),
        (12, hints_12, "Closes #2"),
        (
            13,
            PullLinkHints {
                linked_branch: LinkedBranchHint::Unchecked,
                ..hints_13
            },
            "",
        ),
        (14, hints_14, "Closes #404"),
        (15, hints_15, ""),
        (16, hints_16, ""),
    ] {
        let mut page = pull_page_value(
            REPO,
            number,
            &format!("sha{number:04}"),
            &hints.branch,
            body,
        );
        if number == 15 {
            page["state"] = json!("merged");
        }
        fake.set_pull_page(REPO, number, Ok(PullPage { page, hints }));
    }

    let due = part.due(&world, 1_000);
    assert!(due.work.is_empty());
    assert_eq!(fake.pull_collection_reads(), 0);
    assert_eq!(fake.pulls(), 0);
    assert_eq!(fake.reads(), 0);
    assert_eq!(fake.issue_row_reads(), 0);
    assert_eq!(fake.linked_branch_reads(), 0);

    let rows = list(&mut part, &world, "watch").expect("resolved");
    assert_eq!(fake.pull_collection_reads(), 1);
    assert_eq!(fake.pulls(), 0);
    assert_eq!(fake.reads(), 0);
    assert_eq!(fake.issue_row_reads(), 1);
    assert_eq!(fake.linked_branch_reads(), 0);
    assert_eq!(
        rows.iter()
            .map(|r| r["number"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [10, 11, 12, 13, 14, 15, 16, 17]
    );
    let by_num = |n: u64| rows.iter().find(|r| r["number"] == n).expect("row");
    assert_eq!(by_num(10)["issue"]["title"], "Explicit issue 7 v1");
    assert_eq!(
        *by_num(11),
        json!({
            "number":11, "title":"PR #11", "state":"open", "sha":"sha0011",
            "branch":"issue-1-fix", "draft":true, "checks":"running",
            "issue_key":{"service":"fake","source":REPO,"key":"1"},
            "issue":{"number":1,"title":"Watch issue 1","milestone":1,
                     "labels":[{"name":"watch","color":"#112233"}],"state":"open",
                     "updated_at":"2026-12-10T00:00:00Z","closed_at":null}
        })
    );
    for (number, key) in [
        (10, "7"),
        (11, "1"),
        (12, "2"),
        (13, "3"),
        (14, "404"),
        (15, "8"),
    ] {
        assert_eq!(
            by_num(number)["issue_key"],
            IssueKey::new("fake", REPO, key).to_json(),
            "PR #{number}"
        );
    }
    assert_eq!(by_num(14)["issue"], Value::Null);
    assert_eq!(by_num(15)["state"], "merged");
    assert_eq!(by_num(17)["state"], "closed");
    for number in [16, 17] {
        assert_eq!(by_num(number)["issue_key"], Value::Null, "PR #{number}");
        assert_eq!(by_num(number)["issue"], Value::Null, "PR #{number}");
    }

    let read_page = |part: &mut Mirrors, world: &World, number: u64, sha: &str| -> Value {
        let raw = part
            .read(
                world,
                &Command::Pull {
                    project: None,
                    repo: REPO.into(),
                    number,
                    sha: sha.into(),
                },
            )
            .expect("answers pull")
            .and_then(|a| a.wait())
            .expect("page");
        serde_json::from_str(&raw).expect("JSON")
    };

    for num in 10..=16 {
        let row = by_num(num);
        let page = read_page(&mut part, &world, num, row["sha"].as_str().unwrap());
        assert_eq!(page["issue_key"], row["issue_key"], "PR #{num}");
        assert_eq!(page["issue"], row["issue"], "PR #{num}");
    }
    assert_eq!(fake.pulls(), 7);
    assert_eq!(fake.pull_collection_reads(), 1);
    assert_eq!(
        fake.reads(),
        0,
        "page reads never run a full repo state read"
    );
    assert_eq!(
        fake.linked_branch_reads(),
        1,
        "only PR 13 needed linked-branch fallback"
    );

    fake.set_compact_issue(
        REPO,
        "7",
        Some(compact_issue(7, "Explicit issue 7 v2", "closed")),
    );
    let rows_v2 = list(&mut part, &world, "watch").expect("resolved");
    assert_eq!(fake.pull_collection_reads(), 2);
    assert_eq!(fake.pulls(), 7);
    let page_v2 = read_page(&mut part, &world, 10, "sha0010");
    let row_10_v2 = rows_v2.iter().find(|r| r["number"] == 10).unwrap();
    assert_eq!(row_10_v2["issue"]["title"], "Explicit issue 7 v2");
    assert_eq!(row_10_v2["issue"]["state"], "closed");
    assert_eq!(page_v2["issue"], row_10_v2["issue"]);
    assert_eq!(page_v2["issue_key"], row_10_v2["issue_key"]);
    assert_eq!(fake.reads(), 0);
}

#[test]
fn separate_issue_source_unsupported_tracker_dedup_and_service_errors() {
    let (mut part, tracker) = part();
    let fake = Arc::new(FakeMirror::with_id("forge"));
    part.add(fake.clone());
    let mut world = World::default();
    let source = "ankh-morpork/tracker";
    add_project(&mut world, "watch", "fake", source, "forge", REPO);
    add_project(&mut world, "guild", "ledger", "GUILD", "forge", REPO);
    associate_pull(&mut world, "guild", "GUILD-7", "20", false);
    fake.set_compact_issue(
        REPO,
        "5",
        Some(compact_issue(5, "Code-host issue 5", "open")),
    );
    tracker.set_compact_issue(
        source,
        "5",
        Some(compact_issue(5, "Tracker issue 5", "open")),
    );

    fake.set_recent_pulls(
        REPO,
        Ok(vec![
            pull_row(
                20,
                "issue-5",
                PullLinkHints {
                    branch_issue: Some(5),
                    body_issue: None,
                    linked_branch: LinkedBranchHint::None,
                    branch: "issue-5".into(),
                },
            ),
            pull_row(
                21,
                "issue-5-a",
                PullLinkHints {
                    branch_issue: Some(5),
                    body_issue: None,
                    linked_branch: LinkedBranchHint::None,
                    branch: "issue-5-a".into(),
                },
            ),
            pull_row(
                22,
                "other",
                PullLinkHints {
                    branch_issue: None,
                    body_issue: Some(5),
                    linked_branch: LinkedBranchHint::None,
                    branch: "other".into(),
                },
            ),
        ]),
    );

    let rows = list(&mut part, &world, "watch").expect("resolved");
    assert_eq!(fake.pull_collection_reads(), 1);
    assert_eq!(tracker.pull_collection_reads(), 0);
    assert_eq!(fake.pulls(), 0);
    assert_eq!(fake.issue_row_reads(), 0);
    assert_eq!(
        rows[0]["issue_key"],
        IssueKey::new("ledger", "GUILD", "GUILD-7").to_json()
    );
    assert_eq!(rows[0]["issue"], Value::Null);
    assert_eq!(
        rows[1]["issue_key"],
        IssueKey::new("fake", source, "5").to_json()
    );
    assert_eq!(rows[1]["issue"]["title"], "Tracker issue 5");
    assert_eq!(rows[1]["issue"], rows[2]["issue"]);
    assert_eq!(
        tracker.issue_row_batches(),
        vec![(source.into(), vec!["5".into()])]
    );

    let page = |part: &mut Mirrors, world: &World, project: Option<&str>, repo: &str, number| {
        let raw = part
            .read(
                world,
                &Command::Pull {
                    project: project.map(ProjectId::new),
                    repo: repo.into(),
                    number,
                    sha: "c0ffee1".into(),
                },
            )
            .unwrap()?
            .wait()?;
        Ok::<Value, String>(serde_json::from_str(&raw).unwrap())
    };
    for (number, row) in [(20, &rows[0]), (21, &rows[1])] {
        let value = pull_page_value(REPO, number, "c0ffee1", "issue-5", "");
        fake.set_pull_page(
            REPO,
            number,
            Ok(PullPage {
                hints: crate::hints_from_page(&value),
                page: value,
            }),
        );
        let opened = page(&mut part, &world, Some("watch"), REPO, number).unwrap();
        assert_eq!(opened["issue_key"], row["issue_key"], "PR #{number}");
        assert_eq!(opened["issue"], row["issue"], "PR #{number}");
    }
    assert!(page(&mut part, &world, Some("watch"), "klatch/watch", 21).is_err());
    assert_eq!(fake.pulls(), 2);
    assert_eq!(tracker.pulls(), 0);
    world.projects.remove(&ProjectId::new("guild"));
    let opened = page(&mut part, &world, None, "forge:ankh-morpork/watch", 21).unwrap();
    assert_eq!(opened["issue"], rows[1]["issue"]);
    assert_eq!(opened["issue_key"], rows[1]["issue_key"]);

    tracker.fail_issue_rows(
        source,
        Some(Failure::new(
            After::Refused,
            "GraphQL token lacks repo scope",
            Some(403),
        )),
    );
    let err = list(&mut part, &world, "watch").expect_err("refused");
    assert_eq!(err, "GraphQL token lacks repo scope");

    fake.set_recent_pulls(
        REPO,
        Err(Failure::new(
            After::Unknown,
            "pull list truncated at 2000 items",
            None,
        )),
    );
    let err = list(&mut part, &world, "watch").expect_err("truncated");
    assert_eq!(err, "pull list truncated at 2000 items");
    assert_eq!(fake.pull_collection_reads(), 3);
    assert_eq!(fake.pulls(), 3);

    fake.set_pull_page(
        REPO,
        20,
        Err(Failure::new(
            After::Refused,
            "the head of #20 is now deadbeef, not c0ffee1",
            None,
        )),
    );
    let err = part
        .read(
            &world,
            &Command::Pull {
                project: Some(ProjectId::new("watch")),
                repo: REPO.into(),
                number: 20,
                sha: "c0ffee1".into(),
            },
        )
        .expect("answers")
        .and_then(|a| a.wait())
        .expect_err("wrong head");
    assert!(err.contains("deadbeef"), "{err}");
}

#[test]
fn unsupported_defaults_for_compact_pulls_and_issue_lookups_and_pull_only_service() {
    struct PullOnly;
    impl crate::Mirror for PullOnly {
        fn id(&self) -> &'static str {
            "only"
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
        fn pull<'a>(&'a self, repo: &'a str, number: u64, sha: &'a str) -> crate::Call<'a, Value> {
            Box::pin(async move {
                Ok(json!({
                    "repo": repo,
                    "number": number,
                    "sha": sha,
                    "branch": "issue-9",
                    "body": "",
                }))
            })
        }
    }

    let refused_pulls =
        block_on(crate::Mirror::recent_pulls(&PullOnly, REPO, &[])).expect_err("unsupported pulls");
    assert_eq!(refused_pulls.after, After::Refused);
    assert!(
        refused_pulls.why.contains("only") && refused_pulls.why.contains("does not support"),
        "{}",
        refused_pulls.why
    );

    let refused_issues = block_on(crate::Mirror::issue_rows(
        &PullOnly,
        REPO,
        &["9".into()],
        &[],
    ))
    .expect_err("unsupported issues");
    assert_eq!(refused_issues.after, After::Refused);
    assert!(
        refused_issues.why.contains("only") && refused_issues.why.contains("does not support"),
        "{}",
        refused_issues.why
    );

    let mut part = Mirrors::default();
    part.add(Arc::new(PullOnly));
    let mut world = World::default();
    add_project(&mut world, "watch", "only", REPO, "only", REPO);
    assert_eq!(
        list(&mut part, &world, "watch").unwrap_err(),
        refused_pulls.why
    );
    let raw = part
        .read(
            &World::default(),
            &Command::Pull {
                project: None,
                repo: REPO.into(),
                number: 12,
                sha: "abc1234".into(),
            },
        )
        .expect("answers")
        .and_then(|a| a.wait())
        .expect("page");
    let page: Value = serde_json::from_str(&raw).expect("JSON");
    assert_eq!(
        page["issue_key"],
        json!({"service": "only", "source": REPO, "key": "9"})
    );
    assert_eq!(page["issue"], Value::Null);
}
