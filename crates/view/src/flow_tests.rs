use super::*;
use crate::command::Commands as _;
use crate::event::Event;
pub(crate) use crate::fixture::flow::{green, submit};
use crate::ids::GroupId;
pub(crate) use temet_work_command::fixture::flow::PARALLEL;
pub use temet_work_world::fixture::flow::{
    ankh, own, review_files, saved, six, stage_agents, sync, watch,
};

pub(crate) fn edited_round() {
    use serde_json::json;
    let id = six();
    let mut w = watch(Some(&review_files()));
    stage_agents(&mut w);
    let group = GroupId::new("watch");
    let initial = json!([
        {"name":"plan","brief":"Plan the bell."},
        {"name":"implement","checkout":"worktree","brief":"First cast."},
        {"name":"inspect","reviewers":["vimes","angua"],"on_revise":"implement","rounds":3,"brief":"Listen."},
        {"name":"land","merge":true}
    ]);
    let mut update = initial.clone();
    update[0]["brief"] = json!("Plan again.");
    update[1]["brief"] = json!("Second cast.");
    update[1]["model"] = json!("haiku");
    let mut save = saved(&id, update, 2);
    if let Event::WorkflowSet { workflow } = &mut save {
        workflow.agents.insert(
            "angua".into(),
            "---\nname: angua\n---\nHear the bell.".into(),
        );
    }
    let before = w.clone();
    let mut log = vec![
        Event::Held,
        sync(),
        saved(&id, initial, 1),
        Event::IssueFlowsEnabled,
        Event::Resumed,
        save,
        Event::PlanWritten {
            issue: id.clone(),
            plan: Default::default(),
        },
        submit(&id),
        green(&id),
    ];
    for event in &log {
        w.apply(event);
    }
    assert!(
        w.stage_text(&id, &ankh(), Role::Refiner)
            .contains("Plan the bell.")
    );
    assert!(
        w.stage_text(&id, &ankh(), Role::Author)
            .contains("Second cast.")
    );
    let review = w.issues[&id].active_review().unwrap().clone();
    let answer = |seat: &str, verdict| Event::SeatReviewRecorded {
        issue: id.clone(),
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: seat.into(),
        agent: None,
        verdict,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    };
    let approved = answer("vimes", crate::Verdict::Approve);
    w.apply(&approved);
    log.push(approved.clone());
    let revise = answer(
        "angua",
        crate::Verdict::Block {
            points: vec!["Recast it.".into()],
        },
    );
    for (removed, stages) in [
        (
            false,
            json!([
                {"name":"plan","brief":"Plan again."},
                {"name":"cast","renamed_from":"implement","checkout":"worktree","brief":"Third cast.","model":"opus"},
                {"name":"inspect","reviewers":["vimes"],"on_revise":"plan","brief":"Read the roster."},
                {"name":"land","merge":true}
            ]),
        ),
        (
            true,
            json!([
                {"name":"plan","brief":"Plan again."},
                {"name":"forge","checkout":"worktree"},
                {"name":"land","merge":true}
            ]),
        ),
    ] {
        let edit = w
            .check(
                None,
                &crate::Command::SetWorkflow {
                    issue: id.clone(),
                    stages: stages.as_array().cloned(),
                    at_ms: 3,
                    planned: false,
                    runs: true,
                    until: None,
                    force: false,
                    expect: Some(2),
                },
            )
            .unwrap()
            .unwrap();
        let mut active = w.clone();
        active.apply(&edit);
        let restored = World::from_loaded(active.objects(), active.catalog.clone());
        let bytes = serde_json::to_vec(&edit).unwrap();
        let replay = before
            .clone()
            .replay_onto(&[log.clone(), vec![serde_json::from_slice(&bytes).unwrap()]].concat())
            .0;
        for case in [&active, &restored, &replay] {
            assert_eq!(case.issues[&id].selection, active.issues[&id].selection);
            assert_eq!(case.issues[&id].flow, active.issues[&id].flow);
            assert!(case.issues[&id].active_review().unwrap().seat_done("vimes"));
            assert_eq!(
                case.issue_flow(&id).revise_target("inspect").unwrap().name,
                "implement"
            );
            let launch = case.launch(&group, Role::Reviewer, &id, None).unwrap();
            assert_eq!(launch.seat.as_deref(), Some("angua"));
            assert!(
                launch.brief.task.contains("Hear the bell.")
                    && launch.brief.task.contains("Listen.")
            );
            let files = crate::stagetext::Files {
                work: own(),
                ..Default::default()
            };
            let preview = crate::stagetext::stage_plan(case, &ankh(), Some(&id))
                .unwrap()
                .build(&files);
            assert!(
                preview
                    .iter()
                    .any(|s| s.stage == "inspect" && s.text().contains("Hear the bell."))
            );
            assert!(
                crate::stagetext::stage_plan(case, &ankh(), None)
                    .unwrap()
                    .build(&files)
                    .iter()
                    .any(|s| s.stage == "build")
            );
        }
        let mut cleared = active.clone();
        cleared.apply(&saved(&id, json!(null), 4));
        assert!(
            cleared.issues[&id]
                .active_review()
                .unwrap()
                .seat_done("vimes")
        );
        assert!(
            cleared
                .stage_text_for(&id, &ankh(), Role::Reviewer, Some("inspect"), Some("angua"))
                .contains("Hear the bell.")
        );
        active.apply(&revise);
        let place = active.place(&active.issues[&id]).unwrap();
        assert_eq!(place.round, 2);
        if removed {
            assert_eq!(place.stage, "plan");
            assert!(
                active
                    .stage_text(&id, &ankh(), Role::Refiner)
                    .contains("Plan again.")
            );
        } else {
            assert_eq!(place.stage, "cast");
            assert_eq!(
                active
                    .chosen(&group, Role::Author, Some(&id))
                    .model
                    .as_deref(),
                Some("opus")
            );
            assert!(
                active
                    .stage_text(&id, &ankh(), Role::Author)
                    .contains("Third cast.")
            );
            active.apply(&submit(&id));
            active.apply(&green(&id));
            let next = active.issues[&id].active_review().unwrap();
            assert_ne!(next.generation, review.generation);
            assert_eq!(next.seats, ["vimes"]);
            assert_eq!(
                active
                    .issue_flow(&id)
                    .revise_target("inspect")
                    .unwrap()
                    .name,
                "plan"
            );
            assert!(active.apply(&approved).is_empty());
            assert!(
                !active.issues[&id]
                    .active_review()
                    .unwrap()
                    .seat_done("vimes")
            );
        }
    }
}
