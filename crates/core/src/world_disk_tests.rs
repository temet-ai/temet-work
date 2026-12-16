//! A machine whose work disk is below its `disk_free_min` starts no new agent
//! and is listed under Problems until it is back above its limit. A machine
//! with no limit, or not read yet, is never held.

pub(crate) use temet_work_world::fixture::world_disk::{free, limit};

use std::collections::BTreeMap;

use super::*;

#[test]
fn a_machine_with_no_limit_or_no_reading_is_not_held_and_an_old_reading_says_its_age() {
    let mut w = World::default();
    free(&mut w, LOCAL, 0);
    w.apply(&group(&["m1"], 1));
    assert_eq!(w.apply(&sync("1", "m1", 1, &[])), vec![refiner("1")]);
    assert!(w.disk_problems(0).is_empty());
    assert_eq!(w.disk_machines(), vec![MachineId::new(LOCAL)]);
    assert_eq!(w.disk_line(&MachineId::new(LOCAL)), "0.0 GB free, no limit");

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    w.apply(&group(&["m1"], 1));
    assert_eq!(w.apply(&sync("1", "m1", 1, &[])), vec![refiner("1")]);
    assert!(w.disk_problems(0).is_empty());
    assert_eq!(
        w.disk_line(&MachineId::new(LOCAL)),
        "not read yet, limit 20 GB"
    );

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, 12_340_000_000);
    let now = 14 * 60_000;
    assert_eq!(
        w.disk_problems(now)["disk on local"],
        "12.3 GB free on the disk of its work folders, below its disk_free_min of 20 GB; \
         no new agent starts there, read 14 minutes ago"
    );
    assert_eq!(
        w.disk_line(&MachineId::new(LOCAL)),
        "12.3 GB free, limit 20 GB; no agent starts there"
    );
    assert!(
        crate::text::text(&w, &BTreeMap::new())
            .contains("Machines\n  local  12.3 GB free, limit 20 GB; no agent starts there\n")
    );
    assert!(!w.disk_problems(5 * 60_000)["disk on local"].contains("ago"));
}
