//! Commands following merges, one stage at a time in each project.

pub use temet_work_model::after_merge::{Queue, Run};

#[cfg(test)]
use crate::ids::IssueId;
#[cfg(test)]
use crate::model::Stage;
#[cfg(test)]
use crate::{Effect, World};
#[cfg(test)]
use std::collections::BTreeSet;

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) use crate::fixture::after_merge::{merge_with, outcome, start_named};

    use super::*;
    use crate::Event;

    #[test]
    fn a_workflow_stop_keeps_its_second_command_across_recovery_and_another_merge() {
        let (mut w, p) = start_named();
        let id = IssueId::new("watch", "12");
        let other = IssueId::new("watch", "13");
        let stages = serde_json::json!([
            {"name":"land","merge":true},
            {"name":"deploy","run":"make deploy","on":"morpork"},
            {"name":"verify","run":"make verify","on":"morpork","after":"deploy"}
        ]);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        assert_eq!(
            merge_with(&mut w, &p, "12", stages.clone(), "first"),
            std::slice::from_ref(&dispatch)
        );
        let mut policy = w.workflows[&id].clone();
        policy.until = Some("deploy".into());
        policy.at_ms = 2;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        let deploy = outcome(&w, &p, true);
        assert!(w.apply(&deploy).is_empty());
        assert!(w.projects[&p].after_merge.running.is_none());
        assert!(w.after_merge_again().is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert_eq!(
            w.projects[&p].after_merge.waiting_stage(&id),
            Some("verify")
        );
        assert!(w.after_merge_again().is_empty());
        let view = crate::view::View::new(&w, &Default::default());
        let row = view.issues.iter().find(|i| i.id == id.to_string()).unwrap();
        assert_eq!(row.workflow_stop_state, crate::view::StopState::At);
        assert!(row.waits.iter().any(|w| w.words == "stopped at deploy"));
        assert_eq!(
            merge_with(&mut w, &p, "13", stages, "second"),
            std::slice::from_ref(&dispatch)
        );
        let peer = IssueId::new("watch", "14");
        let siblings = serde_json::json!([
            {"name":"land","merge":true},
            {"name":"publish","run":"make publish","on":"morpork","after":"land"},
            {"name":"verify","run":"make verify","on":"morpork","after":"land"}
        ]);
        assert!(merge_with(&mut w, &p, "14", siblings, "third").is_empty());
        let mut sibling = w.workflows[&peer].clone();
        sibling.until = Some("verify".into());
        sibling.at_ms = 2;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: sibling.clone()
            })
            .is_empty()
        );
        let second = outcome(&w, &p, true);
        assert_eq!(w.apply(&second), std::slice::from_ref(&dispatch));
        let verify = outcome(&w, &p, true);
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().issues,
            BTreeSet::from([other.clone(), peer.clone()])
        );
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("verify"));
        assert_eq!(q.executions(&peer).collect::<Vec<_>>(), [("verify", false)]);
        assert_eq!(outcome(&w, &p, true), verify);
        assert_eq!(w.apply(&verify), [Effect::Close { issue: other }]);
        assert!(w.apply(&verify).is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.executions(&peer).collect::<Vec<_>>(), [("verify", true)]);
        assert_eq!(q.waiting_stage(&peer), Some("publish"));
        assert!(q.running.is_none());
        sibling.until = None;
        sibling.at_ms = 3;
        let publish = Event::WorkflowSet { workflow: sibling };
        assert_eq!(w.apply(&publish), std::slice::from_ref(&dispatch));
        assert!(w.apply(&publish).is_empty());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("publish"));
        assert_eq!(
            q.running.as_ref().unwrap().commands[0].command,
            "make publish"
        );
        let published = outcome(&w, &p, true);
        assert_eq!(w.apply(&published), [Effect::Close { issue: peer }]);
        assert!(w.apply(&published).is_empty());
        assert_ne!(w.issues[&id].stage, Stage::Done);
        policy.until = None;
        policy.at_ms = 1;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        policy.at_ms = 3;
        policy.runs = false;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        assert!(w.missing().start.is_empty());
        policy.at_ms = 4;
        policy.runs = true;
        let mut missed = w.clone();
        missed.workflows.insert(id.clone(), policy.clone());
        let recovered = World::from_loaded(missed.objects(), Default::default());
        let release = Event::WorkflowSet { workflow: policy };
        let mut issue_owner = w.clone();
        issue_owner.claims = Some(crate::Claims {
            issues: [id.clone()].into(),
            ..Default::default()
        });
        assert!(issue_owner.apply(&release).is_empty());
        assert_eq!(w.apply(&release), std::slice::from_ref(&dispatch));
        assert_eq!(
            w.projects[&p].after_merge,
            recovered.projects[&p].after_merge
        );
        assert_eq!(
            w.start_machine(&dispatch),
            Some(crate::ids::MachineId::new("morpork"))
        );
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().commit,
            "first"
        );
        assert!(w.apply(&release).is_empty());
        let last = outcome(&w, &p, true);
        assert_ne!(verify, last);
        assert!(w.apply(&verify).is_empty());
        assert_eq!(
            issue_owner.apply(&last),
            [Effect::Close { issue: id.clone() }]
        );
        assert!(issue_owner.apply(&last).is_empty());
        assert_eq!(w.apply(&last), [Effect::Close { issue: id.clone() }]);
        assert_eq!(w.issues[&id].stage, Stage::Done);
        assert!(w.projects[&p].after_merge.is_empty());
        a_person_starts_the_marked_stage(w, &p);
    }

    fn a_person_starts_the_marked_stage(mut w: World, p: &crate::ids::ProjectId) {
        use crate::view::{StatusWord, WaitKind};
        use temet_work_command::Commands as _;
        crate::fixture::after_merge::checkout(&mut w, p);
        let id = IssueId::new("watch", "15");
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let stages = serde_json::json!([
            {"name":"land","merge":true},
            {"name":"deploy","run":"make deploy","on":"morpork"},
            {"name":"verify","run":"make verify","on":"morpork","started_by":"person"},
            {"name":"report","run":"make report","on":"morpork"},
            {"name":"publish","run":"make publish","on":"morpork","after":"land"}
        ]);
        assert_eq!(
            merge_with(&mut w, p, "15", stages, "fourth"),
            std::slice::from_ref(&dispatch)
        );
        for (stage, next) in [("deploy", vec![dispatch.clone()]), ("publish", vec![])] {
            assert_eq!(w.projects[p].after_merge.active_stage(), Some(stage));
            let passed = outcome(&w, p, true);
            assert_eq!(w.apply(&passed), next, "{stage}");
        }
        let mut w = World::from_loaded(w.objects(), Default::default());
        let kept = w.workflows[&id].stages.as_ref().unwrap().to_values();
        assert_eq!(kept[2]["started_by"], "person");
        let q = &w.projects[p].after_merge;
        assert!(q.running.is_none());
        assert_eq!(q.waiting_stage(&id), Some("verify"));
        let view = crate::view::View::new(&w, &Default::default());
        let row = view.issues.iter().find(|i| i.id == id.to_string()).unwrap();
        assert_eq!(row.status, StatusWord::Waiting);
        assert!(row.waits.iter().any(|w| w.kind == WaitKind::WorkflowManual
            && w.words == "verify waits for a person to start it"));
        let listed = crate::attention::of(&view, p);
        assert!(
            listed
                .iter()
                .any(|a| a.issue == row.id && a.stage.as_deref() == Some("verify"))
        );
        crate::fixture::follow::compare_start(&w, &id, "report", "verify has to pass first");
        let command = temet_work_command::fixture::world::named(&w, &id, "verify");
        let request = w.events(None, &command).unwrap();
        assert_eq!(w.apply(&request[0]), std::slice::from_ref(&dispatch));
        for (stage, next) in [
            ("verify", dispatch),
            ("report", Effect::Close { issue: id }),
        ] {
            assert_eq!(w.projects[p].after_merge.active_stage(), Some(stage));
            let passed = outcome(&w, p, true);
            assert_eq!(w.apply(&passed), [next]);
        }
    }
}
