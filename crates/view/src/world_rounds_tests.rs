//! Resuming an author or reviewer that ended at the next fix or review round,
//! unless a person stopped it, it was stopped after its last reminder or its
//! context was renewed.

use crate::command::Commands as _;

use super::*;

#[test]
fn the_next_rounds_agents_resume_or_start_fresh_by_how_the_last_ones_ended() {
    named_reviews();
    crate::flow::tests::edited_round();
}

fn named_reviews() {
    use crate::follow::tests::compare_start;
    use crate::world::tests::{named, stopped_after_plan};
    let id = IssueId::new("ankh", "12");
    for (plan, code) in [("plan-review", "review"), ("inspect", "audit")] {
        let mut log = stopped_after_plan();
        log.pop();
        let result = log.pop().unwrap();
        let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
            &id,
            serde_json::json!([
                {"name":"plan"},{"name":plan,"reviewers":["vimes"],"on_revise":"plan"},
                {"name":"implement","checkout":"worktree"},{"name":code,"reviewers":["angua"]},{"name":"merge","merge":true}
            ]),
            2,
        ) else {
            unreachable!()
        };
        workflow.runs = false;
        log.extend([Event::WorkflowSet { workflow }, result]);
        let (mut w, _) = World::replay(&log);
        w.readers = Some("/readers".into());
        let before = w.clone();
        compare_start(&w, &id, plan, "");
        compare_start(&w, &id, code, "missing pull request for ankh");
        assert_eq!(
            w.events(None, &named(&w, &id, code)),
            Err("missing pull request for ankh".into())
        );
        assert_eq!(before, w);
        let mut two = w.clone();
        two.projects.remove(&id.project);
        let i = two.issues.get_mut(&id).unwrap();
        i.plan.as_mut().unwrap().repos = vec![id.project.clone(), ProjectId::new("guild")];
        i.pulls.insert(id.project.clone(), "57".into());
        compare_start(&two, &id, code, "missing pull request for guild");
        assert_eq!(
            two.events(None, &named(&two, &id, code)),
            Err("missing pull request for guild".into())
        );
        let req = w.events(None, &named(&w, &id, plan)).unwrap();
        assert!(matches!(
            w.apply(&req[0]).as_slice(),
            [Effect::StartAgent {
                role: Role::Reviewer,
                folder: None,
                ..
            }]
        ));
        let launch = w
            .launch(&GroupId::new("watch"), Role::Reviewer, &id, None)
            .unwrap();
        assert_eq!(launch.stage.as_deref(), Some(plan));
        assert_eq!(launch.seat.as_deref(), Some("vimes"));
        assert!(launch.brief.folder.is_some());
        assert_eq!(
            launch.brief.folder,
            w.readers_folder(&id.project, &launch.machine)
        );
    }
}
