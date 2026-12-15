//! `merged_by = person`: an approved issue whose checks pass waits in merging
//! for a person to merge its pull requests on the code host, and finishes once
//! they are merged.

use super::*;
use crate::model::Addresses;
use crate::settings::{Scope, Value};

fn merged_by(scope: Scope, who: &str) -> Event {
    Event::SettingSet {
        scope,
        role: None,
        key: "merged_by".into(),
        value: Value::Text(who.into()),
        by: "person".into(),
    }
}

fn is_merge(e: &Effect) -> bool {
    matches!(e, Effect::Merge { .. })
}

/// watch#12 reviewing pull request 57, which a person merges.
fn reviewing_57_by_a_person() -> World {
    let mut w = watch_12_working();
    w.apply(&merged_by(Scope::Global, "person"));
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&head_57("c0ffee"));
    w
}

fn head_57(head: &str) -> Event {
    Event::PullHead {
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        head: head.into(),
    }
}

fn waits_for_a_person(w: &World, issue: &IssueId) {
    assert_eq!(w.issues[issue].stage, Stage::Merging);
    assert!(
        !w.missing().start.iter().any(is_merge),
        "{:?}",
        w.missing().start
    );
}

#[test]
fn an_approved_issue_whose_checks_pass_waits_for_a_person_however_approved_and_wherever_set() {
    let mut w = reviewing_57_by_a_person();
    let effects = approve_12(&mut w, 1);
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    waits_for_a_person(&w, &watch_12());
    let mut twin = reviewing_57_by_a_person();
    twin.apply(&merged_by(Scope::Global, "daemon"));
    assert!(approve_12(&mut twin, 1).contains(&Effect::Merge { issue: watch_12() }));
    assert!(
        twin.missing()
            .start
            .contains(&Effect::Merge { issue: watch_12() })
    );

    let mut w = reviewing_57_by_a_person();
    let mut effects = w.apply(&Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    effects.extend(w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    }));
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    waits_for_a_person(&w, &watch_12());

    let mut w = arbitrating();
    w.apply(&merged_by(Scope::Global, "person"));
    let mut effects = w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    effects.extend(w.apply(&ruling(true)));
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    waits_for_a_person(&w, &issue("1"));

    let mut w = ruled(false);
    w.apply(&merged_by(Scope::Global, "person"));
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 4 });
    let effects = w.apply(&overturned(0));
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    waits_for_a_person(&w, &issue("1"));

    let mut w = watch_12_working();
    w.apply(&merged_by(Scope::Project(pid("watch")), "person"));
    assert!(w.person_merges(&watch_12()));
    w.apply(&merged_by(Scope::Task(watch_12()), "daemon"));
    assert!(!w.person_merges(&watch_12()));
}

#[test]
fn the_pull_request_a_person_merged_finishes_the_issue_but_a_tracker_close_before_it_does_not() {
    let mut w = reviewing_57_by_a_person();
    approve_12(&mut w, 1);
    let effects = w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: watch_12(),
        repo: Some(pid("watch")),
    });
    assert!(effects.contains(&Effect::Close { issue: watch_12() }));
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    assert_eq!(w.issues[&watch_12()].stage, Stage::Done);
    assert!(w.issues[&watch_12()].closed_by_loop);

    let mut w = reviewing_57_by_a_person();
    approve_12(&mut w, 1);
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: watch_12(),
        title: "A night shift rota".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    });
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Merging);
    assert!(!i.closed_by_a_person());
    let effects = w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: watch_12(),
        repo: Some(pid("watch")),
    });
    assert!(effects.contains(&Effect::Close { issue: watch_12() }));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Done);
    assert!(i.closed_by_loop && !i.closed_by_a_person());
}

/// GLD-12 merging pull requests in ui and api, which a person merges, with
/// each repository's code address.
fn merging_two_by_a_person() -> World {
    let mut w = two_repos_planned();
    w.apply(&merged_by(Scope::Global, "person"));
    plan_two(&mut w);
    ready_both(&mut w);
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    let effects = w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    for (repo, code) in [
        ("ui", "https://example.com/guild/ui"),
        ("api", "https://example.com/guild/api"),
    ] {
        w.addresses.insert(
            pid(repo),
            Addresses {
                issues: None,
                code: Some(code.into()),
                ..Addresses::default()
            },
        );
    }
    w
}

