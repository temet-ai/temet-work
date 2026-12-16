use super::*;
use crate::command::Command;
use crate::command::Commands as _;
use crate::event::{Event, Verdict};
pub(crate) use crate::fixture::world::{
    CLOSED_57, apply_all, block_12, closed_57, failed_rust_12, named, observed, pull_57_ready,
    ready_12, review_submission, run_ready, stopped_after_plan, watch_12_ci_running_57,
    watch_12_merging_57,
};
use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId,
};
use crate::model::{Decision, DecisionKind, Plan, Role, Stage};
pub use temet_work_world::fixture::world::{
    approve_12, arbitrating, author, block, ended, folder, gld, group, in_review, issue, merged,
    merging_two, on_watch_12, overturned, passed_12, pid, plan_two, planned, refiner, ruling,
    stage, started, sync, two_repos_planned, verdict, waited_on, watch_12, watch_12_working,
    working_on_one,
};
pub(crate) use temet_work_world::fixture::world::{
    checks, launched_task, pull_ready, ready_both, told_a_reviewer,
};
pub use temet_work_world::run_world_cases;

#[test]
fn dependency_order_and_author_placement_cases() {
    run_world_cases!(
        starts_authors_in_scope_on_a_free_folder_one_issue_to_a_folder_once_dependencies_are_done,
    );
}

#[test]
fn review_round_and_ruling_cases() {
    run_world_cases!(
        overturning_a_decision_moves_its_issue_by_its_stage_and_a_repeat_or_unknown_option_changes_nothing,
        an_author_replacing_one_is_given_the_pull_request_to_fix_unless_it_replaced_one_after_a_block,
        a_reviewer_of_one_or_several_repositories_is_given_the_replacement_of_a_closed_pull_request,
        a_block_point_naming_a_repository_reaches_the_author_and_a_single_repository_reviewer_is_told_as_before,
    );
}

#[test]
fn reviewer_and_arbiter_transition_cases() {
    run_world_cases!(
        the_next_round_waits_on_its_reviewer_and_a_repeated_round_1_is_sent_again_unless_approved,
    );
}

#[test]
fn pull_request_close_and_recovery_cases() {
    run_world_cases!(
        each_repositorys_branch_is_kept_named_in_a_conflict_and_its_closed_pull_request_reopened_or_replaced_there,
        a_pull_request_closed_after_ci_failed_is_dropped_and_a_missing_agent_is_started_until_three_have_ended,
    );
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

pub fn overturning_a_decision_moves_its_issue_by_its_stage_and_a_repeat_or_unknown_option_changes_nothing()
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

/// What an author on issue 1 is told of its pull request 57.
const GIVEN_57: &str = "- ankh (ankh-morpork/watch): pull request 57\n\
                        Push your fixes to that pull request's branch. Do not open another pull \
                        request.\n";

pub fn an_author_replacing_one_is_given_the_pull_request_to_fix_unless_it_replaced_one_after_a_block()
 {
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

pub fn a_reviewer_of_one_or_several_repositories_is_given_the_replacement_of_a_closed_pull_request()
{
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

pub fn a_block_point_naming_a_repository_reaches_the_author_and_a_single_repository_reviewer_is_told_as_before()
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

pub fn each_repositorys_branch_is_kept_named_in_a_conflict_and_its_closed_pull_request_reopened_or_replaced_there()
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

pub fn a_pull_request_closed_after_ci_failed_is_dropped_and_a_missing_agent_is_started_until_three_have_ended()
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
    let next = Effect::StartReview {
        issue: issue("1"),
        round: 2,
    };
    assert_eq!(w.apply(&pull_ready()), vec![next.clone()]);
    assert!(!waited_on(&w, "reviewer-1"), "not told yet");
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    assert!(waited_on(&w, "reviewer-1"), "told while CI runs");
    assert_eq!(w.apply(&checks(true)), vec![], "told once");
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
        assert_eq!(w.apply(&checks(true)), vec![], "{path}: told before CI");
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

#[path = "world_scope_tests.rs"]
mod scope;

#[path = "world_milestone_tests.rs"]
mod milestone;

#[path = "world_disk_tests.rs"]
mod disk;

#[path = "tests_changed_tests.rs"]
mod tests_changed;

#[path = "world_readers_tests.rs"]
mod readers;

#[path = "world_refine_tests.rs"]
mod refine;

#[path = "world_assign_tests.rs"]
mod assign;

#[path = "world_person_merge_tests.rs"]
mod person_merge;
