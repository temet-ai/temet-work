//! The tracker contract against every tracker in this repository: the fake,
//! GitHub on its fake REST API, and Jira and GitLab on their recorded output.

use ::tracker::feed;
use ::tracker::{FakeTracker, TrackedIssue, TrackedMilestone};
use github::fixture::Issues;
use gitlab::tracker::GitLab;
use jira::fixture::{Recorded, SITE, Writing};
use jira::tracker::Jira;
use temet_work_conformance::tracker::{Harness, check, check_blocking, check_comments};

/// A project to read, an issue the contract may write to, and whether it may
/// file one.
struct On {
    project: &'static str,
    writable: Option<&'static str>,
    may_create: bool,
}

impl Harness for On {
    fn project(&self) -> String {
        self.project.into()
    }
    fn writable_issue(&self) -> Option<String> {
        self.writable.map(String::from)
    }
    fn may_create(&self) -> bool {
        self.may_create
    }
    fn edits_comments(&self) -> Option<bool> {
        Some(true)
    }
}

const fn read_only(project: &'static str) -> On {
    On {
        project,
        writable: None,
        may_create: false,
    }
}

fn issue(key: &str, milestone: Option<&str>) -> TrackedIssue {
    TrackedIssue {
        meta: None,
        key: key.into(),
        title: format!("issue {key}"),
        body: String::new(),
        milestone: milestone.map(String::from),
        depends_on: vec![],
        order: key.parse().unwrap_or(0),
        from_outside: false,
        closed: false,
    }
}

fn fake() -> FakeTracker {
    FakeTracker {
        issues: vec![
            ("ankh/morpork".into(), issue("1", Some("Watch"))),
            ("ankh/morpork".into(), issue("2", None)),
        ],
        milestones: vec![
            (
                "ankh/morpork".into(),
                TrackedMilestone {
                    title: "Watch".into(),
                    open: 1,
                    number: Some(1),
                    due: Some("2026-12-12".into()),
                },
            ),
            (
                "ankh/morpork".into(),
                TrackedMilestone {
                    title: "Snuff".into(),
                    open: 0,
                    number: None,
                    due: None,
                },
            ),
        ],
        ..FakeTracker::default()
    }
}

#[test]
fn the_fake_passes_the_tracker_contract_with_a_retitle() {
    use tracker::BlockingTracker;
    let mut local = local::tracker::Local::default();
    assert!(matches!(
        local.add_labels("ankh", "12", &["lamps".into()]),
        Err(tracker::TrackerError::NotOffered(_))
    ));
    assert!(matches!(
        local.unblock("ankh", "12", "7"),
        Err(tracker::TrackerError::NotOffered(_))
    ));
    let mut tracker = fake();
    assert_eq!(
        temet_work_conformance::check_changes(
            ::tracker::BlockingTracker::changes(&tracker),
            feed::Offers {
                reads: feed::ISSUES,
                channel: feed::ISSUES
            }
        ),
        Ok(())
    );
    let writable = On {
        writable: Some("2"),
        ..read_only("ankh/morpork")
    };
    assert_eq!(check_blocking(&mut tracker, &writable), Ok(()));
    assert!(
        tracker
            .issues
            .iter()
            .any(|(_, i)| i.key == "2" && i.title.starts_with("Contract"))
    );
}

#[test]
fn github_passes_the_tracker_contract_on_recorded_answers() {
    let radar = "temet-ai/radar";
    for harness in [
        read_only(radar),
        On {
            may_create: true,
            ..read_only(radar)
        },
        On {
            writable: Some("44"),
            ..read_only(radar)
        },
    ] {
        let gh: github::tracker::GitHub = Issues::new().github();
        assert_eq!(
            temet_work_conformance::check_changes(
                ::tracker::Tracker::changes(&gh),
                feed::Offers {
                    reads: feed::ISSUES,
                    channel: feed::ISSUES
                }
            ),
            Ok(())
        );
        assert_eq!(check(&gh, &harness), Ok(()), "{harness:?}");
    }
}

