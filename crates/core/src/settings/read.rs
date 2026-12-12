//! The ordered, typed settings read for a single target.

use super::{Level, ONLY_GLOBAL, ONLY_PROJECT, Resolved, Scope, Target, Value, specs};
use crate::World;
use crate::ids::{GroupId, ProjectId};
use crate::model::{Role, Step};
use crate::stages::{Pick, Selection};

/// A setting together with its intrinsic default, before scoped overrides.
#[derive(Debug, serde::Serialize)]
pub struct SettingRow {
    /// Its public key.
    pub key: &'static str,
    /// What applies to this target, if anything.
    pub value: Option<Value>,
    /// The build's default or the default flow fact.
    pub default: Option<Value>,
    /// What supplied the effective value.
    pub source: Option<Source>,
}

/// The winner of the resolution, with only the relevant identifiers.
#[derive(Default, Debug, serde::Serialize)]
pub struct Source {
    /// The winning level or source kind.
    pub level: &'static str,
    /// The target that supplied the value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Who set a scoped value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The selected agent spec.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The group supplying that spec.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The experiment supplying the variant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experiment: Option<String>,
    /// The escalation round.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u8>,
    /// The applied repository file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<&'static str>,
    /// The stage that supplied an agent choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

impl Source {
    fn builtin() -> Self {
        Self {
            level: "built_in",
            ..Default::default()
        }
    }

    fn flow(project: &ProjectId, stage: Option<String>) -> Self {
        Self {
            level: "flow",
            file: Some(crate::flow::FILE),
            scope: Some(project.to_string()),
            stage,
            ..Default::default()
        }
    }

    fn resolved(r: Resolved) -> (Value, Self) {
        let source = match r.level {
            Level::BuiltIn => Self::builtin(),
            Level::Experiment => Self {
                level: "experiment",
                experiment: r.by.map(|s| s.trim_start_matches("experiment ").to_owned()),
                scope: r.scope.map(|s| s.to_string()),
                ..Default::default()
            },
            level => Self {
                level: level.name(),
                scope: r.scope.map(|s| s.to_string()),
                by: r.by,
                ..Default::default()
            },
        };
        (r.value, source)
    }
}

impl SettingRow {
    fn new(key: &'static str, default: Option<Value>, effective: Option<(Value, Source)>) -> Self {
        let (value, source) = effective.unzip();
        Self {
            key,
            value,
            default,
            source,
        }
    }
}

impl World {
    fn selected_setting(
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

    /// The settings in declaration order, followed by the repository's flow facts.
    pub fn settings_read(
        &self,
        target: &Target,
        role: Option<Role>,
    ) -> Result<Vec<SettingRow>, String> {
        let scope = self.scope_of(target)?;
        let chain = self.chain(&scope);
        let project = chain.iter().find_map(|(_, at)| {
            if let Scope::Project(p) = at {
                Some(p)
            } else {
                None
            }
        });
        let picked_role = role.unwrap_or(Role::Author);
        let chosen = if let Scope::Task(id) = &scope {
            let group = self
                .issues
                .get(id)
                .and_then(|i| self.stage_group(i, Step::of(picked_role)))
                .unwrap_or_else(|| GroupId::new(""));
            let selection = self.selection(&group, picked_role, Some(id));
            Some((group, selection))
        } else {
            None
        };
        let mut rows = Vec::new();
        for spec in specs() {
            if spec.key == "setup"
                || !chain.iter().any(|(level, _)| spec.levels.contains(level))
                || (spec.levels == ONLY_GLOBAL && !matches!(scope, Scope::Global))
                || (spec.levels == ONLY_PROJECT && !matches!(scope, Scope::Project(_)))
            {
                continue;
            }
            let effective = match spec.key {
                "runtime" | "model" | "effort" => chosen.as_ref().and_then(|(group, selected)| {
                    self.selected_setting(&scope, picked_role, group, selected, spec.key)
                }),
                _ => self.resolve(&scope, role, spec.key).map(Source::resolved),
            };
            rows.push(SettingRow::new(
                spec.key,
                self.setting_default(spec.key),
                effective,
            ));
        }
        if let Some(project) = project {
            self.read_facts(project, &mut rows);
        }
        Ok(rows)
    }

    fn read_facts(&self, project: &ProjectId, rows: &mut Vec<SettingRow>) {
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
