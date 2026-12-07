//! Readers run in the daemon's readers' folder: a refiner, reviewer, arbiter or
//! investigator starts while an author holds every work folder of its project,
//! and its launch names the readers' folder, never the author's.

use super::*;
use crate::settings::{Scope, Value};

/// The daemon's readers' folder in these tests.
const READERS: &str = "/srv/temet-work/readers";

/// The readers' folder of the project watch.
fn readers_of_watch() -> Option<std::path::PathBuf> {
    Some(format!("{READERS}/watch").into())
}

/// author-1 working on watch#12 in w1, the only work folder of watch, in a
/// world with a readers' folder.
fn author_1_holds_the_only_folder() -> World {
    let mut w = watch_12_working();
    w.readers = Some(READERS.into());
    assert_eq!(w.folders.len(), 1);
    assert_eq!(w.folders[&FolderId::new("w1")].holder, Some(watch_12()));
    w
}

/// The launch of a `role` on `issue` now, holding no work folder.
fn reader(w: &World, role: Role, issue: &IssueId) -> Launch {
    w.launch(&GroupId::new("watch"), role, issue, None)
        .expect("launch")
}

/// Whether `launch` runs on this machine in the readers' folder of watch, holding
/// no work folder.
fn in_readers_folder(launch: &Launch) {
    assert_eq!(launch.machine, MachineId::new(LOCAL));
    assert_eq!(launch.folder, None);
    assert_eq!(launch.brief.folder, readers_of_watch());
    assert_ne!(launch.brief.folder, Some("/srv/watch/w1".into()));
}

#[test]
fn reviewer_1_on_watch_12_starts_while_author_1_holds_the_only_work_folder() {
    let mut w = author_1_holds_the_only_folder();
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    let effects = w.apply(&passed_12());
    assert!(
        effects.contains(&Effect::StartReview {
            issue: watch_12(),
            round: 1,
        }),
        "{effects:?}"
    );
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.agent, AgentId::new("reviewer-1"));
    in_readers_folder(&launch);
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn a_refiner_starts_while_author_1_holds_the_only_work_folder() {
    let mut w = author_1_holds_the_only_folder();
    let watch_13 = IssueId::new("watch", "13");
    let effects = w.apply(&Event::IssueSynced {
        issue: watch_13.clone(),
        title: "A rota for the day shift".into(),
        milestone: None,
        depends_on: vec![],
        order: 2,
        closed: false,
    });
    assert_eq!(
        effects,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: watch_13.clone(),
            folder: None,
        }]
    );
    let launch = reader(&w, Role::Refiner, &watch_13);
    assert_eq!(launch.agent, AgentId::new("refiner-1"));
    in_readers_folder(&launch);
}

#[test]
fn an_arbiter_starts_while_author_1_holds_the_only_work_folder() {
    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(watch_12()),
        role: None,
        key: "review_rounds".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&passed_12());
    w.apply(&on_watch_12(started("reviewer-1", Role::Reviewer, "12")));
    let effects = w.apply(&block_12(1));
    assert!(
        effects.contains(&Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Arbiter,
            issue: watch_12(),
            folder: None,
        }),
        "{effects:?}"
    );
    let launch = reader(&w, Role::Arbiter, &watch_12());
    assert_eq!(launch.agent, AgentId::new("arbiter-1"));
    in_readers_folder(&launch);
}

#[test]
fn an_investigator_starts_while_author_1_holds_the_only_work_folder() {
    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: 0,
    });
    let launch = w
        .launch_investigator(&GroupId::new("watch"))
        .expect("launch");
    assert_eq!(launch.agent, AgentId::new("investigator-1"));
    in_readers_folder(&launch);
}

#[test]
fn a_reader_on_another_machine_runs_in_the_readers_folder_there() {
    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(watch_12()),
        role: Some(Role::Reviewer),
        key: "machine".into(),
        value: Value::Text("uberwald".into()),
        by: "person".into(),
    });
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    let effects = w.apply(&passed_12());
    assert!(
        effects.contains(&Effect::StartReview {
            issue: watch_12(),
            round: 1,
        }),
        "no folder of watch is on uberwald, and it starts all the same: {effects:?}"
    );
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.machine, MachineId::new("uberwald"));
    assert_eq!(launch.brief.folder, readers_of_watch());
    assert_eq!(w.machine_waits(), vec![]);
}

#[test]
fn without_a_readers_folder_a_reader_runs_in_no_folder() {
    let w = watch_12_working();
    assert_eq!(w.readers, None);
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.brief.folder, None);
}

