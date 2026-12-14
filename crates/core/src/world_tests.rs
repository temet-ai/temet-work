use super::*;
use crate::command::Command;
use crate::event::{Event, Verdict};
use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId,
};
use crate::model::{Decision, DecisionKind, Plan, Role, Stage};

fn issue(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub(super) fn flow_with_loop_words(project: ProjectId, author: &str) -> Event {
    let flow = format!(
        r#"
        [[stage]]
        name = "ready"
        [[stage]]
        name = "{author}"
        checkout = "worktree"
        [[stage]]
        name = "check"
        reviewers = ["watch"]
        [[stage]]
        name = "in_review"
        merge = "squash"
    "#
    );
    Event::SettingSet {
        scope: Scope::Project(project),
        role: None,
        key: crate::flow::FLOW_SETTING.into(),
        value: Value::Text(flow),
        by: "person".into(),
    }
}

fn group(milestones: &[&str], refining_at_once: usize) -> Event {
    Event::GroupCreated {
        group: GroupId::new("watch"),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: milestones.iter().map(|m| MilestoneId::new(*m)).collect(),
        refining_at_once,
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
        project: ProjectId::new("ankh"),
        machine: MachineId::new("morpork"),
        path: format!("/srv/ankh/{id}"),
        kind: Default::default(),
    }
}

fn sync(key: &str, milestone: &str, order: u64, deps: &[&str]) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("issue {key}"),
        milestone: Some(MilestoneId::new(milestone)),
        depends_on: deps.iter().map(|d| issue(d)).collect(),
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

fn refiner(key: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: issue(key),
        folder: None,
    }
}

fn author(key: &str, folder: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: issue(key),
        folder: Some(FolderId::new(folder)),
    }
}

fn plans_match_open_peers_and_wait_for_the_current_revision() {
    use crate::plans::{Entry, Published};
    let mut w = World::replay(&[
        group(&["m1"], 4),
        sync("12", "m1", 12, &[]),
        sync("7", "m1", 7, &[]),
        sync("3", "m1", 3, &[]),
    ])
    .0;
    let plan = |key: &str, repo: &str| Event::PlanWritten {
        issue: issue(key),
        plan: Plan {
            functions: vec!["light_lamp".into(), "light_lamp".into(), "trim_wick".into()],
            repos: vec![ProjectId::new(repo)],
            ..Default::default()
        },
    };
    let compared = |key: &str, revision| Event::PlanCompared {
        issue: issue(key),
        revision,
    };
    for (key, repo) in [("12", "ankh"), ("7", "ankh"), ("3", "klatch")] {
        let effects = w.apply(&plan(key, repo));
        assert_eq!(
            effects,
            [Effect::ComparePlan {
                issue: issue(key),
                revision: 1
            }],
            "{key}"
        );
    }
    assert_eq!(
        crate::view::issue_view(&w, &w.issues[&issue("12")]).waits[0].words,
        "plans are being compared"
    );
    let mut w = World::from_loaded(w.objects(), Default::default());
    assert!(w.apply(&compared("12", 0)).is_empty());
    assert_eq!(
        w.missing()
            .start
            .iter()
            .filter(|e| matches!(e, Effect::ComparePlan { .. }))
            .count(),
        3
    );
    w.apply(&compared("3", 1));
    w.apply(&compared("7", 1));
    let writes = w.apply(&compared("12", 1));
    assert_eq!(
        writes
            .iter()
            .filter(|e| matches!(e, Effect::PublishPlan { .. }))
            .count(),
        2
    );
    assert!(w.apply(&compared("12", 1)).is_empty());
    assert_eq!(
        crate::text::functions(&w, None, &issue("12")),
        "light_lamp  ankh#7\ntrim_wick  ankh#7"
    );
    for (id, peer) in [("7", "12"), ("12", "7")] {
        let add = w.plan_delta(&issue(id)).add;
        assert_eq!(add, [Entry::Related(issue(peer))].into());
        w.apply(&Event::PlanPublished {
            issue: issue(id),
            result: Published {
                created: add,
                ..Default::default()
            },
        });
        assert!(w.issues[&issue(id)].blockers().next().is_none());
    }
    let mut close = sync("7", "m1", 7, &[]);
    if let Event::IssueSynced { closed, .. } = &mut close {
        *closed = true;
    }
    w.apply(&close);
    assert_eq!(
        w.plan_delta(&issue("12")).remove,
        [Entry::Related(issue("7"))].into()
    );
    assert_eq!(
        crate::text::functions(&w, None, &issue("12")),
        "light_lamp\ntrim_wick"
    );
}

fn a_plan_blocker_holds_the_author_until_the_observed_link_is_removed() {
    use crate::plans::Published;
    let mut w = World::replay(&[
        group(&["m1"], 2),
        folder("f1"),
        sync("12", "m1", 12, &[]),
        sync("7", "m1", 7, &[]),
    ])
    .0;
    let request = Event::PlanWritten {
        issue: issue("12"),
        plan: Plan {
            labels: vec!["lamps".into()],
            depends_on: vec![issue("7")],
            ..Default::default()
        },
    };
    assert_eq!(
        w.apply(&request),
        [Effect::PublishPlan { issue: issue("12") }]
    );
    let created = w.plan_delta(&issue("12")).add;
    w.apply_at(
        10,
        &Event::PlanPublished {
            issue: issue("12"),
            result: Published {
                created: created.clone(),
                ..Default::default()
            },
        },
    );
    w.apply(&sync("12", "m1", 12, &[]));
    assert_eq!(stage(&w, "12"), Stage::Ready);
    w.apply(&Event::PlanObserved {
        issue: issue("12"),
        started: 11,
        seen: created.clone(),
        absent: Default::default(),
    });
    let released = w.apply(&Event::PlanObserved {
        issue: issue("12"),
        started: 12,
        seen: Default::default(),
        absent: created,
    });
    assert_eq!(
        released
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
            ))
            .count(),
        1
    );
    let mut w = World::from_loaded(w.objects(), Default::default());
    w.issues.get_mut(&issue("12")).unwrap().stage = Stage::Refining;
    w.apply(&request);
    assert!(w.plan_delta(&issue("12")).is_empty());

    let mut w = World::replay(&[
        group(&["m1"], 2),
        folder("f1"),
        sync("12", "m1", 12, &[]),
        sync("7", "m1", 7, &[]),
        request.clone(),
    ])
    .0;
    let blocker = crate::plans::Entry::Blocker(issue("7"));
    w.apply_at(
        10,
        &Event::PlanPublished {
            issue: issue("12"),
            result: Published {
                created: [blocker.clone()].into(),
                ..Default::default()
            },
        },
    );
    w.apply_at(
        11,
        &Event::PlanPublished {
            issue: issue("12"),
            result: Published {
                removed: [blocker.clone()].into(),
                ..Default::default()
            },
        },
    );
    let mut w = World::from_loaded(w.objects(), Default::default());
    let mut restored = sync("12", "m1", 12, &["7"]);
    w.apply(&restored);
    let seen: crate::plans::Entries = [blocker.clone()].into();
    w.apply(&Event::PlanObserved {
        issue: issue("12"),
        started: 20,
        seen: seen.clone(),
        absent: Default::default(),
    });
    assert!(w.issues[&issue("12")].depends_on.contains(&issue("7")));
    assert!(
        w.issues[&issue("12")]
            .publication
            .present
            .contains(&blocker)
    );
    assert!(!w.issues[&issue("12")].publication.owned.contains(&blocker));
    assert!(w
        .start_waits(
            &w.groups[&GroupId::new("watch")],
            &w.issues[&issue("12")]
        )
        .iter()
        .any(|wait| matches!(wait.why, crate::placement::Why::On { ref on, .. } if on == &issue("7"))));
    w.apply(&Event::PlanObserved {
        issue: issue("12"),
        started: 10,
        seen: Default::default(),
        absent: [blocker.clone()].into(),
    });
    assert!(w.issues[&issue("12")].depends_on.contains(&issue("7")));
    restored = sync("12", "m1", 12, &[]);
    w.apply(&restored);
    assert!(w.issues[&issue("12")].depends_on.contains(&issue("7")));
}

/// A world where issue 1 has a plan and an author working in folder `f1`.
fn working_on_one() -> World {
    let (world, _) = World::replay(&[
        group(&["m1"], 1),
        folder("f1"),
        sync("1", "m1", 1, &[]),
        planned("1"),
    ]);
    world
}

fn stage(world: &World, key: &str) -> Stage {
    world.issues[&issue(key)].stage
}

fn run_world_case(name: &str, case: fn()) {
    if let Err(error) = std::panic::catch_unwind(case) {
        let message = error
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| error.downcast_ref::<&str>().copied())
            .unwrap_or("non-string panic");
        panic!("{name}: {message}");
    }
}

macro_rules! run_world_cases {
    ($($case:ident),+ $(,)?) => {
        $(run_world_case(stringify!($case), $case);)+
    };
}

#[test]
fn dependency_order_and_author_placement_cases() {
    run_world_cases!(
        refines_one_issue_at_a_time_in_milestone_then_tracker_order_dependencies_first,
        refines_and_starts_a_dependency_first_even_one_another_group_takes,
        starts_authors_in_scope_on_a_free_folder_one_issue_to_a_folder_once_dependencies_are_done,
        a_plan_blocker_holds_the_author_until_the_observed_link_is_removed,
    );
}

#[test]
fn plan_comparison_and_review_wait_cases() {
    run_world_cases!(
        plans_match_open_peers_and_wait_for_the_current_revision,
        a_workflow_stop_leaves_the_worktree_and_slot_free_through_plan_review,
    );
}

#[test]
fn review_round_and_ruling_cases() {
    run_world_cases!(
        review_blocks_go_back_to_the_author_then_an_arbiter_and_an_old_rounds_verdict_changes_nothing,
        overturning_a_decision_moves_its_issue_by_its_stage_and_a_repeat_or_unknown_option_changes_nothing,
        an_author_replacing_one_is_given_the_pull_request_to_fix_unless_it_replaced_one_after_a_block,
        a_reviewer_of_one_or_several_repositories_is_given_the_replacement_of_a_closed_pull_request,
        an_area_reviewer_is_told_to_read_each_pull_request_even_when_one_is_not_on_record,
        a_block_point_naming_a_repository_reaches_the_author_and_a_single_repository_reviewer_is_told_as_before,
        a_closed_or_replaced_pull_request_ends_a_persons_review_waiver_and_its_stopped_reviewer_uses_no_start,
        an_author_hears_its_fixes_until_it_has_a_new_one_in_its_brief_and_a_reopened_issue_is_worked_again,
        a_ci_failure_refused_merge_or_conflict_keeps_the_review_round_and_a_conflict_fix_names_rules_push_and_ready,
    );
}

#[test]
fn reviewer_and_arbiter_transition_cases() {
    run_world_cases!(
        an_approving_reviewer_is_not_waited_on_replaced_or_told_again,
        the_next_round_waits_on_its_reviewer_and_a_repeated_round_1_is_sent_again_unless_approved,
        no_reviewer_starts_or_hears_a_round_until_ci_has_passed_and_red_ci_goes_back_to_the_author,
        an_approving_arbiter_is_not_waited_on_or_replaced_and_a_later_block_leaves_it_to_rule,
        a_send_back_or_conflict_stops_the_arbiter_uses_no_start_and_the_next_block_starts_only_one,
    );
}

#[test]
fn pull_request_close_and_recovery_cases() {
    run_world_cases!(
        merges_once_review_and_checks_pass_closes_and_frees_the_folder_and_failures_or_rulings_send_it_back,
        closing_an_issue_frees_its_folder_or_finishes_it_and_the_same_events_give_the_same_state,
        a_pull_request_a_person_closed_is_dropped_and_the_next_author_is_asked_for_another,
        each_repositorys_branch_is_kept_named_in_a_conflict_and_its_closed_pull_request_reopened_or_replaced_there,
        a_pull_request_closed_in_review_or_with_the_arbiter_goes_back_to_its_author_and_while_fixing_keeps_the_stage,
        a_pull_request_closed_after_ci_failed_is_dropped_and_a_missing_agent_is_started_until_three_have_ended,
        the_newest_agent_hears_a_closed_issue_frees_its_folder_once_its_agents_end_and_a_moved_folder_is_updated,
        a_lost_merge_is_asked_for_again_and_a_tracker_close_while_merging_does_not_finish_it,
        an_older_log_replays_as_done_at_the_merge_and_an_ended_agent_stays_ended_after_a_late_update,
    );
}

#[test]
fn repository_and_folder_lifecycle_cases() {
    run_world_cases!(
        a_group_takes_an_areas_issues_and_projects_and_works_one_in_its_plans_first_repository,
        an_issue_holds_and_its_author_is_told_a_folder_per_repository_and_a_close_releases_them_all,
        briefs_checks_and_conflicts_name_every_pull_request_or_the_repository_at_fault,
        merges_go_in_the_plans_order_keep_a_refused_one_on_record_and_resume_after_a_replay,
        old_single_pull_events_read_as_the_first_repositorys_and_the_text_lists_each_pull_request,
        a_new_pull_request_in_a_merged_repository_merges_again_and_a_close_after_the_first_merge_drops_nothing,
        an_issue_takes_every_folder_on_the_first_repositorys_machine_or_none,
        readers_run_in_the_readers_folder_without_holding_one_and_folder_clones_sets_its_flag,
    );
}

