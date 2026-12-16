//! A review under the rules after [`Event::LoopRulesChanged`]: a recorded block
//! goes to the arbiter, whose ruling is final and reaches every running agent.

pub(crate) use temet_work_command::fixture::world_one_round::{
    BELL, LAMP, arbitrating, block, flow_world, push_event, rule, run_cmd, start_role,
    starts_a_reviewer, under_new_rules, write_plan_with_result,
};

use crate::command::Commands as _;

use super::*;
use crate::command::Command;
use crate::event::Verdict;
use crate::model::Plan;
use crate::tell::tests::{agent, watch_12};

#[path = "finding_tests.rs"]
mod findings;

#[test]
fn a_block_goes_to_the_arbiter_at_once_and_its_ruling_sends_back_only_the_upheld_points() {
    a_block_whose_points_name_no_done_when_is_taken_as_an_approve();
    a_recorded_block_goes_to_the_arbiter_at_once();
    a_ruling_with_one_point_upheld_and_one_rejected_sends_the_author_only_the_upheld_point();
    a_ruling_with_no_point_upheld_merges();
    a_ruling_that_leaves_a_point_unruled_is_refused();
    plan_review_rounds_dispute_fix_and_replay();
    let id = IssueId::new("ankh", "12");
    let (mut w, _) = World::replay(&crate::world::tests::review_submission());
    let start = |w: &World| {
        w.events(None, &crate::world::tests::named(w, &id, "review"))
            .unwrap()
            .remove(0)
    };
    w.apply(&start(&w));
    let rev = w.issues[&id].active_review().unwrap();
    let vote = Event::SeatReviewRecorded {
        issue: id.clone(),
        stage: rev.stage.clone(),
        generation: rev.generation,
        round: rev.round,
        seat: "angua".into(),
        agent: None,
        verdict: Verdict::Block {
            points: vec![LAMP.into()],
        },
        failed: vec![1],
        open: vec![],
        dispute: true,
        report: None,
    };
    assert!(
        !w.apply(&vote)
            .iter()
            .any(|e| matches!(e, Effect::StartAgent { .. }))
    );
    assert!(w.issues[&id].review_request().is_none());
    let pending = w.missing().start;
    assert!(
        !pending.iter().any(|e| matches!(
            e,
            Effect::StartAgent { .. }
                | Effect::StartReview { .. }
                | Effect::RequestFix { .. }
                | Effect::Merge { .. }
                | Effect::RunStage { .. }
        )),
        "{pending:?}"
    );
    assert!(matches!(
        w.apply(&start(&w)).as_slice(),
        [Effect::StartAgent {
            role: Role::Arbiter,
            ..
        }]
    ));
    assert!(!w.workflows[&id].runs);
}

fn a_block_whose_points_name_no_done_when_is_taken_as_an_approve() {
    let mut w = under_new_rules();
    let effects = block(&mut w, None);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Merging);
    assert!(
        effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
    let review = i.reviews.last().expect("recorded");
    assert!(review.approve && !review.blocks(), "{review:?}");
    assert_eq!(review.points, [LAMP, BELL], "the advice is kept");
}

fn a_recorded_block_goes_to_the_arbiter_at_once() {
    let mut w = under_new_rules();
    let effects = block(&mut w, Some(vec![1]));
    assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 1 });
    let arbiters = effects
        .iter()
        .filter(|e| {
            matches!(
                e,
                Effect::StartAgent {
                    role: Role::Arbiter,
                    ..
                }
            )
        })
        .count();
    assert_eq!(arbiters, 1, "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. })),
        "{effects:?}"
    );
}

fn a_ruling_with_one_point_upheld_and_one_rejected_sends_the_author_only_the_upheld_point() {
    let mut w = arbitrating();
    rule(
        &mut w,
        "1 upheld: the dusk test fails at lamp.rs:12\n2 rejected: no done-when asks for a bell",
    );
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    assert_eq!(
        i.fix,
        [format!("{LAMP}\nUpheld: the dusk test fails at lamp.rs:12")]
    );
    let ruling = w.decisions.values().last().expect("ruled");
    assert_eq!(ruling.kind, DecisionKind::Ruling { approve: false });
}

