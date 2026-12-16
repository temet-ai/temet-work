//! A review under the rules after [`Event::LoopRulesChanged`]: a recorded block
//! goes to the arbiter, whose ruling is final and reaches every running agent.

use super::*;
use crate::command::Command;
use crate::event::Verdict;
use crate::model::Plan;
use crate::tell::tests::{agent, in_review, started, watch_12};

const LAMP: &str = "the lamp at the Watch House stays dark: the dusk test fails";
const BELL: &str = "the bell is rung by hand";

fn block(w: &mut World, failed: Option<Vec<usize>>) -> Vec<Effect> {
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Block {
            points: vec![LAMP.into(), BELL.into()],
        },
        failed,
        open: None,
    })
}

fn under_new_rules() -> World {
    let (mut w, _) = in_review();
    w.apply(&Event::LoopRulesChanged);
    w
}

fn arbitrating() -> World {
    let mut w = under_new_rules();
    block(&mut w, Some(vec![1]));
    w.apply(&started("arbiter-1", Role::Arbiter));
    w
}

fn rule(w: &mut World, reason: &str) -> (Vec<Event>, Vec<Effect>) {
    let command = Command::Rule {
        issue: watch_12(),
        approve: false,
        reason: reason.into(),
        question: None,
    };
    let events = w
        .events(Some(&agent("arbiter-1")), &command)
        .expect("ruled");
    let effects = events.iter().flat_map(|e| w.apply(e)).collect();
    (events, effects)
}

fn starts_a_reviewer(e: &Effect) -> bool {
    matches!(
        e,
        Effect::StartReview { .. }
            | Effect::StartAgent {
                role: Role::Reviewer,
                ..
            }
    )
}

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

#[test]
fn after_a_fix_ruling_the_next_head_merges_with_no_reviewer_and_nothing_waits_on_a_person() {
    a_fix_ruling_then_the_authors_next_head_passing_ci_tries_the_merge_with_no_reviewer();
    a_ruling_sends_a_message_that_asks_no_answer_to_each_running_agent_of_the_issue();
    a_ruling_waiting_for_a_reviewer_that_ended_starts_no_reviewer();
    ok_done_and_a_ruling_ask_no_answer_and_any_other_message_does();
    an_older_log_with_a_block_in_round_1_then_ready_replays_to_the_same_issue();
    a_fix_ruling_waives_the_review_and_leaves_nothing_waiting_on_a_person();
    distinct_stage_caps_code_review_rewind_and_compatibility();
    consecutive_code_reviews_keep_their_own_verdicts();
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

fn a_fix_ruling_then_the_authors_next_head_passing_ci_tries_the_merge_with_no_reviewer() {
    let mut w = arbitrating();
    let (_, mut seen) = rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    let ready = Command::Ready {
        issue: watch_12(),
        pull: None,
        pulls: Default::default(),
        replies: vec!["lit the lamp".into(), "rejected by the ruling".into()],
    };
    for e in w.events(Some(&agent("author-1")), &ready).expect("ready") {
        seen.extend(w.apply(&e));
    }
    assert!(!w.missing().start.iter().any(starts_a_reviewer));
    let passed = w.apply(&Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: Vec::new(),
        on_main: Vec::new(),
    });
    assert!(
        passed.contains(&Effect::Merge { issue: watch_12() }),
        "{passed:?}"
    );
    seen.extend(passed);
    assert!(!seen.iter().any(starts_a_reviewer), "{seen:?}");
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
}

fn a_ruling_sends_a_message_that_asks_no_answer_to_each_running_agent_of_the_issue() {
    let mut w = arbitrating();
    let (events, effects) = rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    let sent: Vec<Role> = events
        .iter()
        .filter_map(|e| match e {
            Event::MessageSent { message } if message.from_role == Role::Arbiter => {
                Some(message.to)
            }
            _ => None,
        })
        .collect();
    assert_eq!(sent, [Role::Author, Role::Reviewer]);
    for to in ["author-1", "reviewer-1"] {
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::Tell { agent: a, .. } if *a == agent(to))),
            "{to}: {effects:?}"
        );
    }
    let message = &w.issues[&watch_12()].messages[0];
    assert!(
        message.text.contains("1 upheld: the dusk test fails"),
        "{}",
        message.text
    );
    let typed = crate::brief::told(message);
    assert!(typed.contains("which asks for no answer"), "{typed}");
    assert!(!typed.contains("Answer it before you go on"), "{typed}");
}

