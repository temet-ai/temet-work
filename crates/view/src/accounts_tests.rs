//! Accounts: the `account` setting's list, the first listed account taken for a
//! start whatever an older log recorded on it, and the same state from a replay
//! and from a store's objects.

pub use temet_work_world::fixture::accounts::{AT_1640, replayed, started, work_limited, world};

use std::collections::BTreeMap;

#[test]
fn status_names_each_agents_account_and_neither_its_text_nor_its_json_holds_a_folder_limits_or_usage()
 {
    let mut events = world();
    events.extend(started(AT_1640, "refiner-1", Some("home")));
    let w = replayed(&events);
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(text.contains("(on local, account home)"), "{text}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let json = serde_json::to_string(&view).expect("json");
    assert!(json.contains("\"account\":\"home\""), "{json}");
    assert!(!json.contains("hex-home"), "no folder in the view: {json}");

    let w = replayed(&work_limited());
    let text = crate::text::text(&w, &BTreeMap::new());
    assert!(!text.contains("Accounts"), "{text}");
    assert!(!text.contains("held until"), "{text}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let json = serde_json::to_value(&view).expect("json");
    assert!(json.get("limits").is_none(), "{json}");
    assert!(json.get("usage").is_none(), "{json}");
}