fn refines_one_issue_at_a_time_in_milestone_then_tracker_order_dependencies_first() {
    let mut w = World::default();
    assert_eq!(w.apply(&group(&["m1"], 1)), vec![]);
    assert_eq!(w.apply(&sync("1", "m1", 1, &[])), vec![refiner("1")]);
    assert_eq!(w.apply(&sync("2", "m1", 2, &[])), vec![]);
    assert_eq!(stage(&w, "2"), Stage::New);
    assert_eq!(w.apply(&planned("1")), vec![refiner("2")]);
    assert_eq!(stage(&w, "1"), Stage::Ready);

    let (_, effects) = World::replay(&[
        sync("1", "m1", 1, &[]),
        sync("2", "m2", 2, &[]),
        sync("3", "m2", 3, &[]),
        group(&["m2", "m1"], 3),
    ]);
    assert_eq!(effects, vec![refiner("2"), refiner("3"), refiner("1")]);

    let (_, effects) = World::replay(&[
        sync("1", "m1", 1, &["3"]),
        sync("2", "m1", 2, &[]),
        sync("3", "m1", 3, &["2"]),
        sync("4", "m1", 4, &[]),
        group(&["m1"], 3),
    ]);
    assert_eq!(effects, vec![refiner("2"), refiner("3"), refiner("1")]);

    let none = Event::IssueSynced {
        labels: None,
        issue: issue("3"),
        title: "issue 3".into(),
        milestone: None,
        depends_on: vec![],
        order: 3,
        from_outside: false,
        closed: false,
    };
    let mut w = World::default();
    w.apply(&sync("1", "m1", 1, &["2", "3"]));
    w.apply(&sync("2", "Later", 2, &[]));
    w.apply(&none);
    w.apply(&sync("4", "Later", 4, &[]));
    assert_eq!(
        w.apply(&group(&["m1"], 3)),
        vec![refiner("2"), refiner("3"), refiner("1")]
    );
    assert_eq!(stage(&w, "4"), Stage::New);
    w.apply(&planned("1"));
    w.apply(&planned("2"));
    let watch = &w.groups[&GroupId::new("watch")];
    let waits: Vec<String> = w
        .start_waits(watch, &w.issues[&issue("1")])
        .into_iter()
        .map(|s| match s.why {
            crate::placement::Why::On { on, hold, .. } => format!("{on} {hold:?}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(waits, ["ankh#2 NotDone(Ready)", "ankh#3 NotDone(Refining)"]);
    assert!(!w.out_of_scope(&w.issues[&issue("2")]));
}

fn no_milestone(key: &str, deps: &[&str]) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue(key),
        title: format!("issue {key}"),
        milestone: None,
        depends_on: deps.iter().map(|d| issue(d)).collect(),
        order: key.parse().unwrap_or(0),
        from_outside: false,
        closed: false,
    }
}

fn refines_and_starts_a_dependency_first_even_one_another_group_takes() {
    let mut w = World::default();
    w.apply(&group(&["m1"], 1));
    w.apply(&sync("1", "m1", 1, &["3"]));
    w.apply(&sync("2", "m1", 2, &[]));
    w.apply(&no_milestone("3", &[]));
    assert_eq!(w.apply(&planned("1")), vec![refiner("3")]);

    let mut w = World::default();
    w.apply(&group(&["m1"], 3));
    w.apply(&sync("1", "m1", 1, &["3"]));
    w.apply(&sync("2", "m1", 2, &[]));
    w.apply(&no_milestone("3", &[]));
    for key in ["1", "2", "3"] {
        w.apply(&planned(key));
    }
    assert_eq!(w.apply(&folder("f1")), vec![author("3", "f1")]);

    let klatch = Event::GroupCreated {
        group: GroupId::new("desert"),
        name: "Desert watch".into(),
        projects: vec![ProjectId::new("klatch")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    };
    let needs = Event::IssueSynced {
        labels: None,
        issue: IssueId::new("klatch", "3"),
        title: "issue 3".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![issue("100")],
        order: 3,
        from_outside: false,
        closed: false,
    };
    let three = IssueId::new("klatch", "3");
    let (w, _) = World::replay(&[
        group(&["m1"], 1),
        klatch,
        sync("100", "Later", 100, &[]),
        needs,
        Event::PlanWritten {
            issue: three.clone(),
            plan: Plan::default(),
        },
    ]);
    let later = &w.issues[&issue("100")];
    assert_eq!(later.stage, Stage::Refining);
    assert_eq!(later.group, Some(GroupId::new("watch")));
    let desert = &w.groups[&GroupId::new("desert")];
    let waits: Vec<String> = w
        .start_waits(desert, &w.issues[&three])
        .into_iter()
        .map(|s| match s.why {
            crate::placement::Why::On { on, hold, .. } => format!("{on} {hold:?}"),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(waits, ["ankh#100 NotDone(Refining)"]);
}

fn starts_authors_in_scope_on_a_free_folder_one_issue_to_a_folder_once_dependencies_are_done() {
    let other_project = Event::IssueSynced {
        labels: None,
        issue: IssueId::new("unseen", "9"),
        title: "elsewhere".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    };
    let (w, effects) = World::replay(&[group(&["m1"], 5), other_project, sync("2", "m9", 2, &[])]);
    assert_eq!(effects, vec![]);
    assert_eq!(stage(&w, "2"), Stage::New);

    let mut w = World::default();
    w.apply(&group(&["m1"], 2));
    w.apply(&sync("1", "m1", 1, &["2"]));
    w.apply(&sync("2", "m1", 2, &[]));
    w.apply(&planned("1"));
    w.apply(&planned("2"));
    assert_eq!(stage(&w, "1"), Stage::Ready);
    assert_eq!(w.apply(&folder("f1")), vec![author("2", "f1")]);
    assert_eq!(w.apply(&folder("f2")), vec![]);
    assert_eq!(stage(&w, "1"), Stage::Ready);

    let (w, effects) = World::replay(&[
        group(&["m1"], 2),
        folder("f1"),
        sync("1", "m1", 1, &[]),
        sync("2", "m1", 2, &[]),
        planned("1"),
        planned("2"),
    ]);
    let authors: Vec<&Effect> = effects
        .iter()
        .filter(|e| {
            matches!(
                e,
                Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(authors, vec![&author("1", "f1")]);
    assert_eq!(stage(&w, "2"), Stage::Ready);

    only_implementation_waits_for_dependencies_after_a_rewind();
}

fn only_implementation_waits_for_dependencies_after_a_rewind() {
    use crate::command::Command;
    use crate::model::{Check, FolderKind};

    let flow = r#"
[[stage]]
name = "plan"

[[stage]]
name = "plan-review"
reviewers = ["vimes", "vetinari"]
rounds = 1

[[stage]]
name = "implement"
checkout = "worktree"

[[stage]]
name = "review"
reviewers = ["vimes"]
rounds = 2
on_revise = "plan"

[[stage]]
name = "merge"
merge = "squash"
"#;
    let mut w = World::default();
    let briefs: std::collections::BTreeMap<String, String> = [
        (crate::flow::FILE.to_string(), flow.to_string()),
        (
            crate::flow::default_facts().agent_path("vimes"),
            "Vimes checks fit.".into(),
        ),
        (
            crate::flow::default_facts().agent_path("vetinari"),
            "Vetinari checks done-when.".into(),
        ),
    ]
    .into();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: Some("fake".into()),
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: ProjectId::new("ankh"),
        commit: "c0ffee7".into(),
        text: None,
        briefs,
    });
    w.apply(&group(&["m1"], 4));
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("f1"),
        project: ProjectId::new("ankh"),
        machine: MachineId::new(LOCAL),
        path: "/srv/ankh/f1".into(),
        kind: FolderKind::Worktree {
            checkout: "/srv/ankh/repo".into(),
        },
    });
    w.apply(&Event::LoopRulesChanged);
    w.apply(&sync("7", "m1", 1, &[]));
    w.apply(&sync("12", "m1", 2, &["7"]));
    assert_eq!(stage(&w, "12"), Stage::Refining);

    let start_role = |w: &mut World, role: Role, folder: Option<&str>| -> AgentId {
        let f = folder.map(FolderId::new);
        let l = w
            .launch(&GroupId::new("watch"), role, &issue("12"), f.as_ref())
            .expect("launch");
        let id = l.agent.clone();
        w.apply(&Event::AgentStarted {
            agent: id.clone(),
            group: GroupId::new("watch"),
            role,
            issue: Some(issue("12")),
            machine: l.machine,
            folder: f,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            effort: None,
            session_id: None,
            brief: None,
            base: None,
            issue_text: None,
        });
        id
    };
    let run = |w: &mut World, by: &AgentId, cmd: &Command| -> Vec<Effect> {
        w.events(Some(by), cmd)
            .expect("accepted")
            .iter()
            .flat_map(|e| w.apply(e))
            .collect()
    };
    let prep_or_author = |effects: &[Effect]| -> usize {
        effects
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Effect::Prepare { issue: i, .. }
                        | Effect::StartAgent {
                            role: Role::Author,
                            issue: i,
                            ..
                        } if *i == issue("12")
                )
            })
            .count()
    };

    let ref1 = start_role(&mut w, Role::Refiner, None);
    run(
        &mut w,
        &ref1,
        &Command::Note {
            issue: issue("12"),
            id: "01950000-0000-7000-8000-000000000401".into(),
            kind: "result".into(),
            text: "Plan for #12".into(),
            replaces: None,
            step: None,
        },
    );
    let plan_fx = run(
        &mut w,
        &ref1,
        &Command::Plan {
            issue: issue("12"),
            plan: Plan {
                checks: vec![Check {
                    done_when: "bell rings".into(),
                    proven_by: "cargo test bell".into(),
                    state: None,
                }],
                ..Plan::default()
            },
        },
    );
    assert_eq!(stage(&w, "12"), Stage::InReview { round: 1 });
    assert_eq!(prep_or_author(&plan_fx), 0);

    let r1 = start_role(&mut w, Role::Reviewer, None);
    let r2 = start_role(&mut w, Role::Reviewer, None);
    run(
        &mut w,
        &r1,
        &Command::Review {
            issue: issue("12"),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
    let arb_fx = run(
        &mut w,
        &r2,
        &Command::Review {
            issue: issue("12"),
            verdict: Verdict::Block {
                points: vec!["add bell timing".into()],
            },
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
    assert_eq!(stage(&w, "12"), Stage::Arbitration { round: 1 });
    assert_eq!(prep_or_author(&arb_fx), 0);

    let arb1 = start_role(&mut w, Role::Arbiter, None);
    let ruled_fx = run(
        &mut w,
        &arb1,
        &Command::Rule {
            issue: issue("12"),
            approve: true,
            reason: "1 rejected: timing is covered".into(),
            question: None,
        },
    );
    assert_eq!(stage(&w, "12"), Stage::Ready);
    assert_eq!(prep_or_author(&ruled_fx), 0, "waits while #7 is open");
    assert_eq!(prep_or_author(&w.missing().start), 0);

    let dep_closed = w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue("7"),
        title: "issue 7".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: true,
    });
    assert_eq!(
        dep_closed
            .iter()
            .filter(|e| matches!(e, Effect::Prepare { issue: i, .. } if *i == issue("12")))
            .count(),
        1
    );
    let prepared = w.apply(&Event::FolderPrepared {
        folder: FolderId::new("f1"),
        issue: issue("12"),
        commit: None,
    });
    assert_eq!(
        prepared
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Author,
                    issue: i,
                    ..
                } if *i == issue("12")
            ))
            .count(),
        1
    );

    let auth1 = start_role(&mut w, Role::Author, Some("f1"));
    w.apply(&sync("8", "m1", 3, &[]));
    w.apply(&sync("12", "m1", 2, &["7", "8"]));
    let ready = run(
        &mut w,
        &auth1,
        &Command::Ready {
            issue: issue("12"),
            pull: Some("120".into()),
            pulls: Default::default(),
            replies: Vec::new(),
        },
    );
    let [
        Effect::PrepareReview {
            issue: id,
            repo,
            sequence,
        },
    ] = ready.as_slice()
    else {
        panic!("expected branch preparation, got {ready:?}")
    };
    w.apply(&Event::ReviewWorkFinished {
        issue: id.clone(),
        repo: repo.clone(),
        sequence: *sequence,
        result: Box::new(crate::stage_check::ResultOf::Updated(
            crate::stage_check::Update {
                head: "cafe".into(),
                base: "beef".into(),
                ..Default::default()
            },
        )),
    });
    w.apply(&Event::ChecksFinished {
        issue: issue("12"),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    });
    let cr1 = start_role(&mut w, Role::Reviewer, None);
    run(
        &mut w,
        &cr1,
        &Command::Review {
            issue: issue("12"),
            verdict: Verdict::Block {
                points: vec!["rethink design".into()],
            },
            failed: vec![1],
            open: Vec::new(),
        },
    );
    assert_eq!(stage(&w, "12"), Stage::Refining);
    w.apply(&Event::AgentChanged {
        agent: auth1,
        state: AgentState::Ended,
        lost: false,
    });
    w.apply(&Event::WorktreeRemoved {
        folder: FolderId::new("f1"),
    });

    let ref2 = start_role(&mut w, Role::Refiner, None);
    run(
        &mut w,
        &ref2,
        &Command::Note {
            issue: issue("12"),
            id: "01950000-0000-7000-8000-000000000402".into(),
            kind: "result".into(),
            text: "Revised plan for #12".into(),
            replaces: None,
            step: None,
        },
    );
    run(
        &mut w,
        &ref2,
        &Command::Plan {
            issue: issue("12"),
            plan: Plan {
                checks: vec![Check {
                    done_when: "bell rings".into(),
                    proven_by: "cargo test bell".into(),
                    state: None,
                }],
                ..Plan::default()
            },
        },
    );
    let r3 = start_role(&mut w, Role::Reviewer, None);
    let r4 = start_role(&mut w, Role::Reviewer, None);
    run(
        &mut w,
        &r3,
        &Command::Review {
            issue: issue("12"),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
    let after_rewind_approve = run(
        &mut w,
        &r4,
        &Command::Review {
            issue: issue("12"),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
    assert_eq!(stage(&w, "12"), Stage::Ready);
    assert_eq!(
        prep_or_author(&after_rewind_approve),
        0,
        "waits while #8 is open after rewind"
    );
    assert_eq!(prep_or_author(&w.missing().start), 0);

    let dep8_closed = w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue("8"),
        title: "issue 8".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: Vec::new(),
        order: 3,
        from_outside: false,
        closed: true,
    });
    assert_eq!(
        dep8_closed
            .iter()
            .filter(|e| matches!(e, Effect::Prepare { issue: i, .. } if *i == issue("12")))
            .count(),
        1
    );
}

fn review_blocks_go_back_to_the_author_then_an_arbiter_and_an_old_rounds_verdict_changes_nothing() {
    let mut w = working_on_one();
    let pr = Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    };
    let block = |round| Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round,
        verdict: Verdict::Block {
            points: vec![format!("no test for sk-{}", "x".repeat(20))],
        },
        failed: None,
        open: None,
    };
    for round in 1..3 {
        assert_eq!(w.apply(&pr), vec![], "no reviewer while CI runs");
        assert_eq!(
            w.apply(&checks(true)),
            vec![Effect::StartReview {
                issue: issue("1"),
                round
            }]
        );
        assert_eq!(
            w.apply(&block(round)),
            vec![Effect::RequestFix {
                issue: issue("1"),
                points: vec!["no test for [redacted:openai]".into()]
            }]
        );
        assert_eq!(
            w.issues[&issue("1")].reviews.last().unwrap().points,
            ["no test for [redacted:openai]"]
        );
    }
    w.apply(&pr);
    w.apply(&checks(true));
    assert_eq!(
        w.apply(&block(3)),
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Arbiter,
            issue: issue("1"),
            folder: None
        }]
    );
    assert_eq!(stage(&w, "1"), Stage::Arbitration { round: 3 });

    let mut w = working_on_one();
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    let stale = Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round: 2,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    };
    assert_eq!(w.apply(&stale), vec![]);
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
}

fn merges_once_review_and_checks_pass_closes_and_frees_the_folder_and_failures_or_rulings_send_it_back()
 {
    for checks_first in [false, true] {
        let mut w = working_on_one();
        w.apply(&Event::PullRequestReady {
            issue: issue("1"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        let approve = Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("1"),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        };
        let checks = Event::ChecksFinished {
            issue: issue("1"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        };
        if checks_first {
            assert_eq!(
                w.apply(&checks),
                vec![Effect::StartReview {
                    issue: issue("1"),
                    round: 1
                }]
            );
            assert_eq!(w.apply(&approve), vec![Effect::Merge { issue: issue("1") }]);
        } else {
            assert_eq!(w.apply(&approve), vec![]);
            assert_eq!(w.apply(&checks), vec![Effect::Merge { issue: issue("1") }]);
        }
    }

    let mut w = working_on_one();
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    let effects = w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: false,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert!(matches!(effects.as_slice(), [Effect::RequestFix { .. }]));
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 1 });

    let mut w = World::default();
    for e in [
        group(&["m1"], 2),
        folder("f1"),
        sync("1", "m1", 1, &[]),
        sync("2", "m1", 2, &[]),
        planned("1"),
        planned("2"),
        Event::PullRequestReady {
            issue: issue("1"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("1"),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        },
        Event::ChecksFinished {
            issue: issue("1"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
    ] {
        w.apply(&e);
    }
    assert_eq!(
        w.apply(&Event::Merged {
            snapshot: None,
            commit: None,
            issue: issue("1"),
            repo: None
        }),
        vec![
            Effect::Close { issue: issue("1") },
            Effect::ReleaseFolder {
                folder: FolderId::new("f1")
            },
            author("2", "f1"),
        ]
    );
    assert_eq!(stage(&w, "1"), Stage::Done);
    assert!(w.issues[&issue("1")].closed_by_loop);

    for approve in [true, false] {
        let mut w = working_on_one();
        w.apply(&Event::PullRequestReady {
            issue: issue("1"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        for round in 1..=3 {
            w.apply(&Event::ReviewFinished {
                size: None,
                opened: None,
                took_ms: None,
                issue: issue("1"),
                round,
                verdict: Verdict::Block { points: vec![] },
                failed: None,
                open: None,
            });
            if round < 3 {
                w.apply(&Event::PullRequestReady {
                    issue: issue("1"),
                    pull: None,
                    pulls: Default::default(),
                    replies: Vec::new(),
                    tests: None,
                });
            }
        }
        w.apply(&Event::ChecksFinished {
            issue: issue("1"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        });
        let ruling = Event::DecisionMade {
            decision: Decision {
                id: DecisionId(1),
                issue: issue("1"),
                by: AgentId::new("arbiter-1"),
                kind: DecisionKind::Ruling { approve },
                question: "Must the elicitation fields be tested?".into(),
                options: vec!["approve".into(), "send back".into()],
                chosen: if approve { 0 } else { 1 },
                reason: "Scope names every elicitation field".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: None,
                point: None,
            },
        };
        let effects = w.apply(&ruling);
        if approve {
            assert_eq!(effects, vec![Effect::Merge { issue: issue("1") }]);
        } else {
            assert_eq!(
                effects,
                vec![Effect::RequestFix {
                    issue: issue("1"),
                    points: vec!["Scope names every elicitation field".into()]
                }]
            );
        }
    }
}

/// A world where issue 1 is with the arbiter after three review rounds, its
/// checks still running.
fn arbitrating() -> World {
    let mut w = working_on_one();
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    for round in 1..=3 {
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("1"),
            round,
            verdict: Verdict::Block { points: vec![] },
            failed: None,
            open: None,
        });
        if round < 3 {
            w.apply(&Event::PullRequestReady {
                issue: issue("1"),
                pull: None,
                pulls: Default::default(),
                replies: Vec::new(),
                tests: None,
            });
        }
    }
    w
}

/// The arbiter's ruling on issue 1.
fn ruling(approve: bool) -> Event {
    Event::DecisionMade {
        decision: Decision {
            id: DecisionId(1),
            issue: issue("1"),
            by: AgentId::new("arbiter-1"),
            kind: DecisionKind::Ruling { approve },
            question: "Must the fields be tested?".into(),
            options: vec!["merge".into(), "fix first".into()],
            chosen: usize::from(!approve),
            reason: "scope names every field".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: None,
            point: None,
        },
    }
}

/// A world where the arbiter ruled on issue 1 after its checks passed.
fn ruled(approve: bool) -> World {
    let mut w = arbitrating();
    w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    w.apply(&ruling(approve));
    w
}

fn overturned(to: usize) -> Event {
    Event::DecisionOverturned {
        decision: DecisionId(1),
        to,
        reason: "the fields are tested elsewhere".into(),
        by: "person".into(),
    }
}

fn an_overturned_plan_ruling_keeps_waiting_for_an_author() {
    let (mut w, _) = World::replay(&stopped_after_plan());
    let id = issue("12");
    let mut made = ruling(true);
    if let Event::DecisionMade { decision } = &mut made {
        decision.issue = id.clone();
    }
    w.apply(&made);
    let begin = |w: &World| {
        let mut w = w.clone();
        let events = w.events(None, &named(&w, &id, "implement")).unwrap();
        w.apply(&events[0])
    };
    let expected = begin(&w);
    assert!(matches!(expected.as_slice(), [Effect::Prepare { .. }]));
    for phase in [
        Stage::InReview { round: 1 },
        Stage::Arbitration { round: 1 },
    ] {
        let mut w = w.clone();
        let deferred = &mut w.issues.get_mut(&id).unwrap().selection.deferred;
        let Some(crate::selection::Deferred::Advance { phase: at, .. }) = deferred.as_deref_mut()
        else {
            panic!("{deferred:?}")
        };
        *at = phase;
        let before = w.issues[&id].selection.clone();
        assert!(w.apply(&overturned(1)).is_empty());
        assert_eq!(w.issues[&id].stage, Stage::Ready);
        assert_eq!(w.issues[&id].selection, before);
        assert_eq!(begin(&w), expected);
    }
}

fn overturning_a_decision_moves_its_issue_by_its_stage_and_a_repeat_or_unknown_option_changes_nothing()
 {
    let mut clean = arbitrating();
    let mut made = ruling(false);
    let Event::DecisionMade { decision } = &mut made else {
        unreachable!()
    };
    decision.reason = format!("xoxb-{}", "w".repeat(10));
    clean.apply_at(14, &made);
    assert_eq!(
        clean.decisions[&DecisionId(1)].reason,
        crate::redact::EXAMPLES["reason"]
    );
    let mut reverse = overturned(0);
    let Event::DecisionOverturned { reason, .. } = &mut reverse else {
        unreachable!()
    };
    *reason = format!(
        "-----BEGIN {}-----\nWatch\n-----END {}-----",
        "PRIVATE KEY", "PRIVATE KEY"
    );
    clean.apply(&reverse);
    assert_eq!(
        clean.decisions[&DecisionId(1)].overturn_reason,
        "[redacted:private-key]"
    );
    an_overturned_plan_ruling_keeps_waiting_for_an_author();
    let mut w = ruled(true);
    assert_eq!(stage(&w, "1"), Stage::Merging);
    assert_eq!(
        w.apply(&overturned(1)),
        vec![Effect::RequestFix {
            issue: issue("1"),
            points: vec!["the fields are tested elsewhere".into()]
        }]
    );
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 3 });
    assert!(!w.issues[&issue("1")].review_ok);
    assert_eq!(w.decisions[&DecisionId(1)].overturned_to, Some(1));

    let mut w = ruled(false);
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 3 });
    assert_eq!(w.apply(&overturned(0)), vec![]);
    assert_eq!(
        stage(&w, "1"),
        Stage::Fixing { round: 3 },
        "the fix finishes"
    );
    assert_eq!(
        w.apply(&Event::PullRequestReady {
            issue: issue("1"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        }),
        vec![]
    );
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 4 });
    assert_eq!(w.missing().start, vec![], "no reviewer is started");
    assert_eq!(
        w.apply(&Event::ChecksFinished {
            issue: issue("1"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        }),
        vec![Effect::Merge { issue: issue("1") }]
    );
    assert_eq!(stage(&w, "1"), Stage::Merging);

    let mut w = ruled(false);
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 4 });
    assert_eq!(
        w.apply(&overturned(0)),
        vec![Effect::Merge { issue: issue("1") }]
    );

    for approve in [true, false] {
        let mut w = ruled(approve);
        if !approve {
            w.apply(&Event::PullRequestReady {
                issue: issue("1"),
                pull: None,
                pulls: Default::default(),
                replies: Vec::new(),
                tests: None,
            });
            w.apply(&Event::ReviewFinished {
                size: None,
                opened: None,
                took_ms: None,
                issue: issue("1"),
                round: 4,
                verdict: Verdict::Approve,
                failed: None,
                open: None,
            });
            w.apply(&Event::ChecksFinished {
                issue: issue("1"),
                passed: true,
                failing: vec![],
                on_main: Vec::new(),
            });
        }
        w.apply(&Event::Merged {
            snapshot: None,
            commit: None,
            issue: issue("1"),
            repo: None,
        });
        let before = w.issues[&issue("1")].clone();
        assert_eq!(w.apply(&overturned(usize::from(approve))), vec![]);
        let arbiter = |i: &Issue| -> Vec<(crate::model::Outcome, u64)> {
            i.outcomes
                .iter()
                .filter(|c| c.role == Role::Arbiter)
                .map(|c| (c.outcome, c.count))
                .collect()
        };
        assert_eq!(arbiter(&before), [(crate::model::Outcome::Kept, 1)]);
        assert_eq!(
            arbiter(&w.issues[&issue("1")]),
            [(crate::model::Outcome::Overturned, 1)]
        );
        let mut after = w.issues[&issue("1")].clone();
        after.outcomes.clone_from(&before.outcomes);
        assert_eq!(after, before);
        assert_eq!(stage(&w, "1"), Stage::Done);
        assert!(w.decisions[&DecisionId(1)].overturned_to.is_some());
    }

    let mut w = ruled(true);
    w.apply(&overturned(1));
    let after_first = w.clone();
    let again = w.apply(&overturned(1));
    assert_eq!(again, vec![]);
    assert_eq!(w.issues, after_first.issues);
    assert_eq!(w.decisions, after_first.decisions);

    let mut w = working_on_one();
    w.apply(&Event::DecisionMade {
        decision: Decision {
            id: DecisionId(1),
            issue: issue("1"),
            by: AgentId::new("refiner-1"),
            kind: DecisionKind::Choice,
            question: "Which connection?".into(),
            options: vec!["a second connection".into(), "stay legacy".into()],
            chosen: 1,
            reason: "easiest to undo".into(),
            overturned_to: None,
            overturn_reason: String::new(),
            outcome: None,
            ran_as: None,
            cost: None,
            point: None,
        },
    });
    let before = w.issues.clone();
    assert_eq!(w.apply(&overturned(5)), vec![]);
    assert_eq!(w.decisions[&DecisionId(1)].overturned_to, None);
    assert_eq!(w.apply(&overturned(1)), vec![], "the option already chosen");
    assert_eq!(w.apply(&overturned(0)), vec![]);
    assert_eq!(w.decisions[&DecisionId(1)].overturned_to, Some(0));
    assert_eq!(w.issues, before);
}

