//! A machine whose work disk is below its `disk_free_min` starts no new agent
//! and is listed under Problems until it is back above its limit. A machine
//! with no limit, or not read yet, is never held.

use std::collections::BTreeMap;

use super::*;
use crate::model::DiskReading;

const GB: u64 = crate::disk::GB;

fn limit(w: &mut World, machine: &str, gb: u64) {
    w.disk_limits.insert(MachineId::new(machine), gb);
}

fn free(w: &mut World, machine: &str, bytes: u64) {
    w.disk_free.insert(
        MachineId::new(machine),
        DiskReading {
            free_bytes: bytes,
            read_ms: 0,
        },
    );
}

fn holder(w: &World, folder: &str) -> Option<IssueId> {
    w.folders[&FolderId::new(folder)].holder.clone()
}

fn review(round: u8) -> Effect {
    Effect::StartReview {
        issue: issue("1"),
        round,
    }
}

#[test]
fn a_machine_below_its_limit_starts_no_refiner_and_lists_the_problem_until_it_is_back_above() {
    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, 5 * GB);
    w.apply(&group(&["m1"], 1));
    assert_eq!(
        w.apply(&sync("1", "m1", 1, &[])),
        vec![],
        "no refiner starts"
    );
    assert_eq!(stage(&w, "1"), Stage::Refining);
    assert_eq!(w.missing(), Missing::default());
    assert_eq!(
        w.disk_problems(0),
        BTreeMap::from([(
            "disk on local".to_string(),
            "5.0 GB free on the disk of its work folders, below its disk_free_min of 20 GB; \
             no new agent starts there"
                .to_string()
        )])
    );

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, 5 * GB);
    w.apply(&group(&["m1"], 1));
    w.apply(&sync("1", "m1", 1, &[]));
    assert_eq!(w.missing().start, vec![]);
    free(&mut w, LOCAL, 30 * GB);
    assert_eq!(w.missing().start, vec![refiner("1")]);
    assert!(w.disk_problems(0).is_empty());
}

#[test]
fn a_short_machine_starts_no_author_reviewer_arbiter_or_investigation_but_running_agents_still_hear()
 {
    let mut w = World::default();
    limit(&mut w, "morpork", 20);
    w.apply(&group(&["m1"], 1));
    w.apply(&folder("f1"));
    assert_eq!(w.apply(&sync("1", "m1", 1, &[])), vec![refiner("1")]);
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    free(&mut w, "morpork", 19 * GB);
    assert_eq!(
        w.apply(&planned("1")),
        vec![Effect::StopAgent {
            agent: AgentId::new("refiner-1")
        }]
    );
    assert_eq!(stage(&w, "1"), Stage::Working);
    assert_eq!(holder(&w, "f1"), Some(issue("1")), "placed as ever");
    w.apply(&ended("refiner-1"));
    assert_eq!(w.missing().start, vec![]);
    assert!(w.waits_for_disk(&Effect::Prepare {
        issue: issue("1"),
        folder: FolderId::new("f1"),
    }));
    free(&mut w, "morpork", 21 * GB);
    assert_eq!(w.missing().start, vec![author("1", "f1")]);

    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, GB);
    let ready = Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    };
    assert_eq!(w.apply(&ready), vec![], "no reviewer starts");
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
    assert_eq!(w.missing().start, vec![]);
    assert!(w.waits_for_disk(&Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Arbiter,
        issue: issue("1"),
        folder: None,
    }));
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    assert!(!w.waits_for_disk(&review(1)));

    let mut w = in_review();
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    limit(&mut w, "morpork", 20);
    free(&mut w, "morpork", 0);
    let block = verdict(
        1,
        Verdict::Block {
            points: vec!["the clock tower test stops at midnight".into()],
        },
    );
    let out = w.apply(&block);
    assert!(
        out.iter()
            .any(|e| matches!(e, Effect::RequestFix { issue: i, .. } if i == &issue("1"))),
        "{out:?}"
    );

    let mut w = World::default();
    w.apply(&group(&["m1"], 1));
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, GB);
    assert_eq!(w.investigation_events(0, true), vec![]);
    assert!(w.waits_for_disk(&Effect::Investigate {
        group: GroupId::new("watch"),
    }));
    free(&mut w, LOCAL, 25 * GB);
    assert!(matches!(
        w.investigation_events(0, true).as_slice(),
        [Event::InvestigationStarted { .. }]
    ));
}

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

#[test]
fn the_machines_read_are_those_with_listed_folders_and_a_replay_without_disk_builds_the_same_world()
{
    let mut w = World {
        worktrees: Some("/srv/state/worktrees".into()),
        readers: Some("/srv/state/readers".into()),
        ..World::default()
    };
    w.apply(&folder("f1"));
    w.apply(&folder("f2"));
    w.apply(&Event::FolderRemoved {
        folder: FolderId::new("f2"),
    });
    assert_eq!(
        w.disk_machines(),
        vec![MachineId::new(LOCAL), MachineId::new("morpork")]
    );
    assert_eq!(
        w.disk_paths(&MachineId::new("morpork")),
        vec!["/srv/ankh/f1", "/srv/state/worktrees", "/srv/state/readers"]
    );
    assert_eq!(
        w.disk_paths(&MachineId::new(LOCAL)),
        vec!["/srv/state/worktrees", "/srv/state/readers"]
    );

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    limit(&mut w, "morpork", 20);
    free(&mut w, LOCAL, GB);
    free(&mut w, "morpork", GB);
    let events = [
        group(&["m1"], 2),
        folder("f1"),
        folder("f2"),
        sync("1", "m1", 1, &[]),
        sync("2", "m1", 2, &[]),
        planned("1"),
        planned("2"),
    ];
    for e in &events {
        w.apply(e);
    }
    let (replayed, _) = World::replay(&events);
    assert_eq!(w.issues, replayed.issues);
    assert_eq!(w.folders, replayed.folders);
    assert_eq!(w.agents, replayed.agents);
}
