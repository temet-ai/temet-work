use temet_work_model::Event;
use temet_work_model::flow::Run;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::stage_check::Action;
use temet_work_model::stage_check::Job;
use temet_work_model::tests_changed::ReadyTests;

pub fn add_check(log: &mut [Event], id: &IssueId, stage: &str, rebase: bool) {
    let mut jobs = Vec::new();
    if rebase {
        jobs.push(Job {
            repo: id.project.clone(),
            head: "cafe".into(),
            action: Action::Rebase {
                branch: "watch-12".into(),
            },
        });
    }
    jobs.push(Job {
        repo: id.project.clone(),
        head: "cafe".into(),
        action: Action::Check {
            stage: stage.into(),
            session: stage == "implement",
            run: Run {
                command: format!("make {stage}"),
                on: MachineId::new("morpork"),
                timeout_minutes: 5,
                check: None,
            },
        },
    });
    if rebase {
        jobs.push(jobs[1].clone());
    }
    let ready = log
        .iter_mut()
        .find(|e| matches!(e, Event::PullRequestReady { .. }))
        .unwrap();
    let Event::PullRequestReady { tests, .. } = ready else {
        unreachable!()
    };
    *tests = Some(ReadyTests {
        paths: vec![],
        preparation: jobs,
        changes: vec![],
        size: vec![],
        base: "face".into(),
        head: "cafe".into(),
    });
}
