//! A repository's state and a client's writes through the daemon's socket
//! answers, with the mirror part on its fake service.

#![cfg(feature = "mirror")]

use crate::each;
use std::sync::Arc;

use mirror::fake::FakeMirror;
use mirror::{
    After, CompactIssue, Failure, Mirror, Mirrors, PullLinkHints, PullPage, PullRow, RowLabel,
};
use serde_json::Value;
use temet_work::socket;
use temet_work_core::ids::ProjectId;
use temet_work_core::write::{
    ImageContent, LabelAction, MAX_IMAGE_BYTES, Progress, Write, Written,
};
use temet_work_core::{Command, Host, Peer, Reply, Request, World};

const REPO: &str = "ankh-morpork/watch";

fn host() -> (Host, Arc<FakeMirror>) {
    host_with(World::default(), "fake")
}

fn host_with(world: World, service: &'static str) -> (Host, Arc<FakeMirror>) {
    let fake = Arc::new(FakeMirror::with_id(service));
    let mut part = Mirrors::default();
    part.add(fake.clone() as Arc<dyn Mirror>);
    let host = Host::new(world, vec![Box::new(part)]);
    (host, fake)
}

fn ask(host: &mut Host, now_ms: u64, command: Command) -> Reply {
    socket::answer(host, now_ms, &Request::new(None, command), &Peer::Person).expect("answer")
}

fn kettle() -> Command {
    Command::Write {
        guard: Default::default(),
        repo: REPO.into(),
        id: "omit-1796201000000-4211".into(),
        write: Write::Issue {
            depends_on: Vec::new(),
            workflow: None,
            milestone_name: None,
            title: "feat: the Watch needs a new kettle".into(),
            body: "Nobby broke it.".into(),
            labels: Vec::new(),
            milestone: None,
        },
    }
}

fn list_reads_on_the_receiving_daemon_and_guards_the_next_edit() {
    use mirror::global::GlobalWrites;
    use temet_work_core::{Claims, Event, ids::ProjectId, version::Guard};
    for global in [false, true] {
        let fake = Arc::new(FakeMirror::default());
        let service = fake.clone();
        let part = GlobalWrites::new(move || {
            let mut part = Mirrors::default();
            part.add(service.clone());
            part
        });
        let mut world = World {
            claims: Some(Claims {
                global,
                ..Claims::default()
            }),
            ..World::default()
        };
        for (id, tracker) in [("watch", "fake"), ("guild", "elsewhere")] {
            world.apply(&Event::ProjectAdded {
                project: ProjectId::new(id),
                tracker: tracker.into(),
                name: "Ankh-Morpork/Watch".into(),
                code_host: Some("bare".into()),
                repo: Some("ankh-morpork/clacks".into()),
            });
        }
        let mut host = Host::new(world, vec![Box::new(part)]);
        let list = |project: &str| Command::List {
            project: ProjectId::new(project),
        };
        host.advance(1).unwrap();
        for (id, reason) in [
            ("unknown", "no project"),
            ("guild", "elsewhere"),
            ("watch", "no complete"),
        ] {
            let reply = ask(&mut host, 2, list(id));
            assert!(
                matches!(&reply,Reply::Refused { why,.. } if why.contains(reason)),
                "{id} {global} {reply:?}"
            );
        }
        assert_eq!(fake.row_reads(), (1, 0));
        fake.sync_rows(REPO, Ok((vec![], vec![]))).unwrap();
        let read = |host: &mut Host| {
            let Reply::Done { text } = ask(host, 3, list("watch")) else {
                panic!("list refused for global={global}")
            };
            serde_json::from_str::<serde_json::Value>(&text).unwrap()
        };
        assert_eq!(
            read(&mut host),
            serde_json::json!({"milestones":[],"issues":[]})
        );
        assert_eq!(fake.row_reads(), (2, 0));
        fake.sync_rows(
            REPO,
            Ok((
                vec![mirror::IssueRow {
                    number: 12,
                    title: "Lamp".into(),
                    labels: vec![],
                    milestone: None,
                    state: "open".into(),
                    closed_at: None,
                    updated_at: None,
                    mark: mirror::issue_mark(
                        &serde_json::json!({"number":12,"title":"Lamp","body":"Wick"}),
                    ),
                }],
                vec![],
            )),
        )
        .unwrap();
        let row = &read(&mut host)["issues"][0];
        assert_eq!(row["number"], 12);
        assert_eq!(fake.row_reads(), (3, 0));
        if global {
            let edit = |id: &str| Command::Write {
                repo: "fake:Ankh-Morpork/WATCH".into(),
                id: id.into(),
                guard: Guard {
                    expect: Some(serde_json::from_value(row["version"].clone()).unwrap()),
                    force: false,
                },
                write: Write::Move {
                    issue: 12,
                    milestone: Some(3),
                },
            };
            assert!(matches!(
                ask(&mut host, 4, edit("vimes")),
                Reply::Write {
                    progress: Progress::Pending,
                    ..
                }
            ));
            assert!(matches!(
                ask(&mut host, 4, edit("carrot")),
                Reply::Refused {
                    conflict: Some(_),
                    ..
                }
            ));
            let updated = read(&mut host);
            assert_eq!(
                updated["issues"][0]["pending"],
                serde_json::json!(["vimes"])
            );
            assert_eq!(updated["issues"][0]["milestone"], 3);
            assert_eq!(fake.row_reads(), (4, 0));
        }
        assert_eq!((fake.reads(), fake.pulls(), fake.finds()), (0, 0, 0));
        assert!(fake.contexts().is_empty() && fake.made().is_empty());
    }
}