fn a_ruling_waiting_for_a_reviewer_that_ended_starts_no_reviewer() {
    let mut w = arbitrating();
    rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    w.apply(&crate::tell::tests::ended("reviewer-1"));
    assert!(!w.missing().start.iter().any(starts_a_reviewer));
    assert!(!w.deliveries(&watch_12()).iter().any(|e| matches!(
        e,
        Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }
    )));
}

fn ok_done_and_a_ruling_ask_no_answer_and_any_other_message_does() {
    for text in [
        "ok",
        "OK.",
        "done 1a2b3c",
        "Done: 1a2b3c",
        "The arbiter's ruling on watch#12, final: it merges.",
    ] {
        assert!(!crate::brief::asks_answer(text), "{text}");
    }
    for text in [
        "okay, why the bell?",
        "no: the dusk test passes",
        "Is the lamp lit at dusk?",
    ] {
        assert!(crate::brief::asks_answer(text), "{text}");
    }
    let question = crate::model::Message {
        n: 1,
        issue: watch_12(),
        from: agent("arbiter-1"),
        from_role: Role::Arbiter,
        to: Role::Author,
        text: "Is the lamp lit at dusk?".into(),
        at: 0,
        heard_by: None,
        change: None,
        not_heard: None,
        peer: None,
    };
    assert!(crate::brief::told(&question).contains("Answer it before you go on"));
}

fn an_older_log_with_a_block_in_round_1_then_ready_replays_to_the_same_issue() {
    let (mut w, mut log) = in_review();
    let blocked = Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: watch_12(),
        round: 1,
        verdict: Verdict::Block {
            points: vec![LAMP.into()],
        },
        failed: None,
        open: None,
    };
    w.apply(&blocked);
    log.push(blocked);
    let ready = Command::Ready {
        issue: watch_12(),
        pull: None,
        pulls: Default::default(),
        replies: vec!["lit the lamp".into()],
    };
    for e in w.events(Some(&agent("author-1")), &ready).expect("ready") {
        w.apply(&e);
        log.push(e);
    }
    let mut replayed = World::default();
    replayed.catalog.clone_from(&w.catalog);
    for e in &log {
        replayed.apply(e);
    }
    let before = replayed.issues[&watch_12()].clone();
    assert_eq!(before.stage, Stage::InReview { round: 2 });
    assert_eq!(before.reviews.len(), 1);
    assert!(before.reviews[0].blocks());
    assert_eq!(before.reviews[0].replies, ["lit the lamp"]);
    replayed.apply(&Event::LoopRulesChanged);
    assert_eq!(replayed.issues[&watch_12()], before);
}

fn a_fix_ruling_waives_the_review_and_leaves_nothing_waiting_on_a_person() {
    let mut w = arbitrating();
    rule(&mut w, "1 upheld: the dusk test fails\n2 rejected: no bell");
    let i = &w.issues[&watch_12()];
    assert!(i.review_waived);
    assert_eq!(w.waits(i), None);
}