#[test]
fn github_writes_carry_no_etag_and_the_retitle_is_a_patch_of_the_title() {
    let fake = Issues::new();
    let writable = On {
        writable: Some("44"),
        ..read_only("temet-ai/radar")
    };
    assert_eq!(check(&fake.github(), &writable), Ok(()));
    let first = fake
        .seen()
        .into_iter()
        .find(|s| s.method == "PATCH")
        .expect("a PATCH");
    assert_eq!(first.path, "/repos/temet-ai/radar/issues/44");
    assert_eq!(
        first.body,
        serde_json::json!({ "title": "Contract check: a new title" })
    );
    assert!(
        fake.seen()
            .iter()
            .filter(|s| s.method != "GET")
            .all(|s| !s.conditional),
        "a write carries no ETag"
    );
    let said: Vec<_> = fake
        .seen()
        .into_iter()
        .filter(|s| s.path.contains("/comments") && s.method != "GET" && s.status < 300)
        .map(|s| (s.method, s.path))
        .collect();
    let route = "/repos/temet-ai/radar/issues";
    assert_eq!(
        said,
        [
            ("POST".into(), format!("{route}/44/comments")),
            ("POST".into(), format!("{route}/44/comments")),
            ("PATCH".into(), format!("{route}/comments/5000000002")),
        ],
        "a comment, then one that is edited"
    );
}

fn labelled_sync(tracker: &mut dyn ::tracker::BlockingTracker, project: &str, key: &str) {
    use temet_work_core::{Event, World, ids::ProjectId};
    let mut world = World::default();
    let id = ProjectId::new("watch");
    world.apply(&Event::ProjectAdded {
        project: id.clone(),
        tracker: tracker.id().into(),
        name: project.into(),
        code_host: None,
        repo: None,
    });
    let listed = tracker
        .issues(project)
        .expect("issues")
        .into_iter()
        .find(|i| i.key == key)
        .expect("ticket")
        .observation();
    assert!(listed.created_ms.is_some(), "{project}");
    let mut before = listed.clone();
    before.labels = Some(Default::default());
    let mut sample = world.sample(&id, feed::Part::Issues, None).unwrap();
    sample.listed(0, [before]);
    for event in sample.finish() {
        world.apply(&event);
    }
    let mut sample = world.sample(&id, feed::Part::Issues, None).unwrap();
    sample.listed(1, [listed]);
    assert!(
        matches!(&sample.finish()[..], [Event::RepositoryChanged {change}, Event::RepositoryObserved {..}]
        if matches!(&change.detail, feed::Detail::Labelled{number, label, ..} if number == key && label == "night")),
        "{project}"
    );
}

#[test]
fn jira_passes_the_tracker_contract_on_recorded_output() {
    labelled_sync(
        &mut Jira::with(Box::new(Recorded::default())).site(SITE),
        "DEMO",
        "DEMO-41",
    );
    for harness in [
        read_only("DEMO"),
        On {
            may_create: true,
            ..read_only("DEMO")
        },
    ] {
        let mut jira = Jira::with(Box::new(Recorded::default())).site(SITE);
        assert_eq!(
            temet_work_conformance::check_changes(
                ::tracker::BlockingTracker::changes(&jira),
                feed::Offers {
                    reads: feed::ISSUES,
                    channel: &[]
                }
            ),
            Ok(())
        );
        assert_eq!(check_blocking(&mut jira, &harness), Ok(()), "{harness:?}");
    }
    let fake = Writing::default();
    let mut jira = Jira::with(Box::new(fake.clone())).site(SITE);
    let writable = On {
        writable: Some("DEMO-41"),
        ..read_only("DEMO")
    };
    assert_eq!(check_blocking(&mut jira, &writable), Ok(()));
    let sent = fake.recorded.sent.lock().expect("lock").clone();
    let edits: Vec<_> = sent
        .iter()
        .filter(|r| r.method == "PUT" && r.path.contains("/comment/"))
        .collect();
    assert_eq!(edits[0].path, "/rest/api/3/issue/DEMO-41/comment/20002");
    let body: serde_json::Value =
        serde_json::from_str(edits[0].body.as_deref().expect("a body")).expect("json");
    assert_eq!(
        body["body"]["content"][1]["content"][0]["text"],
        "Four & \"five\" = <lamps> are lit."
    );
}