#[test]
fn with_several_repositories_it_names_each_next_and_a_closed_pull_request_goes_back_to_its_author()
{
    let mut w = merging_two_by_a_person();
    let next = |w: &World| w.person_to_merge(&w.issues[&gld()]);
    assert_eq!(
        next(&w),
        Some((
            pid("ui"),
            "12".into(),
            Some("https://example.com/guild/ui/pull/12".into())
        ))
    );
    let effects = merged(&mut w, "ui");
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    waits_for_a_person(&w, &gld());
    assert_eq!(
        next(&w),
        Some((
            pid("api"),
            "34".into(),
            Some("https://example.com/guild/api/pull/34".into())
        ))
    );
    let effects = merged(&mut w, "api");
    assert!(effects.contains(&Effect::Close { issue: gld() }));
    assert_eq!(w.issues[&gld()].stage, Stage::Done);
    assert_eq!(next(&w), None);

    let mut w = merging_two();
    assert_eq!(w.person_to_merge(&w.issues[&gld()]), None);
    assert!(merged(&mut w, "ui").contains(&Effect::Merge { issue: gld() }));

    let mut w = reviewing_57_by_a_person();
    approve_12(&mut w, 1);
    let effects = w.apply(&closed_57());
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    assert_eq!(
        i.fix,
        [
            "pull request 57 was closed without merging: reopen it if its branch still exists, or \
          open a new one"
        ]
    );
    assert!(i.pulls.is_empty() && i.heads.is_empty(), "{i:?}");
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. })),
        "{effects:?}"
    );
    assert!(!effects.iter().any(is_merge));
}

#[test]
fn a_new_head_while_merging_sends_it_back_to_review_and_the_same_or_an_unrecorded_one_changes_nothing()
 {
    let mut w = reviewing_57_by_a_person();
    assert_eq!(w.issues[&watch_12()].heads[&pid("watch")], "c0ffee");
    approve_12(&mut w, 1);
    let before = w.issues[&watch_12()].clone();
    assert_eq!(w.apply(&head_57("c0ffee")), vec![]);
    assert_eq!(w.issues[&watch_12()], before);

    let mut w = reviewing_57_by_a_person();
    approve_12(&mut w, 1);
    let review = |round| Effect::StartReview {
        issue: watch_12(),
        round,
    };
    let effects = w.apply(&head_57("deadbeef"));
    assert_eq!(effects, vec![review(2)], "its review starts while CI runs");
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 2 });
    assert!(!i.review_ok && i.checks_ok.is_none() && !i.review_waived && !i.told);
    assert_eq!(i.heads[&pid("watch")], "deadbeef");
    assert_eq!(w.missing().start, vec![review(2)]);
    w.apply(&Event::Told {
        issue: watch_12(),
        upto: 0,
    });
    assert_eq!(w.apply(&passed_12()), vec![]);
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 2 });
    let effects = w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 2,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    assert!(!effects.iter().any(is_merge), "{effects:?}");
    waits_for_a_person(&w, &watch_12());

    let mut w = watch_12_merging_57();
    w.apply(&head_57("c0ffee"));
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
    assert_eq!(w.apply(&head_57("deadbeef")), vec![review(1)]);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert!(!i.review_ok && i.checks_ok.is_none(), "{i:?}");

    let mut w = reviewing_57_by_a_person();
    let before = w.issues[&watch_12()].clone();
    w.apply(&Event::PullHead {
        issue: watch_12(),
        repo: pid("watch"),
        number: "56".into(),
        head: "feed".into(),
    });
    assert_eq!(w.issues[&watch_12()], before);
}

fn status_lines(w: &World) -> Vec<String> {
    crate::text::text(w, &BTreeMap::new())
        .lines()
        .filter(|l| l.contains("waits"))
        .map(|l| l.trim().to_string())
        .collect()
}

