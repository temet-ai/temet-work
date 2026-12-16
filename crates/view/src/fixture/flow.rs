use temet_work_model::event::Event;
use temet_work_model::ids::IssueId;

pub fn submit(id: &IssueId) -> Event {
    Event::PullRequestReady {
        issue: id.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: vec![],
        tests: None,
    }
}

pub fn green(id: &IssueId) -> Event {
    Event::ChecksFinished {
        issue: id.clone(),
        passed: true,
        failing: vec![],
        on_main: vec![],
    }
}
