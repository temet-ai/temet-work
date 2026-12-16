//! A project, folder or group the configuration no longer lists: it takes no
//! new work, what is in the loop finishes, and then it goes.

pub(crate) use crate::fixture::world_removal::{
    ankh, apply_all, approved, author_in_ankh_1, author_started, ended, folder, group, issue,
    merged, planned, project, ready, starts_author, sync, watch,
};

use super::*;
use crate::event::Event;
use crate::ids::{FolderId, GroupId, ProjectId};
use crate::model::Stage;

#[test]
fn a_removed_folder_goes_once_nothing_holds_it_and_no_author_starts_there() {
    a_free_folder_goes_at_once_and_no_author_is_placed_there();
}

#[test]
fn a_removed_group_takes_nothing_new_and_goes_once_its_work_merges() {
    a_group_still_listed_would_have_investigated();
}

#[test]
fn a_removed_project_is_not_taken_from_and_goes_with_its_settings_once_its_work_finishes() {
    a_removed_projects_new_issue_is_in_no_groups_scope();
    a_removed_project_with_nothing_in_the_loop_goes_at_once();
    a_removed_projects_settings_from_the_file_last_until_it_goes();
}

#[test]
fn a_removal_of_an_unknown_or_leaving_id_changes_nothing_replays_alike_and_is_undone_by_putting_it_back()
 {
    an_id_the_world_does_not_hold_or_one_already_leaving_changes_nothing();
    replaying_the_log_gives_the_same_world();
    putting_an_item_back_while_it_finishes_clears_leaving();
    putting_an_item_back_after_it_went_adds_it_again();
}

pub fn a_free_folder_goes_at_once_and_no_author_is_placed_there() {
    let mut w = World::default();
    apply_all(&mut w, &[project(), group(&["ankh"]), folder("ankh-2")]);
    w.apply(&Event::FolderRemoved {
        folder: FolderId::new("ankh-2"),
    });
    assert!(w.folders.is_empty());
    let effects = apply_all(&mut w, &[sync("3", "Clocks", 1), planned("3")]);
    assert!(!starts_author(&effects), "{effects:?}");
    assert_eq!(w.issues[&issue("3")].stage, Stage::Ready);
}

pub fn a_group_still_listed_would_have_investigated() {
    let mut w = author_in_ankh_1();
    w.apply(&ready("3"));
    assert!(
        w.investigation_events(0, true)
            .iter()
            .any(|e| matches!(e, Event::InvestigationStarted { .. }))
    );
}

pub fn a_removed_projects_new_issue_is_in_no_groups_scope() {
    let mut w = author_in_ankh_1();
    w.apply(&Event::ProjectRemoved { project: ankh() });
    let effects = w.apply(&sync("5", "Clocks", 3));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(w.issues[&issue("5")].stage, Stage::New);
    assert_eq!(w.queue(&w.groups[&watch()]), 0, "no work for its group");
}

pub fn a_removed_project_with_nothing_in_the_loop_goes_at_once() {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[project(), group(&["ankh"]), sync("3", "Bells", 1)],
    );
    w.apply(&Event::ProjectRemoved { project: ankh() });
    assert!(w.projects.is_empty());
    assert!(w.issues.is_empty());
}

fn an_id_the_world_does_not_hold_or_one_already_leaving_changes_nothing() {
    let mut w = author_in_ankh_1();
    for e in [
        Event::FolderRemoved {
            folder: FolderId::new("ankh-9"),
        },
        Event::GroupRemoved {
            group: GroupId::new("guild"),
        },
        Event::ProjectRemoved {
            project: ProjectId::new("klatch"),
        },
    ] {
        let before = w.clone();
        assert_eq!(w.apply(&e), vec![]);
        assert_eq!(
            World {
                applied: before.applied,
                ..w.clone()
            },
            before
        );
    }
    w.apply(&Event::FolderRemoved {
        folder: FolderId::new("ankh-1"),
    });
    let before = w.clone();
    w.apply(&Event::FolderRemoved {
        folder: FolderId::new("ankh-1"),
    });
    assert_eq!(
        World {
            applied: before.applied,
            ..w
        },
        before
    );
}

