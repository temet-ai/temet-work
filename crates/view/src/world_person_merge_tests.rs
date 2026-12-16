//! `merged_by = person`: an approved issue whose checks pass waits in merging
//! for a person to merge its pull requests on the code host, and finishes once
//! they are merged.

pub(crate) use temet_work_command::fixture::world_person_merge::{
    merged_by, merging_two_by_a_person, reviewing_57_by_a_person,
};

use super::*;
use crate::model::Addresses;
use crate::settings::Scope;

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
