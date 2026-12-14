//! A project, folder or group the configuration no longer lists: it takes no
//! new work, what is in the loop finishes, and then it goes.

use super::*;
use crate::event::{Event, Verdict};
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{AgentState, Plan, Role, Stage};
use crate::view::View;

fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

fn watch() -> GroupId {
    GroupId::new("watch")
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn project() -> Event {
    Event::ProjectAdded {
        project: ankh(),
        tracker: "fake".into(),
        name: "city/ankh".into(),
        code_host: None,
        repo: None,
    }
}

fn group(projects: &[&str]) -> Event {
    Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: projects.iter().map(|p| ProjectId::new(*p)).collect(),
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("Clocks")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    }
}

fn folder(id: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: ankh(),
        machine: MachineId::new("morpork"),
        path: format!("/srv/{id}"),
        kind: Default::default(),
    }
}

fn sync(key: &str, milestone: &str, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new(milestone)),
        depends_on: Vec::new(),
        order,
        from_outside: false,
        closed: false,
    }
}

fn planned(key: &str) -> Event {
    Event::PlanWritten {
        issue: issue(key),
        plan: Plan::default(),
    }
}

fn author_started(agent: &str, key: &str, folder: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: watch(),
        role: Role::Author,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: Some(FolderId::new(folder)),
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

fn ended(agent: &str) -> Event {
    Event::AgentChanged {
        agent: AgentId::new(agent),
        state: AgentState::Ended,
        lost: false,
    }
}

fn ready(key: &str) -> Event {
    Event::PullRequestReady {
        issue: issue(key),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

fn approved(key: &str) -> [Event; 2] {
    [
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue(key),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        },
        Event::ChecksFinished {
            issue: issue(key),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
    ]
}

fn merged(key: &str) -> Event {
    Event::Merged {
        snapshot: None,
        commit: None,
        issue: issue(key),
        repo: None,
    }
}

fn apply_all(w: &mut World, events: &[Event]) -> Vec<Effect> {
    events.iter().flat_map(|e| w.apply(e)).collect()
}

fn starts_author(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::StartAgent {
                role: Role::Author,
                ..
            }
        )
    })
}

/// `ankh#3` has an author working in `ankh-1`, the only work folder, and
/// `ankh#4` is ready and waits for one.
fn author_in_ankh_1() -> World {
    let mut w = World::default();
    apply_all(
        &mut w,
        &[
            project(),
            group(&["ankh"]),
            folder("ankh-1"),
            sync("3", "Clocks", 1),
            planned("3"),
            author_started("author-1", "3", "ankh-1"),
            sync("4", "Clocks", 2),
            planned("4"),
        ],
    );
    assert_eq!(w.issues[&issue("3")].stage, Stage::Working);
    assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
    w
}

fn status(w: &World) -> String {
    crate::text::text(w, &BTreeMap::new())
}

#[test]
fn a_removed_folder_goes_once_nothing_holds_it_and_no_author_starts_there() {
    a_held_folder_stays_until_its_issue_and_author_let_it_go_and_no_author_starts_there();
    a_free_folder_goes_at_once_and_no_author_is_placed_there();
}

#[test]
fn a_removed_group_takes_nothing_new_and_goes_once_its_work_merges() {
    a_removed_group_takes_nothing_new_and_goes_once_its_issue_in_review_merges();
    a_group_still_listed_would_have_investigated();
}