fn a_write_is_pending_at_once_then_done_once_and_the_state_holds_it() {
    let mut configured = World::default();
    for service in ["fake", "clacks"] {
        configured.apply(&temet_work_core::Event::ProjectAdded {
            project: ProjectId::new(service),
            tracker: service.to_uppercase(),
            name: REPO.to_uppercase(),
            code_host: None,
            repo: None,
        });
    }
    let (mut routed, tracker) = host_with(configured, "fake");
    assert!(
        matches!(ask(&mut routed,1000,kettle()),Reply::Refused{why,..} if why.contains("## Done when"))
    );
    let mut valid = kettle();
    if let Command::Write {
        write: Write::Issue { body, .. },
        ..
    } = &mut valid
    {
        *body="Filed by session watch-12.\n## What it is for\n## What changes\n## Done when\n## Out of scope".into();
    }
    assert!(matches!(
        ask(&mut routed, 1001, valid),
        Reply::Write {
            progress: Progress::Pending,
            ..
        }
    ));
    assert!(tracker.made().is_empty());

    let (mut host, fake) = host();
    host.advance(1_000).expect("first call");
    let reply = ask(&mut host, 2_000, kettle());
    assert_eq!(
        serde_json::to_string(&reply).expect("json"),
        r#"{"reply":"write","id":"omit-1796201000000-4211","state":"pending"}"#
    );
    assert!(matches!(
        ask(&mut host, 2_001, kettle()),
        Reply::Write {
            progress: Progress::Pending,
            ..
        }
    ));
    host.advance(2_002).expect("the write runs");
    assert_eq!(fake.made().len(), 1);
    let again = ask(&mut host, 2_003, kettle());
    assert_eq!(
        serde_json::to_string(&again).expect("json"),
        r#"{"reply":"write","id":"omit-1796201000000-4211","state":"done","kind":"issue","issue":1,"url":"https://example.com/ankh-morpork/watch/issues/1"}"#
    );
    host.advance(2_004).expect("nothing more");
    assert_eq!(fake.made().len(), 1);
    let Reply::Repo { state } = ask(&mut host, 2_005, Command::Repo { repo: REPO.into() }) else {
        panic!("no state");
    };
    assert_eq!(state["repo"], REPO);
    assert!(state["pulls"].is_array());
    assert_eq!(state["issues"][0]["number"], 1);
    assert_eq!(state["pending"][0]["state"], "done");
    assert_eq!(state["pending"][0]["issue"], 1);
    assert!(matches!(
        host.world().writes["omit-1796201000000-4211"].progress,
        Progress::Done {
            done: Written::Issue { issue: 1, .. }
        }
    ));
}

#[cfg(feature = "store")]
fn a_completion_lost_on_commit_is_recovered_in_the_same_host() {
    use store::{Fake, Store, block_on};
    use temet_work_core::Event;
    use temet_work_core::version::Guard;

    let log = Fake::default();
    let (host, fake) = host();
    let mut host = host.defer();
    fake.open(REPO, 12, "Repair the watch house lamp");
    host.flush(1_000).unwrap();
    let id = "carrot-labels-12";
    let command = Command::Write {
        guard: Guard::FORCE,
        repo: REPO.into(),
        id: id.into(),
        write: Write::Labels {
            issue: 12,
            labels: vec!["night shift".into()],
        },
    };
    assert!(matches!(
        ask(&mut host, 2_000, command.clone()),
        Reply::Write {
            progress: Progress::Pending,
            ..
        }
    ));
    let mut asked = host.flush(2_000).unwrap();
    block_on(log.commit(vec![asked.batch])).unwrap();
    assert_eq!(asked.jobs.len(), 1);
    host.settle(2_001, asked.jobs.pop().unwrap().run()).unwrap();
    assert_eq!(fake.made().len(), 1);
    assert_eq!(
        fake.finds(),
        0,
        "the part started before this write was asked"
    );
    let done = host.flush(2_001).unwrap();
    assert!(
        matches!(done.batch.events.as_slice(), [(_, Event::WriteDone { id: write_id, .. })] if write_id == id)
    );
    assert!(done.jobs.is_empty());
    log.fail_next("the disk is full");
    assert_eq!(
        block_on(log.commit(vec![done.batch])).unwrap_err().0,
        "the disk is full"
    );
    let restored = World::from_loaded(block_on(log.load()).unwrap(), Default::default());
    assert_eq!(restored.writes[id].progress, Progress::Pending);
    assert!(host.reload(restored).is_empty());

    let mut recovery = host.flush(2_002).unwrap();
    assert_eq!(recovery.jobs.len(), 1);
    assert!(recovery.batch.events.is_empty());
    host.settle(2_003, recovery.jobs.pop().unwrap().run())
        .unwrap();
    let done = host.flush(2_003).unwrap();
    assert!(done.jobs.is_empty());
    block_on(log.commit(vec![done.batch])).unwrap();
    assert_eq!(fake.finds(), 1);
    assert_eq!(
        fake.made().len(),
        1,
        "the lookup for labels cannot recover a result itself"
    );
    let page =
        block_on(log.events_after(Default::default(), vec!["WriteDone".into()], 10)).unwrap();
    assert!(
        matches!(page.events.as_slice(), [event] if matches!(&event.event, Event::WriteDone { id: write_id, .. } if write_id == id))
    );
    assert!(matches!(
        ask(&mut host, 2_004, command),
        Reply::Write {
            progress: Progress::Done {
                done: Written::Labels { issue: 12, .. }
            },
            ..
        }
    ));
}