#[test]
fn an_agents_folder_is_its_work_folder_or_else_its_readers_folder() {
    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-2"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(watch_12()),
        machine: MachineId::new("morpork"),
        folder: Some(FolderId::new("w1")),
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    w.apply(&on_watch_12(started("reviewer-1", Role::Reviewer, "12")));
    w.apply(&Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: 0,
    });
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("investigator-1"),
        group: GroupId::new("watch"),
        role: Role::Investigator,
        issue: None,
        machine: MachineId::new("morpork"),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let folder_of = |agent: &str| w.folder_of(&w.agents[&AgentId::new(agent)]);
    assert_eq!(folder_of("author-2"), Some("/srv/watch/w1".into()));
    assert_eq!(folder_of("reviewer-1"), readers_of_watch());
    assert_eq!(folder_of("investigator-1"), readers_of_watch());
}

/// Where the person's checkout of watch is on this machine in these tests.
const CHECKOUT: &str = "/home/vimes/watch";

/// author_1_holds_the_only_folder, with a worktree folder of watch on this
/// machine, `w2`, of the checkout at [`CHECKOUT`].
fn with_a_checkout_here() -> World {
    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("w2"),
        project: pid("watch"),
        machine: MachineId::new(LOCAL),
        path: "/srv/temet-work/worktrees/watch/2".into(),
        kind: crate::model::FolderKind::Worktree {
            checkout: CHECKOUT.into(),
        },
    });
    w
}

/// The checkout at [`CHECKOUT`], which the person made.
fn checkout() -> crate::placement::Checkout {
    crate::placement::Checkout {
        path: CHECKOUT.into(),
        clones: false,
    }
}

/// The words a reader in a checkout its project's readers share is told.
const IN_A_CHECKOUT: &str =
    "This folder is a checkout of a recent head of the project's default branch, shared with the";

/// The words a reader in an empty readers' folder is told.
const NOT_YOURS: &str = "This folder is not yours";

#[test]
fn a_reader_on_a_machine_with_a_checkout_of_its_project_shares_a_worktree_of_it() {
    let w = with_a_checkout_here();
    let watch = pid("watch");
    assert_eq!(
        w.checkout_on(&watch, &MachineId::new(LOCAL)),
        Some(checkout())
    );
    for role in [Role::Refiner, Role::Reviewer, Role::Arbiter] {
        let launch = reader(&w, role, &watch_12());
        in_readers_folder(&launch);
        assert_eq!(
            w.readers_checkout(&launch),
            Some(crate::placement::ReadersCheckout {
                project: watch.clone(),
                checkout: checkout(),
                in_use: false,
            }),
            "{role:?}"
        );
        assert!(launch.brief.task.contains(IN_A_CHECKOUT), "{role:?}");
        assert!(!launch.brief.task.contains(NOT_YOURS), "{role:?}");
    }
}

#[test]
fn a_reader_on_a_machine_with_no_checkout_of_its_project_keeps_the_empty_folder() {
    let w = author_1_holds_the_only_folder();
    let launch = reader(&w, Role::Refiner, &watch_12());
    in_readers_folder(&launch);
    assert_eq!(w.checkout_on(&pid("watch"), &MachineId::new(LOCAL)), None);
    assert_eq!(w.readers_checkout(&launch), None);
    assert!(launch.brief.task.contains(NOT_YOURS));
    assert!(
        launch
            .brief
            .task
            .contains("not as the files in this folder stand")
    );
    let mut w = with_a_checkout_here();
    w.apply(&Event::SettingSet {
        scope: Scope::Task(watch_12()),
        role: Some(Role::Reviewer),
        key: "machine".into(),
        value: Value::Text("uberwald".into()),
        by: "person".into(),
    });
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.machine, MachineId::new("uberwald"));
    assert_eq!(w.readers_checkout(&launch), None);
    assert!(launch.brief.task.contains(NOT_YOURS));
}

#[test]
fn a_main_folder_is_a_checkout_and_one_leaving_the_configuration_is_none() {
    let mut w = author_1_holds_the_only_folder();
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("main"),
        project: pid("watch"),
        machine: MachineId::new(LOCAL),
        path: CHECKOUT.into(),
        kind: crate::model::FolderKind::Main,
    });
    let watch = pid("watch");
    let here = MachineId::new(LOCAL);
    assert_eq!(w.checkout_on(&watch, &here), Some(checkout()));
    w.apply(&Event::FolderRemoved {
        folder: FolderId::new("main"),
    });
    assert_eq!(w.checkout_on(&watch, &here), None);
}

