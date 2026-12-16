//! What came of a verdict or a ruling: when an issue settles
//! each, what is counted on the issue, and which `[[agent]]` it is counted
//! under.

pub(crate) use temet_work_command::fixture::outcome::{Run, watch44};

use std::collections::BTreeMap;

use super::*;
use crate::view::View;

#[test]
fn the_counts_survive_a_load_that_holds_out_done_rounds_stay_sorted_and_hold_no_zero() {
    let mut run = Run::new(1);
    run.review(false);
    run.checks(true);
    run.arbitrated(true);
    run.merge();
    let counts = run.counts();
    assert_eq!(counts.len(), 2);
    let none = BTreeMap::new();
    let loaded = run.w.objects().without_done_plans();
    let w = World::from_loaded(loaded, BTreeMap::new());
    assert!(
        w.issues[&watch44()].reviews.is_empty(),
        "the rounds are held out"
    );
    assert!(w.decisions.is_empty(), "the decisions are held out");
    assert_eq!(
        w.issues[&watch44()].outcomes,
        run.w.issues[&watch44()].outcomes
    );
    assert_eq!(View::new(&w, &none).judged, View::new(&run.w, &none).judged);
    assert_eq!(View::new(&w, &none).judged.outcomes.len(), 2);

    let mut counts = Vec::new();
    let vimes = "vimes".to_string();
    count(
        &mut counts,
        Role::Reviewer,
        Some(&vimes),
        Outcome::Merged,
        true,
    );
    count(&mut counts, Role::Arbiter, None, Outcome::Kept, true);
    count(&mut counts, Role::Reviewer, None, Outcome::Merged, true);
    count(
        &mut counts,
        Role::Reviewer,
        Some(&vimes),
        Outcome::Merged,
        true,
    );
    let order: Vec<(Role, Option<&str>, u64)> = counts
        .iter()
        .map(|c| (c.role, c.ran_as.as_deref(), c.count))
        .collect();
    assert_eq!(
        order,
        [
            (Role::Reviewer, None, 1),
            (Role::Reviewer, Some("vimes"), 2),
            (Role::Arbiter, None, 1)
        ]
    );
    count(&mut counts, Role::Arbiter, None, Outcome::Kept, false);
    count(&mut counts, Role::Arbiter, None, Outcome::Kept, false);
    assert_eq!(counts.len(), 2);
}
