//! What an issue's agents used, kept when each ends: the last reading logged
//! just before the end, what a resumed agent added over its predecessor, and the
//! sums by role.

pub(crate) use crate::fixture::used::{ankh, ended, setup, started, used};

use super::*;

#[test]
fn the_sums_are_by_role_then_runtime_and_model_and_leave_out_agents_with_no_reading() {
    let (w, _) = World::replay(&sums());
    assert_eq!(
        by_role(&w, &ankh("1")),
        vec![
            RoleUse {
                role: "author".into(),
                runtime: Some("vimes".into()),
                model: Some("sonnet".into()),
                agents: 2,
                tokens: 180_000,
                cost_cents: Some(300),
            },
            RoleUse {
                role: "reviewer".into(),
                runtime: Some("carrot".into()),
                model: Some("gpt-5".into()),
                agents: 1,
                tokens: 50_000,
                cost_cents: None,
            },
        ]
    );
    assert!(by_role(&w, &ankh("2")).is_empty());
}

/// The events of issue 1 of ankh with two ended authors on vimes/sonnet, one
/// of which reported a cost, a reviewer on carrot/gpt-5 that reported none, and
/// a refiner that ended with no reading.
pub(crate) fn sums() -> Vec<Event> {
    let mut events = setup();
    events.extend([
        started("refiner-1", Role::Refiner, "vimes", "sonnet"),
        ended("refiner-1", false),
        started("author-1", Role::Author, "vimes", "sonnet"),
        used("author-1", 100_000, Some(300)),
        ended("author-1", false),
        started("author-2", Role::Author, "vimes", "sonnet"),
        used("author-2", 80_000, None),
        ended("author-2", false),
        started("reviewer-1", Role::Reviewer, "carrot", "gpt-5"),
        used("reviewer-1", 50_000, None),
        ended("reviewer-1", false),
    ]);
    events
}