fn flow_world(flow_toml: &str) -> (World, Vec<Event>) {
    let mut w = World {
        readers: Some(std::path::PathBuf::from("/srv/readers")),
        ..Default::default()
    };
    let mut log = Vec::new();
    let briefs: std::collections::BTreeMap<String, String> = [
        (crate::flow::FILE.to_string(), flow_toml.to_string()),
        (
            crate::flow::default_facts().agent_path("vimes"),
            "You are Sam Vimes. Check fit.".to_string(),
        ),
        (
            crate::flow::default_facts().agent_path("vetinari"),
            "You are Vetinari. Check done-when.".to_string(),
        ),
    ]
    .into();
    let init = [
        Event::ProjectAdded {
            project: ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: Some("fake".into()),
            repo: None,
        },
        Event::ProjectFileRead {
            project: ProjectId::new("watch"),
            commit: "c0ffee12".into(),
            text: None,
            briefs,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("watch")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("watch"),
            machine: MachineId::new(LOCAL),
            path: "/srv/watch/f1".into(),
            kind: Default::default(),
        },
        Event::LoopRulesChanged,
        Event::IssueSynced {
            labels: None,
            issue: watch_12(),
            title: "Keep the watch lamp lit".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 12,
            from_outside: false,
            closed: false,
        },
    ];
    for e in init {
        w.apply(&e);
        log.push(e);
    }
    (w, log)
}

fn push_event(w: &mut World, log: &mut Vec<Event>, e: Event) -> Vec<Effect> {
    let effects = w.apply(&e);
    log.push(e);
    effects
}

fn run_cmd(w: &mut World, log: &mut Vec<Event>, by: &AgentId, cmd: &Command) -> Vec<Effect> {
    let events = w
        .events(Some(by), cmd)
        .unwrap_or_else(|e| panic!("{by} refused on {cmd:?}: {e}"));
    events
        .into_iter()
        .flat_map(|e| push_event(w, log, e))
        .collect()
}

fn start_role(
    w: &mut World,
    log: &mut Vec<Event>,
    role: Role,
    folder: Option<&str>,
) -> (AgentId, crate::launch::Launch) {
    let folder_id = folder.map(FolderId::new);
    let launch = w
        .launch(
            &GroupId::new("watch"),
            role,
            &watch_12(),
            folder_id.as_ref(),
        )
        .expect("launch");
    let id = launch.agent.clone();
    push_event(
        w,
        log,
        Event::AgentStarted {
            agent: id.clone(),
            group: GroupId::new("watch"),
            role,
            issue: Some(watch_12()),
            machine: launch.machine.clone(),
            folder: folder_id,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            effort: None,
            session_id: None,
            brief: None,
            base: None,
            issue_text: None,
        },
    );
    (id, launch)
}

