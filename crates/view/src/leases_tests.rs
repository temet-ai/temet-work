pub(crate) use crate::fixture::leases::{TERM, ankh, holder, take, world};

use crate::command::{Command, Request};
use crate::event::Event;
use crate::model::ClientLease;
use crate::reply::{Reply, news};

#[test]
fn the_wire_forms_are_the_contracts_and_a_project_being_removed_takes_no_lease() {
    for line in [
        r#"{"by":null,"command":{"command":"take_lease","project":"ankh","kind":"drive","key":"morpork","holder":{"machine":"morpork","pid":4242},"for_ms":180000}}"#,
        r#"{"by":null,"command":{"command":"renew_lease","project":"ankh","kind":"drive","key":"morpork","epoch":1,"for_ms":180000}}"#,
        r#"{"by":null,"command":{"command":"give_lease","project":"ankh","kind":"drive","key":"morpork","epoch":1}}"#,
        r#"{"by":null,"command":{"command":"leases","project":"ankh"}}"#,
    ] {
        let request: Request = serde_json::from_str(line).expect(line);
        assert_eq!(serde_json::to_string(&request).expect("json"), line);
    }
    let taken = ClientLease {
        project: ankh(),
        kind: "drive".into(),
        key: "morpork".into(),
        holder: Some(holder("morpork", 4242)),
        epoch: 1,
        until_ms: 1_764_770_180_000,
    };
    let line = r#"{"reply":"leases","leases":[{"project":"ankh","kind":"drive","key":"morpork","holder":{"machine":"morpork","pid":4242},"epoch":1,"until_ms":1764770180000}]}"#;
    let reply = Reply::Leases {
        leases: vec![taken.clone()],
    };
    assert_eq!(serde_json::to_string(&reply).expect("json"), line);
    assert_eq!(serde_json::from_str::<Reply>(line).expect("a reply"), reply);
    assert_eq!(
        news(&Event::LeaseTaken {
            lease: taken.clone()
        }),
        Some(reply)
    );
    let gone = ClientLease {
        holder: None,
        ..taken
    };
    for event in [
        Event::LeaseGiven {
            lease: gone.clone(),
        },
        Event::LeaseLapsed {
            lease: gone.clone(),
        },
    ] {
        assert_eq!(
            serde_json::to_string(&news(&event).expect("news")).expect("json"),
            r#"{"reply":"leases","leases":[{"project":"ankh","kind":"drive","key":"morpork","holder":null,"epoch":1,"until_ms":1764770180000}]}"#
        );
    }
    let keyless: Command =
        serde_json::from_str(r#"{"command":"leases","project":"ankh"}"#).expect("a command");
    assert_eq!(keyless, Command::Leases { project: ankh() });

    let mut w = world();
    for name in ["omit", "dawids-macbook-pro-2"] {
        assert!(
            crate::leases::take_lease(&w, None, &take(name, 1, TERM)).is_ok(),
            "{name}"
        );
    }
    w.projects.get_mut(&ankh()).expect("ankh").leaving = true;
    let why = crate::leases::take_lease(&w, None, &take("morpork", 1, TERM)).expect_err("refused");
    assert!(why.contains("ankh is being removed"), "{why}");
}
