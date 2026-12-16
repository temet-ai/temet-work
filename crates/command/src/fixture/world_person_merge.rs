use crate::fixture::world::apply_all;
use crate::fixture::world::ready_12;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::model::Addresses;
use temet_work_model::settings::Scope;
use temet_work_model::settings::Value;
use temet_work_world::fixture::world::gld;
use temet_work_world::fixture::world::pid;
use temet_work_world::fixture::world::plan_two;
use temet_work_world::fixture::world::ready_both;
use temet_work_world::fixture::world::two_repos_planned;
use temet_work_world::fixture::world::watch_12;
use temet_work_world::fixture::world::watch_12_working;
use temet_work_world::world::World;

pub fn merged_by(scope: Scope, who: &str) -> Event {
    Event::SettingSet {
        scope,
        role: None,
        key: "merged_by".into(),
        value: Value::Text(who.into()),
        by: "person".into(),
    }
}

pub fn is_merge(e: &Effect) -> bool {
    matches!(e, Effect::Merge { .. })
}

/// watch#12 reviewing pull request 57, which a person merges.
pub fn reviewing_57_by_a_person() -> World {
    let mut w = watch_12_working();
    w.apply(&merged_by(Scope::Global, "person"));
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&head_57("c0ffee"));
    w
}

pub fn head_57(head: &str) -> Event {
    Event::PullHead {
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        head: head.into(),
    }
}

/// GLD-12 merging pull requests in ui and api, which a person merges, with
/// each repository's code address.
pub fn merging_two_by_a_person() -> World {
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
