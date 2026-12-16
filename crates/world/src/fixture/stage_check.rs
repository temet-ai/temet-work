use crate::Effect;
use crate::Event;
use crate::World;
use crate::ids::FolderId;
use crate::ids::GroupId;
use crate::ids::IssueId;
use crate::ids::MachineId;
use crate::model::FlowState;
use crate::model::FolderKind;
use crate::model::Role;
use crate::model::Stage;
use std::collections::BTreeMap;
use temet_work_model::stage_check::ResultOf;

pub fn watch(session: &str, review: &str, rebase: bool) -> (World, IssueId) {
    let id = IssueId::new("watch", "12");
    let mut w = World::default();
    let project = id.project.clone();
    w.apply(&Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    let text = format!(
        "[project]\nrebase_before_review={rebase}\n[[stage]]\nname='plan'\n[[stage]]\nname='implement'\ncheckout='worktree'\n{session}\n[[stage]]\nname='review'\nreviewers=['vimes']\n{review}"
    );
    w.apply(&Event::ProjectFileRead {
        project: project.clone(),
        commit: "c0ffee".into(),
        text: None,
        briefs: [(crate::flow::FILE.into(), text)].into(),
    });
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: id.clone(),
        title: "Light the lamps".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let folder = FolderId::new("watch-1");
    w.apply(&Event::FolderAdded {
        folder: folder.clone(),
        project,
        machine: MachineId::new("morpork"),
        path: "/work/watch".into(),
        kind: FolderKind::Worktree {
            checkout: "/watch".into(),
        },
    });
    let i = w.issues.get_mut(&id).unwrap();
    i.folder = Some(folder);
    i.stage = Stage::Working;
    i.flow = Some(FlowState {
        stage: "implement".into(),
        generation: 1,
        ..Default::default()
    });
    (w, id)
}

pub fn submit(w: &mut World, id: &IssueId) -> Vec<Effect> {
    w.apply(&submission(w, id))
}

/// `id` worked by a group that does its reviews.
pub fn group(w: &mut World, id: &IssueId) {
    let group = GroupId::new("watch");
    w.apply(&Event::GroupCreated {
        group: group.clone(),
        name: "Night watch".into(),
        projects: vec![id.project.clone()],
        areas: Vec::new(),
        milestones: Vec::new(),
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    w.issues.get_mut(id).unwrap().group = Some(group);
}

pub fn pushed(id: &IssueId, head: &str) -> Event {
    Event::PullHead {
        issue: id.clone(),
        repo: id.project.clone(),
        number: "57".into(),
        head: head.into(),
    }
}

/// How many reviewers `effects` start or tell.
pub fn reviewers(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|e| {
            matches!(
                e,
                Effect::StartReview { .. }
                    | Effect::StartAgent {
                        role: Role::Reviewer,
                        ..
                    }
            )
        })
        .count()
}

pub fn submission(w: &World, id: &IssueId) -> Event {
    let mut tests = w.before_review(id, true);
    if let Some(t) = tests.as_mut() {
        t.head = "cafe".into();
    }
    Event::PullRequestReady {
        issue: id.clone(),
        pull: Some("57".into()),
        pulls: BTreeMap::new(),
        replies: vec![],
        tests,
    }
}

pub fn finish(w: &mut World, id: &IssueId, result: ResultOf) -> Vec<Effect> {
    w.apply(&Event::ReviewWorkFinished {
        issue: id.clone(),
        repo: id.project.clone(),
        sequence: w.issues[id].preparation.sequence,
        result: Box::new(result),
    })
}

pub fn check(commit: &str, passed: bool) -> ResultOf {
    ResultOf::Checked {
        commit: commit.into(),
        passed,
        tail: "the third lamp is out".into(),
    }
}