/// Every kind removed, finishing and gone, then put back.
fn removals() -> Vec<Event> {
    let mut events = vec![
        project(),
        group(&["ankh"]),
        folder("ankh-1"),
        folder("ankh-2"),
        sync("3", "Clocks", 1),
        planned("3"),
        author_started("author-1", "3", "ankh-1"),
        Event::FolderRemoved {
            folder: FolderId::new("ankh-1"),
        },
        Event::FolderRemoved {
            folder: FolderId::new("ankh-2"),
        },
        Event::GroupRemoved { group: watch() },
        Event::ProjectRemoved { project: ankh() },
        ready("3"),
    ];
    events.extend(approved("3"));
    events.extend([merged("3"), ended("author-1")]);
    events
}

fn replaying_the_log_gives_the_same_world() {
    let events = removals();
    let mut one_by_one = World::default();
    for (n, e) in events.iter().enumerate() {
        one_by_one.apply(e);
        let (replayed, _) = World::replay(&events[..=n]);
        assert_eq!(replayed, one_by_one, "after event {n}: {e:?}");
    }
    assert!(one_by_one.folders.is_empty());
    assert!(one_by_one.groups.is_empty());
    assert!(one_by_one.projects.is_empty());
}

fn putting_an_item_back_while_it_finishes_clears_leaving() {
    let mut w = author_in_ankh_1();
    apply_all(
        &mut w,
        &[
            Event::FolderRemoved {
                folder: FolderId::new("ankh-1"),
            },
            Event::GroupRemoved { group: watch() },
            Event::ProjectRemoved { project: ankh() },
        ],
    );
    apply_all(&mut w, &[folder("ankh-1"), group(&["ankh"]), project()]);
    let f = &w.folders[&FolderId::new("ankh-1")];
    assert!(!f.leaving);
    assert_eq!(
        f.holder,
        Some(issue("3")),
        "it keeps the issue that holds it"
    );
    assert!(!w.groups[&watch()].leaving);
    assert!(!w.projects[&ankh()].leaving);
}

fn putting_an_item_back_after_it_went_adds_it_again() {
    let (mut w, _) = World::replay(&removals());
    let effects = apply_all(
        &mut w,
        &[
            project(),
            group(&["ankh"]),
            folder("ankh-1"),
            sync("4", "Clocks", 2),
            planned("4"),
        ],
    );
    assert!(starts_author(&effects), "{effects:?}");
    assert!(!w.projects[&ankh()].leaving);
    assert!(w.gone.is_empty(), "listed again, it is no longer gone");
    assert!(!w.groups[&watch()].leaving);
    assert_eq!(w.folders[&FolderId::new("ankh-1")].holder, Some(issue("4")));
}

fn set(scope: Scope, key: &str, value: Value, by: &str) -> Event {
    Event::SettingSet {
        scope,
        role: None,
        key: key.into(),
        value,
        by: by.into(),
    }
}

pub fn a_removed_projects_settings_from_the_file_last_until_it_goes() {
    let mut w = author_in_ankh_1();
    let clocks = Scope::Milestone {
        of: ankh(),
        name: "Clocks".into(),
    };
    apply_all(
        &mut w,
        &[
            set(Scope::Project(ankh()), "ci", Value::Flag(false), FILE),
            set(clocks.clone(), "ci", Value::Flag(false), FILE),
            set(
                Scope::Project(ankh()),
                "merge",
                Value::Text("rebase".into()),
                "person",
            ),
            set(Scope::Global, "ci", Value::Flag(true), FILE),
        ],
    );
    w.apply(&Event::ProjectRemoved { project: ankh() });
    w.apply(&ready("3"));
    apply_all(&mut w, &approved("3"));
    assert!(!w.repo_flag(&issue("3"), &ankh(), "ci"));
    w.apply(&merged("3"));
    assert!(!w.projects.contains_key(&ankh()));
    let left: Vec<_> = w
        .settings
        .keys()
        .map(|(s, _, k)| (s.clone(), k.as_str()))
        .collect();
    assert_eq!(
        left,
        [(Scope::Global, "ci"), (Scope::Project(ankh()), "merge"),],
        "the file's settings for it and its milestones go; a person's and the global stay"
    );
}