fn a_ruling_with_no_point_upheld_merges() {
    let mut w = arbitrating();
    let (_, effects) = rule(&mut w, "1 rejected: the lamp is lit\n2 rejected: no bell");
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
    assert!(
        effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
}

fn a_ruling_that_leaves_a_point_unruled_is_refused() {
    let w = arbitrating();
    let command = Command::Rule {
        issue: watch_12(),
        approve: false,
        reason: "1 upheld: the dusk test fails".into(),
        question: None,
    };
    let why = w
        .events(Some(&agent("arbiter-1")), &command)
        .expect_err("refused");
    assert!(
        why.contains("rules 1 points and watch#12's block has 2"),
        "{why}"
    );
}

fn plan_review_rounds_dispute_fix_and_replay() {
    let flow = r#"
[[stage]]
name = "plan"
brief = "Write the plan."

[[stage]]
name = "plan-review"
reviewers = ["vimes", "vetinari"]
rounds = 2
brief = "Review the plan."

[[stage]]
name = "implement"
checkout = "worktree"
brief = "Implement the plan."

[[stage]]
name = "review"
reviewers = ["vimes"]
rounds = 1

[[stage]]
name = "merge"
merge = "squash"
"#;
    let (mut w, mut log) = flow_world(flow);
    let (refiner1, _) = start_role(&mut w, &mut log, Role::Refiner, None);

    let note1 = "01950000-0000-7000-8000-000000000101";
    let effects = write_plan_with_result(&mut w, &mut log, &refiner1, note1, "Plan draft 1");
    assert_eq!(effects.iter().filter(|e| starts_a_reviewer(e)).count(), 2);

    let (rev1, l1) = start_role(&mut w, &mut log, Role::Reviewer, None);
    let (rev2, l2) = start_role(&mut w, &mut log, Role::Reviewer, None);
    assert!(l1.brief.task.contains("You are Sam Vimes") && l1.brief.task.contains(note1));
    assert!(l2.brief.task.contains("You are Vetinari") && l2.brief.task.contains(note1));

    let id = watch_12();
    let view = crate::view::issue_view(&w, &w.issues[&id]);
    assert_eq!(view.column.as_deref(), Some("plan-review"));
    assert_eq!(view.stages[1].round, 1);
    assert!(
        w.runs_of(&id)
            .iter()
            .any(|group| { group.name.as_deref() == Some("plan-review") && group.runs.len() == 2 })
    );

    let approve = Command::Review {
        issue: watch_12(),
        verdict: Verdict::Approve,
        failed: Vec::new(),
        open: Vec::new(),
    };
    run_cmd(&mut w, &mut log, &rev1, &approve);
    let block1 = Command::Review {
        issue: watch_12(),
        verdict: Verdict::Block {
            points: vec!["add dusk check".into()],
        },
        failed: Vec::new(),
        open: Vec::new(),
    };
    let rev_effects = run_cmd(&mut w, &mut log, &rev2, &block1);
    assert_eq!(w.issues[&watch_12()].stage, Stage::Refining);
    assert!(
        !rev_effects.iter().any(|e| matches!(
            e,
            Effect::StartAgent {
                role: Role::Arbiter,
                ..
            }
        )),
        "round 1 below cap 2 must not arbitrate: {rev_effects:?}"
    );
    assert!(
        w.events(Some(&rev1), &approve).is_err(),
        "stale seat rejected after REVISE"
    );

    let view = crate::view::issue_view(&w, &w.issues[&id]);
    let rows: Vec<_> = view
        .stages
        .iter()
        .map(|row| (row.stage.as_str(), row.round))
        .collect();
    assert_eq!(
        rows,
        [
            ("plan", 2),
            ("plan-review", 1),
            ("implement", 0),
            ("review", 0),
            ("merge", 0)
        ]
    );
    assert_eq!(view.column.as_deref(), Some("plan"));
    assert_eq!(
        view.stages[0].sent_back_from.as_deref(),
        Some("plan-review")
    );
    assert_eq!(view.stages[1].look, crate::view::StageLook::Waiting);

    let (refiner2, ref2_launch) = start_role(&mut w, &mut log, Role::Refiner, None);
    assert!(
        ref2_launch.brief.task.contains("add dusk check"),
        "{}",
        ref2_launch.brief.task
    );
    let stale_plan = Command::Plan {
        issue: watch_12(),
        plan: Plan {
            checks: vec![crate::model::Check {
                done_when: "the lamp lights at dusk".into(),
                proven_by: "cargo test lamp_dusk".into(),
                state: None,
            }],
            ..Plan::default()
        },
    };
    assert!(
        w.events(Some(&refiner2), &stale_plan).is_err(),
        "plan without fresh result note is refused after REVISE"
    );
    run_cmd(
        &mut w,
        &mut log,
        &refiner2,
        &Command::Note {
            issue: watch_12(),
            id: "01950000-0000-7000-8000-000000000102".into(),
            kind: "finding".into(),
            text: "Not a result note".into(),
            replaces: None,
            step: None,
        },
    );
    assert!(
        w.events(Some(&refiner2), &stale_plan).is_err(),
        "finding note does not satisfy result-note requirement"
    );

    let note2 = "01950000-0000-7000-8000-000000000103";
    let r2_effects = write_plan_with_result(&mut w, &mut log, &refiner2, note2, "Plan draft 2");
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 2 });
    assert_eq!(
        r2_effects.iter().filter(|e| starts_a_reviewer(e)).count(),
        2
    );

    let (rev3, l3) = start_role(&mut w, &mut log, Role::Reviewer, None);
    let (rev4, l4) = start_role(&mut w, &mut log, Role::Reviewer, None);
    assert!(l3.brief.task.contains(note2) && !l3.brief.task.contains("Plan draft 1"));
    assert!(l4.brief.task.contains(note2));
    assert!(
        w.events(Some(&rev1), &approve).is_err(),
        "old execution reviewer rejected"
    );

    let dispute = Command::Arbitrate {
        issue: watch_12(),
        text: "Does dusk check need a fake clock?".into(),
        options: vec!["yes".into(), "no".into()],
    };
    let q_effects = run_cmd(&mut w, &mut log, &rev3, &dispute);
    assert_eq!(
        q_effects
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Arbiter,
                    ..
                }
            ))
            .count(),
        1
    );
    let (q_arb, q_launch) = start_role(&mut w, &mut log, Role::Arbiter, None);
    assert!(
        q_launch
            .brief
            .task
            .contains(&crate::flow::unnamed_role("arbiter")),
        "{}",
        q_launch.brief.task
    );
    assert!(
        q_launch
            .brief
            .task
            .contains("You rule on one issue whose review rounds ran out"),
        "{}",
        q_launch.brief.task
    );
    run_cmd(
        &mut w,
        &mut log,
        &q_arb,
        &Command::Rule {
            issue: watch_12(),
            approve: true,
            reason: "Use a fake clock.".into(),
            question: Some(1),
        },
    );
    push_event(
        &mut w,
        &mut log,
        Event::AgentChanged {
            agent: q_arb,
            state: AgentState::Ended,
            lost: false,
        },
    );

    run_cmd(
        &mut w,
        &mut log,
        &rev3,
        &Command::Review {
            issue: watch_12(),
            verdict: Verdict::Block {
                points: vec![LAMP.into()],
            },
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
    let cap_effects = run_cmd(
        &mut w,
        &mut log,
        &rev4,
        &Command::Review {
            issue: watch_12(),
            verdict: Verdict::Block {
                points: vec![BELL.into()],
            },
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 2 });
    assert_eq!(
        cap_effects
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Arbiter,
                    ..
                }
            ))
            .count(),
        1
    );
    let record = w.issues[&watch_12()].reviews.last().unwrap();
    assert_eq!(record.points, [LAMP, BELL]);
    assert!(record.reviewer.is_none());
    let (arb, arb_launch) = start_role(&mut w, &mut log, Role::Arbiter, None);
    assert!(
        arb_launch
            .brief
            .task
            .contains(&crate::flow::unnamed_role("arbiter")),
        "{}",
        arb_launch.brief.task
    );
    run_cmd(
        &mut w,
        &mut log,
        &arb,
        &Command::Rule {
            issue: watch_12(),
            approve: false,
            reason: "1 upheld: lamp check is missing\n2 rejected: bell is out of scope".into(),
            question: None,
        },
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::Refining);
    assert_eq!(
        w.issues[&watch_12()].fix,
        [format!("{LAMP}\nUpheld: lamp check is missing")]
    );

    let (replayed, _) = World::replay(&log);
    assert_eq!(replayed.issues[&watch_12()], w.issues[&watch_12()]);
    let reloaded = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(reloaded.issues[&watch_12()], w.issues[&watch_12()]);

    let (refiner3, ref3_launch) = start_role(&mut w, &mut log, Role::Refiner, None);
    assert!(ref3_launch.brief.task.contains("lamp check is missing"));
    assert!(!ref3_launch.brief.task.contains(BELL));

    let note3 = "01950000-0000-7000-8000-000000000104";
    let pass_effects = write_plan_with_result(&mut w, &mut log, &refiner3, note3, "Plan draft 3");
    assert!(
        !pass_effects.iter().any(starts_a_reviewer),
        "{pass_effects:?}"
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::Working);
    for _ in 0..3 {
        assert!(!w.missing().start.iter().any(starts_a_reviewer));
    }
}