#[test]
fn a_removed_project_is_not_taken_from_and_goes_with_its_settings_once_its_work_finishes() {
    a_removed_project_is_not_taken_from_and_goes_with_its_new_issues_once_its_work_finishes();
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

#[test]
fn a_worktree_lowering_authors_drops_is_removed_once_free_and_asked_for_once() {
    lowering_authors_removes_a_free_worktree_at_once_and_keeps_it_until_the_removal_is_reported();
    a_held_worktree_is_removed_only_once_its_issue_is_done_and_its_author_has_ended();
    lowering_then_raising_authors_before_the_removal_is_in_places_no_author_there_until_it_is();
    a_removal_is_not_asked_for_again_once_its_project_leaves_the_configuration();
    a_removal_on_a_machine_the_configuration_drops_goes_once_the_runner_gives_it_up();
}

fn a_held_folder_stays_until_its_issue_and_author_let_it_go_and_no_author_starts_there() {
    let mut w = author_in_ankh_1();
    let ankh_1 = FolderId::new("ankh-1");
    assert_eq!(
        w.apply(&Event::FolderRemoved {
            folder: ankh_1.clone()
        }),
        vec![]
    );
    let f = &w.folders[&ankh_1];
    assert!(f.leaving);
    assert_eq!(f.holder, Some(issue("3")));
    assert!(
        status(&w).contains("Leaving\n  folder ankh-1 (ankh): leaving, held by ankh#3\n"),
        "{}",
        status(&w)
    );

    w.apply(&ready("3"));
    apply_all(&mut w, &approved("3"));
    let effects = w.apply(&merged("3"));
    assert_eq!(w.issues[&issue("3")].stage, Stage::Done);
    assert!(!starts_author(&effects), "{effects:?}");
    assert!(w.folders[&ankh_1].holder.is_none());
    assert!(
        status(&w).contains("  folder ankh-1 (ankh): leaving, in use by author-1\n"),
        "{}",
        status(&w)
    );

    let effects = w.apply(&ended("author-1"));
    assert!(
        !w.folders.contains_key(&ankh_1),
        "gone once nothing holds it"
    );
    assert!(!starts_author(&effects), "{effects:?}");
    assert_eq!(
        w.issues[&issue("4")].stage,
        Stage::Ready,
        "it waits for a folder"
    );
    assert!(!status(&w).contains("Leaving"), "{}", status(&w));
}

fn a_free_folder_goes_at_once_and_no_author_is_placed_there() {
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

fn a_removed_group_takes_nothing_new_and_goes_once_its_issue_in_review_merges() {
    let mut w = author_in_ankh_1();
    w.apply(&ready("3"));
    assert_eq!(w.issues[&issue("3")].stage, Stage::InReview { round: 1 });
    w.apply(&Event::GroupRemoved { group: watch() });
    assert!(w.groups[&watch()].leaving);

    let effects = w.apply(&sync("5", "Clocks", 3));
    assert!(effects.is_empty(), "no refiner: {effects:?}");
    assert_eq!(w.issues[&issue("5")].stage, Stage::New);
    assert_eq!(w.issues[&issue("5")].group, None);
    assert!(
        !w.investigation_events(0, true)
            .iter()
            .any(|e| matches!(e, Event::InvestigationStarted { .. })),
        "a leaving group starts no investigation"
    );
    assert_eq!(w.investigation_due_ms(0), None);
    let line = status(&w)
        .lines()
        .find(|l| l.starts_with("  watch "))
        .map(String::from)
        .unwrap_or_default();
    assert!(line.ends_with("; leaving"), "{line}");
    assert!(View::new(&w, &BTreeMap::new()).groups[0].leaving);

    apply_all(&mut w, &approved("3"));
    w.apply(&merged("3"));
    assert_eq!(w.issues[&issue("3")].stage, Stage::Done);
    assert!(w.groups.contains_key(&watch()));
    assert_eq!(w.issues[&issue("4")].stage, Stage::Ready);
    w.apply(&ended("author-1"));
    assert_eq!(w.issues[&issue("4")].stage, Stage::Working);
    w.apply(&ready("4"));
    apply_all(&mut w, &approved("4"));
    w.apply(&merged("4"));
    assert!(
        !w.groups.contains_key(&watch()),
        "gone once its issues finished"
    );
    assert_eq!(w.issues[&issue("5")].stage, Stage::New, "no group takes it");
}

fn a_group_still_listed_would_have_investigated() {
    let mut w = author_in_ankh_1();
    w.apply(&ready("3"));
    assert!(
        w.investigation_events(0, true)
            .iter()
            .any(|e| matches!(e, Event::InvestigationStarted { .. }))
    );
}

fn a_removed_project_is_not_taken_from_and_goes_with_its_new_issues_once_its_work_finishes() {
    let mut w = author_in_ankh_1();
    apply_all(
        &mut w,
        &[
            sync("6", "Bells", 4),
            Event::MilestoneSynced {
                project: ankh(),
                milestone: MilestoneId::new("Clocks"),
                due: None,
                number: None,
                open: true,
            },
        ],
    );
    w.apply(&Event::ProjectRemoved { project: ankh() });
    w.apply(&group(&[]));
    assert!(w.projects[&ankh()].leaving);
    assert!(status(&w).contains("  ankh: city/ankh in fake; leaving\n"));
    assert!(!w.paused(&w.issues[&issue("3")]));
    w.apply(&ready("3"));
    let effects = apply_all(&mut w, &approved("3"));
    assert_eq!(effects, vec![Effect::Merge { issue: issue("3") }]);
    for automatic in [true, false] {
        let mut leaving = w.clone();
        let id = issue("3");
        leaving.apply(&Event::IssueFlowsEnabled);
        leaving.apply(&Event::AfterMergeStagesEnabled);
        let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
            &id,
            serde_json::json!([
                {"name":"land","merge":true},
                {"name":"verify","run":"make verify","on":"morpork"}
            ]),
            1,
        ) else {
            unreachable!()
        };
        workflow.runs = automatic;
        leaving.apply(&Event::WorkflowSet {
            workflow: workflow.clone(),
        });
        let mut event = merged("3");
        if let Event::Merged { commit, .. } = &mut event {
            *commit = Some("cafe".into());
        }
        let mut effects = leaving.apply(&event);
        let release = Effect::ReleaseFolder {
            folder: FolderId::new("ankh-1"),
        };
        assert_eq!(
            effects.iter().filter(|e| **e == release).count(),
            1,
            "automatic={automatic}"
        );
        effects.retain(|e| *e != release && !matches!(e, Effect::StopAgent { .. }));
        assert!(leaving.projects[&ankh()].leaving, "automatic={automatic}");
        assert_eq!(
            leaving.issues[&id].stage,
            Stage::Merging,
            "automatic={automatic}"
        );
        if !automatic {
            assert!(effects.is_empty(), "{effects:?}");
            assert_eq!(
                leaving.projects[&ankh()].after_merge.waiting_stage(&id),
                Some("verify")
            );
            workflow.runs = true;
            workflow.at_ms += 1;
            effects = leaving.apply(&Event::WorkflowSet { workflow });
        }
        assert_eq!(
            effects,
            [Effect::RunAfterMerge { project: ankh() }],
            "automatic={automatic}"
        );
        let result = crate::after_merge::tests::outcome(&leaving, &ankh(), true);
        assert_eq!(
            leaving.apply(&result),
            [Effect::Close { issue: id.clone() }],
            "automatic={automatic}"
        );
        assert_eq!(leaving.issues[&id].stage, Stage::Done);
        assert!(leaving.gone[&ankh()].after_merge.is_empty());
        assert!(!leaving.projects.contains_key(&ankh()));
        assert!(leaving.apply(&result).is_empty());
    }
    let effects = w.apply(&merged("3"));
    assert!(!starts_author(&effects), "{effects:?}");
    assert!(effects.contains(&Effect::Close { issue: issue("3") }));

    assert!(
        !w.projects.contains_key(&ankh()),
        "gone once its work finished"
    );
    let gone = &w.gone[&ankh()];
    assert_eq!(
        (gone.tracker.as_str(), gone.name.as_str()),
        ("fake", "city/ankh")
    );
    assert!(!w.milestones.contains_key(&ankh()));
    assert_eq!(
        w.issues[&issue("3")].stage,
        Stage::Done,
        "a done one is kept"
    );
    assert!(
        !w.issues.contains_key(&issue("4")),
        "its ready one is dropped"
    );
    assert!(
        !w.issues.contains_key(&issue("6")),
        "its new one is dropped"
    );
}

fn a_removed_projects_new_issue_is_in_no_groups_scope() {
    let mut w = author_in_ankh_1();
    w.apply(&Event::ProjectRemoved { project: ankh() });
    let effects = w.apply(&sync("5", "Clocks", 3));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(w.issues[&issue("5")].stage, Stage::New);
    assert_eq!(w.queue(&w.groups[&watch()]), 0, "no work for its group");
}

fn a_removed_project_with_nothing_in_the_loop_goes_at_once() {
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

fn a_removed_projects_settings_from_the_file_last_until_it_goes() {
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

/// Worktree `n` of ankh's checkout at `/srv/ankh`, as `authors = N` gives one
/// for each n up to N.
fn worktree(n: u32) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(format!("ankh/{n}")),
        project: ankh(),
        machine: MachineId::new("morpork"),
        path: format!("/state/worktrees/ankh/{n}"),
        kind: crate::model::FolderKind::Worktree {
            checkout: "/srv/ankh".into(),
        },
    }
}

/// What lowering `authors` below `n` logs for worktree `n`.
fn lowered(n: u32) -> Event {
    Event::FolderRemoved {
        folder: FolderId::new(format!("ankh/{n}")),
    }
}

/// The runner part's report that worktree `n` is gone from disk.
fn removed(n: u32) -> Event {
    Event::WorktreeRemoved {
        folder: FolderId::new(format!("ankh/{n}")),
    }
}

fn remove_worktree(n: u32) -> Effect {
    Effect::RemoveWorktree {
        folder: FolderId::new(format!("ankh/{n}")),
        project: ankh(),
        machine: MachineId::new("morpork"),
        checkout: "/srv/ankh".into(),
        path: format!("/state/worktrees/ankh/{n}"),
    }
}

/// The worktree removals among `effects`.
fn worktree_removals(effects: &[Effect]) -> Vec<&Effect> {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::RemoveWorktree { .. }))
        .collect()
}

