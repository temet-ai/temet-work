//! What a person or an agent asks the daemon to do, by name. The app, the
//! command line and the MCP server all send these. The loop checks each one
//! against the issue's stage before it becomes an event.

pub use temet_work_view::command::{
    COMMAND_DEADLINE, FIRST_VIEW_DEADLINE, RECONNECT_FROM, RECONNECT_UP_TO, Request,
};

pub(crate) use temet_work_command::command::taken_off;
pub use temet_work_command::command::{Commands, depending, filing};
#[cfg(test)]
pub(crate) use temet_work_command::fixture::command_plan_settings::plan as test_plan;

#[cfg(test)]
pub(crate) use temet_work_world::fixture::command_plan_settings::refining;

pub use temet_work_model::command::{At, Command, PERSON};

#[cfg(test)]
use crate::event::Event;
#[cfg(test)]
use crate::ids::AgentId;
#[cfg(test)]
use crate::ids::IssueId;
#[cfg(test)]
use crate::model::Role;
#[cfg(test)]
use crate::settings::Scope;

#[cfg(test)]
pub(crate) use plan_settings::staged;

#[cfg(test)]
mod plan_settings {
    pub(crate) use temet_work_command::fixture::command_plan_settings::{
        apply_all, is, name_agents, plan, read, run,
    };

    pub(crate) use temet_work_world::fixture::command_plan_settings::{issue, refining};

    use super::*;
    use crate::ids::GroupId;
    use crate::settings::Value;

    pub(crate) fn staged(expect: Option<u64>, stages: Vec<serde_json::Value>) -> Command {
        let Command::Plan { issue, plan } = plan(&[("starts", Value::Number(5))]) else {
            unreachable!()
        };
        Command::PlanStages {
            issue,
            plan,
            stages,
            expect,
        }
    }

