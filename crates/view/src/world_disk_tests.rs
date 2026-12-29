//! What status, Problems and the view say of a machine whose work disk is below one of its
//! two limits. A machine with no limit, or not read yet, is never held.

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
    assert_eq!(
        w.disk_line(&MachineId::new(LOCAL), &[]),
        "0.0 GB free, no limit"
    );

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    w.apply(&group(&["m1"], 1));
    assert_eq!(w.apply(&sync("1", "m1", 1, &[])), vec![refiner("1")]);
    assert!(w.disk_problems(0).is_empty());
    assert_eq!(
        w.disk_line(&MachineId::new(LOCAL), &[]),
        "not read yet, disk_free_min 20 GB"
    );

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, 12_340_000_000);
    let now = 14 * 60_000;
    assert_eq!(
        w.disk_problems(now)["disk on local"],
        "12.3 GB free on the disk of its work folders, below its disk_free_min of 20 GB; \
         nothing starts there but a low_disk schedule, read 14 minutes ago"
    );
    assert!(crate::text::text(&w, &BTreeMap::new()).contains(
        "Machines\n  local  12.3 GB free, disk_free_min 20 GB; below disk_free_min, \
             nothing starts there but a low_disk schedule\n"
    ));
    assert!(!w.disk_problems(5 * 60_000)["disk on local"].contains("ago"));
}

#[test]
fn status_and_the_view_say_which_limit_holds_a_machine_and_who_waits() {
    use crate::disk::{Hold, PASSES};
    let mut w = World::default();
    limit(&mut w, LOCAL, 50);
    limit(&mut w, "morpork", 50);
    free(&mut w, "morpork", 40 * crate::disk::GB);
    w.apply(&group(&["m1"], 1));
    w.apply(&folder("f1"));
    w.apply(&sync("1", "m1", 1, &[]));
    w.apply(&planned("1"));
    for (free_gb, hold, waiting, words) in [
        (
            40,
            Some(Hold::NewWork),
            vec!["ankh#1"],
            "; below disk_free_min, only issues with a worktree there go on; waiting: ankh#1",
        ),
        (
            15,
            Some(Hold::Everything),
            vec!["ankh#1"],
            "; below disk_free_stop, nothing starts there but a low_disk schedule; \
             waiting: ankh#1",
        ),
        (60, None, vec![], ""),
    ] {
        free(&mut w, "morpork", free_gb * crate::disk::GB);
        PASSES.set(0);
        let text = crate::text::text(&w, &BTreeMap::new());
        assert_eq!(PASSES.get(), usize::from(hold.is_some()), "{free_gb}");
        let line = format!(
            "  morpork  {free_gb}.0 GB free, disk_free_min 50 GB, disk_free_stop 20 GB{words}\n"
        );
        assert!(text.contains(&line), "{text}");
        let machine = crate::view::machines(&w)
            .into_iter()
            .find(|m| m.name == MachineId::new("morpork"))
            .unwrap();
        assert_eq!(
            (machine.disk_limit_gb, machine.disk_stop_gb),
            (Some(50), Some(20))
        );
        assert_eq!(machine.disk_hold, hold);
        assert_eq!(machine.disk_waiting, waiting);
    }
}