fn lowering_authors_removes_a_free_worktree_at_once_and_keeps_it_until_the_removal_is_reported() {
    let mut log = vec![project(), group(&["ankh"]), worktree(1), worktree(2)];
    let (mut w, _) = World::replay(&log);
    log.push(lowered(2));
    assert_eq!(w.apply(&lowered(2)), [remove_worktree(2)]);
    let f = &w.folders[&FolderId::new("ankh/2")];
    assert!(f.leaving && f.removing.is_some(), "{f:?}");
    assert!(
        status(&w)
            .contains("Leaving\n  folder ankh/2 (ankh): leaving, its worktree being removed\n"),
        "{}",
        status(&w)
    );

    log.push(sync("3", "Clocks", 1));
    assert!(worktree_removals(&w.apply(&sync("3", "Clocks", 1))).is_empty());
    assert_eq!(worktree_removals(&w.missing().start), [&remove_worktree(2)]);
    assert_eq!(worktree_removals(&w.missing().start), [&remove_worktree(2)]);
    let (replayed, _) = World::replay(&log);
    assert_eq!(replayed, w);
    assert_eq!(
        worktree_removals(&replayed.missing().start),
        [&remove_worktree(2)]
    );

    assert_eq!(w.apply(&removed(2)), []);
    assert!(!w.folders.contains_key(&FolderId::new("ankh/2")));
    assert!(worktree_removals(&w.missing().start).is_empty());
    assert!(!status(&w).contains("Leaving"), "{}", status(&w));
    let before = w.clone();
    assert_eq!(apply_all(&mut w, &[removed(2), removed(1)]), []);
    assert_eq!(
        World {
            applied: before.applied + 2,
            ..before
        },
        w
    );
}