fn closing_an_issue_frees_its_folder_or_finishes_it_and_the_same_events_give_the_same_state() {
    let mut w = working_on_one();
    let closed = Event::IssueSynced {
        labels: None,
        issue: issue("1"),
        title: "issue 1".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    };
    assert_eq!(
        w.apply(&closed),
        vec![Effect::ReleaseFolder {
            folder: FolderId::new("f1")
        }]
    );
    assert_eq!(stage(&w, "1"), Stage::Done);

    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    assert!(!w.issues[&issue("1")].has_merged);
    let effects = w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue("1"),
        title: "issue 1".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    });
    assert_eq!(
        effects,
        [
            Effect::StopAgent {
                agent: AgentId::new("author-1")
            },
            Effect::ReleaseFolder {
                folder: FolderId::new("f1")
            }
        ]
    );
    assert_eq!(stage(&w, "1"), Stage::Done);
    assert_eq!(w.folders[&FolderId::new("f1")].holder, None);

    let events = [
        group(&["m2", "m1"], 2),
        folder("f1"),
        folder("f2"),
        sync("1", "m1", 1, &[]),
        sync("2", "m2", 2, &["1"]),
        sync("3", "m2", 3, &[]),
        planned("2"),
        planned("3"),
        Event::PullRequestReady {
            issue: issue("3"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
    ];
    assert_eq!(World::replay(&events), World::replay(&events));
}

pub(crate) fn started(agent: &str, role: Role, key: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(issue(key)),
        machine: MachineId::new("morpork"),
        folder: None,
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
        state: crate::model::AgentState::Ended,
        lost: false,
    }
}

/// Ends `agent`, takes the author `missing` asks for in its place, and returns
/// that author's task as it starts.
fn replace_author(w: &mut World, agent: &str, next: &str) -> String {
    w.apply(&ended(agent));
    crate::handover::answer_empty(w);
    assert_eq!(w.missing().start, vec![author("1", "f1")]);
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &issue("1"),
            Some(&FolderId::new("f1")),
        )
        .expect("launch");
    assert_eq!(launch.agent, AgentId::new(next));
    w.apply(&started(next, Role::Author, "1"));
    launch.brief.task
}

/// Runs `temet-work ready` as `agent`, naming `pull` when there is one, with
/// `replies` to the points of a block.
fn run_ready(w: &mut World, agent: &str, pull: Option<&str>, replies: &[&str]) {
    let ready = Command::Ready {
        issue: issue("1"),
        pull: pull.map(Into::into),
        pulls: Default::default(),
        replies: replies.iter().map(ToString::to_string).collect(),
    };
    for event in w.events(Some(&AgentId::new(agent)), &ready).expect("ready") {
        w.apply(&event);
    }
}

/// A world where author-1 works on issue 1 of a project whose code is
/// ankh-morpork/watch, and has said pull request 57 is ready.
fn pull_57_ready() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "fake".into(),
        name: "city/ankh".into(),
        code_host: Some("fake".into()),
        repo: Some("ankh-morpork/watch".into()),
    });
    for event in [
        group(&["m1"], 1),
        folder("f1"),
        sync("1", "m1", 1, &[]),
        planned("1"),
        started("author-1", Role::Author, "1"),
    ] {
        w.apply(&event);
    }
    run_ready(&mut w, "author-1", Some("57"), &[]);
    w
}

/// What an author on issue 1 is told of its pull request 57.
const GIVEN_57: &str = "- ankh (ankh-morpork/watch): pull request 57\n\
                        Push your fixes to that pull request's branch. Do not open another pull \
                        request.\n";

fn an_author_replacing_one_is_given_the_pull_request_to_fix_unless_it_replaced_one_after_a_block() {
    let mut w = pull_57_ready();
    w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: false,
        failing: vec!["tests".into()],
        on_main: Vec::new(),
    });

    let task = replace_author(&mut w, "author-1", "author-2");
    assert!(task.contains(GIVEN_57), "{task}");
    assert!(task.contains("- CI check tests failed\n"), "{task}");
    assert!(!task.contains("open a pull request"), "{task}");
    assert!(
        crate::brief::before_stop(&task).ends_with("run: temet-work ready ankh#1"),
        "the ready line takes no pull request number: {task}"
    );
    run_ready(&mut w, "author-2", None, &[]);
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
    assert_eq!(w.issues[&issue("1")].pulls[&ProjectId::new("ankh")], "57");

    w.apply(&Event::PullConflicts {
        issue: issue("1"),
        repo: Some(ProjectId::new("ankh")),
    });
    let task = replace_author(&mut w, "author-2", "author-3");
    assert!(task.contains(GIVEN_57), "{task}");
    assert!(
        task.contains("merge that branch into your own branch, then push your own branch"),
        "{task}"
    );
    assert!(!task.contains("--force-with-lease"), "{task}");
    assert!(
        crate::brief::before_stop(&task).ends_with("run: temet-work ready ankh#1"),
        "{task}"
    );
    run_ready(&mut w, "author-3", None, &[]);
    assert_eq!(w.issues[&issue("1")].pulls[&ProjectId::new("ankh")], "57");

    let mut w = pull_57_ready();
    w.apply(&verdict(
        1,
        Verdict::Block {
            points: vec!["no test for a stopped clock".into()],
        },
    ));
    let task = replace_author(&mut w, "author-1", "author-2");
    assert!(task.contains(GIVEN_57), "{task}");
    assert!(
        crate::brief::before_stop(&task)
            .ends_with("run: temet-work ready ankh#1 --reply \"<reply to point 1>\""),
        "{task}"
    );
    run_ready(&mut w, "author-2", None, &["tested it"]);
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 2 });
    assert_eq!(w.issues[&issue("1")].pulls[&ProjectId::new("ankh")], "57");
}

fn watch_12() -> IssueId {
    IssueId::new("watch", "12")
}

fn on_watch_12(event: Event) -> Event {
    match event {
        Event::AgentStarted {
            agent,
            group,
            role,
            machine,
            folder,
            secret_digest,
            runtime,
            model,
            session_id,
            ..
        } => Event::AgentStarted {
            fresh: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent,
            group,
            role,
            issue: Some(watch_12()),
            machine,
            folder,
            secret_digest,
            runtime,
            model,
            session_id,
        },
        other => other,
    }
}

/// A world where author-1 works on watch#12, in folder w1 of the project watch,
/// whose code is ankh-morpork/watch.
fn watch_12_working() -> World {
    let mut w = World::default();
    for event in [
        Event::ProjectAdded {
            project: pid("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![pid("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: pid("watch"),
            machine: MachineId::new("morpork"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
        Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "A night shift rota".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        },
        Event::PlanWritten {
            issue: watch_12(),
            plan: Plan::default(),
        },
        on_watch_12(started("author-1", Role::Author, "12")),
    ] {
        w.apply(&event);
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::Working);
    w
}

/// `temet-work ready` on watch#12 as `agent`, naming `pull` when there is one.
fn ready_12(w: &World, agent: &str, pull: Option<&str>) -> Result<Vec<Event>, String> {
    let ready = Command::Ready {
        issue: watch_12(),
        pull: pull.map(Into::into),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    w.events(Some(&AgentId::new(agent)), &ready)
}

fn apply_all(w: &mut World, events: &[Event]) -> Vec<Effect> {
    events.iter().flat_map(|e| w.apply(e)).collect()
}

/// Passes the checks of round `round` of watch#12, then approves it.
fn approve_12(w: &mut World, round: u8) -> Vec<Effect> {
    let mut effects = w.apply(&passed_12());
    effects.extend(w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    }));
    effects
}

/// CI passed on watch#12's change.
fn passed_12() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    }
}

/// Ends `agent` on watch#12 and returns the task of the author started in its
/// place, `next`.
fn next_author_12(w: &mut World, agent: &str, next: &str) -> String {
    w.apply(&ended(agent));
    crate::handover::answer_empty(w);
    let start = Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: watch_12(),
        folder: Some(FolderId::new("w1")),
    };
    assert_eq!(w.missing().start, vec![start]);
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &watch_12(),
            Some(&FolderId::new("w1")),
        )
        .expect("launch");
    assert_eq!(launch.agent, AgentId::new(next));
    w.apply(&on_watch_12(started(next, Role::Author, "12")));
    launch.brief.task
}

/// watch#12 merging pull request 57, on branch watch-12-night-shift, which
/// review approved and whose checks passed.
fn watch_12_merging_57() -> World {
    let mut w = watch_12_working();
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&Event::PullBranch {
        from_fork: false,
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        branch: "watch-12-night-shift".into(),
    });
    let effects = approve_12(&mut w, 1);
    assert!(effects.contains(&Effect::Merge { issue: watch_12() }));
    w
}

fn closed_57() -> Event {
    Event::PullClosed {
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
    }
}

fn a_pull_request_a_person_closed_is_dropped_and_the_next_author_is_asked_for_another() {
    let mut w = watch_12_merging_57();
    w.apply(&closed_57());
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    assert_eq!(
        i.fix,
        [
            "pull request 57 was closed without merging: reopen it if its branch still exists, or \
          open a new one"
        ]
    );
    assert!(i.pulls.is_empty(), "57 is dropped: {:?}", i.pulls);

    let task = next_author_12(&mut w, "author-1", "author-2");
    for line in [
        "- watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift (closed \
         without merging)\n",
        "Pull request 57 was closed without merging: reopen it if its branch still exists, or \
         open a new pull request. If its branch still exists, a new one can start from it: git \
         fetch, then git switch watch-12-night-shift.\n",
        "- pull request 57 was closed without merging: reopen it if its branch still exists, or \
         open a new one\n",
    ] {
        assert!(task.contains(line), "missing {line:?} in:\n{task}");
    }
    for not in [
        "Push your fixes to that pull request's branch",
        "Do not open another pull request",
    ] {
        assert!(!task.contains(not), "{not:?} in:\n{task}");
    }
    assert!(
        crate::brief::before_stop(&task)
            .ends_with("temet-work ready watch#12 <pull request number>"),
        "{task}"
    );

    assert!(
        ready_12(&w, "author-2", None)
            .is_err_and(|e| e.contains("say which pull request: temet-work ready watch#12")),
    );
    let ready = ready_12(&w, "author-2", Some("58")).expect("ready 58");
    apply_all(&mut w, &ready);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert_eq!(i.pulls, [(pid("watch"), "58".to_string())].into());
    assert!(i.closed.is_empty() && i.branches.is_empty(), "{i:?}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let pulls: Vec<&str> = view.issues[0]
        .pulls
        .iter()
        .map(|p| p.number.as_str())
        .collect();
    assert_eq!(pulls, ["58"]);

    let effects = approve_12(&mut w, 1);
    assert!(
        effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);

    w.apply(&Event::PullBranch {
        from_fork: false,
        issue: watch_12(),
        repo: pid("watch"),
        number: "58".into(),
        branch: "watch-12-rota".into(),
    });
    w.apply(&Event::MergeRefused {
        issue: watch_12(),
        reason: "pull request 58 is not mergeable: the base branch moved".into(),
    });
    let task = next_author_12(&mut w, "author-2", "author-3");
    assert!(
        task.contains(
            "- watch (ankh-morpork/watch): pull request 58, branch watch-12-rota\n\
             Check out its branch first: git fetch, then git switch watch-12-rota. Push your fixes \
             to that pull request's branch. Do not open another pull request.\n"
        ),
        "{task}"
    );
    assert!(!task.contains("57"), "{task}");
    assert!(
        crate::brief::before_stop(&task).ends_with("run: temet-work ready watch#12"),
        "{task}"
    );

    let mut w = watch_12_merging_57();
    let effects = w.apply(&closed_57());
    let fixes: Vec<&Vec<String>> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::RequestFix { issue, points } if *issue == watch_12() => Some(points),
            _ => None,
        })
        .collect();
    let [points] = fixes.as_slice() else {
        panic!("{effects:?}");
    };
    let i = &w.issues[&watch_12()];
    let told = crate::brief::fixes(i, &w.repos_of(i), points);
    assert_eq!(
        told,
        "temet-work: Fix these, from the review or the checks:\n\
         - pull request 57 was closed without merging: reopen it if its branch still exists, or \
         open a new one\n\
         Then push and run: temet-work ready watch#12 <pull request number>"
    );
    let mut w = watch_12_merging_57();
    let before = w.issues[&watch_12()].clone();
    w.apply(&Event::PullClosed {
        issue: watch_12(),
        repo: pid("watch"),
        number: "56".into(),
    });
    assert_eq!(w.issues[&watch_12()], before);
}

/// The text the running reviewer of `issue` is sent for review round `round`,
/// as the runner makes it, and the brief of a reviewer newly launched on it.
fn told_a_reviewer(w: &World, issue: &IssueId, round: u8) -> [String; 2] {
    let i = &w.issues[issue];
    let again = crate::brief::next_round(i, round, &w.pulled(i), &[]);
    [again, launched_task(w, Role::Reviewer, issue)]
}

fn launched_task(w: &World, role: Role, issue: &IssueId) -> String {
    w.launch(&GroupId::new("watch"), role, issue, None)
        .expect("launch")
        .brief
        .task
}

fn a_reviewer_of_one_or_several_repositories_is_given_the_replacement_of_a_closed_pull_request() {
    let mut w = watch_12_merging_57();
    w.apply(&closed_57());
    let ready = ready_12(&w, "author-1", Some("58")).expect("ready 58");
    apply_all(&mut w, &ready);
    let effects = w.apply(&passed_12());
    assert!(
        effects.contains(&Effect::StartReview {
            issue: watch_12(),
            round: 1
        }),
        "{effects:?}"
    );

    let listed = "Review the pull request listed here. A pull request not listed is not part of \
                  the change:\n- watch (ankh-morpork/watch): pull request 58\n";
    let [again, brief] = told_a_reviewer(&w, &watch_12(), 1);
    let arbiter = launched_task(&w, Role::Arbiter, &watch_12());
    for text in [again, brief, arbiter] {
        assert!(text.contains(listed), "missing {listed:?} in:\n{text}");
        assert!(!text.contains("57"), "{text}");
    }

    let mut w = merging_two();
    merged(&mut w, "ui");
    w.apply(&Event::PullClosed {
        issue: gld(),
        repo: pid("api"),
        number: "34".into(),
    });
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(gld()),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let ready = Command::Ready {
        issue: gld(),
        pull: None,
        pulls: [(pid("api"), "35".to_string())].into(),
        replies: Vec::new(),
    };
    let ready = w
        .events(Some(&AgentId::new("author-1")), &ready)
        .expect("ready");
    apply_all(&mut w, &ready);
    let Stage::InReview { round } = w.issues[&gld()].stage else {
        panic!("{:?}", w.issues[&gld()].stage);
    };

    let listed = "A pull request not listed is not part of the change:\n\
                  - ui (group/ui): pull request 12 (merged already)\n\
                  - api (group/api): pull request 35\n";
    for text in told_a_reviewer(&w, &gld(), round) {
        assert!(text.contains(listed), "missing {listed:?} in:\n{text}");
        assert!(!text.contains("34"), "{text}");
        assert!(
            text.contains(
                "One marked merged already is on the default branch and is not reviewed again."
            ),
            "{text}"
        );
        assert!(
            !text.contains("temet-work change guild#GLD-12 ui"),
            "{text}"
        );
    }
}

