use temet_work_command::fixture::world::pull_57_ready;
use temet_work_model::effect::Effect;
use temet_work_model::event::Event;
use temet_work_model::event::Verdict;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::IssueId;
use temet_work_world::fixture::world::issue;
use temet_work_world::fixture::world::started;
use temet_work_world::world::World;

pub fn review_flow(id: &IssueId, runs: bool, until: Option<&str>, at_ms: u64) -> Event {
    let Event::WorkflowSet { mut workflow } = temet_work_world::fixture::flow::saved(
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

pub fn review_vote(id: &IssueId, world: &World, stage: &str, verdict: Verdict) -> Event {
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

pub fn waiting_fix(in_review: bool) -> World {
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
        temet_work_world::fixture::flow::saved(&id, serde_json::Value::Null, 1)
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

pub fn failure(check: &str) -> Event {
    Event::ChecksFinished {
        issue: issue("1"),
        passed: false,
        failing: vec![check.into()],
        on_main: vec![],
    }
}

pub fn seat_ack(w: &World, id: &IssueId, name: &str, seat: Option<&str>) -> [Event; 2] {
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
