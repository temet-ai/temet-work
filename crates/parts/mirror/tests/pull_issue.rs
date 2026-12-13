use std::collections::BTreeMap;
use std::sync::Arc;

use mirror::Mirrors;
use mirror::fake::FakeMirror;
use serde_json::{Value, json};
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::{Command, Event, Part, World};

const REPO: &str = "ankh-morpork/watch";

#[test]
fn an_existing_pull_page_carries_its_linked_issue() {
    let fake = Arc::new(FakeMirror::default());
    fake.open(REPO, 42, "Fix the bell");

    let mut world = World::default();
    let project = ProjectId::new("watch");
    let issue = IssueId::new("watch", "42");
    world.apply_at(
        1_000,
        &Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: REPO.into(),
            code_host: None,
            repo: None,
        },
    );
    world.apply_at(
        1_100,
        &Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: "Fix the bell".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        },
    );
    world.apply_at(
        1_200,
        &Event::PullRequestReady {
            issue,
            pull: Some("12".into()),
            pulls: BTreeMap::new(),
            replies: Vec::new(),
            tests: None,
        },
    );

    let mut part = Mirrors::default();
    part.add(fake.clone());

    let raw = part
        .read(
            &world,
            &Command::Pull {
                project: None,
                repo: REPO.into(),
                number: 12,
                sha: "c0ffee1".into(),
            },
        )
        .expect("the part answers pull")
        .and_then(|answer| answer.wait())
        .expect("a pull page");
    let page: Value = serde_json::from_str(&raw).expect("JSON");

    assert_eq!(page["number"], 12);
    assert_eq!(page["sha"], "c0ffee1");
    assert_eq!(
        page["issue_key"],
        json!({"service": "fake", "source": REPO, "key": "42"})
    );
    assert_eq!(page["issue"]["number"], 42);
    assert_eq!(page["issue"]["title"], "Fix the bell");
    assert_eq!(page["issue"]["state"], "open");
    assert_eq!(fake.pulls(), 1);
    assert_eq!(fake.reads(), 0, "no repository state read for a pull page");
}
