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

/// Whether `launch` runs on this machine in the daemon's empty readers' folder
/// of watch, holding no work folder.
fn in_readers_folder(launch: &Launch) {
    in_readers_folder_at(launch, readers_of_watch());
}

/// Whether `launch` runs on this machine in `folder`, holding no work folder.
fn in_readers_folder_at(launch: &Launch, folder: Option<std::path::PathBuf>) {
    assert_eq!(launch.machine, MachineId::new(LOCAL));
    assert_eq!(launch.folder, None);
    assert_eq!(launch.brief.folder, folder);
    assert_ne!(launch.brief.folder, Some("/srv/watch/w1".into()));
}

/// The worktrees folder of a project whose stage file sets none.
fn default_worktrees() -> String {
    crate::flow::default_facts().worktrees.unwrap_or_default()
}

/// The readers' worktree inside the checkout at [`CHECKOUT`], in the stage
/// file's worktrees folder `worktrees`.
fn readers_in_checkout(worktrees: &str) -> Option<std::path::PathBuf> {
    Some(format!("{CHECKOUT}/{worktrees}/readers").into())
}

#[test]
fn every_reader_role_starts_while_author_1_holds_the_only_work_folder() {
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

    let mut w = author_1_holds_the_only_folder();
    let watch_13 = IssueId::new("watch", "13");
    let effects = w.apply(&Event::IssueSynced {
        labels: None,
        issue: watch_13.clone(),
        title: "A rota for the day shift".into(),
        milestone: None,
        depends_on: vec![],
        order: 2,
        from_outside: false,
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
fn a_reader_runs_in_its_machines_readers_folder_or_none_and_an_agents_folder_is_its_work_folder_first()
 {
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

    let w = watch_12_working();
    assert_eq!(w.readers, None);
    let launch = reader(&w, Role::Reviewer, &watch_12());
    assert_eq!(launch.brief.folder, None);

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
        fresh: None,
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
        fresh: None,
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
fn a_reader_shares_a_worktree_of_a_checkout_on_its_machine_or_else_keeps_the_empty_folder() {
    let w = with_a_checkout_here();
    let watch = pid("watch");
    assert_eq!(
        w.checkout_on(&watch, &MachineId::new(LOCAL)),
        Some(checkout())
    );
    let here = MachineId::new(LOCAL);
    assert_eq!(
        w.readers_folder(&watch, &here),
        readers_in_checkout(&default_worktrees())
    );
    assert_eq!(
        w.readers_folder(&watch, &MachineId::new("uberwald")),
        readers_of_watch()
    );
    let mut own = w.clone();
    own.apply(&Event::ProjectFileRead {
        project: watch.clone(),
        commit: "5eed1e55b0a710".into(),
        text: None,
        briefs: [(
            crate::flow::FILE.to_string(),
            "[project]\nworktrees = \"wt\"\n[[stage]]\nname = \"build\"\ncheckout = \"worktree\"\n"
                .to_string(),
        )]
        .into(),
    });
    assert_eq!(
        own.readers_folder(&watch, &here),
        readers_in_checkout("wt"),
        "the stage file's worktrees folder"
    );
    for role in [Role::Refiner, Role::Reviewer, Role::Arbiter] {
        let launch = reader(&w, role, &watch_12());
        in_readers_folder_at(&launch, readers_in_checkout(&default_worktrees()));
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
fn a_main_folder_is_a_checkout_no_author_gets_the_readers_folder_and_an_investigator_reads_the_shared_checkout()
 {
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

    let mut w = with_a_checkout_here();
    w.apply(&Event::InvestigationStarted {
        group: GroupId::new("watch"),
        agent: AgentId::new("investigator-1"),
        at_ms: 0,
    });
    let launch = w
        .launch_investigator(&GroupId::new("watch"))
        .expect("launch");
    in_readers_folder_at(&launch, readers_in_checkout(&default_worktrees()));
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
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
}

#[test]
fn the_readers_worktree_is_shared_as_it_stands_removed_when_unused_and_its_text_follows_the_machine()
 {
    let mut w = with_a_checkout_here();
    let launch = reader(&w, Role::Refiner, &watch_12());
    assert_eq!(w.readers_checkout(&launch).map(|r| r.in_use), Some(false));
    reviewer_1_runs_here(&mut w);
    let launch = reader(&w, Role::Refiner, &watch_12());
    assert_eq!(w.readers_checkout(&launch).map(|r| r.in_use), Some(true));
    assert!(w.readers_folder_in_use(&pid("watch"), &MachineId::new(LOCAL), None));
    assert!(!w.readers_folder_in_use(&pid("watch"), &MachineId::new("uberwald"), None));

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
            path: format!("{CHECKOUT}/{}/readers", default_worktrees()),
        }),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(
            |e| matches!(e, Effect::RemoveWorktree { folder, .. } if *folder == FolderId::new("w2"))
        ),
        "{effects:?}"
    );

    let mut w = with_a_checkout_here();
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("w3"),
        project: pid("watch"),
        machine: MachineId::new(LOCAL),
        path: "/srv/temet-work/worktrees/watch/3".into(),
        kind: crate::model::FolderKind::Worktree {
            checkout: "/home/vimes/other-watch".into(),
        },
    });
    let effects = w.apply(&Event::FolderRemoved {
        folder: FolderId::new("w2"),
    });
    let freed: Vec<_> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::RemoveReaders { checkout, path, .. } => {
                Some((checkout.as_str(), path.as_str()))
            }
            _ => None,
        })
        .collect();
    let inside = format!("{CHECKOUT}/{}/readers", default_worktrees());
    assert_eq!(
        freed,
        vec![(CHECKOUT, inside.as_str())],
        "another checkout stays listed, and the freed one takes its readers' worktree: {effects:?}"
    );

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