/// What a reviewer of an issue that changes several repositories is told,
/// whatever else its brief or next-round message says.
const READ_EACH_FROM_THE_CODE_HOST: &str = "It changes several repositories. Review every pull request listed here, in this order. \
     `temet-work change guild#GLD-12` prints the change of each one that has not merged, in this \
     order, from the code host; `temet-work change guild#GLD-12 REPO`, with REPO one of the ids \
     listed, prints one of them. One marked merged already is on the default branch and is not \
     reviewed again. Your approve covers every one that has not merged, so approve only when each \
     of them holds.";

fn an_area_reviewer_is_told_to_read_each_pull_request_even_when_one_is_not_on_record() {
    let mut w = two_repos_planned();
    plan_two(&mut w);
    w.apply(&Event::PullRequestReady {
        issue: gld(),
        pull: None,
        pulls: [(pid("ui"), "12".to_string())].into(),
        replies: Vec::new(),
        tests: None,
    });
    let i = &w.issues[&gld()];
    let again = crate::brief::next_round(i, 1, &w.pulled(i), &[]);
    assert!(again.contains(READ_EACH_FROM_THE_CODE_HOST), "{again}");
    assert!(again.contains("REPO: <what is still wrong>"), "{again}");
}

/// GLD-12 in review round 1 with both pull requests on record, its reviewer
/// `reviewer-1` told of the round.
fn reviewing_two() -> World {
    let mut w = two_repos_planned();
    plan_two(&mut w);
    ready_both(&mut w);
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("reviewer-1"),
        group: GroupId::new("watch"),
        role: Role::Reviewer,
        issue: Some(gld()),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    w.apply(&Event::Told {
        issue: gld(),
        upto: 0,
    });
    assert_eq!(w.issues[&gld()].stage, Stage::InReview { round: 1 });
    w
}

fn block_two(w: &mut World, points: &[&str]) -> Result<(), String> {
    let block = Command::Review {
        issue: gld(),
        verdict: Verdict::Block {
            points: points.iter().map(ToString::to_string).collect(),
        },
        failed: Vec::new(),
        open: Vec::new(),
    };
    let events = w.events(Some(&AgentId::new("reviewer-1")), &block)?;
    apply_all(w, &events);
    Ok(())
}

fn a_block_point_naming_a_repository_reaches_the_author_and_a_single_repository_reviewer_is_told_as_before()
 {
    let mut w = reviewing_two();
    block_two(
        &mut w,
        &[
            "api: the clock handler skips leap seconds",
            "both need a changelog line",
            "Note: the guild's own id is no repository",
        ],
    )
    .expect("block");
    let named = "api (group/api): the clock handler skips leap seconds";
    assert_eq!(
        w.issues[&gld()].fix,
        [
            named,
            "both need a changelog line",
            "Note: the guild's own id is no repository"
        ]
    );
    let author = launched_task(&w, Role::Author, &gld());
    assert!(author.contains(named), "{author}");

    let mut w = watch_12_merging_57();
    w.apply(&closed_57());
    let ready = ready_12(&w, "author-1", Some("58")).expect("ready 58");
    apply_all(&mut w, &ready);
    let [again, brief] = told_a_reviewer(&w, &watch_12(), 1);
    for text in [&again, &brief] {
        assert!(
            text.contains(
                "Review the pull request listed here. A pull request not listed is not part of \
                 the change:\n- watch (ankh-morpork/watch): pull request 58\n"
            ),
            "{text}"
        );
        for not in ["`temet-work change", "REPO", "several repositories"] {
            assert!(!text.contains(not), "{not} in:\n{text}");
        }
    }
}

fn each_repositorys_branch_is_kept_named_in_a_conflict_and_its_closed_pull_request_reopened_or_replaced_there()
 {
    let mut w = merging_two();
    let branch = |w: &mut World, repo: &str, number: &str, branch: &str| {
        w.apply(&Event::PullBranch {
            from_fork: false,
            issue: gld(),
            repo: pid(repo),
            number: number.into(),
            branch: branch.into(),
        });
    };
    branch(&mut w, "ui", "12", "gld-12-locks");
    branch(&mut w, "api", "34", "gld-12-keys");
    branch(&mut w, "api", "33", "gld-12-old");
    let i = &w.issues[&gld()];
    assert_eq!(
        i.branches,
        [
            (pid("ui"), "gld-12-locks".to_string()),
            (pid("api"), "gld-12-keys".to_string()),
        ]
        .into()
    );
    branch(&mut w, "api", "34", "gld-12-keys-2");
    assert_eq!(w.issues[&gld()].branches[&pid("api")], "gld-12-keys-2");

    let mut old = serde_json::to_value(&w.issues[&gld()]).expect("serializes");
    let fields = old.as_object_mut().expect("an object");
    fields.remove("branches");
    fields.remove("closed");
    let read: crate::model::Issue = serde_json::from_value(old).expect("reads as before");
    assert!(read.branches.is_empty() && read.closed.is_empty());
    assert_eq!(read.pulls, w.issues[&gld()].pulls);

    let mut w = watch_12_working();
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&Event::PullBranch {
        from_fork: false,
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        branch: "watch-12-night-shift".into(),
    });
    for repo in [Some(pid("watch")), None] {
        let mut w = w.clone();
        w.apply(&Event::PullConflicts {
            issue: watch_12(),
            repo,
        });
        assert_eq!(
            w.issues[&watch_12()].fix,
            [
                "the pull request conflicts with the branch it merges into: merge that branch \
                 into watch-12-night-shift, then push watch-12-night-shift"
            ]
        );
    }

    let mut w = merging_two();
    for (repo, number) in [("ui", "12"), ("api", "34")] {
        w.apply(&Event::PullBranch {
            from_fork: false,
            issue: gld(),
            repo: pid(repo),
            number: number.into(),
            branch: "gld-12-locks".into(),
        });
    }
    merged(&mut w, "ui");
    w.apply(&Event::PullClosed {
        issue: gld(),
        repo: pid("api"),
        number: "34".into(),
    });
    let i = &w.issues[&gld()];
    assert!(matches!(i.stage, Stage::Fixing { .. }));
    assert_eq!(
        i.pulls,
        [(pid("ui"), "12".to_string())].into(),
        "only api dropped"
    );
    assert!(i.merged.contains(&pid("ui")), "ui stays merged");
    assert_eq!(
        i.fix,
        [
            "ui is merged; pull request 34 in api was closed without merging: reopen it if its \
             branch still exists, or open a new one there"
        ]
    );

    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(gld()),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    let task = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &gld(),
            Some(&FolderId::new("ui-1")),
        )
        .expect("launch")
        .brief
        .task;
    assert!(
        task.contains(
            "- ui (group/ui): pull request 12, branch gld-12-locks (merged already)\n\
             - api (group/api): pull request 34, branch gld-12-locks (closed without merging)\n\
             Do not open another pull request in ui.\n\
             Pull request 34 in api was closed without merging: reopen it if its branch still \
             exists, or open a new pull request in api. If its branch still exists, a new one can \
             start from it: in the folder of api, git fetch, then git switch gld-12-locks.\n"
        ),
        "{task}"
    );
    assert!(!task.contains("Push your fixes"), "{task}");
    assert!(
        crate::brief::before_stop(&task)
            .ends_with("run: temet-work ready guild#GLD-12 api=<pull request number>"),
        "{task}"
    );

    let ready = |pulls: &[(&str, &str)]| Command::Ready {
        issue: gld(),
        pull: None,
        pulls: pulls.iter().map(|(r, n)| (pid(r), n.to_string())).collect(),
        replies: Vec::new(),
    };
    let author = AgentId::new("author-1");
    for refused in [ready(&[]), ready(&[("ui", "12")])] {
        assert!(
            w.events(Some(&author), &refused)
                .is_err_and(|e| e.contains("temet-work ready guild#GLD-12 api=<number>")),
        );
    }
    let events = w
        .events(Some(&author), &ready(&[("api", "35")]))
        .expect("ready");
    apply_all(&mut w, &events);
    let effects = w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    assert!(effects.is_empty(), "{effects:?}");
    let effects = w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(effects, vec![Effect::Merge { issue: gld() }]);
    let i = &w.issues[&gld()];
    assert_eq!(i.stage, Stage::Merging, "api is not skipped");
    assert_eq!(i.pulls[&pid("api")], "35");
    assert!(i.merged.contains(&pid("ui")) && !i.merged.contains(&pid("api")));
    let effects = merged(&mut w, "api");
    assert!(
        effects.contains(&Effect::Close { issue: gld() }),
        "{effects:?}"
    );
    assert_eq!(w.issues[&gld()].stage, Stage::Done);
}

/// What the author of watch#12 is told when a person closed pull request 57.
const CLOSED_57: &str = "pull request 57 was closed without merging: reopen it if its branch \
                         still exists, or open a new one";

/// watch#12 in review round 1 with pull request 57, on branch
/// watch-12-night-shift, while CI runs on it and no reviewer has started.
fn watch_12_ci_running_57() -> World {
    let mut w = watch_12_working();
    let ready = ready_12(&w, "author-1", Some("57")).expect("ready 57");
    apply_all(&mut w, &ready);
    w.apply(&Event::PullBranch {
        from_fork: false,
        issue: watch_12(),
        repo: pid("watch"),
        number: "57".into(),
        branch: "watch-12-night-shift".into(),
    });
    w
}

/// watch#12 in review round 1 with pull request 57, on branch
/// watch-12-night-shift, its CI passed and its reviewer-1 running, told of the
/// round.
fn watch_12_reviewing_57() -> World {
    let mut w = watch_12_ci_running_57();
    w.apply(&passed_12());
    w.apply(&on_watch_12(started("reviewer-1", Role::Reviewer, "12")));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert!(i.told);
    w
}

/// Pull request 57, with its branch, as the closed one on record.
fn closed_57_on_record() -> BTreeMap<ProjectId, crate::model::ClosedPull> {
    [(
        pid("watch"),
        crate::model::ClosedPull {
            number: "57".into(),
            branch: Some("watch-12-night-shift".into()),
        },
    )]
    .into()
}

fn fix_12(points: &[&str]) -> Effect {
    Effect::RequestFix {
        issue: watch_12(),
        points: points.iter().map(ToString::to_string).collect(),
    }
}

/// The review's verdict on watch#12: a block with no points.
fn block_12(round: u8) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round,
        verdict: Verdict::Block { points: vec![] },
        failed: None,
        open: None,
    }
}

fn failed_rust_12() -> Event {
    Event::ChecksFinished {
        issue: watch_12(),
        passed: false,
        failing: vec!["rust".into()],
        on_main: Vec::new(),
    }
}

/// The task of a `role` started on watch#12 now, and the text of `temet-work
/// issue watch#12`, which the task sends the agent to. With one pull request the
/// brief lists it with its number.
fn reader_of_12(w: &World, role: Role) -> (String, String) {
    let task = w
        .launch(&GroupId::new("watch"), role, &watch_12(), None)
        .expect("launch")
        .brief
        .task;
    let text = crate::text::issue(w, &watch_12(), &Err("not read here".into())).expect("text");
    (task, text)
}

/// Whether a reader started now is sent to 58 and never hears of 57.
fn sent_to_58(w: &World, role: Role) {
    let (task, text) = reader_of_12(w, role);
    assert!(task.contains("temet-work issue watch#12"), "{task}");
    assert!(!task.contains("57"), "{task}");
    assert!(text.contains("Pull request: watch #58\n"), "{text}");
    assert!(!text.contains("57"), "{text}");
}

fn a_pull_request_closed_in_review_or_with_the_arbiter_goes_back_to_its_author_and_while_fixing_keeps_the_stage()
 {
    let mut w = watch_12_reviewing_57();
    let before = w.issues[&watch_12()].clone();
    let other = Event::PullClosed {
        issue: watch_12(),
        repo: pid("watch"),
        number: "56".into(),
    };
    assert_eq!(w.apply(&other), vec![]);
    assert_eq!(w.issues[&watch_12()], before);

    let effects = w.apply(&closed_57());
    assert_eq!(effects, vec![stop("reviewer-1"), fix_12(&[CLOSED_57])]);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    assert_eq!(i.round, 1);
    assert!(i.fix_keeps_round, "no review round is used up");
    assert_eq!(i.fix, [CLOSED_57]);
    assert!(i.pulls.is_empty() && i.branches.is_empty(), "{i:?}");
    assert_eq!(i.closed, closed_57_on_record());

    let mut w = watch_12_reviewing_57();
    for round in 1..=3 {
        w.apply(&block_12(round));
        if round < 3 {
            let ready = ready_12(&w, "author-1", None).expect("ready");
            apply_all(&mut w, &ready);
        }
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 3 });
    w.apply(&on_watch_12(started("arbiter-1", Role::Arbiter, "12")));

    let effects = w.apply(&closed_57());
    assert_eq!(
        effects,
        vec![stop("reviewer-1"), stop("arbiter-1"), fix_12(&[CLOSED_57])]
    );
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 3 }, "the round is kept");
    assert_eq!(i.fix, [CLOSED_57]);
    assert!(i.pulls.is_empty());
    assert_eq!(i.closed, closed_57_on_record());

    w.apply(&ended("reviewer-1"));
    w.apply(&ended("arbiter-1"));
    let ready = ready_12(&w, "author-1", Some("58")).expect("ready 58");
    apply_all(&mut w, &ready);
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 3 });
    let effects = w.apply(&block_12(3));
    assert!(starts_an_arbiter(&effects), "{effects:?}");
    sent_to_58(&w, Role::Arbiter);

    for (back, keeps) in [(failed_rust_12(), true), (block_12(1), false)] {
        let mut w = watch_12_reviewing_57();
        w.apply(&back);
        w.apply(&Event::Told {
            issue: watch_12(),
            upto: 0,
        });
        let had = w.issues[&watch_12()].fix.clone();
        assert_eq!(w.issues[&watch_12()].fix_keeps_round, keeps);

        let effects = w.apply(&closed_57());
        let mut points: Vec<&str> = had.iter().map(String::as_str).collect();
        points.push(CLOSED_57);
        assert_eq!(effects, vec![stop("reviewer-1"), fix_12(&points)]);
        let i = &w.issues[&watch_12()];
        assert_eq!(i.stage, Stage::Fixing { round: 1 });
        assert_eq!(i.round, 1);
        assert_eq!(i.fix_keeps_round, keeps);
        assert_eq!(i.fix, points);
        assert!(!i.told, "the author hears every point again");
        assert!(i.pulls.is_empty());
        assert_eq!(i.closed, closed_57_on_record());
    }
}

/// watch#12 back with its author in round 3 with pull request 57, on an
/// arbiter's fix ruling that a person has overturned.
fn watch_12_overturned_on_57() -> World {
    let mut w = watch_12_reviewing_57();
    for round in 1..=3 {
        w.apply(&block_12(round));
        if round < 3 {
            let ready = ready_12(&w, "author-1", None).expect("ready");
            apply_all(&mut w, &ready);
            w.apply(&passed_12());
        }
    }
    let mut sent_back = ruling(false);
    if let Event::DecisionMade { decision } = &mut sent_back {
        decision.issue = watch_12();
    }
    w.apply(&sent_back);
    w.apply(&overturned(0));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 3 });
    assert!(i.review_waived);
    w
}

/// That a ready naming `pull` on watch#12 asks for a review once CI has
/// passed on it.
fn ready_asks_for_a_review(w: &mut World, pull: &str) {
    let ready = ready_12(w, "author-1", Some(pull)).expect("ready");
    apply_all(w, &ready);
    let i = &w.issues[&watch_12()];
    let Stage::InReview { round } = i.stage else {
        panic!("{i:?}");
    };
    assert!(!i.review_ok && !i.review_waived, "{i:?}");
    let effects = w.apply(&passed_12());
    let start = Effect::StartReview {
        issue: watch_12(),
        round,
    };
    assert!(effects.contains(&start), "{effects:?}");
    assert!(
        !effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
}

fn a_closed_or_replaced_pull_request_ends_a_persons_review_waiver_and_its_stopped_reviewer_uses_no_start()
 {
    let fixing = watch_12_overturned_on_57();
    let mut in_review = fixing.clone();
    let ready = ready_12(&in_review, "author-1", None).expect("ready");
    apply_all(&mut in_review, &ready);
    assert_eq!(
        in_review.issues[&watch_12()].stage,
        Stage::InReview { round: 4 }
    );
    let mut merging = in_review.clone();
    merging.apply(&Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(merging.issues[&watch_12()].stage, Stage::Merging);

    for mut held in [fixing, in_review, merging] {
        held.apply(&Event::PullClosed {
            issue: watch_12(),
            repo: pid("watch"),
            number: "56".into(),
        });
        assert!(held.issues[&watch_12()].review_waived);

        held.apply(&closed_57());
        let i = &held.issues[&watch_12()];
        assert!(!i.review_ok && !i.review_waived, "{i:?}");
        for pull in ["58", "57"] {
            ready_asks_for_a_review(&mut held.clone(), pull);
        }
    }

    ready_asks_for_a_review(&mut watch_12_overturned_on_57(), "58");

    for pull in [Some("57"), None] {
        let mut w = watch_12_overturned_on_57();
        let ready = ready_12(&w, "author-1", pull).expect("ready");
        assert_eq!(apply_all(&mut w, &ready), vec![], "{pull:?}");
        assert!(w.issues[&watch_12()].review_waived, "{pull:?}");
        let effects = w.apply(&Event::ChecksFinished {
            issue: watch_12(),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        });
        assert_eq!(
            effects,
            vec![Effect::Merge { issue: watch_12() }],
            "{pull:?}"
        );
    }

    let one_start = |w: &mut World| {
        w.apply(&Event::SettingSet {
            scope: crate::settings::Scope::Global,
            role: Some(Role::Reviewer),
            key: "starts".into(),
            value: crate::settings::Value::Number(1),
            by: "person".into(),
        });
    };
    let mut w = watch_12_reviewing_57();
    one_start(&mut w);
    w.apply(&ended("reviewer-1"));
    assert_eq!(w.missing().start, vec![]);
    assert_eq!(w.missing().given_up.len(), 1);

    let in_review = |_: &mut World| {};
    let with_the_arbiter = |w: &mut World| {
        for round in 1..=3 {
            w.apply(&block_12(round));
            if round < 3 {
                let ready = ready_12(w, "author-1", None).expect("ready");
                apply_all(w, &ready);
                w.apply(&passed_12());
            }
        }
        assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 3 });
    };
    let fixing = |w: &mut World| {
        w.apply(&block_12(1));
        let ready = ready_12(w, "author-1", None).expect("ready");
        apply_all(w, &ready);
        w.apply(&failed_rust_12());
        assert_eq!(w.issues[&watch_12()].stage, Stage::Fixing { round: 2 });
    };
    let merging = |w: &mut World| {
        approve_12(w, 1);
        assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
    };
    let stages: [&dyn Fn(&mut World); 4] = [&in_review, &with_the_arbiter, &fixing, &merging];
    for to in stages {
        let mut w = watch_12_reviewing_57();
        one_start(&mut w);
        to(&mut w);
        let (stage, round) = (w.issues[&watch_12()].stage, w.issues[&watch_12()].round);
        w.apply(&on_watch_12(started("arbiter-1", Role::Arbiter, "12")));
        let effects = w.apply(&closed_57());
        for agent in ["reviewer-1", "arbiter-1"] {
            assert!(
                effects.contains(&stop(agent)),
                "{agent} in {stage:?}: {effects:?}"
            );
        }
        w.apply(&ended("reviewer-1"));
        w.apply(&ended("arbiter-1"));

        let ready = ready_12(&w, "author-1", Some("58")).expect("ready 58");
        apply_all(&mut w, &ready);
        assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round });
        assert_eq!(w.missing().start, vec![], "{stage:?}: CI runs on 58");
        w.apply(&passed_12());
        let missing = w.missing();
        assert_eq!(missing.given_up, Vec::<String>::new(), "{stage:?}");
        assert_eq!(
            missing.start,
            vec![Effect::StartReview {
                issue: watch_12(),
                round,
            }],
            "{stage:?}"
        );
        sent_to_58(&w, Role::Reviewer);
    }
}

