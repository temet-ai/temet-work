use std::collections::BTreeMap;
use temet_work_model::Effect;
use temet_work_model::Event;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::ProjectId;
use temet_work_model::model::Stage;
use temet_work_world::World;

pub fn project(w: &mut World, name: &str, run: bool) -> ProjectId {
    let id = ProjectId::new(name);
    w.apply(&Event::ProjectAdded {
        project: id.clone(),
        tracker: "fake".into(),
        name: format!("ankh-morpork/{name}"),
        code_host: None,
        repo: None,
    });
    if run {
        w.apply(&Event::ProjectFileRead { project: id.clone(), commit: "c0".into(), text: None,
                briefs: BTreeMap::from([(crate::flow::FILE.into(), "[[stage]]\nname = 'merge'\nmerge = true\n[[stage]]\nname = 'deploy'\nafter = 'build'\nrun = 'make deploy'\non = 'morpork'\n[[stage]]\nname = 'build'\nafter = 'merge'\nrun = 'make build'\non = 'morpork'\n".into())]) });
    }
    id
}

pub fn sync(w: &mut World, project: &ProjectId, n: &str) -> IssueId {
    let issue = IssueId::new(&project.0, n);
    w.apply(&synced(&issue));
    issue
}

pub fn synced(issue: &IssueId) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: format!("Light lamp {}", issue.key),
        milestone: None,
        depends_on: Vec::new(),
        order: 0,
        from_outside: false,
        closed: false,
    }
}

pub fn start_named() -> (World, ProjectId) {
    let mut w = World::default();
    let p = project(&mut w, "watch", true);
    w.apply(&Event::IssueFlowsEnabled);
    w.apply(&Event::AfterMergeStagesEnabled);
    (w, p)
}

pub fn merge_with(
    w: &mut World,
    p: &ProjectId,
    key: &str,
    stages: serde_json::Value,
    head: &str,
) -> Vec<Effect> {
    let id = sync(w, p, key);
    w.apply(&temet_work_world::fixture::flow::saved(&id, stages, 1));
    let i = w.issues.get_mut(&id).unwrap();
    i.stage = Stage::Merging;
    i.pulls.insert(p.clone(), key.into());
    w.apply(&Event::Merged {
        snapshot: None,
        issue: id,
        repo: Some(p.clone()),
        commit: Some(head.into()),
    })
}

pub fn outcome(w: &World, p: &ProjectId, passed: bool) -> Event {
    let q = &w.projects[p].after_merge;
    Event::AfterMergeRan {
        key: q.execution_key(p),
        project: p.clone(),
        commit: q.running.as_ref().unwrap().commit.clone(),
        passed,
        tail: if passed {
            "ok".into()
        } else {
            format!("hidden\n{}failure", "long output\n".repeat(400))
        },
    }
}

pub fn checkout(w: &mut World, project: &ProjectId) {
    w.apply(&Event::FolderAdded {
        folder: crate::ids::FolderId::new("watch-main"),
        project: project.clone(),
        machine: crate::ids::MachineId::new("morpork"),
        path: "/watch".into(),
        kind: crate::model::FolderKind::Main,
    });
}
