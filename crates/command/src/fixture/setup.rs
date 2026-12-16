use temet_work_model::event::Event;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MilestoneId;

pub const DEFAULT_HEAD: &str = "c0ffee0000000000000000000000000000000000";

pub fn synced(key: &str) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    }
}
