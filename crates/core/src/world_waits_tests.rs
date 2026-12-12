use super::*;
use crate::follow::{Item, Key, Snapshot};
use crate::model::DiskReading;
use crate::view::{Dependency, View, Wait, WaitKind};

fn library() -> IssueId {
    IssueId::new("unseen/university", "9")
}

fn watch() -> World {
    let mut w = city(3);
    for key in ["12", "9", "7", "6"] {
        w.apply(&wsync(key, "Hogswatch", 1));
    }
    w.apply(&Event::ProjectAdded {
        project: library().project,
        tracker: "fake".into(),
        name: "Unseen University".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::IssueSynced {
        issue: library(),
        title: "Catalogue the library".into(),
        milestone: Some(hog()),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let i = w.issues.get_mut(&wi("12")).unwrap();
    i.stage = Stage::Ready;
    i.plan = Some(Plan::default());
    w
}

fn reasons(w: &World) -> Vec<Wait> {
    View::new(w, &BTreeMap::new())
        .issues
        .into_iter()
        .find(|i| i.id == wi("12").to_string())
        .unwrap()
        .waits
}

#[test]
fn every_wait_kind_appears_and_clears_when_its_cause_goes() {
    type Case = (&'static str, WaitKind, &'static str, fn(&mut World, bool));
    use WaitKind::*;
    let cases: &[Case] = &[
        (
            "out of scope",
            OutOfScope,
            "it has no milestone",
            |w, on| {
                w.issues.get_mut(&wi("12")).unwrap().milestone = (!on).then(hog);
            },
        ),
        (
            "indirect dependency",
            Blocker,
            "waiting on ankh-morpork/watch#7 through ankh-morpork/watch#9",
            |w, on| {
                w.issues.get_mut(&wi("9")).unwrap().depends_on = vec![wi("7")];
                w.issues.get_mut(&wi("12")).unwrap().depends_on =
                    on.then(|| wi("9")).into_iter().collect();
            },
        ),
        (
            "dependency outside the group's projects",
            Blocker,
            "waiting on unseen/university#9, out of scope (no group covers it)",
            |w, on| {
                w.issues.get_mut(&wi("12")).unwrap().depends_on =
                    on.then(library).into_iter().collect();
            },
        ),
        (
            "self dependency",
            Blocker,
            "waiting on ankh-morpork/watch#12, not done",
            |w, on| {
                w.issues.get_mut(&wi("12")).unwrap().depends_on =
                    on.then(|| wi("12")).into_iter().collect();
            },
        ),
        ("pause", Milestone, "Hogswatch is paused", |w, on| {
            w.milestone_runs.entry((pid(), hog())).or_default().state = if on {
                RunState::Paused
            } else {
                RunState::Running
            };
        }),
        ("stop", Milestone, "Hogswatch is stopped", |w, on| {
            w.milestone_runs.entry((pid(), hog())).or_default().state = if on {
                RunState::Stopped
            } else {
                RunState::Running
            };
        }),
        (
            "run until",
            Milestone,
            "Hogswatch runs only to plan",
            |w, on| {
                let run = w.milestone_runs.entry((pid(), hog())).or_default();
                run.state = RunState::Running;
                run.until = on.then_some(StageWord::Refining);
            },
        ),
        ("held", Held, "daemon is held", |w, on| w.held = on),
        (
            "agent stopped",
            Stopped,
            "stopped by a person (sam)",
            |w, on| {
                if on {
                    w.stopped_issues.insert(wi("12"), AgentId::new("sam"));
                } else {
                    w.stopped_issues.clear();
                }
            },
        ),
        (
            "slot",
            Slot,
            "no free build slot on morpork (held by ankh-morpork/watch#9)",
            |w, on| {
                let machine = MachineId::new("morpork");
                w.slots.insert(machine.clone(), 1);
                if on {
                    w.slot_holders.insert(wi("9"), machine);
                } else {
                    w.slot_holders.clear();
                }
            },
        ),
        (
            "disk reading recovers",
            Disk,
            "disk on morpork is below its floor (1.0 GB free, limit 2 GB)",
            |w, on| {
                let machine = MachineId::new("morpork");
                w.disk_limits.insert(machine.clone(), 2);
                w.disk_free.insert(
                    machine,
                    DiskReading {
                        free_bytes: if on { 1 } else { 2 } * crate::disk::GB,
                        read_ms: 0,
                    },
                );
                let issue = w.issues.get_mut(&wi("12")).unwrap();
                issue.stage = Stage::Working;
                issue.folder = Some(FolderId::new("w1"));
            },
        ),
        (
            "bug test",
            BugTest,
            "bug test due for review round 1",
            |w, on| {
                let i = w.issues.get_mut(&wi("12")).unwrap();
                i.stage = Stage::InReview { round: 1 };
                i.plan.as_mut().unwrap().bug_test = on.then(|| "check the lamp".into());
                i.tests = Some(crate::tests_changed::TestReport {
                    size: None,
                    started_ms: None,
                    round: 1,
                    changes: None,
                    base: None,
                    head: None,
                    bug: None,
                });
            },
        ),
        ("red main", MainRed, "main is red: the watch", |w, on| {
            let i = w.issues.get_mut(&wi("12")).unwrap();
            i.stage = Stage::InReview { round: 1 };
            i.main_red = on
                .then(|| crate::model::MainRed {
                    repo: pid(),
                    check: "the watch".into(),
                    filed: None,
                })
                .into_iter()
                .collect();
        }),
        (
            "person merges",
            PersonMerge,
            "a person to merge pull request 12",
            |w, on| {
                let i = w.issues.get_mut(&wi("12")).unwrap();
                i.stage = Stage::Merging;
                i.pulls.insert(pid(), "12".into());
                w.apply(&Event::SettingSet {
                    scope: crate::settings::Scope::Global,
                    role: None,
                    key: "merged_by".into(),
                    value: crate::settings::Value::Text(
                        if on { "person" } else { "daemon" }.into(),
                    ),
                    by: "person".into(),
                });
            },
        ),
        (
            "person takes in",
            PersonIntake,
            "a person to take in this outside issue",
            |w, on| {
                let i = w.issues.get_mut(&wi("12")).unwrap();
                i.stage = Stage::New;
                i.group = None;
                i.from_outside = on;
            },
        ),
        ("no group", NoGroup, "no group authors", |w, on| {
            let i = w.issues.get_mut(&wi("12")).unwrap();
            i.group = None;
            i.milestone = Some(if on {
                MilestoneId::new("Glorious May")
            } else {
                hog()
            });
        }),
    ];
    for &(name, kind, words, change) in cases {
        let mut w = watch();
        change(&mut w, true);
        let waits = reasons(&w);
        assert!(
            waits
                .iter()
                .any(|r| r.kind == kind && r.words.contains(words)),
            "{name}: {waits:?}"
        );
        change(&mut w, false);
        let cleared = reasons(&w);
        assert!(
            !cleared.iter().any(|r| r.kind == kind),
            "{name} remained: {cleared:?}"
        );
    }
    let mut w = watch();
    let (_, _, _, short_disk) = cases
        .iter()
        .find(|(name, _, _, _)| *name == "disk reading recovers")
        .unwrap();
    short_disk(&mut w, true);
    w.apply(&wstarted("author", Role::Author, "12"));
    assert!(!reasons(&w).iter().any(|r| r.kind == Disk));
}

#[test]
fn open_blockers_and_dependency_chain_follow_transitive_stages() {
    let mut w = watch();
    w.issues.get_mut(&wi("6")).unwrap().stage = Stage::Done;
    let client = w.issues.get_mut(&wi("12")).unwrap();
    client.depends_on = vec![wi("9"), wi("6"), wi("9"), wi("5")];
    let first = w.issues.get_mut(&wi("9")).unwrap();
    first.stage = Stage::Working;
    first.depends_on = vec![wi("7")];
    let last = w.issues.get_mut(&wi("7")).unwrap();
    last.stage = Stage::Refining;
    last.depends_on = vec![wi("9"), wi("12")];
    w.held = true;
    let view = View::new(&w, &BTreeMap::new());
    let snapshot = Snapshot::of(&view, 1);
    let key = wi("12").to_string();
    let Item::Issue(line) = &snapshot.items[&Key::Issue(key.clone())] else {
        panic!("no line")
    };
    assert_eq!(
        line.issue.open_blockers,
        [wi("9").to_string(), wi("5").to_string()]
    );
    assert!(line.issue.waits.iter().any(|w| w.kind == WaitKind::Held));
    assert!(
        line.issue
            .waits
            .iter()
            .any(|w| w.kind == WaitKind::Blocker && w.words.contains("never synced")),
        "{:?}",
        line.issue.waits
    );
    assert!(
        serde_json::to_value(&line.issue)
            .unwrap()
            .get("dependency_chain")
            .is_none()
    );
    let Item::Detail(detail) = &snapshot.items[&Key::Detail(key)] else {
        panic!("no detail")
    };
    let dep = |key, stage: Option<&str>| Dependency {
        id: wi(key).to_string(),
        stage: stage.map(str::to_owned),
    };
    assert_eq!(
        detail.dependency_chain,
        [
            dep("9", Some("implement")),
            dep("5", None),
            dep("7", Some("plan"))
        ]
    );
    assert_eq!(snapshot.view(), view);
}