#[test]
fn the_status_names_the_next_pull_request_a_person_is_to_merge_and_only_a_person_sets_merged_by() {
    let mut w = reviewing_57_by_a_person();
    w.addresses.insert(
        pid("watch"),
        Addresses {
            issues: None,
            code: Some("https://example.com/ankh-morpork/watch".into()),
            ..Addresses::default()
        },
    );
    approve_12(&mut w, 1);
    assert_eq!(
        status_lines(&w),
        ["watch#12 waits: a person to merge https://example.com/ankh-morpork/watch/pull/57"]
    );
    let text = crate::text::issue(&w, &watch_12(), &Err("none".into())).expect("issue");
    assert!(
        text.contains("Waits: a person to merge https://example.com/ankh-morpork/watch/pull/57\n"),
        "{text}"
    );
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let issue = &view.issues[0];
    let merge = |words: &str| {
        vec![crate::view::Wait {
            kind: crate::view::WaitKind::PersonMerge,
            words: words.into(),
        }]
    };
    assert_eq!(
        issue.waits,
        merge("a person to merge https://example.com/ankh-morpork/watch/pull/57")
    );
    assert_eq!(
        issue.pulls[0].url.as_deref(),
        Some("https://example.com/ankh-morpork/watch/pull/57")
    );
    let json = serde_json::to_value(issue).expect("json");
    assert_eq!(
        json["pulls"][0]["url"],
        "https://example.com/ankh-morpork/watch/pull/57"
    );

    let mut w = reviewing_57_by_a_person();
    approve_12(&mut w, 1);
    assert_eq!(
        status_lines(&w),
        ["watch#12 waits: a person to merge pull request 57 of watch"]
    );
    let view = crate::view::View::new(&w, &BTreeMap::new());
    assert_eq!(view.issues[0].pulls[0].url, None);

    let mut w = merging_two_by_a_person();
    let waits = |w: &World| {
        let view = crate::view::View::new(w, &BTreeMap::new());
        let urls: Vec<Option<String>> =
            view.issues[0].pulls.iter().map(|p| p.url.clone()).collect();
        (view.issues[0].waits.clone(), urls)
    };
    assert_eq!(
        waits(&w),
        (
            merge("a person to merge https://example.com/guild/ui/pull/12"),
            vec![Some("https://example.com/guild/ui/pull/12".into()), None]
        )
    );
    assert_eq!(
        status_lines(&w),
        ["guild#GLD-12 waits: a person to merge https://example.com/guild/ui/pull/12"]
    );
    merged(&mut w, "ui");
    assert_eq!(
        waits(&w),
        (
            merge("a person to merge https://example.com/guild/api/pull/34"),
            vec![None, Some("https://example.com/guild/api/pull/34".into())]
        )
    );
    assert_eq!(
        status_lines(&w),
        ["guild#GLD-12 waits: a person to merge https://example.com/guild/api/pull/34"]
    );

    let w = merging_two();
    assert_eq!(status_lines(&w), Vec::<String>::new());
    let view = crate::view::View::new(&w, &BTreeMap::new());
    assert!(view.issues[0].waits.is_empty());
    assert!(view.issues[0].pulls.iter().all(|p| p.url.is_none()));
    let json = serde_json::to_value(&view.issues[0]).expect("json");
    assert!(json["pulls"][0].get("url").is_none(), "{json}");

    let mut w = watch_12_working();
    let set = |value: &str| Command::Set {
        guard: crate::version::Guard::FORCE,
        target: crate::settings::Target::parse("watch#12"),
        role: None,
        key: "merged_by".into(),
        value: value.into(),
    };
    assert!(w.events(None, &set("person")).is_ok());
    let refused = w
        .events(Some(&AgentId::new("author-1")), &set("person"))
        .expect_err("an agent may not");
    assert!(refused.contains("merged_by"), "{refused}");
    assert!(
        w.events(None, &set("someone"))
            .is_err_and(|e| e.contains("daemon, person"))
    );
    w.apply(&merged_by(Scope::Task(watch_12()), "person"));
    assert_eq!(
        w.setting_text(&watch_12(), None, "merged_by").as_deref(),
        Some("person")
    );
}
