//! A setting changes behaviour for exactly the scope it names.

pub(crate) use temet_work_command::fixture::world_settings_scope::{logged, refining};

pub(crate) use temet_work_world::fixture::world_settings_scope::{blocked, id, working};

use super::*;
use crate::event::Event;
use crate::settings::{Target, Value};

#[test]
fn with_no_settings_the_codes_values_hold_and_an_older_logs_retired_settings_replay_as_nothing() {
    an_old_role_value_for_a_setting_not_read_per_role_replays_as_nothing();
}

#[test]
fn a_setting_is_taken_listed_and_unset_only_at_the_levels_that_read_it() {
    the_listing_passes_over_a_value_at_a_level_that_never_reads_it();
}

fn an_old_role_value_for_a_setting_not_read_per_role_replays_as_nothing() {
    let old = [
        r#"{"SettingSet":{"scope":{"Project":"ankh"},"role":"Reviewer","key":"review_rounds","value":1,"by":"person"}}"#,
        r#"{"SettingSet":{"scope":"Global","role":"Reviewer","key":"review_rounds","value":1,"by":"file"}}"#,
    ];
    let mut w = working();
    for line in old {
        let event: Event = serde_json::from_str(line).expect("still read");
        assert_eq!(w.apply(&event), vec![]);
    }
    assert!(w.settings.is_empty(), "{:?}", w.settings);
    let issue = id("ankh", "1");
    assert_eq!(w.old_review_rounds(&issue), 3);
    let status = crate::text::text(&w, &Default::default());
    assert!(!status.contains("review_rounds"), "{status}");
    for round in 1..3 {
        let sent = blocked(&mut w, &issue, round);
        assert!(sent.iter().any(|e| matches!(e, Effect::RequestFix { .. })));
    }
    let last = blocked(&mut w, &issue, 3);
    assert!(last.iter().any(|e| matches!(
        e,
        Effect::StartAgent {
            role: Role::Arbiter,
            ..
        }
    )));
}

fn the_listing_passes_over_a_value_at_a_level_that_never_reads_it() {
    let mut w = refining();
    for event in [
        logged("ankh#44", "sync_every", Value::Number(5), "refiner-1"),
        logged("ankh:Clocks", "sync_every", Value::Number(7), "person"),
        logged(
            "ankh#44",
            "investigate",
            Value::Text("the tower".into()),
            "person",
        ),
    ] {
        w.apply(&event);
    }
    let listed = crate::text::settings(&w, &Target::parse("ankh#44"), None).expect("known");
    let line = |key: &str| {
        listed
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .find(|words| words.first() == Some(&key))
            .map(|words| words.join(" "))
    };
    assert_eq!(
        line("sync_every").as_deref(),
        Some("sync_every 60 built in")
    );
    assert_eq!(line("investigate"), None, "{listed}");
    assert_eq!(
        w.source_number(&ProjectId::new("ankh"), "sync_every"),
        60,
        "what the project is synced at"
    );
    let status = crate::text::text(&w, &Default::default());
    for held in [
        "  ankh#44: sync_every = 5, set by refiner-1\n",
        "  ankh:Clocks: sync_every = 7, set by person\n",
    ] {
        assert!(status.contains(held), "{status}");
    }
}
