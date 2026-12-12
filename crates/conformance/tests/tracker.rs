//! The tracker contract against every tracker in this repository: the fake,
//! GitHub on its fake REST API, and Jira and GitLab on their recorded output.

use ::tracker::{FakeTracker, TrackedIssue, TrackedMilestone};
use github::fixture::Issues;
use gitlab::tracker::GitLab;
use jira::fixture::{Recorded, SITE, Writing};
use jira::tracker::Jira;
use temet_work_conformance::tracker::{Harness, check, check_blocking};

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
                    due: Some("2026-12-12".into()),
                },
            ),
            (
                "ankh/morpork".into(),
                TrackedMilestone {
                    title: "Snuff".into(),
                    open: 0,
                    due: None,
                },
            ),
        ],
        ..FakeTracker::default()
    }
}

#[test]
fn the_fake_passes_the_tracker_contract_with_a_retitle() {
    let mut tracker = fake();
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
}

#[test]
fn jira_passes_the_tracker_contract_on_recorded_output() {
    for harness in [
        read_only("DEMO"),
        On {
            may_create: true,
            ..read_only("DEMO")
        },
    ] {
        let mut jira = Jira::with(Box::new(Recorded::default())).site(SITE);
        assert_eq!(check_blocking(&mut jira, &harness), Ok(()), "{harness:?}");
    }
    let mut jira = Jira::with(Box::new(Writing::default())).site(SITE);
    let writable = On {
        writable: Some("DEMO-12"),
        ..read_only("DEMO")
    };
    assert_eq!(check_blocking(&mut jira, &writable), Ok(()));
}

#[test]
fn gitlab_passes_the_tracker_contract_on_recorded_output() {
    use gitlab::fixture::{BASE, PROJECT};
    let project = PROJECT;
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
}