fn a_held_worktree_is_removed_only_once_its_issue_is_done_and_its_author_has_ended() {
    let ankh_1 = FolderId::new("ankh/1");
    let (mut w, _) = World::replay(&[
        project(),
        group(&["ankh"]),
        worktree(1),
        sync("3", "Clocks", 1),
        planned("3"),
        Event::FolderPrepared {
            commit: None,
            folder: ankh_1.clone(),
            issue: issue("3"),
        },
        author_started("author-1", "3", "ankh/1"),
    ]);
    assert_eq!(w.folders[&ankh_1].holder, Some(issue("3")));
    assert_eq!(w.apply(&lowered(1)), []);
    assert!(worktree_removals(&w.missing().start).is_empty());

    w.apply(&ready("3"));
    apply_all(&mut w, &approved("3"));
    let effects = w.apply(&merged("3"));
    assert_eq!(w.issues[&issue("3")].stage, Stage::Done);
    assert!(worktree_removals(&effects).is_empty(), "{effects:?}");
    assert!(worktree_removals(&w.missing().start).is_empty());
    assert!(
        status(&w).contains("  folder ankh/1 (ankh): leaving, in use by author-1\n"),
        "{}",
        status(&w)
    );

    let effects = w.apply(&ended("author-1"));
    assert_eq!(
        worktree_removals(&effects),
        [&Effect::RemoveWorktree {
            folder: ankh_1.clone(),
            project: ankh(),
            machine: MachineId::new("morpork"),
            checkout: "/srv/ankh".into(),
            path: format!(
                "/srv/ankh/{}/issue-3",
                crate::flow::default_facts().worktrees.unwrap()
            ),
        }],
        "the issue's own worktree first"
    );
    assert!(w.folders[&ankh_1].removing.is_some());
    assert_eq!(
        worktree_removals(&w.apply(&removed(1))),
        [&remove_worktree(1)],
        "then the slot's old place"
    );
    w.apply(&removed(1));
    assert!(w.folders.is_empty());
}