fn a_pull_request_closed_after_ci_failed_is_dropped_and_a_missing_agent_is_started_until_three_have_ended()
 {
    let mut w = watch_12_ci_running_57();
    w.apply(&failed_rust_12());
    assert_eq!(w.issues[&watch_12()].stage, Stage::Fixing { round: 1 });
    let ready = ready_12(&w, "author-1", None).expect("57 is on record");
    apply_all(&mut w, &ready);
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });

    let effects = w.apply(&closed_57());
    let fixes: Vec<&Vec<String>> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::RequestFix { points, .. } => Some(points),
            _ => None,
        })
        .collect();
    assert_eq!(
        fixes,
        [&vec![CLOSED_57.to_string()]],
        "not the failed check"
    );
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    let told = crate::brief::fixes(i, &w.repos_of(i), fixes[0]);
    assert!(
        told.ends_with("temet-work ready watch#12 <pull request number>"),
        "{told}"
    );
    assert!(
        ready_12(&w, "author-1", None)
            .is_err_and(|e| e.contains("say which pull request: temet-work ready watch#12")),
    );

    let ready = ready_12(&w, "author-1", Some("58")).expect("ready 58");
    apply_all(&mut w, &ready);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert_eq!(i.pulls, [(pid("watch"), "58".to_string())].into());
    assert!(i.closed.is_empty(), "{:?}", i.closed);
    let effects = approve_12(&mut w, 1);
    assert!(
        effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);

    let (mut w, _) = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[])]);
    assert_eq!(
        w.missing().start,
        vec![refiner("1")],
        "decided on, never started"
    );
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    assert_eq!(w.missing(), crate::world::Missing::default());
    for n in 1..=3 {
        w.apply(&ended(&format!("refiner-{n}")));
        if n < 3 {
            assert_eq!(w.missing().start, vec![refiner("1")]);
            w.apply(&started(&format!("refiner-{}", n + 1), Role::Refiner, "1"));
        }
    }
    let gave_up = w.missing();
    assert_eq!(gave_up.start, vec![]);
    assert_eq!(
        gave_up.given_up,
        ["ankh#1: 3 refiners ended before it moved on; no more are started"]
    );
}

/// Which ends of an issue's agents count toward its `starts` limit.
mod lost_to_a_shell {
    use super::*;

    /// An end of `agent` whose program was lost.
    fn lost(agent: &str) -> Event {
        Event::AgentChanged {
            agent: AgentId::new(agent),
            state: crate::model::AgentState::Ended,
            lost: true,
        }
    }

    /// A world whose issue 1 was worked on by author-1, after each of `ends` in
    /// turn has ended the running author and, except after the last, the next
    /// one `missing` asks for has started.
    fn authors_ending(ends: &[fn(&str) -> Event]) -> World {
        let mut w = working_on_one();
        w.apply(&started("author-1", Role::Author, "1"));
        for (n, end) in (1..).zip(ends) {
            if n > 1 {
                assert_eq!(w.missing().start, vec![author("1", "f1")]);
                w.apply(&started(&format!("author-{n}"), Role::Author, "1"));
            }
            let agent = AgentId::new(format!("author-{n}"));
            assert!(w.waiting_on(&w.agents[&agent]), "{agent}");
            w.apply(&end(&agent.0));
        }
        w
    }

    /// What `missing` says once three authors of issue 1 have given up on it.
    const THREE_AUTHORS: &str = "ankh#1: 3 authors ended before it moved on; no more are started";

    #[test]
    fn agent_start_limits_distinguish_lost_shells_and_unstarted_terminals() {
        only_authors_not_lost_to_a_shell_use_up_the_starts();
        a_terminal_that_never_started_counts_toward_neither_limit_and_one_after_an_end_changes_nothing();
        the_lost_limit_is_three_times_the_roles_starts_and_counts_only_losses_before_the_issue_moved_on();
    }

    fn only_authors_not_lost_to_a_shell_use_up_the_starts() {
        let w = authors_ending(&[lost, lost, lost]);
        for n in 1..=3 {
            let a = &w.agents[&AgentId::new(format!("author-{n}"))];
            assert_eq!(a.state, crate::model::AgentState::Ended);
            assert!(!a.ended_waited_on, "{}", a.id);
        }
        let missing = w.missing();
        assert_eq!(missing.start, vec![author("1", "f1")]);
        assert_eq!(missing.given_up, Vec::<String>::new());

        let missing = authors_ending(&[ended, ended, ended]).missing();
        assert_eq!(missing.start, vec![]);
        assert_eq!(missing.given_up, [THREE_AUTHORS]);

        let missing = authors_ending(&[lost, ended, lost, ended]).missing();
        assert_eq!(missing.start, vec![author("1", "f1")], "a fifth");
        assert_eq!(missing.given_up, Vec::<String>::new());

        let missing = authors_ending(&[lost, ended, lost, ended, ended]).missing();
        assert_eq!(missing.start, vec![]);
        assert_eq!(missing.given_up, [THREE_AUTHORS]);
    }

    /// The end of `agent` whose terminal never started.
    fn not_started(agent: &str) -> Event {
        Event::AgentNotStarted {
            agent: AgentId::new(agent),
            why: "the runner could not be reached".into(),
        }
    }

    fn a_terminal_that_never_started_counts_toward_neither_limit_and_one_after_an_end_changes_nothing()
     {
        let ends = [not_started as fn(&str) -> Event; 9];
        let w = authors_ending(&ends);
        for n in 1..=9 {
            let a = &w.agents[&AgentId::new(format!("author-{n}"))];
            assert_eq!(a.state, crate::model::AgentState::Ended, "{}", a.id);
            assert!(!a.ended_waited_on && !a.lost_waited_on, "{}", a.id);
        }
        let missing = w.missing();
        assert_eq!(
            missing.start,
            vec![author("1", "f1")],
            "a tenth, in its folder"
        );
        assert_eq!(missing.given_up, Vec::<String>::new());

        let missing = authors_ending(&[not_started, ended, lost, not_started, ended]).missing();
        assert_eq!(missing.start, vec![author("1", "f1")], "two ended: a sixth");
        let missing =
            authors_ending(&[not_started, ended, not_started, ended, not_started, ended]).missing();
        assert_eq!(missing.start, vec![]);
        assert_eq!(missing.given_up, [THREE_AUTHORS]);

        let mut w = working_on_one();
        w.apply(&started("author-1", Role::Author, "1"));
        w.apply(&ended("author-1"));
        let before = w.agents[&AgentId::new("author-1")].clone();
        assert!(before.ended_waited_on);
        w.apply(&not_started("author-1"));
        assert_eq!(w.agents[&AgentId::new("author-1")], before);
        w.apply(&not_started("author-9"));
        assert!(!w.agents.contains_key(&AgentId::new("author-9")));
    }

    /// What `missing` says once the programs of `n` authors of issue 1 were
    /// lost while it waited on them.
    fn lost_authors(n: u32) -> String {
        format!(
            "ankh#1: the programs of {n} authors were lost before it moved on; no more are started"
        )
    }

    /// Starts an author on issue 1 and loses its program, `ends` times, as
    /// when an out-of-memory kill ends every run at the same point. After each
    /// end it returns what `missing` says, in order.
    fn lost_one_at_a_time(w: &mut World, ends: u32) -> Vec<Missing> {
        (1..=ends)
            .map(|n| {
                let agent = format!("author-{n}");
                w.apply(&started(&agent, Role::Author, "1"));
                assert!(w.waiting_on(&w.agents[&AgentId::new(&agent)]), "{agent}");
                w.apply(&lost(&agent));
                w.missing()
            })
            .collect()
    }

    fn the_lost_limit_is_three_times_the_roles_starts_and_counts_only_losses_before_the_issue_moved_on()
     {
        let mut w = working_on_one();
        let after = lost_one_at_a_time(&mut w, 9);
        for n in [3, 8] {
            let missing = &after[n - 1];
            assert_eq!(missing.start, vec![author("1", "f1")], "after {n} lost");
            assert_eq!(missing.given_up, Vec::<String>::new(), "after {n} lost");
        }
        let missing = &after[8];
        assert_eq!(missing.start, vec![], "after 9 lost");
        assert_eq!(missing.given_up, [lost_authors(9)]);
        assert!(
            w.agents.values().all(|a| !a.ended_waited_on),
            "none used up a start"
        );

        let mut w = working_on_one();
        w.apply(&Event::SettingSet {
            scope: Scope::Task(issue("1")),
            role: Some(Role::Author),
            key: "starts".into(),
            value: Value::Number(2),
            by: "person".into(),
        });
        let after = lost_one_at_a_time(&mut w, 6);
        let missing = &after[4];
        assert_eq!(missing.start, vec![author("1", "f1")], "after 5 lost");
        assert_eq!(missing.given_up, Vec::<String>::new(), "after 5 lost");
        let missing = &after[5];
        assert_eq!(missing.start, vec![], "after 6 lost");
        assert_eq!(missing.given_up, [lost_authors(6)]);

        let mut w = working_on_one();
        for n in 1..=9 {
            w.apply(&started(&format!("author-{n}"), Role::Author, "1"));
        }
        w.apply(&Event::PullRequestReady {
            issue: issue("1"),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
        for n in 1..=9 {
            w.apply(&lost(&format!("author-{n}")));
        }
        assert!(w.agents.values().all(|a| !a.lost_waited_on));
        w.apply(&started("reviewer-1", Role::Reviewer, "1"));
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("1"),
            round: 1,
            verdict: Verdict::Block {
                points: vec!["no test for a stopped clock".into()],
            },
            failed: None,
            open: None,
        });
        assert!(matches!(stage(&w, "1"), Stage::Fixing { .. }));
        let missing = w.missing();
        assert_eq!(missing.given_up, Vec::<String>::new());
        assert_eq!(missing.start, vec![author("1", "f1")]);
    }
}

fn the_newest_agent_hears_a_closed_issue_frees_its_folder_once_its_agents_end_and_a_moved_folder_is_updated()
 {
    let mut w = working_on_one();
    w.apply(&started("author-9", Role::Author, "1"));
    w.apply(&started("author-10", Role::Author, "1"));
    let running = w.running(&issue("1"), Role::Author).expect("an author");
    assert_eq!(
        running.id,
        AgentId::new("author-10"),
        "not the one that sorts last"
    );

    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    w.apply(&sync("2", "m1", 2, &[]));
    w.apply(&planned("2"));
    assert_eq!(stage(&w, "2"), Stage::Ready, "waiting for a folder");
    let close = Event::IssueSynced {
        labels: None,
        issue: issue("1"),
        title: "issue 1".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    };
    let effects = w.apply(&close);
    assert_eq!(
        &effects[..2],
        [
            Effect::StopAgent {
                agent: AgentId::new("author-1")
            },
            Effect::ReleaseFolder {
                folder: FolderId::new("f1")
            }
        ]
    );
    assert_eq!(effects.len(), 2, "{effects:?}");
    assert_eq!(stage(&w, "2"), Stage::Ready, "author-1 may still change f1");
    assert_eq!(
        w.apply(&ended("author-1")),
        [author("2", "f1")],
        "then the next issue takes the folder"
    );

    let mut w = World::default();
    w.apply(&folder("f1"));
    w.apply(&Event::FolderAdded {
        folder: FolderId::new("f1"),
        project: ProjectId::new("klatch"),
        machine: MachineId::new("morpork"),
        path: "/srv/klatch".into(),
        kind: Default::default(),
    });
    assert_eq!(
        w.folders[&FolderId::new("f1")].project,
        ProjectId::new("klatch")
    );
}

fn an_author_hears_its_fixes_until_it_has_a_new_one_in_its_brief_and_a_reopened_issue_is_worked_again()
 {
    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    let points = vec!["no test for a stopped clock".to_string()];
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round: 1,
        verdict: Verdict::Block {
            points: points.clone(),
        },
        failed: None,
        open: None,
    });
    let fix = Effect::RequestFix {
        issue: issue("1"),
        points,
    };
    assert_eq!(
        w.missing().start,
        vec![fix.clone()],
        "after a restart the fix is sent again"
    );
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    assert_eq!(w.missing().start, vec![], "heard it");

    let mut w = working_on_one();
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round: 1,
        verdict: Verdict::Block {
            points: vec!["no test for a stopped clock".into()],
        },
        failed: None,
        open: None,
    });
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &issue("1"),
            Some(&FolderId::new("f1")),
        )
        .expect("launch");
    assert!(
        launch.brief.task.contains("- no test for a stopped clock"),
        "{}",
        launch.brief.task
    );
    w.apply(&started("author-1", Role::Author, "1"));
    assert!(w.issues[&issue("1")].told, "starting it told it");

    let reopen = |closed| Event::IssueSynced {
        labels: None,
        issue: issue("1"),
        title: "issue 1".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed,
    };
    let (mut w, _) = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[]), reopen(true)]);
    assert_eq!(stage(&w, "1"), Stage::Done);
    w.apply(&reopen(false));
    assert_eq!(stage(&w, "1"), Stage::Refining, "reopened, and taken again");

    let mut w = working_on_one();
    if let Some(i) = w.issues.get_mut(&issue("1")) {
        i.stage = Stage::Merging;
    }
    w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: issue("1"),
        repo: None,
    });
    w.apply(&reopen(false));
    assert_eq!(
        stage(&w, "1"),
        Stage::Done,
        "the loop closed it; its close is retried instead"
    );
}

/// World `working_on_one` with issue 1's pull request 57 in review round 1,
/// its CI running and no reviewer started.
fn ci_running() -> World {
    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w
}

/// World `ci_running` once CI has passed, with reviewer-1 started on round 1.
fn in_review() -> World {
    let mut w = ci_running();
    w.apply(&checks(true));
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    w
}

fn a_ci_failure_refused_merge_or_conflict_keeps_the_review_round_and_a_conflict_fix_names_rules_push_and_ready()
 {
    let mut w = ci_running();
    w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: false,
        failing: vec!["tests".into()],
        on_main: Vec::new(),
    });
    assert_eq!(w.issues[&issue("1")].fix, ["CI check tests failed"]);
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    assert_eq!(
        stage(&w, "1"),
        Stage::InReview { round: 1 },
        "still round 1"
    );
    w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    assert_eq!(stage(&w, "1"), Stage::Merging);
    w.apply(&Event::MergeRefused {
        issue: issue("1"),
        reason: "it conflicts with main".into(),
    });
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 1 });
    assert_eq!(
        w.issues[&issue("1")].fix,
        ["the pull request cannot merge: it conflicts with main"]
    );

    let mut w = in_review();
    w.apply(&Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    });
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 1 });
    assert_eq!(
        w.issues[&issue("1")].fix,
        [
            "the pull request conflicts with the branch it merges into: merge that branch into \
             your own branch, then push your own branch"
        ]
    );
    let mut w = in_review();
    w.issues.get_mut(&issue("1")).expect("issue").stage = Stage::Arbitration { round: 2 };
    w.apply(&Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    });
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 2 });
    let mut w = in_review();
    w.issues.get_mut(&issue("1")).expect("issue").stage = Stage::Merging;
    w.apply(&Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    });
    assert_eq!(stage(&w, "1"), Stage::Merging);

    let mut w = in_review();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "fake".into(),
        name: "city/ankh".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: ProjectId::new("ankh"),
        commit: "5eed1e55b0a710".into(),
        text: None,
        briefs: [(
            crate::flow::FILE.to_string(),
            "[[stage]]\nname = \"build\"\ncheckout = \"worktree\"\nbrief = \"When a pull request \
             conflicts with the branch it merges into, rebase onto that branch, then push your \
             branch with `git push --force-with-lease`.\"\n[[stage]]\nname = \"review\"\n\
             reviewers = [\"vimes\"]\n"
                .to_string(),
        )]
        .into(),
    });
    let effects = w.apply(&Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    });
    let [Effect::RequestFix { points, .. }] = effects.as_slice() else {
        panic!("{effects:?}");
    };
    let i = &w.issues[&issue("1")];
    let told = crate::brief::fixes(i, &w.repos_of(i), points);
    let steps = [
        "bring your own branch up to date with that branch as ankh's own rules in your brief say",
        "and push it",
        "temet-work ready ankh#1",
    ];
    let at: Vec<usize> = steps
        .iter()
        .map(|s| told.find(s).unwrap_or_else(|| panic!("no {s:?} in {told}")))
        .collect();
    assert!(at.is_sorted(), "{told}");
    w.apply(&ended("author-1"));
    let brief = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &issue("1"),
            Some(&FolderId::new("f1")),
        )
        .expect("launch")
        .brief
        .task;
    assert!(
        brief.contains(
            "ankh's own instructions:\nWhen a pull request \
             conflicts with the branch it merges into, rebase onto that branch, then push your \
             branch with `git push --force-with-lease`."
        ),
        "{brief}"
    );
}

