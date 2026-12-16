use serde_json::json;
use temet_work_command::command::Commands as _;
use temet_work_command::fixture::merge_check::approve;
use temet_work_command::fixture::merge_check::begin;
use temet_work_command::fixture::merge_check::green;
use temet_work_command::fixture::merge_check::head;
use temet_work_command::fixture::merge_check::submit;
use temet_work_command::fixture::merge_check::watch;
use temet_work_model::Effect;
use temet_work_model::Event;
use temet_work_model::ids::IssueId;
use temet_work_world::World;
use temet_work_world::fixture::flow::saved;

pub fn stages(name: &str) -> serde_json::Value {
    json!([
        {"name":"implement","checkout":"worktree"},
        {"name":"review","reviewers":["angua"]},
        {"name":name,"merge":true,"check":"make bell","on":"morpork"},
        {"name":"ring","run":"make ring","on":"morpork"}
    ])
}

pub fn policy(issue: &IssueId, stages: &serde_json::Value, runs: bool, at: u64) -> Event {
    let Event::WorkflowSet { mut workflow } = saved(issue, stages.clone(), at) else {
        unreachable!()
    };
    workflow.runs = runs;
    Event::WorkflowSet { workflow }
}

pub fn observed(issue: &IssueId, commit: &str) -> crate::workflow::PullReadiness {
    crate::workflow::PullReadiness {
        number: issue.key.clone(),
        head: commit.into(),
        draft: false,
        conflicting: false,
        checks: crate::workflow::PullChecks::Passed,
    }
}

pub fn readiness(issue: &IssueId, commit: &str) -> Event {
    Event::PullReadiness {
        issue: issue.clone(),
        repo: issue.project.clone(),
        observation: observed(issue, commit),
        withdrawn: false,
    }
}

pub fn flows() -> (World, IssueId) {
    let mut w = watch();
    let id = IssueId::new("watch", "12");
    w.apply(&Event::IssueFlowsEnabled);
    w.apply(&Event::AfterMergeStagesEnabled);
    crate::fixture::after_merge::checkout(&mut w, &id.project);
    (w, id)
}

/// `watch#12`, approved, whose workflow waits for a person before its merge stage `name`.
pub fn waiting(name: &str) -> (World, IssueId) {
    let (mut w, id) = flows();
    w.apply(&policy(&id, &stages(name), true, 1));
    begin(&mut w, &id);
    submit(&mut w, &id);
    w.apply(&head(&id, "feed"));
    w.apply(&readiness(&id, "feed"));
    green(&mut w, &id);
    w.apply(&policy(&id, &stages(name), false, 2));
    assert!(approve(&mut w, &id).is_empty());
    assert!(w.missing().start.is_empty());
    (w, id)
}

pub fn start(w: &mut World, issue: &IssueId, stage: &str) -> Vec<Effect> {
    let events = w
        .events(
            None,
            &temet_work_command::fixture::world::named(w, issue, stage),
        )
        .unwrap();
    assert_eq!(events.len(), 1);
    w.apply(&events[0])
}
