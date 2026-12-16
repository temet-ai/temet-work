use temet_work_model::claims::Claims;
use temet_work_model::ids::IssueId;
use temet_work_model::stream::Stream;

pub fn holding(daemon: &str, issues: &[IssueId], others: &[(IssueId, &str)]) -> Claims {
    Claims {
        daemon: daemon.into(),
        issues: issues.iter().cloned().collect(),
        others: others
            .iter()
            .map(|(i, d)| (Stream::Issue(i.clone()), d.to_string()))
            .collect(),
        ..Claims::default()
    }
}