/// The review's verdict on issue 1.
fn verdict(round: u8, verdict: Verdict) -> Event {
    Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round,
        verdict,
        failed: None,
        open: None,
    }
}

fn checks(passed: bool) -> Event {
    Event::ChecksFinished {
        issue: issue("1"),
        passed,
        failing: vec![],
        on_main: Vec::new(),
    }
}

fn waited_on(w: &World, agent: &str) -> bool {
    w.waiting_on(&w.agents[&AgentId::new(agent)])
}

fn an_approving_reviewer_is_not_waited_on_replaced_or_told_again() {
    let mut w = in_review();
    assert!(waited_on(&w, "reviewer-1"), "before its verdict");
    assert_eq!(
        w.apply(&verdict(1, Verdict::Approve)),
        vec![Effect::Merge { issue: issue("1") }]
    );
    assert!(!waited_on(&w, "reviewer-1"));

    let mut w = in_review();
    w.apply(&verdict(1, Verdict::Approve));
    w.apply(&ended("reviewer-1"));
    assert_eq!(
        w.missing().start,
        vec![Effect::Merge { issue: issue("1") }],
        "only the merge is asked for again"
    );

    let mut w = in_review();
    w.apply(&verdict(
        1,
        Verdict::Block {
            points: vec!["no test for a stopped clock".into()],
        },
    ));
    w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&verdict(2, Verdict::Approve));
    assert!(!w.issues[&issue("1")].told);
    assert_eq!(w.missing().start, vec![]);
}

fn the_next_round_waits_on_its_reviewer_and_a_repeated_round_1_is_sent_again_unless_approved() {
    let mut w = in_review();
    w.apply(&block(1));
    w.apply(&pull_ready());
    let red = w.apply(&checks(false));
    assert!(
        !red.iter().any(|e| matches!(e, Effect::StartReview { .. })),
        "{red:?}"
    );
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 2 });
    assert_eq!(w.apply(&pull_ready()), vec![], "the reviewer waits for CI");
    assert!(!waited_on(&w, "reviewer-1"));
    let next = Effect::StartReview {
        issue: issue("1"),
        round: 2,
    };
    assert_eq!(
        w.apply(&checks(true)),
        vec![next.clone()],
        "the reviewer hears it"
    );
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    assert!(waited_on(&w, "reviewer-1"));
    w.apply(&ended("reviewer-1"));
    assert_eq!(w.missing().start, vec![next]);

    let approved = || verdict(1, Verdict::Approve);
    let conflict = || Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    };
    let refused = Event::MergeRefused {
        issue: issue("1"),
        reason: "it conflicts with main".into(),
    };
    let paths = [
        ("still reviewing, then a conflict", vec![conflict()]),
        (
            "a conflict, then red CI on its fix",
            vec![conflict(), pull_ready(), checks(false)],
        ),
        (
            "approved, then the merge refused",
            vec![approved(), refused],
        ),
    ];
    let reviewer = AgentId::new("reviewer-1");
    let approve = Command::Review {
        issue: issue("1"),
        verdict: Verdict::Approve,
        failed: Vec::new(),
        open: Vec::new(),
    };
    for (path, events) in paths {
        let mut w = in_review();
        for event in &events {
            w.apply(event);
        }
        w.apply(&pull_ready());
        assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 }, "{path}");
        assert!(!w.issues[&issue("1")].told, "{path}");
        let running = w.running(&issue("1"), Role::Reviewer).map(|a| &a.id);
        assert_eq!(running, Some(&reviewer), "{path}");
        assert_eq!(w.missing().start, vec![], "{path}: not told while CI runs");
        w.apply(&checks(true));
        let again = Effect::StartReview {
            issue: issue("1"),
            round: 1,
        };
        assert_eq!(w.missing().start, vec![again], "{path}");
        let early = w.check(Some(&reviewer), &approve);
        assert!(
            early
                .as_ref()
                .is_err_and(|e| e.contains("started after your review began")),
            "{path}: {early:?}"
        );

        w.apply(&Event::Told {
            issue: issue("1"),
            upto: 0,
        });
        assert!(waited_on(&w, "reviewer-1"), "{path}");
        assert_eq!(w.missing().start, vec![], "{path}: not sent a third time");
        let heard = w.check(Some(&reviewer), &approve);
        assert!(heard.is_ok(), "{path}: {heard:?}");
    }

    let mut w = in_review();
    w.apply(&Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    });
    w.apply(&pull_ready());
    w.apply(&verdict(1, Verdict::Approve));
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
    assert!(w.issues[&issue("1")].review_ok);
    assert!(!w.issues[&issue("1")].told);
    assert!(w.running(&issue("1"), Role::Reviewer).is_some());
    assert_eq!(w.missing().start, vec![]);
}

fn no_reviewer_starts_or_hears_a_round_until_ci_has_passed_and_red_ci_goes_back_to_the_author() {
    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    let ready = w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    assert_eq!(ready, vec![], "no reviewer while CI runs");
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
    assert_eq!(
        w.apply(&checks(true)),
        vec![Effect::StartReview {
            issue: issue("1"),
            round: 1
        }]
    );
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });

    let mut w = ci_running();
    let mut effects = w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: false,
        failing: vec!["tests".into()],
        on_main: Vec::new(),
    });
    assert!(
        effects.contains(&Effect::RequestFix {
            issue: issue("1"),
            points: vec!["CI check tests failed".into()]
        }),
        "{effects:?}"
    );
    assert_eq!(stage(&w, "1"), Stage::Fixing { round: 1 });
    assert!(w.issues[&issue("1")].reviews.is_empty());
    effects.extend(w.apply(&pull_ready()));
    assert_eq!(
        stage(&w, "1"),
        Stage::InReview { round: 1 },
        "the next ready is still round 1"
    );
    effects.extend(w.missing().start);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::StartReview { .. })),
        "{effects:?}"
    );

    let mut w = ci_running();
    assert_eq!(w.missing().start, vec![]);
    w.apply(&checks(true));
    assert_eq!(
        w.missing().start,
        vec![Effect::StartReview {
            issue: issue("1"),
            round: 1
        }]
    );

    let mut w = in_review();
    w.apply(&block(1));
    assert_eq!(w.apply(&pull_ready()), vec![], "not told while CI runs");
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 2 });
    let running = w.running(&issue("1"), Role::Reviewer).map(|a| a.id.clone());
    assert_eq!(running, Some(AgentId::new("reviewer-1")));
    assert!(!w.issues[&issue("1")].told);
    assert!(!waited_on(&w, "reviewer-1"), "not reminded while CI runs");
    assert_eq!(w.missing().start, vec![], "not told again while CI runs");
    let round_2 = Effect::StartReview {
        issue: issue("1"),
        round: 2,
    };
    assert_eq!(w.apply(&checks(true)), vec![round_2.clone()]);
    assert_eq!(w.missing().start, vec![round_2]);
}

fn an_approving_arbiter_is_not_waited_on_or_replaced_and_a_later_block_leaves_it_to_rule() {
    let mut w = arbitrating();
    w.apply(&started("arbiter-1", Role::Arbiter, "1"));
    assert!(waited_on(&w, "arbiter-1"), "before its ruling");
    w.apply(&ruling(true));
    assert_eq!(stage(&w, "1"), Stage::Arbitration { round: 3 });
    assert!(!waited_on(&w, "arbiter-1"));
    w.apply(&ended("arbiter-1"));
    assert_eq!(w.missing(), crate::world::Missing::default());
    assert_eq!(
        w.apply(&checks(true)),
        vec![Effect::Merge { issue: issue("1") }]
    );

    let block = |round| verdict(round, Verdict::Block { points: vec![] });
    let mut w = in_review();
    for round in 1..3 {
        w.apply(&block(round));
        w.apply(&Event::PullRequestReady {
            issue: issue("1"),
            pull: None,
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        });
    }
    w.apply(&verdict(3, Verdict::Approve));
    w.apply(&block(3));
    w.apply(&started("arbiter-1", Role::Arbiter, "1"));
    assert!(waited_on(&w, "arbiter-1"));
    assert_eq!(
        w.apply(&checks(true)),
        vec![],
        "the approval was taken back"
    );
    assert_eq!(stage(&w, "1"), Stage::Arbitration { round: 3 });
}

fn pull_ready() -> Event {
    Event::PullRequestReady {
        issue: issue("1"),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    }
}

fn block(round: u8) -> Event {
    verdict(round, Verdict::Block { points: vec![] })
}

fn arbiter() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Arbiter,
        issue: issue("1"),
        folder: None,
    }
}

fn starts_an_arbiter(effects: &[Effect]) -> bool {
    effects.iter().any(|e| {
        matches!(
            e,
            Effect::StartAgent {
                role: Role::Arbiter,
                ..
            }
        )
    })
}

fn stop(agent: &str) -> Effect {
    Effect::StopAgent {
        agent: AgentId::new(agent),
    }
}

/// The arbiters on issue 1 whose sessions have not ended.
fn arbiters_running(w: &World) -> Vec<&str> {
    w.agents
        .values()
        .filter(|a| {
            a.issue == Some(issue("1"))
                && a.role == Role::Arbiter
                && a.state != crate::model::AgentState::Ended
        })
        .map(|a| a.id.0.as_str())
        .collect()
}

/// Arbiter `n`'s "fix first" ruling on issue 1, as decision `n`.
fn fix_first(n: u64) -> Event {
    let Event::DecisionMade { mut decision } = ruling(false) else {
        unreachable!("a ruling is a decision")
    };
    decision.id = DecisionId(n);
    decision.by = AgentId::new(format!("arbiter-{n}"));
    Event::DecisionMade { decision }
}

fn a_send_back_or_conflict_stops_the_arbiter_uses_no_start_and_the_next_block_starts_only_one() {
    let mut w = arbitrating();
    w.apply(&started("arbiter-1", Role::Arbiter, "1"));
    assert_eq!(stage(&w, "1"), Stage::Arbitration { round: 3 });
    let effects = w.apply(&Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    });
    assert!(effects.contains(&stop("arbiter-1")), "{effects:?}");
    w.apply(&ended("arbiter-1"));
    w.apply(&pull_ready());
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 3 }, "same round");
    let effects = w.apply(&block(3));
    assert!(effects.contains(&arbiter()), "{effects:?}");
    w.apply(&started("arbiter-2", Role::Arbiter, "1"));
    assert_eq!(arbiters_running(&w), ["arbiter-2"]);
    let running = w.running(&issue("1"), Role::Arbiter).map(|a| &a.id);
    assert_eq!(running, Some(&AgentId::new("arbiter-2")));

    let refused = Event::MergeRefused {
        issue: issue("1"),
        reason: "it conflicts with main".into(),
    };
    let conflict = Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    };
    let rows: [(&str, Vec<Event>, Event, u8); 6] = [
        ("a conflict", vec![], conflict, 3),
        ("a failed check", vec![], checks(false), 3),
        ("a fix-first ruling", vec![], ruling(false), 4),
        (
            "an approval overturned in arbitration",
            vec![ruling(true)],
            overturned(1),
            4,
        ),
        (
            "an approval overturned while merging",
            vec![checks(true), ruling(true)],
            overturned(1),
            4,
        ),
        (
            "a refused merge after an approval",
            vec![checks(true), ruling(true)],
            refused,
            3,
        ),
    ];
    for (path, before, send_back, next) in rows {
        let mut w = arbitrating();
        w.apply(&started("arbiter-1", Role::Arbiter, "1"));
        for e in &before {
            w.apply(e);
        }
        let effects = w.apply(&send_back);
        assert!(effects.contains(&stop("arbiter-1")), "{path}: {effects:?}");
        assert!(
            matches!(stage(&w, "1"), Stage::Fixing { .. }),
            "{path}: {:?}",
            stage(&w, "1")
        );
        w.apply(&ended("arbiter-1"));
        w.apply(&pull_ready());
        assert_eq!(stage(&w, "1"), Stage::InReview { round: next }, "{path}");
        let effects = w.apply(&block(next));
        assert!(effects.contains(&arbiter()), "{path}: {effects:?}");
        w.apply(&started("arbiter-2", Role::Arbiter, "1"));
        assert_eq!(arbiters_running(&w), ["arbiter-2"], "{path}");
    }

    let conflict = Event::PullConflicts {
        issue: issue("1"),
        repo: None,
    };
    let rows: [(&str, Event, u8, bool, Vec<Effect>); 2] = [
        ("a conflict", conflict, 3, true, vec![]),
        (
            "a fix-first ruling",
            ruling(false),
            4,
            false,
            vec![stop("arbiter-1")],
        ),
    ];
    for (path, send_back, round, waits, asked) in rows {
        let mut w = arbitrating();
        w.apply(&started("arbiter-1", Role::Arbiter, "1"));
        w.apply(&send_back);
        w.apply(&pull_ready());
        let effects = w.apply(&block(round));
        assert!(!starts_an_arbiter(&effects), "{path}: {effects:?}");
        assert_eq!(stage(&w, "1"), Stage::Arbitration { round }, "{path}");
        assert_eq!(waited_on(&w, "arbiter-1"), waits, "{path}");
        let missing = w.missing();
        assert_eq!(missing.start, asked, "{path}");
        w.apply(&ended("arbiter-1"));
        let missing = w.missing();
        assert_eq!(missing.start, vec![arbiter()], "{path}");
        assert_eq!(missing.given_up, Vec::<String>::new(), "{path}");
    }

    let mut w = arbitrating();
    for (n, round) in [(1, 3), (2, 4)] {
        let id = format!("arbiter-{n}");
        w.apply(&started(&id, Role::Arbiter, "1"));
        let effects = w.apply(&fix_first(n));
        assert!(effects.contains(&stop(&id)), "{effects:?}");
        w.apply(&ended(&id));
        w.apply(&pull_ready());
        w.apply(&block(round + 1));
    }
    assert_eq!(stage(&w, "1"), Stage::Arbitration { round: 5 });
    w.apply(&started("arbiter-3", Role::Arbiter, "1"));
    w.apply(&ended("arbiter-3"));
    let missing = w.missing();
    assert_eq!(missing.start, vec![arbiter()]);
    assert_eq!(missing.given_up, Vec::<String>::new());
}

fn a_lost_merge_is_asked_for_again_and_a_tracker_close_while_merging_does_not_finish_it() {
    let mut w = in_review();
    if let Some(i) = w.issues.get_mut(&issue("1")) {
        i.stage = Stage::Merging;
    }
    assert_eq!(w.missing().start, vec![Effect::Merge { issue: issue("1") }]);
    if let Some(i) = w.issues.get_mut(&issue("1")) {
        i.stage = Stage::Done;
    }
    assert_eq!(
        w.missing().start,
        vec![stop("author-1"), stop("reviewer-1")]
    );

    let mut w = in_review();
    if let Some(i) = w.issues.get_mut(&issue("1")) {
        i.stage = Stage::Merging;
    }
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue("1"),
        title: "issue 1".into(),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    });
    assert_eq!(
        stage(&w, "1"),
        Stage::Merging,
        "closed on merge; the loop closes it once the merge is in"
    );
}

fn an_older_log_replays_as_done_at_the_merge_and_an_ended_agent_stays_ended_after_a_late_update() {
    let (w, _) = World::replay(&[
        group(&["m1"], 1),
        folder("f1"),
        sync("1", "m1", 1, &[]),
        planned("1"),
        pull_ready(),
        verdict(1, Verdict::Approve),
        checks(true),
        Event::Merged {
            snapshot: None,
            commit: None,
            issue: issue("1"),
            repo: None,
        },
        Event::Deployed { issue: issue("1") },
        Event::Verified {
            issue: issue("1"),
            passed: false,
            output: "the clock struck twelve".into(),
        },
        Event::IssueSynced {
            labels: None,
            issue: issue("1"),
            title: "issue 1".into(),
            milestone: Some(MilestoneId::new("m1")),
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: true,
        },
    ]);
    assert_eq!(stage(&w, "1"), Stage::Done);
    assert!(w.issues[&issue("1")].has_merged);
    assert!(w.issues[&issue("1")].closed_by_loop);
    assert_eq!(w.folders[&FolderId::new("f1")].holder, None);

    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    w.apply(&ended("author-1"));
    w.apply(&Event::AgentChanged {
        agent: AgentId::new("author-1"),
        state: crate::model::AgentState::Working {
            doing: "sending the plan".into(),
        },
        lost: false,
    });
    assert_eq!(
        w.agents[&AgentId::new("author-1")].state,
        crate::model::AgentState::Ended
    );
}

/// An area `sc` of projects `ui` and `api`, its issues from its own tracker, a
/// folder in each project, and a group that takes the whole area.
fn area_world() -> World {
    World::replay(&area_events()).0
}

fn area_events() -> Vec<Event> {
    vec![
        Event::AreaDefined {
            area: ProjectId::new("guild"),
            name: "Thieves' Guild".into(),
            projects: vec![ProjectId::new("ui"), ProjectId::new("api")],
            tracker: "fake".into(),
            tracker_name: "GLD".into(),
        },
        Event::ProjectAdded {
            project: ProjectId::new("ui"),
            tracker: String::new(),
            name: "group/ui".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::ProjectAdded {
            project: ProjectId::new("api"),
            tracker: String::new(),
            name: "group/api".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("ui-1"),
            project: ProjectId::new("ui"),
            machine: MachineId::new("morpork"),
            path: "/srv/ui-1".into(),
            kind: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("api-1"),
            project: ProjectId::new("api"),
            machine: MachineId::new("morpork"),
            path: "/srv/api-1".into(),
            kind: Default::default(),
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![],
            areas: vec![ProjectId::new("guild")],
            milestones: vec![],
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
    ]
}

fn area_issue(source: &str, key: &str) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new(source, key),
        title: format!("{source} {key}"),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    }
}

