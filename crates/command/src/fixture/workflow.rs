use temet_work_model::command::Command;
use temet_work_model::event::Event;
use temet_work_model::ids::AgentId;
use temet_work_model::ids::GroupId;
use temet_work_model::ids::IssueId;
use temet_work_model::ids::MachineId;
use temet_work_model::model::IssueWorkflow;
use temet_work_model::model::Role;
use temet_work_model::workflow::Edit;
use temet_work_model::workflow::Member;
use temet_work_model::workflow::Stop;
use temet_work_world::world::World;

pub fn issue(project: &str, key: &str) -> IssueId {
    IssueId::new(project, key)
}

/// Issues 6 and 7 of ankh and 1 of quirm, synced, with author-1 on ankh#6.
pub fn world() -> World {
    let mut events = Vec::new();
    for (project, key) in [("ankh", "6"), ("ankh", "7"), ("quirm", "1")] {
        events.push(Event::IssueSynced {
            labels: None,
            issue: issue(project, key),
            title: format!("The lamp on Treacle Mine Road {key}"),
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        });
    }
    events.push(Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: Some(issue("ankh", "6")),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
    World::replay(&events).0
}

pub fn project_world(six: &IssueId, flow: &str) -> World {
    let mut w = world();
    w.apply(&Event::ProjectAdded {
        project: six.project.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: six.project.clone(),
        commit: "c0ffee".into(),
        text: None,
        briefs: [(crate::flow::FILE.into(), flow.into())].into(),
    });
    w
}

pub fn watch(key: &str) -> IssueId {
    issue("watch", key)
}

pub fn chain() -> (World, Edit) {
    let mut w = project_world(
        &watch("12"),
        "[[stage]]\nname='plan'\n[[stage]]\nname='plan-review'\n[[stage]]\nname='build'\ncheckout='worktree'",
    );
    w.apply(&Event::IssueFlowsEnabled);
    for (key, links) in [
        ("12", vec!["7"]),
        ("7", vec![]),
        ("8", vec!["9"]),
        ("9", vec!["12"]),
        ("10", vec!["11"]),
        ("11", vec![]),
        ("13", vec![]),
    ] {
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: watch(key),
            title: "Light the lamps".into(),
            milestone: None,
            depends_on: links.into_iter().map(watch).collect(),
            order: 1,
            from_outside: false,
            closed: false,
        });
    }
    w.issues.get_mut(&watch("10")).unwrap().stage = crate::model::Stage::Done;
    (
        w,
        Edit {
            issue: watch("12"),
            runs: true,
            chain: true,
            stop: Stop::Stage("plan-review".into()),
        },
    )
}

pub fn preview(w: &World, edit: &Edit) -> Vec<IssueWorkflow> {
    let plan =
        crate::workflow::workflow_plan(w, None, &Command::PreviewWorkflow { edit: edit.clone() })
            .unwrap();
    assert!(plan.events.is_empty());
    plan.workflows
}

pub fn apply(edit: &Edit, rows: &[IssueWorkflow], force: bool) -> Command {
    Command::ApplyWorkflow {
        edit: edit.clone(),
        members: rows
            .iter()
            .map(|w| Member {
                issue: w.issue.clone(),
                expect: (!force).then_some(w.at_ms),
            })
            .collect(),
        force,
    }
}