    fn a_staged_plan_checks_the_writer_again_when_its_role_arrives() {
        let mut w = refining();
        let id = issue();
        let sender = AgentId::new("refiner-1");
        w.apply(&Event::ProjectFileRead {
            project: id.project.clone(),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(
                crate::flow::FILE.into(),
                "[project]\nagents='roles'\n[[stage]]\nname='plan'".into(),
            )]
            .into(),
        });
        let command = staged(
            Some(0),
            vec![serde_json::json!({"name":"plan","agent":"vimes"})],
        );
        assert!(crate::workflow::workflow_read_for(&w, None, &command).is_err());
        let read = crate::workflow::workflow_read_for(&w, Some(&sender), &command)
            .unwrap()
            .unwrap();
        assert_eq!(read.files["vimes"].path, "roles/vimes.md");
        let roles = || [("vimes".into(), "Read the ledger".into())].into();
        assert!(crate::workflow::finish_role_read(&w, &read, Default::default()).is_err());
        let mut follower = w.clone();
        follower.claims = Some(Default::default());
        assert!(crate::workflow::finish_role_read(&follower, &read, roles()).is_err());
        let mut stopped = w.clone();
        stopped.agents.remove(&sender);
        assert!(crate::workflow::finish_role_read(&stopped, &read, roles()).is_err());
        let mut changed = w.clone();
        changed.project_files.get_mut(&id.project).unwrap().commit = "faded".into();
        assert!(crate::workflow::finish_role_read(&changed, &read, roles()).is_err());
        let batch = crate::workflow::finish_role_read(&w, &read, roles()).unwrap();
        assert!(matches!(batch.as_slice(), [
            Event::SettingSet { .. }, Event::WorkflowSet { workflow }, Event::PlanWritten { .. }
        ] if workflow.planned && workflow.agents["vimes"] == "Read the ledger"));
        let replayed = w.replay_onto(&batch).0;
        assert_eq!(replayed.workflows[&id].agents["vimes"], "Read the ledger");
        assert!(crate::workflow::finish_role_read(&replayed, &read, roles()).is_err());
    }

    fn a_refused_staged_plan_returns_no_partial_batch() {
        let w = refining();
        let sender = AgentId::new("refiner-1");
        let stages = vec![serde_json::json!({"name":"plan"})];
        let good = staged(Some(0), stages.clone());
        let before = w.events(Some(&sender), &good).unwrap();
        assert!(
            matches!(before.as_slice(), [Event::SettingSet { .. }, Event::WorkflowSet { workflow }, Event::PlanWritten { .. }] if workflow.planned)
        );
        let check = |command: &Command| w.versioned_events(Some(&sender), command).unwrap_err();
        assert!(check(&staged(Some(42), stages.clone())).current.is_some());
        assert!(check(&staged(None, stages)).why.contains("version"));
        for raw in [
            serde_json::json!(null),
            serde_json::json!({"name":"bell","after":["watch"]}),
            serde_json::json!({"name":"tock","unknown":true}),
        ] {
            check(&staged(Some(0), vec![raw]));
        }
        check(&staged(Some(0), vec![]));
        for bad in [None, Some(AgentId::new("author-1"))] {
            assert!(w.events(bad.as_ref(), &good).is_err());
        }
        for role in [Role::Author, Role::Reviewer] {
            let mut wrong = w.clone();
            wrong.agents.get_mut(&sender).unwrap().role = role;
            assert!(wrong.events(Some(&sender), &good).is_err(), "{role:?}");
        }
        let mut illegal = good.clone();
        if let Command::PlanStages { plan, .. } = &mut illegal {
            plan.settings
                .insert("runtime".into(), Value::Text("hex".into()));
        }
        check(&illegal);
        let mut empty = good.clone();
        if let Command::PlanStages { plan, .. } = &mut empty {
            plan.checks.clear();
        }
        check(&empty);
        let mut other = good.clone();
        if let Command::PlanStages { issue, .. } = &mut other {
            *issue = IssueId::new("ankh", "2");
        }
        check(&other);
        assert!(w.workflows.is_empty());
        assert_eq!(w.events(Some(&sender), &good).unwrap(), before);
        let mut advanced = refining();
        apply_all(&mut advanced, &before);
        let next = staged(
            Some(advanced.workflows[&issue()].at_ms),
            vec![serde_json::json!({"name":"plan"})],
        );
        assert!(advanced.events(Some(&sender), &next).is_err());
    }

    #[test]
    fn refiner_and_person_settings_resolve_the_author_model_and_machine() {
        a_plans_settings_are_the_refiners_task_level_events_first_and_its_model_is_the_authors();
    }

    fn a_plans_settings_are_the_refiners_task_level_events_first_and_its_model_is_the_authors() {
        a_refused_staged_plan_returns_no_partial_batch();
        a_staged_plan_checks_the_writer_again_when_its_role_arrives();
        {
            let mut w = refining();
            let command = plan(&[
                ("model", Value::Text("opus".into())),
                ("starts", Value::Number(5)),
            ]);
            let events = run(&mut w, Some("refiner-1"), &command);
            assert!(matches!(events.last(), Some(Event::PlanWritten { .. })));
            assert_eq!(events.len(), 3, "two settings, then the plan");
            let recorded: Vec<(&str, Option<Role>)> = events[..2]
                .iter()
                .map(|e| match e {
                    Event::SettingSet {
                        scope: Scope::Task(i),
                        role,
                        key,
                        by,
                        ..
                    } if i == &issue() && by == "refiner-1" => (key.as_str(), *role),
                    other => panic!("not the refiner's task-level setting: {other:?}"),
                })
                .collect();
            assert_eq!(recorded, [("model", Some(Role::Author)), ("starts", None)]);
            assert_eq!(
                read(&w, Role::Author, "model"),
                is("opus", "task, set by refiner-1")
            );
            assert_eq!(w.setting_number(&issue(), None, "starts"), 5);
        }
        {
            let mut w = refining();
            name_agents(
                &mut w,
                &[
                    (Role::Reviewer, "deep", "alpha", "opus"),
                    (Role::Arbiter, "deep", "alpha", "opus"),
                ],
            );
            let command = plan(&[("model", Value::Text("sonnet".into()))]);
            run(&mut w, Some("refiner-1"), &command);
            for (role, model) in [
                (Role::Author, "sonnet"),
                (Role::Reviewer, "opus"),
                (Role::Arbiter, "opus"),
            ] {
                let launch = w
                    .launch(&GroupId::new("watch"), role, &issue(), None)
                    .expect("known");
                assert_eq!(launch.brief.model.as_deref(), Some(model), "{role:?}");
            }
        }
    }
}