fn a_ten_mib_image_travels_over_the_socket_and_never_echoes_its_encoded_bytes() {
    let (mut host, fake) = host();
    fake.add_milestone(REPO, 1, "Night Watch");
    fake.open(REPO, 5, "Sam Vimes's boots");
    host.advance(1_000).expect("first call");

    let mut encoded = "QUFB".repeat(MAX_IMAGE_BYTES.div_ceil(3));
    encoded.replace_range(encoded.len() - 4.., "QQ==");
    assert_eq!(encoded.len(), temet_work_core::write::MAX_IMAGE_ENCODED);

    let dir = std::env::temp_dir().join(format!("temet-work-mirror-sock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let sock = dir.join("daemon.sock");
    let person = dir.join("person-token");

    let inbox = socket::listen(&sock, &person).expect("listen");
    let img_req = Request::new(
        None,
        Command::Write {
            guard: Default::default(),
            repo: REPO.into(),
            id: "omit-img-10mib".into(),
            write: Write::Image {
                content: ImageContent::new(encoded),
                extension: "png".into(),
                alt: Some("watch crest".into()),
            },
        },
    );
    let client = std::thread::spawn(move || (socket::send(&sock, &img_req), img_req.command));
    let pending = inbox.recv().expect("received request");
    let pending_reply =
        socket::answer(&mut host, 2_000, &pending.request, &Peer::Person).expect("answered");
    let log_line = socket::request_line(&pending.request, &pending_reply).expect("log line");
    pending.answer(pending_reply.clone());
    let (wire_reply, image) = client.join().expect("client");
    let wire_reply = wire_reply.expect("socket reply");
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(wire_reply, pending_reply);
    let pending_json = serde_json::to_string(&wire_reply).expect("json");
    assert_eq!(
        pending_json,
        r#"{"reply":"write","id":"omit-img-10mib","state":"pending"}"#
    );
    assert!(!log_line.contains("QUFB"), "log leaked bytes: {log_line}");

    let Reply::Repo { state: before } = ask(&mut host, 2_001, Command::Repo { repo: REPO.into() })
    else {
        panic!("no state");
    };
    let before_json = before.to_string();
    assert!(!before_json.contains("QUFB"), "pending repo leaked bytes");
    assert_eq!(before["pending"][0]["kind"], "image");
    assert_eq!(before["pending"][0]["state"], "pending");
    assert_eq!(before["pending"][0]["branch"], "temet-images");

    host.advance(2_002).expect("image runs");
    let done_reply = ask(&mut host, 2_003, image);
    let done_json = serde_json::to_string(&done_reply).expect("done json");
    assert!(!done_json.contains("QUFB"), "done reply leaked bytes");
    let Reply::Write {
        progress:
            Progress::Done {
                done:
                    Written::Image {
                        branch,
                        path,
                        url,
                        markdown,
                    },
            },
        ..
    } = done_reply
    else {
        panic!("expected done image: {done_json}");
    };
    assert_eq!(branch, "temet-images");
    assert!(url.contains(&format!("/blob/temet-images/{path}?raw=true")));
    assert_eq!(markdown, format!("![watch crest]({url})"));
    assert_eq!(
        fake.image_bytes(REPO, "temet-images", &path)
            .map(|b| b.len()),
        Some(MAX_IMAGE_BYTES)
    );

    let Reply::Repo { state: after } = ask(&mut host, 2_004, Command::Repo { repo: REPO.into() })
    else {
        panic!("no state");
    };
    let after_json = after.to_string();
    assert!(!after_json.contains("QUFB"), "done repo leaked bytes");
    assert_eq!(after["pending"][0]["state"], "done");
    assert_eq!(after["pending"][0]["path"], path);
    assert_eq!(after["pending"][0]["markdown"], markdown);

    fake.fail(Failure::new(After::Refused, "Forbidden", Some(403)));
    let fail_cmd = Command::Write {
        guard: Default::default(),
        repo: REPO.into(),
        id: "omit-img-fail".into(),
        write: Write::Image {
            content: ImageContent::new("AQIDBA=="),
            extension: "gif".into(),
            alt: None,
        },
    };
    let _ = ask(&mut host, 2_005, fail_cmd.clone());
    host.advance(2_006).expect("failed write runs");
    let failed_reply = ask(&mut host, 2_007, fail_cmd.clone());
    let failed_json = serde_json::to_string(&failed_reply).expect("failed json");
    assert_eq!(
        failed_json,
        r#"{"reply":"write","id":"omit-img-fail","state":"failed","kind":"image","why":"Forbidden","status":403}"#
    );
    assert!(!failed_json.contains("AQIDBA=="));
    let fail_log = socket::request_line(&Request::new(None, fail_cmd), &failed_reply).expect("log");
    assert!(!fail_log.contains("AQIDBA=="));
    let Reply::Repo {
        state: failed_state,
    } = ask(&mut host, 2_008, Command::Repo { repo: REPO.into() })
    else {
        panic!("no state");
    };
    let failed_entry = failed_state["pending"]
        .as_array()
        .expect("pending")
        .iter()
        .find(|e| e["id"] == "omit-img-fail")
        .expect("failed entry");
    assert_eq!(failed_entry["state"], "failed");
    assert_eq!(failed_entry["error"], "Forbidden");
    assert!(!failed_state.to_string().contains("AQIDBA=="));

    let label_cmd = Command::Write {
        guard: Default::default(),
        repo: REPO.into(),
        id: "omit-lbl-1".into(),
        write: Write::Label {
            action: LabelAction::Make,
            name: "area: boots".into(),
            label_id: None,
            new_name: None,
            color: Some("#d94fb0".into()),
        },
    };
    let _ = ask(&mut host, 2_010, label_cmd.clone());
    host.advance(2_011).expect("label make runs");
    let label_done = serde_json::to_string(&ask(&mut host, 2_012, label_cmd)).expect("json");
    assert_eq!(
        label_done,
        r##"{"reply":"write","id":"omit-lbl-1","state":"done","kind":"label","action":"make","label_id":1,"name":"area: boots","color":"#d94fb0"}"##
    );

    let ms_cmd = Command::Write {
        guard: temet_work_core::version::Guard::FORCE,
        repo: REPO.into(),
        id: "omit-ms-1".into(),
        write: Write::MilestoneEdit {
            milestone: 1,
            title: Some("Day Watch".into()),
            description: None,
            due_on: Some("2026-12-31".into()),
        },
    };
    let _ = ask(&mut host, 2_013, ms_cmd.clone());
    host.advance(2_014).expect("milestone edit runs");
    let ms_done = serde_json::to_string(&ask(&mut host, 2_015, ms_cmd)).expect("json");
    assert_eq!(
        ms_done,
        r#"{"reply":"write","id":"omit-ms-1","state":"done","kind":"milestone_edit","milestone":1,"title":"Day Watch","due_on":"2026-12-31T00:00:00Z"}"#
    );

    let issue_cmd = Command::Write {
        guard: temet_work_core::version::Guard::FORCE,
        repo: REPO.into(),
        id: "omit-issue-edit-1".into(),
        write: Write::IssueEdit {
            issue: 5,
            title: Some("Dry boots".into()),
            body: Some(String::new()),
        },
    };
    let _ = ask(&mut host, 2_016, issue_cmd.clone());
    host.advance(2_017).expect("issue edit runs");
    let issue_done = serde_json::to_string(&ask(&mut host, 2_018, issue_cmd)).expect("json");
    assert_eq!(
        issue_done,
        r#"{"reply":"write","id":"omit-issue-edit-1","state":"done","kind":"issue_edit","issue":5,"title":"Dry boots","body":"","updated_at":"2026-12-12T10:00:00Z"}"#
    );
}

fn two_edits_of_the_same_repository_observation_and_a_retry_reach_the_service_once() {
    use temet_work_core::version::{Guard, Version};
    let (mut host, fake) = host();
    fake.open(REPO, 12, "Mend the clock");
    host.advance(1).unwrap();
    let read = |host: &mut Host, at| {
        let Reply::Repo { state } = ask(host, at, Command::Repo { repo: REPO.into() }) else {
            panic!("no state");
        };
        serde_json::from_value::<Version>(state["issues"][0]["version"].clone()).unwrap()
    };
    let seen = read(&mut host, 2);
    let edit = |id: &str, expect: Version| Command::Write {
        guard: Guard {
            expect: Some(expect),
            force: false,
        },
        repo: "fake:Ankh-Morpork/Watch".into(),
        id: id.into(),
        write: Write::IssueEdit {
            issue: 12,
            title: Some("Mend the lamp".into()),
            body: None,
        },
    };
    let first = edit("vimes-1", seen.clone());
    let pending = ask(&mut host, 3, first.clone());
    assert!(matches!(
        pending,
        Reply::Write {
            progress: Progress::Pending,
            ..
        }
    ));
    let stale = ask(&mut host, 3, edit("carrot-1", seen.clone()));
    assert!(
        matches!(
            stale,
            Reply::Refused {
                conflict: Some(_),
                ..
            }
        ),
        "{stale:?}"
    );
    assert_eq!(ask(&mut host, 3, first.clone()), pending);
    assert_eq!(fake.reads(), 1);
    assert!(fake.made().is_empty());

    host.advance(4).unwrap();
    assert_eq!(fake.made().len(), 1);
    assert!(matches!(
        ask(&mut host, 4, first),
        Reply::Write {
            progress: Progress::Done { .. },
            ..
        }
    ));
    let after = read(&mut host, 5);
    assert_ne!(after, seen);
    fake.open(REPO, 12, "Mend the gate");
    let current = read(&mut host, 6);
    assert_ne!(current, after);
    let refused = ask(&mut host, 7, edit("carrot-2", after));
    assert!(
        matches!(refused, Reply::Refused { conflict: Some(conflict), .. } if conflict.current == current)
    );
    assert_eq!(fake.reads(), 3);
    assert_eq!(fake.made().len(), 1);
}

fn a_bad_repository_or_id_is_refused() {
    let (mut host, _) = host();
    assert!(matches!(
        ask(
            &mut host,
            1,
            Command::Repo {
                repo: "watch".into()
            }
        ),
        Reply::Refused { .. }
    ));
    let Command::Write { write, .. } = kettle() else {
        unreachable!()
    };
    let bad = Command::Write {
        guard: Default::default(),
        repo: REPO.into(),
        id: "no spaces".into(),
        write,
    };
    assert!(matches!(ask(&mut host, 2, bad), Reply::Refused { .. }));
}

fn project_pulls_and_pages_match_the_examples() {
    let mut world = World::default();
    for (project, host) in [("watch", "github"), ("guild", "forge")] {
        world.apply(&temet_work_core::Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: "github".into(),
            name: REPO.into(),
            code_host: Some(host.into()),
            repo: Some(REPO.into()),
        });
    }
    let (mut host, fake) = host_with(world, "github");
    let example = |prefix: &str| {
        include_str!("../../docs/commands.md")
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with(prefix))
            .expect("documented JSON")
    };
    let read = |host: &mut Host, project: &str| {
        let request =
            temet_work::cli::request(&["pulls".into(), project.into()], None, |_| panic!())
                .unwrap();
        let json = serde_json::to_string(&request).unwrap();
        if project == "watch" {
            assert_eq!(json, example(r#"{"by":null,"command":{"command":"pulls""#));
        }
        let request: Request = serde_json::from_str(&json).unwrap();
        assert!(!request.command.changes() && request.command.read_by_a_part());
        let reply = socket::answer(host, 1, &request, &Peer::NONE).unwrap();
        let wire = serde_json::to_string(&reply).unwrap();
        serde_json::from_str::<Reply>(&wire).unwrap()
    };
    for (project, reason) in [
        ("klatch", "there is no project klatch"),
        (
            "guild",
            "no service in this build holds forge:ankh-morpork/watch",
        ),
    ] {
        let reply = read(&mut host, project);
        assert!(
            matches!(reply, Reply::Refused { ref why, .. } if why.contains(reason)),
            "{reply:?}"
        );
    }
    assert_eq!(fake.pull_collection_reads(), 0);
    assert_eq!(read(&mut host, "watch"), Reply::Done { text: "[]".into() });

    let hints = PullLinkHints {
        body_issue: Some(1),
        branch: "misc".into(),
        ..Default::default()
    };
    fake.set_recent_pulls(
        REPO,
        Ok(vec![PullRow {
            number: 12,
            title: "Mend the boots".into(),
            state: "open".into(),
            sha: "c0ffee1".into(),
            branch: "misc".into(),
            draft: true,
            checks: "running".into(),
            hints: hints.clone(),
        }]),
    );
    fake.set_compact_issue(
        REPO,
        "1",
        Some(CompactIssue {
            number: 1,
            title: "Sam Vimes's boots let the rain in".into(),
            milestone: Some(1),
            labels: vec![RowLabel {
                name: "area: boots".into(),
                color: "#d94fb0".into(),
            }],
            state: "open".into(),
            updated_at: Some("2026-12-11T00:00:00Z".into()),
            closed_at: None,
        }),
    );
    let Reply::Done { text } = read(&mut host, "watch") else {
        panic!("no list")
    };
    let rows: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        rows,
        serde_json::from_str::<Value>(example(r#"[{"number":12,"title":"Mend the boots""#))
            .unwrap()
    );
    assert_eq!(
        (fake.pull_collection_reads(), fake.pulls(), fake.reads()),
        (2, 0, 0)
    );
    assert!(host.logged().is_empty());
    fake.set_pull_page(
        REPO,
        12,
        Ok(PullPage {
            hints,
            page: serde_json::json!({
                "repo":REPO,"number":12,"sha":"c0ffee1","state":"open","branch":"misc","files":[],
                "commits":[],"reviews":[],"review_comments":[],"comments":[],"failed":[],
                "compare":{"ahead_by":1,"behind_by":0,"status":"ahead"}
            }),
        }),
    );
    let request: Request =
        serde_json::from_str(example(r#"{"by":null,"command":{"command":"pull""#)).unwrap();
    let reply = ask(&mut host, 2, request.command);
    assert_eq!(
        reply,
        serde_json::from_str::<Reply>(example(r#"{"reply":"pull","pull":{"repo""#)).unwrap()
    );
    let Reply::Pull { pull } = reply else {
        panic!("no page")
    };
    assert_eq!(rows[0]["issue_key"], pull["issue_key"]);
    assert_eq!(rows[0]["issue"], pull["issue"]);
    assert_eq!((fake.pull_collection_reads(), fake.pulls()), (2, 1));

    fake.set_recent_pulls(
        REPO,
        Err(Failure::new(After::Unknown, "pull list incomplete", None)),
    );
    assert!(
        matches!(read(&mut host, "watch"), Reply::Refused { why, .. } if why == "pull list incomplete")
    );
    assert_eq!(fake.pull_collection_reads(), 3);
}

fn a_pull_request_page_comes_back_as_a_pull_reply_and_a_bad_commit_is_refused() {
    let (mut host, fake) = host();
    let pull = |sha: &str| Command::Pull {
        project: None,
        repo: REPO.into(),
        number: 12,
        sha: sha.into(),
    };
    let reply = ask(&mut host, 1, pull("c0ffee1"));
    let line = serde_json::to_string(&reply).expect("json");
    assert!(line.starts_with(r#"{"reply":"pull","pull":{"#), "{line}");
    let Reply::Pull { pull: page } = reply else {
        panic!("no page: {reply:?}");
    };
    assert_eq!(page["number"], 12);
    assert_eq!(page["files"][0]["filename"], "src/bell.rs");
    assert_eq!(fake.pulls(), 1);
    assert!(matches!(
        ask(&mut host, 2, pull("main")),
        Reply::Refused { .. }
    ));
    let elsewhere = Command::Pull {
        project: None,
        repo: "watch".into(),
        number: 12,
        sha: "c0ffee1".into(),
    };
    assert!(matches!(
        ask(&mut host, 3, elsewhere),
        Reply::Refused { .. }
    ));
    assert_eq!(fake.pulls(), 1, "a refused ask reaches no service");
    let reason = "the head of #12 is now deadbeef, not c0ffee1";
    fake.set_pull_page(REPO, 12, Err(Failure::new(After::Refused, reason, None)));
    assert!(
        matches!(ask(&mut host, 4, pull("c0ffee1")), Reply::Refused { why, .. } if why == reason)
    );
    assert_eq!(fake.pulls(), 2);
}

fn closed_milestone_reads_through_mirror_once_and_keeps_closed_group_unchanged() {
    use mirror::{IssueRow, RowLabel};
    use temet_work::cli;
    use temet_work_core::closed::{DAY_MS, DEFAULT_DAYS, parse_rfc3339_ms};
    use temet_work_core::event::Event;
    use temet_work_core::follow::Followed;
    use temet_work_core::ids::{GroupId, IssueId, ProjectId};

    let now_ms = parse_rfc3339_ms("2026-12-12T12:00:00Z").expect("fixed clock");
    let cutoff_7 = now_ms - DEFAULT_DAYS * DAY_MS;
    let cutoff_10 = now_ms - 10 * DAY_MS;

    let watch = ProjectId::new("watch");
    let guild = ProjectId::new("guild");
    let ledger = ProjectId::new("ledger");
    let city = ProjectId::new("city");
    let group = GroupId::new("watch");
    let (mut world, _) = World::replay(&[
        Event::ProjectAdded {
            project: watch.clone(),
            tracker: "fake".into(),
            name: REPO.into(),
            code_host: Some("fake".into()),
            repo: Some(REPO.into()),
        },
        Event::ProjectAdded {
            project: guild.clone(),
            tracker: String::new(),
            name: String::new(),
            code_host: Some("fake".into()),
            repo: Some("ankh-morpork/guild".into()),
        },
        Event::AreaDefined {
            area: city.clone(),
            name: "City".into(),
            projects: vec![guild.clone()],
            tracker: "fake".into(),
            tracker_name: REPO.into(),
        },
        Event::ProjectAdded {
            project: ledger.clone(),
            tracker: "jira".into(),
            name: "WATCH".into(),
            code_host: Some("fake".into()),
            repo: Some("ankh-morpork/ledger".into()),
        },
        Event::GroupCreated {
            group: group.clone(),
            name: "Watch".into(),
            projects: vec![watch.clone()],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("watch", "3"),
            title: "Wind the watch house clock".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 3,
            from_outside: false,
            closed: false,
        },
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new("watch", "3"),
            title: "Wind the watch house clock".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 3,
            from_outside: false,
            closed: true,
        },
    ]);
    world.clock.now_ms = now_ms;

    let fake = Arc::new(FakeMirror::default());
    let mut part = Mirrors::default();
    part.add(fake.clone() as Arc<dyn Mirror>);
    let mut host = Host::new(world, vec![Box::new(part)]);

    let parse = |line: &str| {
        let argv: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        cli::request(&argv, None, |_| Err("no file".into())).expect(line)
    };
    let send = |host: &mut Host, req: &Request| {
        socket::answer(host, now_ms, req, &Peer::NONE).expect("answer")
    };

    host.advance(now_ms).expect("idle advance");
    for cmd in [
        Command::Status,
        Command::View,
        Command::WatchSummary,
        Command::Follow {
            what: Followed::Project(watch.clone()),
        },
    ] {
        let _ = send(&mut host, &Request::new(None, cmd));
    }

    let group_req = parse("closed watch");
    assert_eq!(
        serde_json::to_string(&group_req.command).expect("group wire"),
        r#"{"command":"closed","group":"watch"}"#
    );
    assert_eq!(
        send(&mut host, &group_req),
        Reply::Done {
            text: "watch#3 Wind the watch house clock\n".into()
        }
    );

    for invalid in [
        Command::ClosedMilestone {
            project: watch.clone(),
            milestone: 0,
            days: 7,
        },
        Command::ClosedMilestone {
            project: watch.clone(),
            milestone: 2,
            days: 0,
        },
        Command::ClosedMilestone {
            project: watch.clone(),
            milestone: 2,
            days: u64::MAX,
        },
        Command::ClosedMilestone {
            project: watch.clone(),
            milestone: 2,
            days: 100_000,
        },
        Command::ClosedMilestone {
            project: ProjectId::new("klatch"),
            milestone: 2,
            days: 7,
        },
        Command::ClosedMilestone {
            project: ledger,
            milestone: 2,
            days: 7,
        },
    ] {
        assert!(
            matches!(
                send(&mut host, &Request::new(None, invalid.clone())),
                Reply::Refused { why, .. } if !why.is_empty()
            ),
            "{invalid:?}"
        );
    }
    assert_eq!(fake.row_reads(), (0, 0));
    assert_eq!(fake.reads(), 0);
    assert_eq!(fake.pulls(), 0);

    let row =
        |number, title: &str, milestone, state: &str, closed_at: Option<&str>, updated_at: &str| {
            IssueRow {
                number,
                title: title.into(),
                milestone,
                labels: vec![RowLabel {
                    name: "watch".into(),
                    color: "#112233".into(),
                }],
                state: state.into(),
                updated_at: Some(updated_at.into()),
                closed_at: closed_at.map(str::to_string),
                mark: format!("mark-{number}"),
            }
        };
    fake.set_closed_rows(
        REPO,
        2,
        cutoff_7,
        Ok(vec![
            row(
                12,
                "Exact seven-day boundary",
                Some(2),
                "closed",
                Some("2026-12-05T12:00:00Z"),
                "2026-12-05T12:00:00Z",
            ),
            row(
                13,
                "Just outside seven-day boundary",
                Some(2),
                "closed",
                Some("2026-12-05T11:59:59Z"),
                "2026-12-12T10:00:00Z",
            ),
            row(
                14,
                "Closed today",
                Some(2),
                "closed",
                Some("2026-12-12T09:00:00Z"),
                "2026-12-12T09:00:00Z",
            ),
            row(
                15,
                "Other milestone",
                Some(3),
                "closed",
                Some("2026-12-12T09:00:00Z"),
                "2026-12-12T09:00:00Z",
            ),
            row(
                16,
                "Reopened issue",
                Some(2),
                "open",
                Some("2026-12-12T09:00:00Z"),
                "2026-12-12T10:00:00Z",
            ),
            row(
                17,
                "Missing closure time",
                Some(2),
                "closed",
                None,
                "2026-12-12T09:00:00Z",
            ),
            row(
                18,
                "Old closure edited today",
                Some(2),
                "closed",
                Some("2026-11-01T00:00:00Z"),
                "2026-12-12T11:00:00Z",
            ),
        ]),
    );

    let default_req = parse("closed watch --milestone 2");
    assert_eq!(
        serde_json::from_str::<Command>(
            r#"{"command":"closed_milestone","project":"watch","milestone":2}"#
        )
        .expect("default days wire"),
        default_req.command
    );
    let Reply::Done { text } = send(&mut host, &default_req) else {
        panic!("expected Reply::Done");
    };
    assert_eq!(
        text,
        r#"[{"number":12,"title":"Exact seven-day boundary","milestone":2,"closed_at":"2026-12-05T12:00:00Z"},{"number":14,"title":"Closed today","milestone":2,"closed_at":"2026-12-12T09:00:00Z"}]"#
    );
    assert_eq!(fake.row_reads(), (0, 1));
    assert_eq!(fake.closed_calls(), vec![(REPO.into(), 2, cutoff_7)]);
    assert_eq!(fake.reads(), 0);
    assert_eq!(fake.pulls(), 0);

    fake.set_closed_rows(
        REPO,
        2,
        cutoff_10,
        Ok(vec![
            row(
                11,
                "Closed nine days ago",
                Some(2),
                "closed",
                Some("2026-12-03T12:00:00Z"),
                "2026-12-03T12:00:00Z",
            ),
            row(
                14,
                "Closed today",
                Some(2),
                "closed",
                Some("2026-12-12T09:00:00Z"),
                "2026-12-12T09:00:00Z",
            ),
        ]),
    );
    let ten_req = parse("closed watch --milestone 2 --days 10");
    let Reply::Done { text: ten_text } = send(&mut host, &ten_req) else {
        panic!("expected Reply::Done");
    };
    assert_eq!(
        ten_text,
        r#"[{"number":11,"title":"Closed nine days ago","milestone":2,"closed_at":"2026-12-03T12:00:00Z"},{"number":14,"title":"Closed today","milestone":2,"closed_at":"2026-12-12T09:00:00Z"}]"#
    );
    assert_eq!(fake.row_reads(), (0, 2));
    assert_eq!(
        fake.closed_calls(),
        vec![(REPO.into(), 2, cutoff_7), (REPO.into(), 2, cutoff_10)]
    );

    let area_req = parse("closed guild --milestone 2");
    assert_eq!(send(&mut host, &area_req), Reply::Done { text });
    assert_eq!(fake.row_reads(), (0, 3));

    fake.set_closed_rows(
        REPO,
        2,
        cutoff_7,
        Err(Failure::new(After::Refused, "Forbidden", Some(403))),
    );
    assert_eq!(
        send(&mut host, &default_req),
        Reply::Refused {
            conflict: None,
            why: "Forbidden".into()
        }
    );
    assert_eq!(fake.row_reads(), (0, 4));

    fake.set_closed_rows(
        REPO,
        2,
        cutoff_7,
        Err(Failure::new(After::Unknown, "lost the last page", None)),
    );
    assert_eq!(
        send(&mut host, &default_req),
        Reply::Refused {
            conflict: None,
            why: "lost the last page".into()
        }
    );
    assert_eq!(fake.row_reads(), (0, 5));
    assert_eq!(fake.reads(), 0);
    assert_eq!(fake.pulls(), 0);
}

/// With every part of the build, `repo` reaches the mirror part, not a part
/// that reads code; in the sandbox GitHub's service calls nothing and says so.
#[cfg(all(feature = "codehost", feature = "mirror-github"))]
fn with_every_part_repo_reaches_the_mirror() {
    let mut host = Host::new(World::default(), temet_work::parts());
    let reply = ask(&mut host, 1, Command::Repo { repo: REPO.into() });
    let Reply::Refused { why, .. } = reply else {
        panic!("not refused in the sandbox: {reply:?}");
    };
    assert!(why.contains("TEMET_WORK_SANDBOX"), "{why}");
}

#[test]
fn the_mirror_part_writes_and_reads_through_its_service() {
    each::cases!(
        list_reads_on_the_receiving_daemon_and_guards_the_next_edit,
        two_edits_of_the_same_repository_observation_and_a_retry_reach_the_service_once,
        a_write_is_pending_at_once_then_done_once_and_the_state_holds_it,
        #[cfg(feature = "store")]
        a_completion_lost_on_commit_is_recovered_in_the_same_host,
        a_ten_mib_image_travels_over_the_socket_and_never_echoes_its_encoded_bytes,
        a_bad_repository_or_id_is_refused,
        project_pulls_and_pages_match_the_examples,
        a_pull_request_page_comes_back_as_a_pull_reply_and_a_bad_commit_is_refused,
        closed_milestone_reads_through_mirror_once_and_keeps_closed_group_unchanged,
        #[cfg(all(feature = "codehost", feature = "mirror-github"))]
        with_every_part_repo_reaches_the_mirror,
    );
}
