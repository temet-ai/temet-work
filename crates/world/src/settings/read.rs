//! The ordered, typed settings read for a single target.

use temet_work_model::settings::read::{SettingRow, Source};

use super::{Scope, Value};
use crate::World;
use crate::ids::{GroupId, ProjectId};
use crate::model::Role;
use crate::stages::{Pick, Selection};

impl World {
    pub fn selected_setting(
        &self,
        scope: &Scope,
        role: Role,
        group: &GroupId,
        selection: &Selection,
        key: &str,
    ) -> Option<(Value, Source)> {
        let Scope::Task(id) = scope else {
            return None;
        };
        let choice = match key {
            "runtime" => selection.runtime.as_ref(),
            "model" => selection.model.as_ref(),
            "effort" => selection.effort.as_ref(),
            _ => return None,
        };
        let Some((value, pick)) = choice else {
            return self.agent_fallback(scope, role, key).map(Source::resolved);
        };
        let source = match pick {
            Pick::Task(by) => Source {
                level: "task",
                scope: Some(id.to_string()),
                by: Some(by.clone()),
                ..Default::default()
            },
            Pick::Agent => Source {
                level: "agent",
                agent: Some(selection.agent.as_ref()?.id.clone()),
                group: Some(group.to_string()),
                ..Default::default()
            },
            Pick::Route(route) => Source {
                level: "route",
                agent: Some(selection.agent.as_ref()?.id.clone()),
                group: Some(group.to_string()),
                route: Some(route.clone()),
                ..Default::default()
            },
            Pick::Experiment(e) => Source {
                level: "experiment",
                scope: Some(id.to_string()),
                experiment: Some(e.0.to_string()),
                ..Default::default()
            },
            Pick::Escalation => Source {
                level: "escalation",
                scope: Some(id.to_string()),
                round: Some(self.issues.get(id)?.escalations.last()?.round),
                ..Default::default()
            },
            Pick::Flow(stage) => Source::flow(&id.project, Some(stage.clone())),
            Pick::Workflow(stage) => Source {
                level: "workflow",
                scope: Some(id.to_string()),
                stage: Some(stage.clone()),
                ..Default::default()
            },
            Pick::BuiltIn => Source::builtin(),
        };
        Some((Value::Text(value.clone()), source))
    }
}

impl World {
    pub fn read_facts(&self, project: &ProjectId, rows: &mut Vec<SettingRow>) {
        let (flow, _, fallback) = self.flow_of(project);
        let defaults = crate::flow::default_facts();
        let raw = if fallback {
            crate::flow::Facts::default()
        } else {
            flow.facts
        };
        for (key, own, default) in [
            ("branch", raw.branch, defaults.branch),
            ("worktrees", raw.worktrees, defaults.worktrees),
            ("agents", raw.agents, defaults.agents),
            ("build", raw.build, defaults.build),
            ("test", raw.test, defaults.test),
            ("check", raw.check, defaults.check),
            ("setup", raw.setup, defaults.setup),
        ] {
            let effective = if let Some(value) = own {
                Some((Value::Text(value), Source::flow(project, None)))
            } else if key == "setup" {
                self.resolve(&Scope::Project(project.clone()), None, key)
                    .map(Source::resolved)
            } else {
                default.clone().map(|v| (Value::Text(v), Source::builtin()))
            };
            let effective =
                effective.filter(|(v, _)| key != "setup" || !v.to_string().trim().is_empty());
            rows.push(SettingRow::new(key, default.map(Value::Text), effective));
        }
    }
}