#[test]
fn gitlab_passes_the_tracker_contract_on_recorded_output() {
    use gitlab::fixture::{BASE, PROJECT};
    let project = PROJECT;
    labelled_sync(
        &mut GitLab::with(Box::new(gitlab::fixture::Issues::new())),
        project,
        "3",
    );
    for harness in [
        read_only(project),
        On {
            may_create: true,
            ..read_only(project)
        },
        On {
            writable: Some("5"),
            ..read_only(project)
        },
    ] {
        let mut glab = GitLab::with(Box::new(gitlab::fixture::Issues::new()));
        assert_eq!(
            temet_work_conformance::check_changes(
                ::tracker::BlockingTracker::changes(&glab),
                feed::Offers {
                    reads: feed::ISSUES,
                    channel: &[]
                }
            ),
            Ok(())
        );
        assert_eq!(check_blocking(&mut glab, &harness), Ok(()), "{harness:?}");
    }
    let recorded = gitlab::fixture::Issues::new();
    let mut glab = GitLab::with(Box::new(recorded.clone()));
    let writable = On {
        writable: Some("5"),
        ..read_only(project)
    };
    assert_eq!(check_blocking(&mut glab, &writable), Ok(()));
    let path = format!("{BASE}/issues/5");
    let writes: Vec<Vec<String>> = recorded
        .seen()
        .into_iter()
        .filter(|a| a.get(1).is_some_and(|f| f == "-X"))
        .collect();
    for (method, at, field) in [
        ("PUT", path.clone(), "title=Contract check: a new title"),
        ("POST", format!("{path}/notes"), "body=contract check"),
        (
            "PUT",
            format!("{path}/notes/9002"),
            "body=<!-- temet-work:report project=contract schedule=check -->\nFour & \"five\" = \
             <lamps> are lit.",
        ),
        ("PUT", path.clone(), "state_event=close"),
        ("PUT", path.clone(), "state_event=reopen"),
    ] {
        let want: Vec<String> = ["api", "-X", method, &at, "--raw-field", field]
            .map(String::from)
            .to_vec();
        assert!(writes.contains(&want), "{want:?} not in {writes:?}");
    }
}

impl std::fmt::Debug for On {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} (writes to {:?}, files: {})",
            self.project, self.writable, self.may_create
        )
    }
}

/// A request as it arrives, answered by the fake, as it leaves.
#[test]
fn a_tracker_request_in_json_is_answered_by_the_fake_in_json() {
    use ::tracker::wire::{Request, answer};
    let request: Request =
        serde_json::from_str(r#"{"method": "address", "params": {"project": "ankh/morpork"}}"#)
            .expect("a request");
    let reply = temet_work_core::work::block_on(answer(
        &::tracker::Blocked::new(FakeTracker::default()),
        request,
    ))
    .expect("an answer");
    assert_eq!(
        serde_json::to_value(reply).expect("a reply"),
        serde_json::json!({"method": "address", "result": "https://fake.example.com/ankh/morpork/issues"})
    );
}

#[test]
fn local_passes_the_tracker_contract_and_counts_each_write_it_refuses() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("local-tracker");
    let folder = local::fixture::made(&root);
    let mut tracker = local::tracker::Local::new(folder.clone());
    assert_eq!(
        temet_work_conformance::check_changes(
            ::tracker::BlockingTracker::changes(&tracker),
            feed::Offers {
                reads: &[],
                channel: &[]
            }
        ),
        Ok(())
    );
    assert_eq!(
        check_blocking(&mut tracker, &read_only(local::fixture::PROJECT)),
        Ok(())
    );
    assert!(folder.refused(local::fixture::PROJECT).is_empty());
    let writable = On {
        writable: Some("1"),
        ..read_only(local::fixture::PROJECT)
    };
    let refused = check_blocking(&mut tracker, &writable).expect_err("a write is refused");
    assert!(refused.contains("retitle"), "{refused}");
    assert_eq!(folder.refused(local::fixture::PROJECT).len(), 1);
    assert_eq!(
        check_comments(
            &::tracker::Blocked::new(&mut tracker),
            local::fixture::PROJECT,
            "1"
        ),
        Ok(false),
        "it edits no comment"
    );
    let writes: Vec<String> = folder
        .refused(local::fixture::PROJECT)
        .into_iter()
        .map(|r| r.write)
        .collect();
    assert_eq!(writes[1..], ["edit_comment", "post_comment"]);
}