fn write_plan_with_result(
    w: &mut World,
    log: &mut Vec<Event>,
    refiner: &AgentId,
    note_id: &str,
    note_text: &str,
) -> Vec<Effect> {
    run_cmd(
        w,
        log,
        refiner,
        &Command::Note {
            issue: watch_12(),
            id: note_id.into(),
            kind: "result".into(),
            text: note_text.into(),
            replaces: None,
            step: None,
        },
    );
    run_cmd(
        w,
        log,
        refiner,
        &Command::Plan {
            issue: watch_12(),
            plan: Plan {
                checks: vec![crate::model::Check {
                    done_when: "the lamp lights at dusk".into(),
                    proven_by: "cargo test lamp_dusk".into(),
                    state: None,
                }],
                ..Plan::default()
            },
        },
    )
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

fn distinct_stage_caps_code_review_rewind_and_compatibility() {
    let cases = [
        (
            "omitted plan-review and rounds defaults to cap 1",
            r#"
[[stage]]
name = "draft"

[[stage]]
name = "build"
checkout = "worktree"

[[stage]]
name = "audit"
reviewers = ["vimes"]

[[stage]]
name = "land"
merge = "squash"
"#,
            1u8,
            false,
        ),
        (
            "code review rounds 2 allows one revision then arbitrates",
            r#"
[[stage]]
name = "draft"

[[stage]]
name = "build"
checkout = "worktree"

[[stage]]
name = "audit"
reviewers = ["vimes"]
rounds = 2

[[stage]]
name = "land"
merge = "squash"
"#,
            2u8,
            false,
        ),
        (
            "code review with on_revise plan rewinds and invalidates downstream",
            r#"
[[stage]]
name = "plan"

[[stage]]
name = "plan-review"
reviewers = ["vimes"]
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
"#,
            2u8,
            true,
        ),
    ];

    for (name, flow_toml, cap, rewinds_to_plan) in cases {
        let (mut w, mut log) = flow_world(flow_toml);
        let (refiner, _) = start_role(&mut w, &mut log, Role::Refiner, None);
        write_plan_with_result(
            &mut w,
            &mut log,
            &refiner,
            "01950000-0000-7000-8000-000000000201",
            "Plan v1",
        );
        if rewinds_to_plan {
            let (pr_rev, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
            run_cmd(
                &mut w,
                &mut log,
                &pr_rev,
                &Command::Review {
                    issue: watch_12(),
                    verdict: Verdict::Approve,
                    failed: Vec::new(),
                    open: Vec::new(),
                },
            );
        }
        assert_eq!(w.issues[&watch_12()].stage, Stage::Working, "{name}");
        let (author1, _) = start_role(&mut w, &mut log, Role::Author, Some("f1"));
        run_cmd(
            &mut w,
            &mut log,
            &author1,
            &Command::Note {
                issue: watch_12(),
                id: "01950000-0000-7000-8000-000000000205".into(),
                kind: "result".into(),
                text: "Set the lamp timer to dusk.".into(),
                replaces: None,
                step: None,
            },
        );
        run_cmd(
            &mut w,
            &mut log,
            &author1,
            &Command::Ready {
                issue: watch_12(),
                pull: Some("42".into()),
                pulls: Default::default(),
                replies: Vec::new(),
            },
        );
        push_event(
            &mut w,
            &mut log,
            Event::ChecksFinished {
                issue: watch_12(),
                passed: true,
                failing: Vec::new(),
                on_main: Vec::new(),
            },
        );
        let (cr1, launch) = start_role(&mut w, &mut log, Role::Reviewer, None);
        assert!(
            launch.brief.task.contains("Set the lamp timer to dusk."),
            "{name}"
        );
        let block_cmd = Command::Review {
            issue: watch_12(),
            verdict: Verdict::Block {
                points: if rewinds_to_plan {
                    vec![LAMP.into(), BELL.into()]
                } else {
                    vec![LAMP.into()]
                },
            },
            failed: vec![1],
            open: Vec::new(),
        };
        let r1_effects = run_cmd(&mut w, &mut log, &cr1, &block_cmd);
        if cap == 1 {
            assert_eq!(
                w.issues[&watch_12()].stage,
                Stage::Arbitration { round: 1 },
                "{name}"
            );
            assert_eq!(
                r1_effects
                    .iter()
                    .filter(|e| matches!(
                        e,
                        Effect::StartAgent {
                            role: Role::Arbiter,
                            ..
                        }
                    ))
                    .count(),
                1,
                "{name}"
            );
        } else if !rewinds_to_plan {
            assert_eq!(
                w.issues[&watch_12()].stage,
                Stage::Fixing { round: 1 },
                "{name}"
            );
            run_cmd(
                &mut w,
                &mut log,
                &author1,
                &Command::Ready {
                    issue: watch_12(),
                    pull: None,
                    pulls: Default::default(),
                    replies: vec!["fixed lamp".into()],
                },
            );
            push_event(
                &mut w,
                &mut log,
                Event::ChecksFinished {
                    issue: watch_12(),
                    passed: true,
                    failing: Vec::new(),
                    on_main: Vec::new(),
                },
            );
            assert!(
                w.events(Some(&cr1), &block_cmd).is_err(),
                "previous execution"
            );
            let (cr2, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
            let r2_effects = run_cmd(&mut w, &mut log, &cr2, &block_cmd);
            assert_eq!(
                w.issues[&watch_12()].stage,
                Stage::Arbitration { round: 2 },
                "{name}"
            );
            assert_eq!(
                r2_effects
                    .iter()
                    .filter(|e| matches!(
                        e,
                        Effect::StartAgent {
                            role: Role::Arbiter,
                            ..
                        }
                    ))
                    .count(),
                1,
                "{name}"
            );
        } else {
            assert_eq!(w.issues[&watch_12()].stage, Stage::Refining, "{name}");
            assert!(w.issues[&watch_12()].folder.is_none(), "{name}");
            assert!(w.events(Some(&cr1), &block_cmd).is_err(), "stale reviewer");
            assert!(
                w.events(
                    Some(&author1),
                    &Command::Ready {
                        issue: watch_12(),
                        pull: Some("42".into()),
                        pulls: Default::default(),
                        replies: Vec::new(),
                    }
                )
                .is_err(),
                "stale author"
            );
            push_event(
                &mut w,
                &mut log,
                Event::AgentChanged {
                    agent: author1.clone(),
                    state: AgentState::Ended,
                    lost: false,
                },
            );
            let (refiner2, _) = start_role(&mut w, &mut log, Role::Refiner, None);
            let pr2_effects = write_plan_with_result(
                &mut w,
                &mut log,
                &refiner2,
                "01950000-0000-7000-8000-000000000202",
                "Plan v2",
            );
            assert_eq!(
                pr2_effects.iter().filter(|e| starts_a_reviewer(e)).count(),
                1,
                "invalidated plan-review must run again"
            );
            let (pr_rev2, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
            run_cmd(
                &mut w,
                &mut log,
                &pr_rev2,
                &Command::Review {
                    issue: watch_12(),
                    verdict: Verdict::Approve,
                    failed: Vec::new(),
                    open: Vec::new(),
                },
            );
            let (author2, _) = start_role(&mut w, &mut log, Role::Author, Some("f1"));
            run_cmd(
                &mut w,
                &mut log,
                &author2,
                &Command::Ready {
                    issue: watch_12(),
                    pull: Some("42".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                },
            );
            assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 2 });
            push_event(
                &mut w,
                &mut log,
                Event::ChecksFinished {
                    issue: watch_12(),
                    passed: true,
                    failing: Vec::new(),
                    on_main: Vec::new(),
                },
            );
            let (cr2, launch) = start_role(&mut w, &mut log, Role::Reviewer, None);
            assert!(
                launch.brief.task.contains(LAMP),
                "previous code point missing"
            );
            let r2_effects = run_cmd(
                &mut w,
                &mut log,
                &cr2,
                &Command::Review {
                    issue: watch_12(),
                    verdict: Verdict::Block { points: vec![] },
                    failed: vec![1],
                    open: vec![1],
                },
            );
            let records = &w.issues[&watch_12()].reviews;
            assert_eq!(records.last().unwrap().points, [LAMP]);
            assert!(records[records.len() - 2].states.is_empty());
            assert_eq!(
                records[records.len() - 3].states,
                [PointState::Open, PointState::Resolved]
            );
            assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 2 });
            assert_eq!(
                r2_effects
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
        }

        let (arb, _) = start_role(&mut w, &mut log, Role::Arbiter, None);
        run_cmd(
            &mut w,
            &mut log,
            &arb,
            &Command::Rule {
                issue: watch_12(),
                approve: false,
                reason: "1 upheld: fix lamp".into(),
                question: None,
            },
        );
        if rewinds_to_plan {
            assert_eq!(w.issues[&watch_12()].stage, Stage::Refining, "{name}");
            let running_author = w
                .agents
                .values()
                .filter(|a| a.role == Role::Author && a.state != AgentState::Ended)
                .map(|a| a.id.clone())
                .collect::<Vec<_>>();
            for a in running_author {
                push_event(
                    &mut w,
                    &mut log,
                    Event::AgentChanged {
                        agent: a,
                        state: AgentState::Ended,
                        lost: false,
                    },
                );
            }
            let (refiner3, _) = start_role(&mut w, &mut log, Role::Refiner, None);
            write_plan_with_result(
                &mut w,
                &mut log,
                &refiner3,
                "01950000-0000-7000-8000-000000000203",
                "Plan v3",
            );
            let (pr_rev3, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
            run_cmd(
                &mut w,
                &mut log,
                &pr_rev3,
                &Command::Review {
                    issue: watch_12(),
                    verdict: Verdict::Approve,
                    failed: Vec::new(),
                    open: Vec::new(),
                },
            );
            let (author3, _) = start_role(&mut w, &mut log, Role::Author, Some("f1"));
            let ready_effects = run_cmd(
                &mut w,
                &mut log,
                &author3,
                &Command::Ready {
                    issue: watch_12(),
                    pull: Some("42".into()),
                    pulls: Default::default(),
                    replies: Vec::new(),
                },
            );
            assert!(!ready_effects.iter().any(starts_a_reviewer), "{name}");
            assert!(!w.missing().start.iter().any(starts_a_reviewer), "{name}");
            assert_ne!(w.issues[&watch_12()].stage, Stage::Merging, "waits for CI");
            let merged = push_event(
                &mut w,
                &mut log,
                Event::ChecksFinished {
                    issue: watch_12(),
                    passed: true,
                    failing: Vec::new(),
                    on_main: Vec::new(),
                },
            );
            assert_eq!(
                merged
                    .iter()
                    .filter(|e| matches!(e, Effect::Merge { .. }))
                    .count(),
                1
            );
            assert!(!w.missing().start.iter().any(starts_a_reviewer));
            assert!(!merged.iter().any(starts_a_reviewer));
        } else {
            let ready_effects = run_cmd(
                &mut w,
                &mut log,
                &author1,
                &Command::Ready {
                    issue: watch_12(),
                    pull: None,
                    pulls: Default::default(),
                    replies: vec!["fixed lamp".into()],
                },
            );
            assert!(!ready_effects.iter().any(starts_a_reviewer), "{name}");
            assert!(!w.missing().start.iter().any(starts_a_reviewer), "{name}");
            assert_ne!(w.issues[&watch_12()].stage, Stage::Merging, "waits for CI");
            let red = push_event(
                &mut w,
                &mut log,
                Event::ChecksFinished {
                    issue: watch_12(),
                    passed: false,
                    failing: vec!["clock".into()],
                    on_main: vec![],
                },
            );
            assert!(!red.iter().any(starts_a_reviewer));
            w = World::from_loaded(w.objects(), w.catalog.clone());
            let repaired = run_cmd(
                &mut w,
                &mut log,
                &author1,
                &Command::Ready {
                    issue: watch_12(),
                    pull: Some("42".into()),
                    pulls: Default::default(),
                    replies: vec![],
                },
            );
            assert!(!repaired.iter().any(starts_a_reviewer));
            assert!(!w.missing().start.iter().any(starts_a_reviewer));
            let merged = push_event(
                &mut w,
                &mut log,
                Event::ChecksFinished {
                    issue: watch_12(),
                    passed: true,
                    failing: Vec::new(),
                    on_main: Vec::new(),
                },
            );
            assert_eq!(
                merged
                    .iter()
                    .filter(|e| matches!(e, Effect::Merge { .. }))
                    .count(),
                1
            );
            assert!(!w.missing().start.iter().any(starts_a_reviewer));
            assert!(!merged.iter().any(starts_a_reviewer));
        }
    }

    let review_target_flow = r#"
[[stage]]
name = "plan"

[[stage]]
name = "plan-review"
reviewers = ["vimes"]
rounds = 2

[[stage]]
name = "implement"
checkout = "worktree"

[[stage]]
name = "review"
reviewers = ["vimes"]
rounds = 2
on_revise = "plan-review"

[[stage]]
name = "merge"
merge = "squash"
"#;
    let (mut w, mut log) = flow_world(review_target_flow);
    let (refiner, _) = start_role(&mut w, &mut log, Role::Refiner, None);
    let kept_note = "01950000-0000-7000-8000-000000000301";
    write_plan_with_result(&mut w, &mut log, &refiner, kept_note, "Retained plan note");
    let (pr_rev, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
    run_cmd(
        &mut w,
        &mut log,
        &pr_rev,
        &Command::Review {
            issue: watch_12(),
            verdict: Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        },
    );
    let (author, _) = start_role(&mut w, &mut log, Role::Author, Some("f1"));
    run_cmd(
        &mut w,
        &mut log,
        &author,
        &Command::Ready {
            issue: watch_12(),
            pull: Some("42".into()),
            pulls: Default::default(),
            replies: Vec::new(),
        },
    );
    push_event(
        &mut w,
        &mut log,
        Event::ChecksFinished {
            issue: watch_12(),
            passed: true,
            failing: Vec::new(),
            on_main: Vec::new(),
        },
    );
    let (cr, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
    let rewound = run_cmd(
        &mut w,
        &mut log,
        &cr,
        &Command::Review {
            issue: watch_12(),
            verdict: Verdict::Block {
                points: vec![LAMP.into()],
            },
            failed: vec![1],
            open: Vec::new(),
        },
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 1 });
    assert_eq!(rewound.iter().filter(|e| starts_a_reviewer(e)).count(), 1);
    let (_, pr_again) = start_role(&mut w, &mut log, Role::Reviewer, None);
    assert!(
        pr_again.brief.task.contains(kept_note),
        "retained earlier plan result note: {}",
        pr_again.brief.task
    );
}

fn consecutive_code_reviews_keep_their_own_verdicts() {
    let flow = r#"
[[stage]]
name = "plan"
[[stage]]
name = "implement"
checkout = "worktree"
[[stage]]
name = "design"
reviewers = ["vimes"]
[[stage]]
name = "checks"
reviewers = ["vetinari"]
rounds = 2
on_revise = "design"
[[stage]]
name = "merge"
merge = "squash"
"#;
    let id = watch_12();
    let approve = Command::Review {
        issue: id.clone(),
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
    };
    let head = |value: &str| Event::PullHead {
        issue: id.clone(),
        repo: id.project.clone(),
        number: "42".into(),
        head: value.into(),
    };
    let green = Event::ChecksFinished {
        issue: id.clone(),
        passed: true,
        failing: vec![],
        on_main: vec![],
    };
    let (mut w, mut log) = flow_world(flow);
    push_event(
        &mut w,
        &mut log,
        Event::SettingSet {
            scope: Scope::Task(id.clone()),
            role: None,
            key: "merged_by".into(),
            value: Value::Text("person".into()),
            by: "person".into(),
        },
    );
    let (refiner, _) = start_role(&mut w, &mut log, Role::Refiner, None);
    write_plan_with_result(
        &mut w,
        &mut log,
        &refiner,
        "01950000-0000-7000-8000-000000000341",
        "Test the clock",
    );
    let (author, _) = start_role(&mut w, &mut log, Role::Author, Some("f1"));
    run_cmd(
        &mut w,
        &mut log,
        &author,
        &Command::Ready {
            issue: id.clone(),
            pull: Some("42".into()),
            pulls: Default::default(),
            replies: vec![],
        },
    );
    push_event(&mut w, &mut log, head("abc"));
    push_event(&mut w, &mut log, green.clone());
    let (design, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
    let mut repair = w.clone();
    let mut repairs = log.clone();
    run_cmd(
        &mut repair,
        &mut repairs,
        &design,
        &Command::Review {
            issue: id.clone(),
            verdict: Verdict::Block {
                points: vec![LAMP.into()],
            },
            failed: vec![1],
            open: vec![],
        },
    );
    let (arb, _) = start_role(&mut repair, &mut repairs, Role::Arbiter, None);
    run_cmd(
        &mut repair,
        &mut repairs,
        &arb,
        &Command::Rule {
            issue: id.clone(),
            approve: false,
            reason: "1 upheld: fix lamp".into(),
            question: None,
        },
    );
    for passed in [false, true] {
        run_cmd(
            &mut repair,
            &mut repairs,
            &author,
            &Command::Ready {
                issue: id.clone(),
                pull: None,
                pulls: Default::default(),
                replies: if passed {
                    vec![]
                } else {
                    vec!["fixed lamp".into()]
                },
            },
        );
        let effects = push_event(
            &mut repair,
            &mut repairs,
            Event::ChecksFinished {
                issue: id.clone(),
                passed,
                failing: if passed { vec![] } else { vec!["clock".into()] },
                on_main: vec![],
            },
        );
        assert_eq!(
            effects.iter().filter(|e| starts_a_reviewer(e)).count(),
            usize::from(passed)
        );
    }
    let (_, remaining) = start_role(&mut repair, &mut repairs, Role::Reviewer, None);
    assert!(
        remaining.brief.task.contains("You are Vetinari"),
        "only checks should run"
    );
    let first = w.events(Some(&design), &approve).unwrap();
    for event in &first {
        push_event(&mut w, &mut log, event.clone());
    }
    let before = w.issues[&id].clone();
    for event in &first {
        assert!(
            !push_event(&mut w, &mut log, event.clone())
                .iter()
                .any(starts_a_reviewer)
        );
    }
    assert_eq!(w.issues[&id], before);
    assert_eq!(w.issues[&id].stage, Stage::InReview { round: 1 });
    let (checks, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
    let mut branch = w.clone();
    let mut history = log.clone();
    let block = Command::Review {
        issue: id.clone(),
        verdict: Verdict::Block {
            points: vec![LAMP.into(), BELL.into()],
        },
        failed: vec![1],
        open: vec![],
    };
    let mut reviewer = checks.clone();
    for ruled in [false, true] {
        let effects = run_cmd(&mut branch, &mut history, &reviewer, &block);
        if ruled {
            assert!(!effects.iter().any(starts_a_reviewer));
            let (arb, _) = start_role(&mut branch, &mut history, Role::Arbiter, None);
            run_cmd(
                &mut branch,
                &mut history,
                &arb,
                &Command::Rule {
                    issue: id.clone(),
                    approve: false,
                    reason: "1 upheld: fix the lamp\n2 rejected: outside scope".into(),
                    question: None,
                },
            );
        }
        let (target, launch) = start_role(&mut branch, &mut history, Role::Reviewer, None);
        assert!(launch.brief.task.contains(LAMP), "{ruled}");
        assert_eq!(launch.brief.task.contains(BELL), !ruled);
        let result = run_cmd(&mut branch, &mut history, &target, &approve);
        assert_eq!(
            result.iter().filter(|e| starts_a_reviewer(e)).count(),
            usize::from(!ruled)
        );
        if !ruled {
            reviewer = start_role(&mut branch, &mut history, Role::Reviewer, None).0;
        }
    }
    run_cmd(&mut w, &mut log, &checks, &approve);
    assert_eq!(w.issues[&id].stage, Stage::Merging);
    let mut live = w.clone();
    let starts = live.apply(&head("def"));
    assert!(!starts.iter().any(starts_a_reviewer));
    let due = live.missing().start;
    assert!(!due.iter().any(starts_a_reviewer));
    assert!(
        due.contains(&Effect::StopAgent {
            agent: design.clone()
        }),
        "the next design review resumes the session that approved, once it has ended"
    );
    live.apply(&Event::AgentChanged {
        agent: design.clone(),
        state: crate::model::AgentState::Ended,
        lost: false,
    });
    let due = live.missing().start;
    assert_eq!(due.iter().filter(|e| starts_a_reviewer(e)).count(), 1);
    for agent in [&design, &checks] {
        push_event(
            &mut w,
            &mut log,
            Event::AgentChanged {
                agent: agent.clone(),
                state: crate::model::AgentState::Ended,
                lost: false,
            },
        );
    }
    let starts = push_event(&mut w, &mut log, head("def"));
    assert_eq!(w.issues[&id].stage, Stage::InReview { round: 2 });
    assert_eq!(starts.iter().filter(|e| starts_a_reviewer(e)).count(), 1);
    w = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(
        w.missing()
            .start
            .iter()
            .filter(|e| starts_a_reviewer(e))
            .count(),
        1
    );
    assert!(w.events(Some(&checks), &approve).is_err());
    for _ in 0..2 {
        let (seat, _) = start_role(&mut w, &mut log, Role::Reviewer, None);
        run_cmd(&mut w, &mut log, &seat, &approve);
    }
    assert!(matches!(w.issues[&id].stage, Stage::InReview { .. }));
    push_event(&mut w, &mut log, green);
    assert_eq!(w.issues[&id].stage, Stage::Merging);
    assert_eq!(World::replay(&log).0.issues[&id], w.issues[&id]);
}
