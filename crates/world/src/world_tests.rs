use super::*;
use crate::event::{Event, Verdict};
pub(crate) use crate::fixture::world::{
    approve_12, arbitrating, area_events, area_issue, area_world, author, block, checks,
    ci_running, ended, folder, gld, group, in_review, issue, merged, merging_two, on_watch_12,
    overturned, pid, plan_two, planned, pull_ready, ready_both, refiner, ruling, stage, started,
    starts_an_arbiter, stop, sync, told_a_reviewer, two_repo_plan, two_repos_planned, verdict,
    waited_on, watch_12, working_on_one,
};
use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId,
};
use crate::model::{Decision, DecisionKind, Plan, Role, Stage};
pub(crate) use crate::run_world_cases;

pub fn a_plan_blocker_holds_the_author_until_the_observed_link_is_removed() {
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

#[test]
fn dependency_order_and_author_placement_cases() {
    run_world_cases!(
        refines_one_issue_at_a_time_in_milestone_then_tracker_order_dependencies_first,
        refines_and_starts_a_dependency_first_even_one_another_group_takes,
        a_plan_blocker_holds_the_author_until_the_observed_link_is_removed,
    );
}

#[test]
fn review_round_and_ruling_cases() {
    run_world_cases!(
        review_blocks_go_back_to_the_author_then_an_arbiter_and_an_old_rounds_verdict_changes_nothing,
        an_area_reviewer_is_told_to_read_each_pull_request_even_when_one_is_not_on_record,
        an_author_hears_its_fixes_until_it_has_a_new_one_in_its_brief_and_a_reopened_issue_is_worked_again,
        a_ci_failure_refused_merge_or_conflict_keeps_the_review_round_and_a_conflict_fix_names_rules_push_and_ready,
    );
}

#[test]
fn reviewer_and_arbiter_transition_cases() {
    run_world_cases!(
        an_approving_reviewer_is_not_waited_on_replaced_or_told_again,
        a_reviewer_starts_at_the_ready_while_ci_runs_and_red_ci_goes_back_to_the_author,
        an_approving_arbiter_is_not_waited_on_or_replaced_and_a_later_block_leaves_it_to_rule,
        a_send_back_or_conflict_stops_the_arbiter_uses_no_start_and_the_next_block_starts_only_one,
    );
}

#[test]
fn pull_request_close_and_recovery_cases() {
    run_world_cases!(
        merges_once_review_and_checks_pass_closes_and_frees_the_folder_and_failures_or_rulings_send_it_back,
        closing_an_issue_frees_its_folder_or_finishes_it_and_the_same_events_give_the_same_state,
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
        a_new_pull_request_in_a_merged_repository_merges_again_and_a_close_after_the_first_merge_drops_nothing,
        an_issue_takes_every_folder_on_the_first_repositorys_machine_or_none,
        readers_run_in_the_readers_folder_without_holding_one_and_folder_clones_sets_its_flag,
    );
}

pub fn refines_one_issue_at_a_time_in_milestone_then_tracker_order_dependencies_first() {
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

pub fn refines_and_starts_a_dependency_first_even_one_another_group_takes() {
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

pub fn review_blocks_go_back_to_the_author_then_an_arbiter_and_an_old_rounds_verdict_changes_nothing()
 {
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
        assert_eq!(
            w.apply(&pr),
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

pub fn merges_once_review_and_checks_pass_closes_and_frees_the_folder_and_failures_or_rulings_send_it_back()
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

pub fn closing_an_issue_frees_its_folder_or_finishes_it_and_the_same_events_give_the_same_state() {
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

/// What a reviewer of an issue that changes several repositories is told,
/// whatever else its brief or next-round message says.
const READ_EACH_FROM_THE_CODE_HOST: &str = "It changes several repositories. Review every pull request listed here, in this order. \
     `temet-work change guild#GLD-12` prints the change of each one that has not merged, in this \
     order, from the code host; `temet-work change guild#GLD-12 REPO`, with REPO one of the ids \
     listed, prints one of them. One marked merged already is on the default branch and is not \
     reviewed again. Your approve covers every one that has not merged, so approve only when each \
     of them holds.";

pub fn an_area_reviewer_is_told_to_read_each_pull_request_even_when_one_is_not_on_record() {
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

pub fn the_newest_agent_hears_a_closed_issue_frees_its_folder_once_its_agents_end_and_a_moved_folder_is_updated()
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

pub fn an_author_hears_its_fixes_until_it_has_a_new_one_in_its_brief_and_a_reopened_issue_is_worked_again()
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

pub fn a_ci_failure_refused_merge_or_conflict_keeps_the_review_round_and_a_conflict_fix_names_rules_push_and_ready()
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

pub fn an_approving_reviewer_is_not_waited_on_replaced_or_told_again() {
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

pub fn a_reviewer_starts_at_the_ready_while_ci_runs_and_red_ci_goes_back_to_the_author() {
    let round = |round| Effect::StartReview {
        issue: issue("1"),
        round,
    };
    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    let ready = w.apply(&Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    assert_eq!(ready, vec![round(1)]);
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
    assert_eq!(w.missing().start, vec![round(1)]);
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    assert!(w.issues[&issue("1")].told, "its brief holds the round");
    assert_eq!(w.apply(&checks(true)), vec![]);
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
    effects.extend(w.missing().start);
    assert!(!effects.contains(&round(1)), "{effects:?}");
    assert_eq!(
        w.apply(&pull_ready()),
        vec![round(1)],
        "the next ready is still round 1"
    );

    let mut w = in_review();
    w.apply(&block(1));
    assert_eq!(w.apply(&pull_ready()), vec![round(2)]);
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 2 });
    let running = w.running(&issue("1"), Role::Reviewer).map(|a| a.id.clone());
    assert_eq!(running, Some(AgentId::new("reviewer-1")));
    assert!(!w.issues[&issue("1")].told);
    assert!(!waited_on(&w, "reviewer-1"), "not reminded until told");
    assert_eq!(w.missing().start, vec![round(2)]);
    assert_eq!(w.apply(&checks(true)), vec![round(2)], "still not told");
}

pub fn an_approving_arbiter_is_not_waited_on_or_replaced_and_a_later_block_leaves_it_to_rule() {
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

fn arbiter() -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Arbiter,
        issue: issue("1"),
        folder: None,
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

pub fn a_send_back_or_conflict_stops_the_arbiter_uses_no_start_and_the_next_block_starts_only_one()
{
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

pub fn a_lost_merge_is_asked_for_again_and_a_tracker_close_while_merging_does_not_finish_it() {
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

pub fn an_older_log_replays_as_done_at_the_merge_and_an_ended_agent_stays_ended_after_a_late_update()
 {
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

pub fn a_group_takes_an_areas_issues_and_projects_and_works_one_in_its_plans_first_repository() {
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

pub fn an_issue_holds_and_its_author_is_told_a_folder_per_repository_and_a_close_releases_them_all()
{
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

pub fn briefs_checks_and_conflicts_name_every_pull_request_or_the_repository_at_fault() {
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

pub fn merges_go_in_the_plans_order_keep_a_refused_one_on_record_and_resume_after_a_replay() {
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

pub fn a_new_pull_request_in_a_merged_repository_merges_again_and_a_close_after_the_first_merge_drops_nothing()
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

pub fn an_issue_takes_every_folder_on_the_first_repositorys_machine_or_none() {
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

pub fn readers_run_in_the_readers_folder_without_holding_one_and_folder_clones_sets_its_flag() {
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

#[path = "project_pause_tests.rs"]
mod project_pause;

#[path = "world_disk_tests.rs"]
mod disk;

#[path = "tests_changed_tests.rs"]
mod tests_changed;

#[path = "world_readers_tests.rs"]
mod readers;

#[path = "world_person_stop_tests.rs"]
mod person_stop;

#[path = "world_pieces_tests.rs"]
mod pieces;