fn a_group_takes_an_areas_issues_and_projects_and_works_one_in_its_plans_first_repository() {
    let mut w = area_world();
    w.apply(&area_issue("guild", "GLD-12"));
    w.apply(&area_issue("api", "7"));
    w.apply(&area_issue("radar", "44"));
    assert_eq!(
        w.issues[&IssueId::new("guild", "GLD-12")].stage,
        Stage::Refining
    );
    assert_eq!(w.issues[&IssueId::new("api", "7")].stage, Stage::Refining);
    assert_eq!(
        w.issues[&IssueId::new("radar", "44")].stage,
        Stage::New,
        "not in the area"
    );

    let mut w = area_world();
    let id = IssueId::new("guild", "GLD-12");
    w.apply(&area_issue("guild", "GLD-12"));
    let refiner = w
        .launch(&GroupId::new("watch"), Role::Refiner, &id, None)
        .expect("refiner");
    assert!(
        refiner.brief.task.contains("repositories are: ui, api"),
        "{}",
        refiner.brief.task
    );
    assert!(refiner.brief.task.contains("GLD-12 of GLD in its tracker"));
    let effects = w.apply(&Event::PlanWritten {
        issue: id.clone(),
        plan: Plan {
            repos: vec![ProjectId::new("api"), ProjectId::new("ui")],
            settings: Default::default(),
            checks: vec![],
            ..Default::default()
        },
    });
    assert!(effects.contains(&Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: id.clone(),
        folder: Some(FolderId::new("api-1")),
    }));
    assert_eq!(
        w.repo_of(&w.issues[&id]).map(|p| p.id.0.as_str()),
        Some("api")
    );
}

fn pid(s: &str) -> ProjectId {
    ProjectId::new(s)
}

fn two_repo_plan() -> Plan {
    Plan {
        repos: vec![pid("ui"), pid("api")],
        settings: Default::default(),
        checks: vec![],
        ..Default::default()
    }
}

fn gld() -> IssueId {
    IssueId::new("guild", "GLD-12")
}

/// The area world with GLD-12 planned for [ui, api]; folders as `area_world` has.
fn two_repos_planned() -> World {
    let mut w = area_world();
    w.apply(&area_issue("guild", "GLD-12"));
    w
}

fn plan_two(w: &mut World) -> Vec<Effect> {
    w.apply(&Event::PlanWritten {
        issue: gld(),
        plan: two_repo_plan(),
    })
}

fn ready_both(w: &mut World) -> Vec<Effect> {
    w.apply(&Event::PullRequestReady {
        issue: gld(),
        pull: None,
        pulls: [
            (pid("ui"), "12".to_string()),
            (pid("api"), "34".to_string()),
        ]
        .into(),
        replies: Vec::new(),
        tests: None,
    })
}

fn merged(w: &mut World, repo: &str) -> Vec<Effect> {
    w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: gld(),
        repo: Some(pid(repo)),
    })
}

/// GLD-12 in the merging stage with both pull requests on record.
fn merging_two() -> World {
    let mut w = two_repos_planned();
    plan_two(&mut w);
    ready_both(&mut w);
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(w.issues[&gld()].stage, Stage::Merging);
    w
}

fn an_issue_holds_and_its_author_is_told_a_folder_per_repository_and_a_close_releases_them_all() {
    let mut w = area_world();
    w.apply(&area_issue("guild", "GLD-12"));
    w.folders
        .get_mut(&FolderId::new("api-1"))
        .expect("folder")
        .holder = Some(IssueId::new("api", "1"));
    let effects = plan_two(&mut w);
    assert!(!effects.iter().any(|e| matches!(
        e,
        Effect::StartAgent {
            role: Role::Author,
            ..
        }
    )));
    let i = &w.issues[&gld()];
    assert_eq!(i.stage, Stage::Ready);
    assert_eq!(i.folder, None);
    assert!(i.other_folders.is_empty());
    assert_eq!(
        w.folders[&FolderId::new("ui-1")].holder,
        None,
        "holds nothing"
    );

    w.folders
        .get_mut(&FolderId::new("api-1"))
        .expect("folder")
        .holder = None;
    let effects = w.apply(&Event::FolderAdded {
        folder: FolderId::new("api-1"),
        project: pid("api"),
        machine: MachineId::new("morpork"),
        path: "/srv/api-1".into(),
        kind: Default::default(),
    });
    assert_eq!(
        effects,
        vec![Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: gld(),
            folder: Some(FolderId::new("ui-1")),
        }]
    );
    let i = &w.issues[&gld()];
    assert_eq!(i.other_folders, vec![FolderId::new("api-1")]);
    for f in ["ui-1", "api-1"] {
        assert_eq!(w.folders[&FolderId::new(f)].holder, Some(gld()));
    }

    let mut w = two_repos_planned();
    plan_two(&mut w);
    w.apply(&Event::SettingSet {
        scope: Scope::Area(pid("guild")),
        role: Some(Role::Author),
        key: "sandbox".into(),
        value: Value::Flag(true),
        by: "person".into(),
    });
    w.clone_addresses
        .insert(pid("ui"), "https://example.com/guild/ui".into());
    w.clone_addresses
        .insert(pid("api"), "git@clacks.invalid:guild/api".into());
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &gld(),
            Some(&FolderId::new("ui-1")),
        )
        .expect("launch");
    let task = &launch.brief.task;
    assert!(task.contains("ui (group/ui): /srv/ui-1"), "{task}");
    assert!(task.contains("api (group/api): /srv/api-1"), "{task}");
    assert!(task.contains("same branch name"), "{task}");
    assert!(task.contains("one pull request in each"), "{task}");
    assert!(
        task.contains("ready guild#GLD-12 ui=<pull request number> api=<pull request number>"),
        "{task}"
    );
    assert_eq!(launch.brief.folder, Some("/srv/ui-1".into()));
    let sandbox = launch.brief.sandbox.expect("area sandbox");
    assert_eq!(sandbox.write, ["/srv/ui-1", "/srv/api-1"]);
    assert_eq!(
        sandbox.hosts,
        [
            "example.com",
            "*.example.com",
            "clacks.invalid",
            "*.clacks.invalid"
        ]
    );

    let mut w = two_repos_planned();
    plan_two(&mut w);
    let effects = w.apply(&Event::IssueSynced {
        labels: None,
        issue: gld(),
        title: "x".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    });
    let released: Vec<&Effect> = effects
        .iter()
        .filter(|e| matches!(e, Effect::ReleaseFolder { .. }))
        .collect();
    assert_eq!(released.len(), 2);
    assert!(w.folders.values().all(|f| f.holder.is_none()));
}

fn briefs_checks_and_conflicts_name_every_pull_request_or_the_repository_at_fault() {
    let mut w = two_repos_planned();
    plan_two(&mut w);
    ready_both(&mut w);
    for role in [Role::Reviewer, Role::Arbiter] {
        let task = w
            .launch(&GroupId::new("watch"), role, &gld(), None)
            .expect("launch")
            .brief
            .task;
        assert!(
            task.contains("- ui (group/ui): pull request 12\n- api (group/api): pull request 34\n"),
            "{role:?}: {task}"
        );
        assert!(
            task.contains(READ_EACH_FROM_THE_CODE_HOST),
            "{role:?}: {task}"
        );
    }
    let [again, brief] = told_a_reviewer(&w, &gld(), 1);
    for text in [again, brief] {
        assert!(
            text.contains("- ui (group/ui): pull request 12\n- api (group/api): pull request 34\n"),
            "{text}"
        );
        assert!(text.contains(READ_EACH_FROM_THE_CODE_HOST), "{text}");
        assert!(text.contains("\"REPO: <what"), "{text}");
    }

    let mut w = two_repos_planned();
    plan_two(&mut w);
    ready_both(&mut w);
    w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: false,
        failing: vec!["rust (api)".into()],
        on_main: Vec::new(),
    });
    let i = &w.issues[&gld()];
    assert_eq!(i.checks_ok, Some(false));
    assert!(matches!(i.stage, Stage::Fixing { .. }));
    assert_eq!(i.fix, vec!["CI check rust (api) failed".to_string()]);

    let mut w = two_repos_planned();
    plan_two(&mut w);
    ready_both(&mut w);
    w.apply(&Event::PullConflicts {
        issue: gld(),
        repo: Some(pid("api")),
    });
    assert_eq!(
        w.issues[&gld()].fix,
        [
            "the pull request in api conflicts with the branch it merges into: merge that branch \
             into your own branch, then push your own branch"
        ]
    );
}

fn merges_go_in_the_plans_order_keep_a_refused_one_on_record_and_resume_after_a_replay() {
    let mut w = merging_two();
    let effects = merged(&mut w, "ui");
    assert_eq!(w.issues[&gld()].stage, Stage::Merging);
    assert_eq!(
        effects,
        vec![Effect::Merge { issue: gld() }],
        "next repository"
    );
    assert!(!effects.iter().any(|e| matches!(e, Effect::Close { .. })));
    assert!(
        w.folders.values().all(|f| f.holder.is_some()),
        "folders are held until the last merge"
    );
    let effects = merged(&mut w, "api");
    assert!(effects.contains(&Effect::Close { issue: gld() }));
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(e, Effect::Close { .. }))
            .count(),
        1
    );
    assert_eq!(w.issues[&gld()].stage, Stage::Done);
    assert!(w.issues[&gld()].closed_by_loop);
    assert!(w.folders.values().all(|f| f.holder.is_none()));

    let mut w = merging_two();
    merged(&mut w, "ui");
    w.apply(&Event::MergeRefused {
        issue: gld(),
        reason: "pull request 34 conflicts with the branch it merges into".into(),
    });
    let i = &w.issues[&gld()];
    assert!(matches!(i.stage, Stage::Fixing { .. }));
    assert!(i.merged.contains(&pid("ui")));
    assert_eq!(
        i.fix,
        vec![
            "ui is merged, api cannot merge: pull request 34 conflicts with the branch it merges into"
                .to_string()
        ]
    );
    w.apply(&Event::PullRequestReady {
        issue: gld(),
        pull: None,
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    let effects = w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(effects, vec![Effect::Merge { issue: gld() }]);
    assert!(
        w.issues[&gld()].merged.contains(&pid("ui")),
        "never merged twice"
    );

    let mut log = area_events();
    log.extend([
        area_issue("guild", "GLD-12"),
        Event::PlanWritten {
            issue: gld(),
            plan: two_repo_plan(),
        },
        Event::PullRequestReady {
            issue: gld(),
            pull: None,
            pulls: [
                (pid("ui"), "12".to_string()),
                (pid("api"), "34".to_string()),
            ]
            .into(),
            replies: Vec::new(),
            tests: None,
        },
        Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: gld(),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
        },
        Event::ChecksFinished {
            issue: gld(),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        },
        Event::Merged {
            snapshot: None,
            commit: None,
            issue: gld(),
            repo: Some(pid("ui")),
        },
    ]);
    let (w, _) = World::replay(&log);
    let i = &w.issues[&gld()];
    assert_eq!(i.stage, Stage::Merging);
    assert_eq!(i.merged.iter().collect::<Vec<_>>(), [&pid("ui")]);
    assert_eq!(w.missing().start, vec![Effect::Merge { issue: gld() }]);
    assert!(w.folders.values().all(|f| f.holder == Some(gld())));
}

fn old_single_pull_events_read_as_the_first_repositorys_and_the_text_lists_each_pull_request() {
    let mut w = two_repos_planned();
    plan_two(&mut w);
    w.apply(&Event::PullRequestReady {
        issue: gld(),
        pull: Some("12".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    assert_eq!(
        w.issues[&gld()].pulls.get(&pid("ui")).map(String::as_str),
        Some("12")
    );
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: gld(),
        repo: None,
    });
    assert_eq!(w.issues[&gld()].stage, Stage::Done);

    let mut w = merging_two();
    merged(&mut w, "ui");
    let unread = Err("not read here".into());
    let text = crate::text::issue(&w, &gld(), &unread).expect("text");
    assert!(text.contains("Pull request: ui #12, merged"), "{text}");
    assert!(text.contains("Pull request: api #34\n"), "{text}");
    assert!(text.contains("Folders: ui-1, api-1"), "{text}");
}

fn a_new_pull_request_in_a_merged_repository_merges_again_and_a_close_after_the_first_merge_drops_nothing()
 {
    let mut w = merging_two();
    merged(&mut w, "ui");
    w.apply(&Event::MergeRefused {
        issue: gld(),
        reason: "the main pipeline of ui failed".into(),
    });
    let ready = |w: &mut World, number: &str| {
        w.apply(&Event::PullRequestReady {
            issue: gld(),
            pull: None,
            pulls: [(pid("ui"), number.to_string())].into(),
            replies: Vec::new(),
            tests: None,
        })
    };
    let mut same = w.clone();
    ready(&mut same, "12");
    assert!(same.issues[&gld()].merged.contains(&pid("ui")));
    ready(&mut w, "13");
    assert!(w.issues[&gld()].merged.is_empty());

    let mut w = merging_two();
    merged(&mut w, "ui");
    w.apply(&Event::MergeRefused {
        issue: gld(),
        reason: "conflicts".into(),
    });
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: gld(),
        title: "x".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: true,
    });
    assert!(matches!(w.issues[&gld()].stage, Stage::Fixing { .. }));
    assert!(w.folders.values().all(|f| f.holder.is_some()));
}

fn folder_on(id: &str, project: &str, machine: &str) -> Event {
    Event::FolderAdded {
        folder: FolderId::new(id),
        project: pid(project),
        machine: MachineId::new(machine),
        path: format!("/srv/{id}"),
        kind: Default::default(),
    }
}

fn an_issue_takes_every_folder_on_the_first_repositorys_machine_or_none() {
    let mut w = area_world();
    w.apply(&folder_on("api-1", "api", "mac"));
    w.apply(&area_issue("guild", "GLD-12"));
    plan_two(&mut w);
    assert_eq!(w.issues[&gld()].stage, Stage::Ready);
    assert!(w.folders.values().all(|f| f.holder.is_none()));

    let effects = w.apply(&folder_on("ui-2", "ui", "mac"));
    assert!(effects.contains(&Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: gld(),
        folder: Some(FolderId::new("ui-2")),
    }));
    assert_eq!(w.issues[&gld()].other_folders, [FolderId::new("api-1")]);
    assert_eq!(w.folders[&FolderId::new("ui-1")].holder, None);
    let task = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &gld(),
            Some(&FolderId::new("ui-2")),
        )
        .expect("launch")
        .brief
        .task;
    assert!(
        task.contains("/srv/ui-2") && task.contains("/srv/api-1"),
        "{task}"
    );
}

/// A world with folders `f1` and `f2` where issue 1 is in review: its author
/// holds `f1` and its reviewer runs, recorded with no folder.
fn in_review_with_a_second_folder() -> World {
    let (mut w, _) = World::replay(&[
        group(&["m1"], 2),
        folder("f1"),
        folder("f2"),
        sync("1", "m1", 1, &[]),
        planned("1"),
        started("author-1", Role::Author, "1"),
        Event::PullRequestReady {
            issue: issue("1"),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        },
        started("reviewer-1", Role::Reviewer, "1"),
    ]);
    assert_eq!(w.folders[&FolderId::new("f2")].holder, None);
    w.apply(&sync("2", "m1", 2, &[]));
    w
}

fn reader_launch(w: &World, role: Role, key: &str) -> crate::launch::Brief {
    w.launch(&GroupId::new("watch"), role, &issue(key), None)
        .expect("launch")
        .brief
}

fn readers_run_in_the_readers_folder_without_holding_one_and_folder_clones_sets_its_flag() {
    let mut w = in_review_with_a_second_folder();
    w.readers = Some("/srv/readers".into());
    let leave = "Do not switch its branch or change any file in it.";
    let before = reader_launch(&w, Role::Reviewer, "1");
    assert_eq!(before.folder, Some("/srv/readers/ankh".into()));
    assert!(before.task.contains(leave), "{}", before.task);

    assert_eq!(w.apply(&planned("2")), vec![author("2", "f2")]);
    let after = reader_launch(&w, Role::Reviewer, "1");
    assert_eq!(after.folder, Some("/srv/readers/ankh".into()));
    assert!(after.task.contains(leave), "{}", after.task);

    let mut w = in_review_with_a_second_folder();
    w.readers = Some("/srv/readers".into());
    w.apply(&sync("3", "m1", 3, &[]));
    w.apply(&started("refiner-3", Role::Refiner, "3"));
    for (role, key) in [(Role::Reviewer, "1"), (Role::Refiner, "3")] {
        assert_eq!(
            reader_launch(&w, role, key).folder,
            Some("/srv/readers/ankh".into())
        );
        assert!(w.running(&issue(key), role).is_some());
    }
    assert_eq!(w.apply(&planned("2")), vec![author("2", "f2")]);

    let mut w = World::default();
    w.apply(&folder("f1"));
    assert!(!w.folders[&FolderId::new("f1")].clones);
    let clones = |clones| Event::FolderClones {
        folder: FolderId::new("f1"),
        clones,
    };
    assert_eq!(w.apply(&clones(true)), Vec::new());
    assert!(w.folders[&FolderId::new("f1")].clones);
    w.apply(&folder("f1"));
    assert!(w.folders[&FolderId::new("f1")].clones);
    w.apply(&clones(false));
    assert!(!w.folders[&FolderId::new("f1")].clones);
    let before = w.clone();
    w.apply(&Event::FolderClones {
        folder: FolderId::new("f9"),
        clones: true,
    });
    assert_eq!(w.folders, before.folders);
    let line = serde_json::to_string(&clones(true)).expect("written");
    assert_eq!(
        serde_json::from_str::<Event>(&line).expect("read"),
        clones(true)
    );
}

#[path = "world_scope_tests.rs"]
mod scope;

#[path = "world_hold_tests.rs"]
mod hold;

#[path = "world_milestone_tests.rs"]
mod milestone;

#[path = "world_disk_tests.rs"]
mod disk;

#[path = "tests_changed_tests.rs"]
mod tests_changed;

#[path = "world_readers_tests.rs"]
mod readers;

#[path = "world_person_stop_tests.rs"]
mod person_stop;

#[path = "world_refine_tests.rs"]
mod refine;

#[path = "world_assign_tests.rs"]
mod assign;

#[path = "world_person_merge_tests.rs"]
mod person_merge;

#[path = "world_pieces_tests.rs"]
mod pieces;

fn review_flow(id: &IssueId, runs: bool, until: Option<&str>, at_ms: u64) -> Event {
    let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
        id,
        serde_json::json!([
            {"name":"plan"},
            {"name":"plan-review","reviewers":["vimes"],"rounds":2,"on_revise":"plan"},
            {"name":"parallel","reviewers":["angua"],"after":"plan"},
            {"name":"implement","checkout":"worktree","after":["plan-review","parallel"]},
            {"name":"merge","merge":true}
        ]),
        at_ms,
    ) else {
        unreachable!()
    };
    workflow.runs = runs;
    workflow.until = until.map(str::to_owned);
    Event::WorkflowSet { workflow }
}

fn review_vote(id: &IssueId, world: &World, stage: &str, verdict: Verdict) -> Event {
    let review = world.issues[id].active_review().unwrap();
    assert_eq!(review.stage, stage);
    assert_eq!(world.issues[id].active_reviews().count(), 1);
    Event::SeatReviewRecorded {
        issue: id.clone(),
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: review.seats[0].clone(),
        agent: None,
        verdict,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    }
}