const MARKER: &str = "<!-- temet-work:made project=watch schedule=bell run=0193a1b2 -->";

#[test]
fn schedules_rediscover_marked_artifacts() {
    use serde_json::json;
    use temet_work_core::work::block_on;
    use tracker::{BlockingTracker, Item, Tracker};
    let (made, at) = (1_797_242_400_000, "2026-12-14T10:00:00Z");
    let old = "2026-11-01T10:00:00Z";
    let body = format!("A lamp broke.\n{MARKER}");
    let since = 1_797_200_000_000;

    let fake = Issues::new();
    {
        let mut state = fake.state.lock().expect("state");
        let item = |n: u64, state: &str, at: &str| json!({"number": n, "state": state, "created_at": at, "body": body});
        state.issues = vec![item(90, "closed", at), item(7, "open", old)];
        let mut pull = item(91, "open", at);
        pull["pull_request"] = json!({});
        state.issues.push(pull);
    }
    let found = block_on(fake.github().recent("temet-ai/radar", since)).expect("issues");
    let item = |key: &str| Item {
        key: key.into(),
        created_ms: Some(made),
        body: body.clone(),
    };
    assert_eq!((found.items, found.more), (vec![item("90")], false));
    assert_eq!(fake.seen().len(), 1, "one page, and no read of each issue");
    let many = (0..400).map(|n| json!({"number": 1000 + n, "created_at": at, "body": ""}));
    fake.state.lock().expect("state").issues = many.collect();
    let found = block_on(fake.github().recent("temet-ai/radar", since)).expect("issues");
    assert_eq!((found.items.len(), found.more), (400, true));
    assert_eq!(fake.seen().len(), 5, "four pages at most");

    let notes = gitlab::fixture::Notes::on(vec![
        json!({"iid": 90, "state": "closed", "created_at": at, "description": body}),
    ]);
    let mut glab = GitLab::with(Box::new(notes.clone()));
    let found = glab.recent("ankh-morpork/watch", since).expect("issues");
    assert_eq!((found.items, found.more), (vec![item("90")], false));
    let seen = notes.seen();
    assert_eq!(seen.len(), 1);
    assert!(
        seen[0][1].starts_with(
            "projects/ankh-morpork%2Fwatch/issues?scope=all&state=all&created_after=20"
        ),
        "{seen:?}"
    );

    let writing = Writing::default();
    let doc = json!({"type": "doc", "content": body.lines().map(|l| json!({"type": "paragraph",
        "content": [{"type": "text", "text": l}]})).collect::<Vec<_>>()});
    let jira_at = at.replace('Z', ".000+0000");
    *writing.recent.lock().expect("lock") = vec![
        json!([{"key": "DEMO-90", "fields": {"created": jira_at, "description": doc}}]),
        json!([]),
    ];
    let found = Jira::with(Box::new(writing.clone()))
        .site(SITE)
        .recent("DEMO", since)
        .expect("issues");
    assert_eq!((found.items, found.more), (vec![item("DEMO-90")], false));
    let sent = writing.recorded.sent.lock().expect("lock").clone();
    assert_eq!(sent.len(), 2, "one request for each page");
    let asked = sent[0].body.as_deref().expect("a search");
    assert!(asked.contains("project = DEMO AND created >= -") && !asked.contains("status"));

    let mut local = local::tracker::Local::default();
    assert!(matches!(
        local.recent("ankh", since),
        Err(tracker::TrackerError::NotOffered(_))
    ));
}
