use std::collections::BTreeMap;
use temet_work_model::Effect;
use temet_work_model::Event;
use temet_work_model::Verdict;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Stage;
use temet_work_model::model::Step;
use temet_work_world::World;

pub fn watch() -> World {
    let mut w = World::default();
    let project = ProjectId::new("watch");
    w.apply(&Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project,
        commit: "c0".into(),
        text: None,
        briefs: [(
            crate::flow::FILE.into(),
            "[[stage]]\nname='merge'\nmerge=true\ncheck='make check'".into(),
        )]
        .into(),
    });
    w
}

pub fn submit(w: &mut World, issue: &IssueId) {
    w.apply(&Event::PullRequestReady {
        issue: issue.clone(),
        pull: Some(issue.key.clone()),
        pulls: BTreeMap::new(),
        replies: vec![],
        tests: None,
    });
}

pub fn head(issue: &IssueId, commit: &str) -> Event {
    Event::PullHead {
        issue: issue.clone(),
        repo: issue.project.clone(),
        number: issue.key.clone(),
        head: commit.into(),
    }
}

pub fn green(w: &mut World, issue: &IssueId) -> Vec<Effect> {
    w.apply(&Event::ChecksFinished {
        issue: issue.clone(),
        passed: true,
        failing: vec![],
        on_main: vec![],
    })
}

pub fn ready(w: &mut World, issue: &IssueId) -> Vec<Effect> {
    begin(w, issue);
    submit(w, issue);
    w.apply(&head(issue, "feed"));
    let out = green(w, issue);
    if w.issues[issue].stage == Stage::Merging {
        return out;
    }
    approve(w, issue)
}

pub fn begin(w: &mut World, issue: &IssueId) {
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "Light the lamps".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    w.issues.get_mut(issue).unwrap().stage = Stage::Working;
    w.start_session(issue, Step::Author, &mut Default::default());
}

pub fn approve(w: &mut World, issue: &IssueId) -> Vec<Effect> {
    let Some(review) = w.issues[issue].active_review().cloned() else {
        return w.apply(&Event::ReviewFinished {
            issue: issue.clone(),
            round: 1,
            verdict: Verdict::Approve,
            failed: None,
            open: None,
            size: None,
            opened: None,
            took_ms: None,
        });
    };
    w.apply(&Event::SeatReviewRecorded {
        issue: issue.clone(),
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: review.seats[0].clone(),
        agent: None,
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    })
}

pub fn run(issue: &IssueId) -> Effect {
    Effect::RunMergeCheck {
        issue: issue.clone(),
        repo: issue.project.clone(),
    }
}