fn a_workflow_stop_leaves_the_worktree_and_slot_free_through_plan_review() {
    start_one_fix();
    start_at_stop();
    start_waiting_plan();
    use crate::view::{StopState, View, WaitKind};
    let id = issue("12");
    let change = |runs, until: Option<&str>, at_ms| review_flow(&id, runs, until, at_ms);
    let mut log = vec![
        Event::ProjectAdded {
            project: id.project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::IssueFlowsEnabled,
        group(&["m1"], 2),
        folder("f1"),
        Event::Held,
        sync("12", "m1", 1, &[]),
        change(true, Some("plan-review"), 1),
        Event::Resumed,
    ];
    let (mut w, _) = World::replay(&log);
    let machine = MachineId::new("morpork");
    w.slots.insert(
        machine.clone(),
        crate::machine::Limits {
            sessions: Some(1),
            ..Default::default()
        },
    );
    let state = |world: &World| {
        let view = View::new(world, &Default::default());
        let followed = crate::follow::Snapshot::of(&view, 1);
        assert_eq!(followed.view(), view);
        view.issues
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    assert_eq!(state(&w).workflow_stop_state, StopState::Going);
    assert_eq!(
        serde_json::to_value(state(&w)).unwrap()["workflow_stop_state"],
        "going"
    );
    let plan = Event::PlanWritten {
        issue: id.clone(),
        plan: Plan {
            functions: vec!["light_lamp".into()],
            ..Default::default()
        },
    };
    let first = w.apply(&plan);
    log.push(plan);
    assert_eq!(
        first,
        [Effect::ComparePlan {
            issue: id.clone(),
            revision: 1
        }]
    );
    assert!(
        crate::view::issue_view(&w, &w.issues[&id])
            .waits
            .iter()
            .any(|wait| wait.words == "plans are being compared")
    );
    assert_eq!(
        w.missing().start,
        [Effect::ComparePlan {
            issue: id.clone(),
            revision: 1
        }]
    );
    let compared = Event::PlanCompared {
        issue: id.clone(),
        revision: 1,
    };
    let first = w.apply(&compared);
    log.push(compared);
    assert_eq!(
        first
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Reviewer,
                    ..
                }
            ))
            .count(),
        1
    );
    let mut parallel = w.clone();
    let changed = change(true, None, 2);
    assert!(matches!(
        parallel.apply(&changed).as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    assert_eq!(parallel.issues[&id].active_reviews().count(), 2);
    assert!(parallel.apply(&changed).is_empty());
    parallel.apply(&change(true, Some("parallel"), 3));
    assert_eq!(
        parallel.next_unstarted_seat(&id, &[]).unwrap().0,
        "parallel"
    );
    assert!(matches!(
        parallel.missing().start.as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    assert_eq!(state(&parallel).workflow_stop_state, StopState::Past);
    assert_eq!(
        serde_json::to_value(state(&parallel)).unwrap()["workflow_stop_state"],
        "past"
    );
    let mut client = w.clone();
    let step = client
        .start_step(
            None,
            &crate::steps::tests::start(&id, "implement", "quirm", false),
        )
        .unwrap();
    client.apply(&Event::StepStarted { step });
    assert_eq!(state(&client).workflow_stop_state, StopState::Past);
    assert!(!client.issue_flow(&id).control.allows("merge"));
    let vote = |world: &World, stage: &str, verdict| review_vote(&id, world, stage, verdict);
    let block = vote(
        &w,
        "plan-review",
        Verdict::Block {
            points: vec!["Include the second lamp".into()],
        },
    );
    let mut manual = w.clone();
    manual.apply(&change(false, Some("plan-review"), 2));
    let effects = manual.apply(&block);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::StartAgent { .. } | Effect::RequestFix { .. }))
    );
    assert!(manual.missing().start.is_empty());
    assert!(
        state(&manual)
            .waits
            .iter()
            .any(|w| w.words == "waits for a person to start plan")
    );
    let mut manual = World::from_loaded(manual.objects(), Default::default());
    assert_eq!(
        manual.apply(&change(true, Some("plan-review"), 3)),
        [refiner("12")]
    );
    assert_eq!(manual.issues[&id].stage, Stage::Refining);
    w.apply(&block);
    log.push(block);
    assert_eq!(w.issues[&id].stage, Stage::Refining);
    assert_eq!(state(&w).workflow_stop_state, StopState::Going);
    w.apply(&planned("12"));
    log.push(planned("12"));
    let approve = vote(&w, "plan-review", Verdict::Approve);
    let effects = w.apply(&approve);
    assert!(w.events(None, &named(&w, &id, "implement")).is_err());
    log.push(approve);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::Prepare { .. } | Effect::StartAgent { .. }))
    );
    for world in [
        &w,
        &World::replay(&log).0,
        &World::from_loaded(w.objects(), Default::default()),
    ] {
        let row = state(world);
        let wire = serde_json::to_value(&row).unwrap();
        assert_eq!(wire["workflow_stop"], "plan-review");
        assert_eq!(wire["workflow_stop_state"], "at");
        assert!(
            wire["waits"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["kind"] == "workflow_stop" && w["words"] == "stopped at plan-review")
        );
        assert_eq!(row.workflow_stop.as_deref(), Some("plan-review"));
        assert_eq!(row.workflow_stop_state, StopState::At);
        assert!(
            row.waits
                .iter()
                .any(|w| w.kind == WaitKind::WorkflowStop && w.words == "stopped at plan-review"),
            "{:?}",
            row.waits
        );
        assert!(row.waits.iter().all(|w| w.kind != WaitKind::Slot));
        assert!(world.issues[&id].folder.is_none());
        assert!(
            world
                .folders
                .values()
                .all(|f| f.holder.as_ref() != Some(&id))
        );
        assert_eq!(world.slots_in_use(&machine), 0);
        assert!(world.author_room(&machine));
        assert!(
            world.missing().start.is_empty(),
            "{:?}",
            world.missing().start
        );
    }
    let mut free = w.clone();
    free.apply(&change(true, None, 2));
    let approval = vote(&free, "parallel", Verdict::Approve);
    let finish = free.apply(&approval);
    assert_eq!(finish, [author("12", "f1")]);
    assert_eq!(state(&free).workflow_stop_state, StopState::None);
    assert!(free.apply(&change(true, None, 2)).is_empty());
    w.apply(&crate::flow::tests::saved(
        &issue("13"),
        serde_json::json!([
            {"name":"plan"},{"name":"implement","checkout":"worktree"},{"name":"merge","merge":true}
        ]),
        1,
    ));
    w.apply(&sync("13", "m1", 2, &[]));
    assert_eq!(w.apply(&planned("13")), [author("13", "f1")]);
    assert_eq!(w.folders[&FolderId::new("f1")].holder, Some(issue("13")));
    assert_eq!(
        w.pending_authors(&machine).collect::<Vec<_>>(),
        [&issue("13")]
    );
    assert!(!w.author_room(&machine));
    for (version, name, until, expected) in [
        (2, "unresolved", Some("gone"), StopState::None),
        (3, "cleared", None, StopState::None),
        (4, "outside", Some("plan"), StopState::Past),
        (5, "at", Some("plan-review"), StopState::At),
    ] {
        w.apply(&change(false, until, version));
        let row = state(&w);
        assert_eq!(row.workflow_stop_state, expected, "{name}");
        assert_eq!(w.workflows[&id].until.as_deref(), until);
        if expected == StopState::None {
            assert!(
                row.waits
                    .iter()
                    .any(|w| w.words == "waits for a person to start parallel"),
                "{name} {:?}",
                row.waits
            );
        } else {
            assert!(row.waits.iter().any(|w| w.kind == WaitKind::WorkflowStop));
            assert!(!row.waits.iter().any(|w| w.kind == WaitKind::WorkflowManual));
        }
    }
    let release = change(true, None, 6);
    assert_eq!(
        w.apply(&release)
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Reviewer,
                    ..
                }
            ))
            .count(),
        1
    );
    assert_eq!(w.issues[&id].active_review().unwrap().stage, "parallel");
    assert!(w.apply(&release).is_empty());
}

pub(crate) fn named(w: &World, id: &IssueId, stage: &str) -> Command {
    Command::StartStage {
        issue: id.clone(),
        stage: stage.into(),
        guard: crate::version::Guard {
            expect: Some(crate::version::Version::Revision(w.updated.revision(id))),
            force: false,
        },
    }
}

pub(crate) fn stopped_after_plan() -> Vec<Event> {
    let id = issue("12");
    let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
        &id,
        serde_json::json!([
            {"name":"plan"},
            {"name":"plan-review","reviewers":["vimes"],"rounds":2,"on_revise":"plan"},
            {"name":"implement","checkout":"worktree"},
            {"name":"review","reviewers":["angua"]},
            {"name":"merge","merge":true}
        ]),
        1,
    ) else {
        unreachable!()
    };
    workflow.until = Some("plan-review".into());
    let mut work = folder("f1");
    if let Event::FolderAdded { kind, .. } = &mut work {
        *kind = crate::model::FolderKind::Worktree {
            checkout: "/srv/watch".into(),
        };
    }
    let mut log = vec![
        Event::ProjectAdded {
            project: id.project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::IssueFlowsEnabled,
        group(&["m1"], 2),
        work,
        Event::Held,
        sync("12", "m1", 1, &[]),
        Event::WorkflowSet { workflow },
        Event::Resumed,
        planned("12"),
    ];
    let (w, _) = World::replay(&log);
    let review = w.issues[&id].active_review().unwrap();
    log.push(Event::SeatReviewRecorded {
        issue: id,
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: review.seats[0].clone(),
        agent: None,
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    });
    log
}

pub(crate) fn prepared_watch() -> Event {
    Event::FolderPrepared {
        folder: FolderId::new("f1"),
        issue: issue("12"),
        commit: None,
    }
}

fn start_at_stop() {
    let id = issue("12");
    let (mut w, _) = World::replay(&stopped_after_plan());
    let stop = |w: &World| w.stop_state(&w.issues[&id], &w.issue_flow(&id));
    assert_eq!(stop(&w), crate::view::StopState::At);
    let saved = w.workflows[&id].clone();
    assert!(w.issues[&id].folder.is_none());
    let click = named(&w, &id, "implement");
    let events = w.events(None, &click).unwrap();
    assert_eq!(events.len(), 1);
    let prep = w.apply(&events[0]);
    assert_eq!(
        prep,
        [Effect::Prepare {
            folder: FolderId::new("f1"),
            issue: id.clone()
        }]
    );
    assert_eq!(w.start_machine(&prep[0]), Some(MachineId::new("morpork")));
    assert!(w.events(None, &click).is_err());
    assert!(w.events(None, &named(&w, &id, "implement")).is_err());
    for cancellation in [
        Event::Moved {
            issue: id.clone(),
            stage: Stage::New,
        },
        {
            let mut close = sync("12", "m1", 1, &[]);
            if let Event::IssueSynced { closed, .. } = &mut close {
                *closed = true;
            }
            close
        },
    ] {
        let mut gone = w.clone();
        gone.apply(&cancellation);
        assert!(gone.issues[&id].selection.start.is_none());
        assert!(!gone.apply(&prepared_watch()).contains(&author("12", "f1")));
    }
    let launch = w.apply(&prepared_watch());
    assert_eq!(launch, [author("12", "f1")]);
    assert_eq!(w.start_machine(&launch[0]), Some(MachineId::new("morpork")));
    w.apply(&started("carrot", Role::Author, "12"));
    assert_eq!(stop(&w), crate::view::StopState::Past);
    assert!(w.issues[&id].selection.start.is_none());
    let mut quit = w.clone();
    quit.apply(&ended("carrot"));
    assert!(!quit.missing().start.contains(&author("12", "f1")));
    let again = named(&quit, &id, "implement");
    let request = quit.events(None, &again).unwrap();
    assert_eq!(quit.apply(&request[0]), [author("12", "f1")]);
    assert!(
        quit.versioned_events(None, &again)
            .unwrap_err()
            .current
            .is_some()
    );
    let mut later = quit.clone();
    later.issues.get_mut(&id).unwrap().round += 1;
    assert!(!later.apply(&prepared_watch()).contains(&author("12", "f1")));
    assert!(later.issues[&id].selection.start.is_none());
    let ready = Event::PullRequestReady {
        issue: id.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: vec![],
        tests: None,
    };
    for e in w.apply(&ready).into_iter().chain(w.missing().start) {
        assert!(!matches!(
            e,
            Effect::StartReview { .. } | Effect::StartAgent { .. }
        ));
    }
    assert_eq!(w.workflows[&id], saved);
    assert!(!w.issue_flow(&id).control.allows("review"));
}

fn start_waiting_plan() {
    for plan in ["plan", "survey"] {
        let id = issue("12");
        let stages = if plan == "plan" {
            serde_json::Value::Null
        } else {
            serde_json::json!([
                {"name":plan},{"name":"plan-review","reviewers":["vimes"],"on_revise":plan},
                {"name":"implement","checkout":"worktree"},{"name":"merge","merge":true}
            ])
        };
        let mut log = vec![Event::IssueFlowsEnabled, group(&["m1"], 2), Event::Held];
        for key in ["12", "13"] {
            let Event::WorkflowSet { mut workflow } =
                crate::flow::tests::saved(&issue(key), stages.clone(), 1)
            else {
                unreachable!()
            };
            workflow.runs = false;
            log.extend([sync(key, "m1", 1, &[]), Event::WorkflowSet { workflow }]);
        }
        log.push(Event::Resumed);
        let (mut w, actions) = World::replay(&log);
        assert!(actions.is_empty() && w.missing().start.is_empty(), "{plan}");
        let mut full = w.clone();
        full.groups
            .get_mut(&GroupId::new("watch"))
            .unwrap()
            .refining_at_once = 0;
        assert!(
            full.events(None, &named(&full, &id, plan))
                .unwrap_err()
                .contains("refiner slot")
        );
        let request = w.events(None, &named(&w, &id, plan)).unwrap();
        assert_eq!(w.apply(&request[0]), [refiner("12")], "{plan}");
        assert_eq!(w.issues[&id].selection.get(plan).unwrap().round, 1);
        assert_eq!(w.issues[&issue("13")].stage, Stage::New);
        w.apply(&started("carrot", Role::Refiner, "12"));
        assert!(
            !w.apply(&planned("12"))
                .iter()
                .any(|e| matches!(e, Effect::StartAgent { .. }))
        );
        assert!(!w.workflows[&id].runs);
        assert!(w.issues[&id].selection.deferred.is_some(), "{plan}");
        assert!(
            !w.missing()
                .start
                .iter()
                .any(|e| matches!(e, Effect::StartAgent { .. }))
        );
    }
}

pub(crate) fn waiting_fix(in_review: bool) -> World {
    let mut w = pull_57_ready();
    let id = issue("1");
    if in_review {
        w.issues
            .get_mut(&id)
            .unwrap()
            .revised_from
            .insert(id.project.clone(), "beef".into());
    }
    let Event::WorkflowSet { mut workflow } =
        crate::flow::tests::saved(&id, serde_json::Value::Null, 1)
    else {
        unreachable!()
    };
    workflow.runs = false;
    w.apply(&Event::WorkflowSet { workflow });
    assert!(
        !w.apply(&failure("lamps"))
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
    w
}

pub(crate) fn failure(check: &str) -> Event {
    Event::ChecksFinished {
        issue: issue("1"),
        passed: false,
        failing: vec![check.into()],
        on_main: vec![],
    }
}

fn start_one_fix() {
    let id = issue("1");
    let mut w = waiting_fix(true);
    let click = |w: &World| {
        w.events(None, &named(w, &id, "implement"))
            .unwrap()
            .remove(0)
    };
    let first = click(&w);
    assert!(matches!(
        w.apply(&first).as_slice(),
        [Effect::RequestFix { .. }]
    ));
    assert!(w.issues[&id].fixing_in_review());
    let old = Event::Told {
        issue: id.clone(),
        upto: w.applied,
    };
    let before = named(&w, &id, "implement");
    assert!(w.events(None, &before).is_err());
    assert!(
        !w.apply(&failure("bells"))
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
    assert!(w.issues[&id].selection.start.is_none());
    assert!(
        w.versioned_events(None, &before)
            .unwrap_err()
            .current
            .is_some()
    );
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
    let next = click(&w);
    assert!(
        matches!(w.apply(&next).as_slice(),[Effect::RequestFix{points,..}] if points[0].contains("bells"))
    );
    w.apply(&old);
    assert!(!w.issues[&id].told && w.issues[&id].selection.start.is_some());
    w.apply(&Event::Told {
        issue: id.clone(),
        upto: w.applied,
    });
    assert!(w.issues[&id].told && w.issues[&id].selection.start.is_none());
    assert!(w.events(None, &named(&w, &id, "implement")).is_err());
    let w = World::from_loaded(w.objects(), Default::default());
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
}

pub(crate) fn review_submission() -> Vec<Event> {
    let mut log = stopped_after_plan();
    let id = issue("12");
    let (w, _) = World::replay(&log);
    let mut workflow = w.workflows[&id].clone();
    workflow.runs = false;
    workflow.at_ms += 1;
    log.push(Event::WorkflowSet { workflow });
    let (w, _) = World::replay(&log);
    log.extend(w.events(None, &named(&w, &id, "implement")).unwrap());
    log.extend([
        prepared_watch(),
        started("carrot", Role::Author, "12"),
        Event::PullRequestReady {
            issue: id.clone(),
            pull: Some("57".into()),
            pulls: Default::default(),
            replies: vec![],
            tests: None,
        },
        Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "57".into(),
            head: "cafe".into(),
        },
        observed(&id, "cafe"),
    ]);
    log
}

pub(crate) fn observed(id: &IssueId, head: &str) -> Event {
    Event::PullReadiness {
        issue: id.clone(),
        repo: id.project.clone(),
        withdrawn: false,
        observation: crate::workflow::PullReadiness {
            number: "57".into(),
            head: head.into(),
            draft: false,
            conflicting: false,
            checks: crate::workflow::PullChecks::Passed,
        },
    }
}

pub(crate) fn seat_ack(w: &World, id: &IssueId, name: &str, seat: Option<&str>) -> [Event; 2] {
    let r = w.issues[id].review_request().unwrap();
    [
        started(name, r.role.unwrap(), &id.key),
        Event::AgentStage {
            location: None,
            agent: AgentId::new(name),
            stage: r.stage.clone(),
            execution: r.execution,
            seat: seat.map(str::to_owned),
        },
    ]
}