#[test]
fn an_author_is_never_given_the_readers_folder() {
    let w = with_a_checkout_here();
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &watch_12(),
            Some(&FolderId::new("w1")),
        )
        .expect("launch");
    assert_eq!(launch.brief.folder, Some("/srv/watch/w1".into()));
    assert_eq!(w.readers_checkout(&launch), None);
    assert!(!launch.brief.task.contains(IN_A_CHECKOUT));
    let launch = w
        .launch(&GroupId::new("watch"), Role::Author, &watch_12(), None)
        .expect("launch");
    assert_eq!(launch.brief.folder, None);
    assert_eq!(w.readers_checkout(&launch), None);
    assert!(
        w.folders
            .values()
            .all(|f| Some(std::path::PathBuf::from(&f.path)) != readers_of_watch())
    );
}

#[test]
fn an_investigator_reads_its_first_repository_in_the_shared_checkout() {
    let mut w = with_a_checkout_here();
    w.apply(&Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: 0,
    });
    let launch = w
        .launch_investigator(&GroupId::new("watch"))
        .expect("launch");
    in_readers_folder(&launch);
    assert_eq!(
        w.readers_checkout(&launch).map(|r| (r.project, r.checkout)),
        Some((pid("watch"), checkout()))
    );
    assert!(
        launch
            .brief
            .task
            .contains("This folder is a checkout of a recent head of watch's default branch"),
        "{}",
        launch.brief.task
    );
}

/// `w` with reviewer-1 of watch#12 running on this machine, in no work folder.
fn reviewer_1_runs_here(w: &mut World) {
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("reviewer-1"),
        group: GroupId::new("watch"),
        role: Role::Reviewer,
        issue: Some(watch_12()),
        machine: MachineId::new(LOCAL),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
}

#[test]
fn a_reader_starting_beside_a_live_one_uses_the_shared_checkout_as_it_stands() {
    let mut w = with_a_checkout_here();
    let launch = reader(&w, Role::Refiner, &watch_12());
    assert_eq!(w.readers_checkout(&launch).map(|r| r.in_use), Some(false));
    reviewer_1_runs_here(&mut w);
    let launch = reader(&w, Role::Refiner, &watch_12());
    assert_eq!(w.readers_checkout(&launch).map(|r| r.in_use), Some(true));
    assert!(w.readers_folder_in_use(&pid("watch"), &MachineId::new(LOCAL), None));
    assert!(!w.readers_folder_in_use(&pid("watch"), &MachineId::new("uberwald"), None));
}

#[test]
fn the_readers_worktree_is_removed_once_its_checkout_leaves_and_no_reader_runs_in_it() {
    let mut w = with_a_checkout_here();
    reviewer_1_runs_here(&mut w);
    let effects = w.apply(&Event::FolderRemoved {
        folder: FolderId::new("w2"),
    });
    assert!(
        !effects.iter().any(|e| matches!(
            e,
            Effect::RemoveReaders { .. } | Effect::RemoveWorktree { .. }
        )),
        "kept while reviewer-1 reads there: {effects:?}"
    );
    let effects = w.apply(&ended("reviewer-1"));
    assert!(
        effects.contains(&Effect::RemoveReaders {
            project: pid("watch"),
            machine: MachineId::new(LOCAL),
            checkout: CHECKOUT.into(),
            path: format!("{READERS}/watch"),
        }),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(
            |e| matches!(e, Effect::RemoveWorktree { folder, .. } if *folder == FolderId::new("w2"))
        ),
        "{effects:?}"
    );
}

#[test]
fn a_running_readers_folder_text_follows_the_machine_it_runs_on_not_the_setting() {
    let mut w = with_a_checkout_here();
    reviewer_1_runs_here(&mut w);
    w.apply(&Event::SettingSet {
        scope: Scope::Task(watch_12()),
        role: Some(Role::Reviewer),
        key: "machine".into(),
        value: Value::Text("uberwald".into()),
        by: "person".into(),
    });
    let i = &w.issues[&watch_12()];
    assert_eq!(
        w.reader_reads(i, Role::Reviewer),
        crate::placement::ReadersFolder::Empty,
        "a new reviewer would run on uberwald, which has no checkout"
    );
    assert_eq!(
        w.reads_of(&w.agents[&AgentId::new("reviewer-1")]),
        crate::placement::ReadersFolder::Checkout(pid("watch"))
    );
}
