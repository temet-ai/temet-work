//! Rules on trial: a rule on trial is kept when the issues it reaches merge no
//! worse than as many the group merged before, else reverted. A person's keep or
//! drop wins over either.

pub(crate) use temet_work_command::fixture::trial::{before, watch};

use super::*;
use crate::model::Role;

#[test]
fn the_host_ends_a_trial_in_the_batch_of_its_last_merge() {
    let mut run = before();
    run.trial(1).expect("a person may");
    run.merged(&watch("3"), 0, 0);
    run.sync(&watch("4"), false);
    let refiner = run.start(Role::Refiner, &watch("4"));
    let mut last = run.log.len();
    run.finish(&watch("4"), refiner, 0, 0, false);
    while !matches!(run.log[last], Event::Merged { .. }) {
        last += 1;
    }
    let (world, _) = World::replay(&run.log[..last]);
    let mut host = crate::host::Host::new(world, Vec::new());
    host.handle(0, run.log[last].clone()).expect("logged");
    let logged = host.logged();
    assert!(
        logged
            .iter()
            .any(|(_, e)| matches!(e, Event::RuleTrialEnded { kept: true, .. })),
        "{logged:?}"
    );
    assert_eq!(host.world().rules[&RuleId(1)].state, RuleState::Kept);
}
