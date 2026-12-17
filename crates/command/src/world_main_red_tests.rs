//! A check that fails on the default branch too holds the issue in review
//! instead of sending its author back, and one issue is filed for it.

use super::*;
use crate::model::MainRed;
use crate::{fixture::tell::in_review, tell::tests::watch_12};

fn red(check: &str) -> MainRed {
    MainRed {
        repo: ProjectId::new("watch"),
        check: check.into(),
        filed: None,
    }
}

fn finished(issue: &IssueId, failing: &[&str], on_main: &[&str]) -> Event {
    Event::ChecksFinished {
        issue: issue.clone(),
        passed: false,
        failing: failing.iter().map(|c| c.to_string()).collect(),
        on_main: on_main.iter().map(|c| red(c)).collect(),
    }
}

fn files(effects: &[Effect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::File { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect()
}

fn awaiting_ci() -> (World, IssueId) {
    let (mut w, _) = in_review();
    let id = watch_12();
    w.issues.get_mut(&id).expect("issue").checks_ok = None;
    (w, id)
}

#[test]
fn a_check_failing_on_main_holds_the_issue_and_files_one_issue_for_all_that_report_it() {
    let (mut w, id) = awaiting_ci();
    let before = w.issues[&id].clone();
    let effects = w.apply(&finished(&id, &[], &["test"]));
    assert_eq!(files(&effects), ["fix: Main is red: test"], "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. } | Effect::StopAgent { .. })),
        "{effects:?}"
    );
    let mut held = w.issues[&id].clone();
    assert_eq!(held.main_red, [red("test")]);
    assert_eq!(held.checks_ok, None);
    held.main_red.clear();
    assert_eq!(
        held, before,
        "round, send-backs and escalation are as they were"
    );
    assert_eq!(
        w.waits(&w.issues[&id]).as_deref(),
        Some("main is red: test")
    );

    let second = IssueId::new("watch", "13");
    let mut other = before.clone();
    other.id = second.clone();
    w.issues.insert(second.clone(), other);
    let effects = w.apply(&finished(&second, &[], &["test"]));
    assert!(files(&effects).is_empty(), "{effects:?}");

    let filed = IssueId::new("watch", "99");
    w.apply(&Event::IssueFiled {
        unlabelled: Vec::new(),
        part_of: None,
        group: GroupId::new("watch"),
        agent: AgentId::new("daemon"),
        issue: filed.clone(),
        title: "fix: Main is red: test".into(),
        milestone: None,
        unlinked: Vec::new(),
    });
    for i in [&id, &second] {
        assert_eq!(w.issues[i].main_red[0].filed, Some(filed.clone()));
    }
    assert_eq!(
        w.waits(&w.issues[&id]).as_deref(),
        Some("main is red: test (watch#99)")
    );

    w.apply(&Event::IssueSynced {
        labels: None,
        issue: filed.clone(),
        title: "fix(99): Main is red: test".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 99,
        from_outside: false,
        closed: false,
    });
    let third = IssueId::new("watch", "14");
    let mut later = before;
    later.id = third.clone();
    w.issues.insert(third.clone(), later);
    let effects = w.apply(&finished(&third, &[], &["test"]));
    assert!(files(&effects).is_empty(), "{effects:?}");
    assert_eq!(w.issues[&third].main_red[0].filed, Some(filed));
}

#[test]
fn a_held_issue_is_released_by_the_recovery_and_a_new_head_and_own_failures_send_it_back() {
    let (mut w, id) = awaiting_ci();
    w.apply(&finished(&id, &[], &["test"]));
    w.apply(&Event::MainRecovered {
        issue: id.clone(),
        repo: ProjectId::new("watch"),
    });
    assert!(w.issues[&id].main_red.is_empty());
    assert_eq!(w.issues[&id].checks_ok, None);
    let effects = w.apply(&finished(&id, &["test"], &[]));
    let i = &w.issues[&id];
    assert_eq!(
        (i.stage, i.send_backs, i.fix.clone()),
        (
            Stage::Fixing { round: 1 },
            1,
            vec!["CI check test failed".to_string()]
        )
    );
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. } | Effect::StopAgent { .. }))
    );

    let (mut w, id) = awaiting_ci();
    let head = |head: &str| Event::PullHead {
        issue: id.clone(),
        repo: ProjectId::new("watch"),
        number: "57".into(),
        head: head.into(),
    };
    w.apply(&head("abc"));
    w.apply(&finished(&id, &[], &["test"]));
    w.apply(&head("def"));
    assert!(
        w.issues[&id].main_red.is_empty(),
        "a new head ends the hold"
    );

    let (mut w, id) = awaiting_ci();
    let effects = w.apply(&finished(&id, &["lint"], &["test"]));
    let i = &w.issues[&id];
    assert_eq!(
        (i.stage, i.send_backs, i.fix.clone(), i.main_red.len()),
        (
            Stage::Fixing { round: 1 },
            1,
            vec!["CI check lint failed".to_string()],
            0
        ),
        "only its own failure goes to the author"
    );
    assert_eq!(files(&effects), ["fix: Main is red: test"]);
}