fn lowering_then_raising_authors_before_the_removal_is_in_places_no_author_there_until_it_is() {
    let ankh_1 = FolderId::new("ankh/1");
    let (mut w, _) = World::replay(&[project(), group(&["ankh"]), worktree(1)]);
    assert_eq!(w.apply(&lowered(1)), [remove_worktree(1)]);
    assert_eq!(w.apply(&worktree(1)), []);
    let f = &w.folders[&ankh_1];
    assert!(!f.leaving && f.removing.is_some(), "{f:?}");
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("ankh/9"),
        project: ankh(),
        machine: MachineId::new("morpork"),
        path: "/state/worktrees/ankh/1/".into(),
        kind: crate::model::FolderKind::Worktree {
            checkout: "/srv/ankh".into(),
        },
    });
    let effects = apply_all(&mut w, &[sync("3", "Clocks", 1), planned("3")]);
    assert!(
        !starts_author(&effects) && !effects.iter().any(|e| matches!(e, Effect::Prepare { .. })),
        "{effects:?}"
    );
    assert_eq!(w.issues[&issue("3")].stage, Stage::Ready);
    assert_eq!(w.missing().start, [remove_worktree(1)]);
    assert!(
        status(&w)
            .contains("  folder ankh/1 (ankh): listed again, free once its worktree is removed\n"),
        "{}",
        status(&w)
    );

    assert_eq!(
        w.apply(&removed(1)),
        [Effect::Prepare {
            issue: issue("3"),
            folder: ankh_1.clone(),
        }]
    );
    let f = &w.folders[&ankh_1];
    assert_eq!(
        (f.holder.clone(), f.prepared.clone(), f.removing.clone()),
        (Some(issue("3")), None, None)
    );
    assert_eq!(w.folders[&FolderId::new("ankh/9")].holder, None);
}

fn a_removal_is_not_asked_for_again_once_its_project_leaves_the_configuration() {
    let mut log = vec![project(), group(&["ankh"]), worktree(1), worktree(2)];
    let (mut w, _) = World::replay(&log);
    log.push(lowered(2));
    assert_eq!(w.apply(&lowered(2)), [remove_worktree(2)]);
    log.push(lowered(1));
    assert_eq!(w.apply(&lowered(1)), [remove_worktree(1)]);
    assert_eq!(
        worktree_removals(&w.missing().start),
        [&remove_worktree(1), &remove_worktree(2)]
    );
    let gone = Event::ProjectRemoved { project: ankh() };
    log.push(gone.clone());
    assert_eq!(w.apply(&gone), []);
    assert!(w.folders.is_empty(), "{:?}", w.folders);
    assert!(worktree_removals(&w.missing().start).is_empty());
    assert!(!status(&w).contains("Leaving"), "{}", status(&w));
    let (replayed, _) = World::replay(&log);
    assert_eq!(replayed, w);
    assert_eq!(w.apply(&removed(1)), []);
}

/// Worktree `n` of ankh's checkout at `/Users/vimes/ankh` on the machine mac.
fn worktree_on_mac(n: u32) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(format!("ankh@mac/{n}")),
        project: ankh(),
        machine: MachineId::new("mac"),
        path: format!("/Users/vimes/state/worktrees/ankh/{n}"),
        kind: crate::model::FolderKind::Worktree {
            checkout: "/Users/vimes/ankh".into(),
        },
    }
}

fn remove_on_mac(n: u32) -> Effect {
    Effect::RemoveWorktree {
        folder: FolderId::new(format!("ankh@mac/{n}")),
        project: ankh(),
        machine: MachineId::new("mac"),
        checkout: "/Users/vimes/ankh".into(),
        path: format!("/Users/vimes/state/worktrees/ankh/{n}"),
    }
}

fn a_removal_on_a_machine_the_configuration_drops_goes_once_the_runner_gives_it_up() {
    let mac = MachineId::new("mac");
    let (mut w, _) = World::replay(&[
        project(),
        group(&["ankh"]),
        worktree(1),
        worktree_on_mac(1),
        worktree_on_mac(2),
    ]);
    let lowered_on_mac = |n: u32| Event::FolderRemoved {
        folder: FolderId::new(format!("ankh@mac/{n}")),
    };
    assert_eq!(w.apply(&lowered_on_mac(2)), [remove_on_mac(2)]);
    assert!(w.machine_listed(&mac));
    assert_eq!(w.apply(&lowered_on_mac(1)), [remove_on_mac(1)]);
    assert!(!w.machine_listed(&mac));
    assert!(w.machine_listed(&MachineId::new("morpork")));
    assert!(w.machine_listed(&MachineId::new(LOCAL)));
    assert_eq!(
        worktree_removals(&w.missing().start),
        [&remove_on_mac(1), &remove_on_mac(2)]
    );
    let left = |n: u32| Event::WorktreeLeft {
        folder: FolderId::new(format!("ankh@mac/{n}")),
    };
    assert_eq!(w.apply(&left(2)), []);
    assert!(!w.folders.contains_key(&FolderId::new("ankh@mac/2")));
    assert_eq!(worktree_removals(&w.missing().start), [&remove_on_mac(1)]);
    w.apply(&left(1));
    assert!(worktree_removals(&w.missing().start).is_empty());
    assert!(!status(&w).contains("Leaving"), "{}", status(&w));
    assert_eq!(
        w.folders.keys().cloned().collect::<Vec<_>>(),
        [FolderId::new("ankh/1")]
    );
}
