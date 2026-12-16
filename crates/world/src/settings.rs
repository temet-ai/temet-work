//! Settings at every level, from global down to one task, built from
//! `SettingSet` and `SettingUnset` events, and the resolver that answers what a
//! setting is for an issue and role, and which level set it.

pub use temet_work_model::settings::recorded_role;
pub use temet_work_model::settings::{
    Agents, BRIEF_TEXT_BYTES, COMPACT_AT, Choice, DEFAULT_IMAGE_BRANCH, EFFORT_CAP, Entry, FILE,
    IMAGE_BRANCH, KEEP_AGENT_CHANGES, KEEP_WRITES, Key, Kind, Level, MAIN_SCORES, NOTIFY, RETIRED,
    Resolved, SPECS, ScheduleDefaults, Scope, SettingRow, Source, Spec, Takes, Target, Value,
    builtin, check_branch, check_level, check_role, check_value, glob, parse_value, ratio_milli,
    retired, role_at, spec, specs,
};
use temet_work_model::settings::{
    ONLY_GLOBAL, ONLY_PROJECT, experiment_resolved, per_role, read_at,
};
pub(crate) use temet_work_model::settings::{for_author, is_agent, kept_role};

use crate::ids::{IssueId, ProjectId};
use crate::model::Role;
use crate::stages::Pick;
use crate::world::World;

pub mod read;

impl World {
    /// Where `project`'s notices go, as its `notify` setting names it
    /// (`env:NAME` or `file:PATH`); none when it sends none.
    pub fn notify_reference(&self, project: &crate::ids::ProjectId) -> Option<String> {
        self.text_at(&Scope::Project(project.clone()), None, "notify")
    }

    /// Whether any project sends notices.
    pub fn notifies(&self) -> bool {
        self.projects
            .keys()
            .any(|p| self.notify_reference(p).is_some())
    }
}

impl World {
    /// What a build that cannot start says: a part with no default service and
    /// no global value for its setting. Empty when it can start.
    pub fn unready(&self) -> Vec<String> {
        self.catalog
            .values()
            .filter(|c| c.default.is_none())
            .filter(|c| {
                !self
                    .settings
                    .contains_key(&(Scope::Global, None, c.key.clone()))
            })
            .filter(|c| {
                c.key != "runtime"
                    || self
                        .groups
                        .values()
                        .any(|g| g.does.iter().any(|s| !g.agents.contains_key(&s.role())))
            })
            .map(|c| {
                if c.allowed.is_empty() {
                    format!("this build has no {}", c.key)
                } else {
                    let how = if c.key == "runtime" {
                        "name one in each group's agents, in the machine file's [[agent]]s"
                            .to_string()
                    } else {
                        format!(
                            "set one, in [settings] of the machine file or with temet-work set \
                             global {} VALUE",
                            c.key
                        )
                    };
                    format!(
                        "this build has no default {key}: {how}; this build has: {}",
                        c.allowed.join(", "),
                        key = c.key
                    )
                }
            })
            .collect()
    }

    /// The scopes a setting is looked up in for `scope`, nearest first. A task
    /// reads its milestone, the repository it is worked in, that repository's area
    /// (or its own, for an area's issue) and global.
    pub fn chain(&self, scope: &Scope) -> Vec<(Level, Scope)> {
        let mut out = Vec::new();
        let area_of = |project: &ProjectId| {
            self.areas
                .values()
                .find(|a| a.projects.contains(project))
                .map(|a| a.id.clone())
        };
        match scope {
            Scope::Task(id) => {
                out.push((Level::Task, scope.clone()));
                let issue = self.issues.get(id);
                if let Some(m) = issue.and_then(|i| i.milestone.as_ref()) {
                    out.push((
                        Level::Milestone,
                        Scope::Milestone {
                            of: id.project.clone(),
                            name: m.0.clone(),
                        },
                    ));
                }
                let repo = issue
                    .and_then(|i| self.repo_of(i))
                    .map(|p| p.id.clone())
                    .or_else(|| {
                        self.projects
                            .contains_key(&id.project)
                            .then(|| id.project.clone())
                    });
                if let Some(repo) = &repo {
                    out.push((Level::Project, Scope::Project(repo.clone())));
                }
                let area = if self.areas.contains_key(&id.project) {
                    Some(id.project.clone())
                } else {
                    repo.as_ref().and_then(area_of)
                };
                if let Some(a) = area {
                    out.push((Level::Area, Scope::Area(a)));
                }
            }
            Scope::Milestone { of, .. } => {
                out.push((Level::Milestone, scope.clone()));
                if self.areas.contains_key(of) {
                    out.push((Level::Area, Scope::Area(of.clone())));
                } else {
                    out.push((Level::Project, Scope::Project(of.clone())));
                    if let Some(a) = area_of(of) {
                        out.push((Level::Area, Scope::Area(a)));
                    }
                }
            }
            Scope::Project(p) => {
                out.push((Level::Project, scope.clone()));
                if let Some(a) = area_of(p) {
                    out.push((Level::Area, Scope::Area(a)));
                }
            }
            Scope::Area(_) => out.push((Level::Area, scope.clone())),
            Scope::Global => {}
        }
        out.push((Level::Global, Scope::Global));
        out
    }

    /// The setting `key` over `scope`'s chain for `role` (none: the values for every
    /// role only), and which level set it: the role's own value before the one for
    /// every role, the nearer level first, and the build's own value last.
    pub fn resolve(&self, scope: &Scope, role: Option<Role>, key: &str) -> Option<Resolved> {
        let role = role.filter(|_| per_role(key));
        let keys = self.keys_read(scope, role, key);
        let chain = self.chain(scope).into_iter();
        let mut experiment = match (scope, role) {
            (Scope::Task(issue), Some(r)) if key == "brief" || key == crate::variants::VARIANT => {
                self.experiment_value(issue, r, key)
            }
            _ => None,
        };
        for (level, at) in chain.filter(|(level, _)| read_at(key, *level)) {
            if level != Level::Task
                && let Some((value, id)) = experiment.take()
            {
                return Some(experiment_resolved(scope, value, id));
            }
            let get = |role: Option<Role>| {
                keys.iter()
                    .find_map(|k| self.settings.get(&(at.clone(), role, k.clone())))
            };
            let entry = role.and_then(|r| get(Some(r))).or_else(|| get(None));
            if let Some(e) = entry {
                return Some(Resolved {
                    value: e.value.clone(),
                    level,
                    scope: Some(at),
                    by: Some(e.by.clone()),
                });
            }
        }
        if let Some((value, id)) = experiment {
            return Some(experiment_resolved(scope, value, id));
        }
        let value = self.setting_default(key)?;
        Some(Resolved {
            value,
            level: Level::BuiltIn,
            scope: None,
            by: None,
        })
    }

    pub fn schedule_defaults(&self, project: &ProjectId) -> ScheduleDefaults {
        let scope = Scope::Project(project.clone());
        let read = |key: &str| self.resolve(&scope, None, key).map(|r| r.value);
        let text = |key: &str| read(key).map(|v| v.to_string()).unwrap_or_default();
        let number = |key: &str| match read(key) {
            Some(Value::Number(n)) => n,
            _ => 0,
        };
        ScheduleDefaults {
            runner: text("runner"),
            runtime: text("runtime"),
            permission: text("permission"),
            remind_after: number("remind_after"),
            reminders: number("reminders"),
        }
    }

    pub fn setting_default(&self, key: &str) -> Option<Value> {
        self.catalog
            .get(key)
            .and_then(|c| c.default.clone())
            .map(Value::Text)
            .or_else(|| builtin(key))
    }

    /// The key that answers `key` over `scope` for `role`: for `model` that is
    /// `model.<runtime>` of the runtime that runs there.
    fn keys_read(&self, scope: &Scope, role: Option<Role>, key: &str) -> Vec<String> {
        if key != "model" {
            return vec![key.to_string()];
        }
        if let Scope::Task(issue) = scope {
            return match self.task_runtime(issue, role) {
                Some(runtime) => vec![format!("model.{runtime}")],
                None => vec![key.to_string()],
            };
        }
        match self.resolve(scope, role, "runtime") {
            Some(runtime) => vec![format!("model.{}", runtime.value)],
            None => vec![key.to_string()],
        }
    }

    /// The runtime a plain `model` outside one issue is for: the global
    /// `runtime` for every role, else the build's default.
    pub fn global_runtime(&self) -> Option<Value> {
        self.settings
            .get(&(Scope::Global, None, "runtime".to_string()))
            .map(|e| e.value.clone())
            .or_else(|| {
                self.resolve(&Scope::Global, None, "runtime")
                    .map(|r| r.value)
            })
    }

    /// The key a plain `model` is bound to now: `model.<the global runtime>`.
    /// Every other key, and a plain `model` in a world that knows no runtime,
    /// is its own.
    pub fn bound_key(&self, key: &str) -> String {
        match self.global_runtime() {
            Some(runtime) if key == "model" => format!("model.{runtime}"),
            _ => key.to_string(),
        }
    }
}

impl World {
    /// The runtime an agent of `role` on `issue` runs: the issue's own, else
    /// the agent the group that does its stage names, else the build's
    /// default. For every role, the author's.
    pub fn task_runtime(&self, issue: &IssueId, role: Option<Role>) -> Option<String> {
        let role = role.unwrap_or(Role::Author);
        if role == Role::Reviewer {
            let mut runs = self.reviewer_runtimes(issue).into_keys();
            if let (Some(one), None) = (runs.next(), runs.next()) {
                return Some(one);
            }
        }
        let i = self.issues.get(issue);
        let group = i.and_then(|i| self.stage_group(i, crate::model::Step::of(role)));
        let chosen = group.map(|g| self.chosen(&g, role, Some(issue)));
        chosen
            .and_then(|c| c.runtime)
            .or_else(|| {
                let at = Scope::Task(issue.clone());
                self.settings
                    .get(&(at.clone(), Some(role), "runtime".into()))
                    .or_else(|| self.settings.get(&(at, None, "runtime".into())))
                    .map(|e| e.value.to_string())
            })
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))
    }
}

impl World {
    /// The runtime in effect at `scope` for `role` (none: for every role), with
    /// who set it, when it is neither `bound`, the runtime a plain `model` there
    /// was bound to, nor the global runtime.
    pub fn runtime_unlike_model(
        &self,
        scope: &Scope,
        role: Option<Role>,
        bound: &str,
    ) -> Option<Resolved> {
        let here = self.resolve(scope, role, "runtime")?;
        let runs = here.value.to_string();
        let global = self.global_runtime().map(|g| g.to_string());
        (runs != bound && global.as_deref() != Some(runs.as_str())).then_some(here)
    }

    /// The setting for an issue and role.
    pub fn setting(&self, issue: &IssueId, role: Option<Role>, key: &str) -> Option<Resolved> {
        self.resolve(&Scope::Task(issue.clone()), role, key)
    }

    /// The setting as text, when it has a value.
    pub fn setting_text(&self, issue: &IssueId, role: Option<Role>, key: &str) -> Option<String> {
        self.setting(issue, role, key).map(|r| r.value.to_string())
    }

    /// The setting as a whole number; the built-in one when a level holds a value of
    /// another kind.
    pub fn setting_number(&self, issue: &IssueId, role: Option<Role>, key: &str) -> u64 {
        self.number_at(&Scope::Task(issue.clone()), role, key)
    }

    /// The setting as a whole number, when a level or the built-in values give
    /// it one.
    pub fn setting_count(&self, issue: &IssueId, role: Option<Role>, key: &str) -> Option<u64> {
        self.count_at(&Scope::Task(issue.clone()), role, key)
    }

    /// The setting over `scope`'s chain as a whole number, when a level or the
    /// built-in values give it one.
    pub fn count_at(&self, scope: &Scope, role: Option<Role>, key: &str) -> Option<u64> {
        match self.resolve(scope, role, key).map(|r| r.value) {
            Some(Value::Number(n)) => Some(n),
            _ => None,
        }
    }

    /// The setting over `scope`'s chain as text, when it has a value.
    pub fn text_at(&self, scope: &Scope, role: Option<Role>, key: &str) -> Option<String> {
        self.resolve(scope, role, key).map(|r| r.value.to_string())
    }

    /// The setting over `scope`'s chain as a whole number; the built-in one when a
    /// level holds a value of another kind.
    pub fn number_at(&self, scope: &Scope, role: Option<Role>, key: &str) -> u64 {
        match self.resolve(scope, role, key).map(|r| r.value) {
            Some(Value::Number(n)) => n,
            _ => match builtin(key) {
                Some(Value::Number(n)) => n,
                _ => 0,
            },
        }
    }

    /// The setting as a yes or no; the built-in one when a level holds a value of
    /// another kind.
    pub fn setting_flag(&self, issue: &IssueId, role: Option<Role>, key: &str) -> bool {
        match self.setting(issue, role, key).map(|r| r.value) {
            Some(Value::Flag(b)) => b,
            _ => matches!(builtin(key), Some(Value::Flag(true))),
        }
    }

    /// A yes-or-no setting for one of the repositories an issue changes: the
    /// task's and the milestone's values come first, then that repository's.
    pub fn repo_flag(&self, issue: &IssueId, repo: &ProjectId, key: &str) -> bool {
        let own = self
            .chain(&Scope::Task(issue.clone()))
            .into_iter()
            .filter(|(level, _)| matches!(level, Level::Task | Level::Milestone))
            .find_map(|(_, at)| self.settings.get(&(at, None, key.to_string())))
            .map(|e| e.value.clone());
        let value = own.or_else(|| {
            self.resolve(&Scope::Project(repo.clone()), None, key)
                .map(|r| r.value)
        });
        match value {
            Some(Value::Flag(b)) => b,
            _ => matches!(builtin(key), Some(Value::Flag(true))),
        }
    }

    /// The setting for a project or an area as a source of issues, such as how
    /// often it is synced.
    pub fn source_number(&self, source: &ProjectId, key: &str) -> u64 {
        let scope = if self.areas.contains_key(source) {
            Scope::Area(source.clone())
        } else {
            Scope::Project(source.clone())
        };
        match self.resolve(&scope, None, key).map(|r| r.value) {
            Some(Value::Number(n)) => n,
            _ => match builtin(key) {
                Some(Value::Number(n)) => n,
                _ => 0,
            },
        }
    }

    /// Every setting in effect over `scope` for `role`, in the order of [`specs`].
    /// A runtime, model or effort is in effect only where one issue sets it;
    /// otherwise the group's agent says what runs ([`World::chosen`]).
    pub fn in_effect(&self, scope: &Scope, role: Option<Role>) -> Vec<(&'static str, Resolved)> {
        specs()
            .filter(|s| s.levels != ONLY_GLOBAL || matches!(scope, Scope::Global))
            .filter(|s| s.levels != ONLY_PROJECT || matches!(scope, Scope::Project(_)))
            .filter_map(|s| match s.key {
                "runtime" | "model" | "effort" => {
                    self.agents_value(scope, role, s.key).map(|r| (s.key, r))
                }
                key => self.resolve(scope, role, key).map(|r| (key, r)),
            })
            .collect()
    }

    /// The runtime, model or effort an agent of `role` on the issue `scope`
    /// names runs ([`World::chosen`]). None for a scope wider than one issue.
    pub(crate) fn agents_value(
        &self,
        scope: &Scope,
        role: Option<Role>,
        key: &str,
    ) -> Option<Resolved> {
        let Scope::Task(issue) = scope else {
            return None;
        };
        let role = role.unwrap_or(Role::Author);
        let group = self
            .issues
            .get(issue)
            .and_then(|i| self.stage_group(i, crate::model::Step::of(role)));
        let none = crate::ids::GroupId::new("");
        let selection = self.selection(group.as_ref().unwrap_or(&none), role, Some(issue));
        let from = match key {
            "runtime" => &selection.runtime,
            "model" => &selection.model,
            _ => &selection.effort,
        };
        let by = match (from, &selection.agent, &selection.routed) {
            (Some((v, Pick::Route(route))), Some(agent), _) => Some((
                v,
                Level::Agent,
                None,
                format!("{} of route {route}", agent.id),
            )),
            (Some((v, Pick::Workflow(stage))), _, Some(_)) => Some((
                v,
                Level::Task,
                Some(scope.clone()),
                format!("workflow stage {stage}"),
            )),
            _ => None,
        };
        if let Some((v, level, scope, by)) = by {
            return Some(Resolved {
                value: Value::Text(v.clone()),
                level,
                scope,
                by: Some(by),
            });
        }
        let chosen = crate::stages::Chosen::from(selection);
        let value = match key {
            "runtime" => chosen.runtime.clone(),
            "model" => chosen.model.clone(),
            _ => chosen.effort.clone(),
        };
        let at = Scope::Task(issue.clone());
        let set_here = |k: &str| {
            self.settings
                .get(&(at.clone(), Some(role), k.to_string()))
                .or_else(|| self.settings.get(&(at.clone(), None, k.to_string())))
        };
        let runs = chosen
            .runtime
            .clone()
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()));
        let task_key = match (key, &runs) {
            ("model", Some(runtime)) => format!("model.{runtime}"),
            (k, _) => k.to_string(),
        };
        if let Some(e) =
            set_here(&task_key).filter(|e| value.as_deref() == Some(&e.value.to_string()))
        {
            return Some(Resolved {
                value: e.value.clone(),
                level: Level::Task,
                scope: Some(at),
                by: Some(e.by.clone()),
            });
        }
        let escalated = self
            .issues
            .get(issue)
            .and_then(|i| i.escalations.last())
            .filter(|_| role == Role::Author);
        if let (Some(e), Some(v)) = (escalated, &value) {
            let from_step = match key {
                "runtime" => e.agent.as_ref().map(|a| &a.runtime),
                "model" => e.agent.as_ref().map(|a| &a.model),
                _ => e.effort.as_ref(),
            };
            if from_step == Some(v) {
                return Some(Resolved {
                    value: Value::Text(v.clone()),
                    level: Level::Task,
                    scope: Some(at),
                    by: Some(format!("escalation at round {} ({})", e.round, e.reason)),
                });
            }
        }
        if let Some(v) = &value
            && let Some((given, id)) = self.experiment_value(issue, role, key)
            && given == *v
            && escalated.is_none_or(|e| e.agent.is_none())
        {
            return Some(experiment_resolved(scope, given, id));
        }
        match (value, &chosen.agent, group) {
            (Some(v), Some(agent), Some(group)) => Some(Resolved {
                value: Value::Text(v),
                level: Level::Agent,
                scope: None,
                by: Some(format!("{} of group {group}", agent.id)),
            }),
            (Some(v), None, _) => Some(Resolved {
                value: Value::Text(v),
                level: Level::Project,
                scope: Some(Scope::Project(issue.project.clone())),
                by: Some(crate::flow::FILE.into()),
            }),
            (None, _, _) => self.agent_fallback(scope, role, key),
            _ => None,
        }
    }

    fn agent_fallback(&self, scope: &Scope, role: Role, key: &str) -> Option<Resolved> {
        match key {
            "runtime" => self.resolve(scope, Some(role), key),
            _ => None,
        }
    }

    /// Whether the author's value of `key` at `scope` is an agent's, for a key an
    /// agent may set for the author only. A person's change for every role at that
    /// scope overturns it: within a level the author's value would win otherwise.
    pub fn agents_author_value(&self, scope: &Scope, key: &str) -> bool {
        matches!(scope, Scope::Task(_))
            && for_author(key)
            && self
                .settings
                .get(&(scope.clone(), Some(Role::Author), key.to_string()))
                .is_some_and(|e| is_agent(&e.by))
    }

    /// Drops an agent's value for the author when a change by a person or the
    /// file, for every role, overturns it.
    pub(crate) fn overturn_agents_value(
        &mut self,
        scope: &Scope,
        role: Option<Role>,
        key: &str,
        by: &str,
    ) {
        if role.is_none() && !is_agent(by) && self.agents_author_value(scope, key) {
            self.remove_setting(&(scope.clone(), Some(Role::Author), key.to_string()));
        }
    }

    /// Takes away the plain `model` set at `scope` for `role`, under the
    /// `model.<runtime>` it was bound to, and says which key that was.
    pub(crate) fn drop_plain_model(
        &mut self,
        scope: &Scope,
        role: Option<Role>,
        by: &str,
    ) -> Option<String> {
        let author = (scope.clone(), Some(Role::Author));
        let agents = self
            .plain_models
            .get(&author)
            .filter(|key| role.is_none() && !is_agent(by) && self.agents_author_value(scope, key))
            .cloned();
        if let Some(key) = agents {
            self.plain_models.remove(&author);
            self.remove_setting(&(scope.clone(), Some(Role::Author), key));
        }
        let key = self.plain_models.remove(&(scope.clone(), role))?;
        self.remove_setting(&(scope.clone(), role, key.clone()));
        Some(key)
    }

    pub(crate) fn remove_setting(&mut self, key: &Key) {
        if self.settings.remove(key).is_some() {
            *self.setting_revisions.entry(key.clone()).or_default() += 1;
        }
    }

    /// Records a value as `by`, as `SettingSet` does.
    pub fn put(&mut self, scope: &Scope, role: Option<Role>, key: &str, value: &Value, by: &str) {
        let key = (scope.clone(), role, key.to_string());
        *self.setting_revisions.entry(key.clone()).or_default() += 1;
        self.settings.insert(
            key,
            Entry {
                value: value.clone(),
                by: by.to_string(),
            },
        );
    }
}

#[cfg(test)]
mod level {
    pub(crate) use crate::fixture::settings_level::{base, set, world};

    use super::*;

    /// The permission an agent of `role` on radar#44 runs with: a setting read
    /// per role at every level.
    fn at(w: &World, role: Option<Role>) -> Option<Resolved> {
        w.setting(&IssueId::new("radar", "44"), role, "permission")
    }

    #[test]
    fn a_value_comes_from_the_nearest_level_then_its_role_or_the_built_in_and_machine_needs_a_name()
    {
        {
            let w = world(&base());
            assert_eq!(
                w.setting(&IssueId::new("radar", "44"), None, "model"),
                None,
                "the model has no built-in value"
            );
            let r = w
                .setting(&IssueId::new("radar", "44"), None, "remind_after")
                .expect("built in");
            assert_eq!(
                (r.value.clone(), r.level),
                (Value::Number(10), Level::BuiltIn)
            );
            assert_eq!(r.source(), "built in");
        }
        {
            for empty in ["", "  "] {
                let refused = parse_value("machine", empty);
                assert!(
                    refused
                        .as_ref()
                        .is_err_and(|e| e.starts_with("machine takes")),
                    "{refused:?}"
                );
                assert!(check_value("machine", &Value::Text(empty.into())).is_err());
            }
            assert!(check_value("machine", &Value::Number(2)).is_err());
            assert_eq!(
                parse_value("machine", "mac2"),
                Ok(Value::Text("mac2".into()))
            );
            assert_eq!(builtin("machine"), None);
        }
        {
            let cases = [
                (Scope::Global, Level::Global),
                (Scope::Area(ProjectId::new("guild")), Level::Area),
                (Scope::Project(ProjectId::new("radar")), Level::Project),
                (
                    Scope::Milestone {
                        of: ProjectId::new("radar"),
                        name: "Sign-in".into(),
                    },
                    Level::Milestone,
                ),
                (Scope::Task(IssueId::new("radar", "44")), Level::Task),
            ];
            for (scope, level) in cases {
                let mut events = base();
                events.push(set(scope, None, "permission", "plan", "person"));
                let r = at(&world(&events), None).expect("set");
                assert_eq!(r.level, level);
                assert_eq!(r.value, Value::Text("plan".into()));
                assert_eq!(r.by.as_deref(), Some("person"));
            }
        }
        {
            let mut events = base();
            for (scope, v) in [
                (Scope::Global, "default"),
                (Scope::Area(ProjectId::new("guild")), "acceptEdits"),
                (Scope::Project(ProjectId::new("radar")), "plan"),
                (
                    Scope::Milestone {
                        of: ProjectId::new("radar"),
                        name: "Sign-in".into(),
                    },
                    "dontAsk",
                ),
                (
                    Scope::Task(IssueId::new("radar", "44")),
                    "bypassPermissions",
                ),
            ] {
                events.push(set(scope, None, "permission", v, "person"));
                assert_eq!(
                    at(&world(&events), None).expect("set").value,
                    Value::Text(v.into()),
                    "{v} is nearer than what came before"
                );
            }
        }
        {
            let mut events = base();
            events.push(set(Scope::Global, None, "permission", "plan", "p"));
            events.push(set(
                Scope::Global,
                Some(Role::Reviewer),
                "permission",
                "dontAsk",
                "p",
            ));
            let w = world(&events);
            let text = |role| at(&w, role).map(|r| r.value.to_string());
            assert_eq!(text(Some(Role::Reviewer)).as_deref(), Some("dontAsk"));
            assert_eq!(text(Some(Role::Author)).as_deref(), Some("plan"));
            assert_eq!(text(None).as_deref(), Some("plan"));
        }
        {
            let mut events = base();
            events.push(set(
                Scope::Area(ProjectId::new("guild")),
                Some(Role::Reviewer),
                "permission",
                "dontAsk",
                "p",
            ));
            events.push(set(
                Scope::Project(ProjectId::new("radar")),
                None,
                "permission",
                "plan",
                "p",
            ));
            let w = world(&events);
            let r = at(&w, Some(Role::Reviewer)).expect("set");
            assert_eq!(
                (r.value, r.level),
                (Value::Text("plan".into()), Level::Project)
            );
            events.push(set(
                Scope::Project(ProjectId::new("radar")),
                Some(Role::Reviewer),
                "permission",
                "dontAsk",
                "p",
            ));
            let r = at(&world(&events), Some(Role::Reviewer)).expect("set");
            assert_eq!(r.value, Value::Text("dontAsk".into()));
        }
    }
}

#[cfg(test)]
mod area {
    use super::*;
    use crate::event::Event;
    use crate::fixture::settings_level::{base, set, world};

    #[test]
    fn an_areas_issue_reads_its_repositorys_project_level_then_the_area_then_global() {
        {
            let mut events = base();
            events.push(Event::AreaDefined {
                area: ProjectId::new("guild"),
                name: "Guild".into(),
                projects: vec![ProjectId::new("radar"), ProjectId::new("ledger")],
                tracker: "t".into(),
                tracker_name: "GLD".into(),
            });
            events.push(Event::ProjectAdded {
                project: ProjectId::new("ledger"),
                tracker: String::new(),
                name: "city/ledger".into(),
                code_host: Some("h".into()),
                repo: None,
            });
            events.push(Event::IssueSynced {
                labels: None,
                issue: IssueId::new("guild", "GLD-1"),
                title: "t".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
            events.push(set(
                Scope::Project(ProjectId::new("radar")),
                None,
                "machine",
                "radar's",
                "file",
            ));
            events.push(set(
                Scope::Project(ProjectId::new("ledger")),
                None,
                "machine",
                "ledger's",
                "file",
            ));
            events.push(set(
                Scope::Area(ProjectId::new("guild")),
                None,
                "machine",
                "guild's",
                "file",
            ));
            let w = world(&events);
            let machine = |w: &World| {
                w.setting(&IssueId::new("guild", "GLD-1"), None, "machine")
                    .map(|r| (r.value.to_string(), r.level))
            };
            assert_eq!(machine(&w), Some(("radar's".into(), Level::Project)));
            let mut w = world(&events);
            w.issues
                .get_mut(&IssueId::new("guild", "GLD-1"))
                .expect("synced")
                .plan = Some(crate::model::Plan {
                repos: vec![ProjectId::new("ledger")],
                ..Default::default()
            });
            assert_eq!(machine(&w), Some(("ledger's".into(), Level::Project)));
        }
        {
            let mut events = base();
            events.push(set(Scope::Global, None, "machine", "global", "file"));
            let w = world(&events);
            let at = |w: &World| {
                w.setting(&IssueId::new("radar", "44"), None, "machine")
                    .map(|r| r.level)
            };
            assert_eq!(at(&w), Some(Level::Global));
            events.push(set(
                Scope::Area(ProjectId::new("guild")),
                None,
                "machine",
                "guild",
                "file",
            ));
            assert_eq!(at(&world(&events)), Some(Level::Area));
        }
    }
}

#[cfg(test)]
mod replay {
    use super::*;
    use crate::event::Event;
    use crate::fixture::settings_level::{base, set, world};

    #[test]
    fn a_later_event_overrides_and_an_older_logs_agent_permission_is_ignored_and_refiners_model_is_the_authors()
     {
        {
            let mut events = base();
            events.push(set(Scope::Global, None, "model", "sonnet", "file"));
            events.push(set(Scope::Global, None, "model", "haiku", "person"));
            events.push(set(
                Scope::Global,
                Some(Role::Author),
                "model",
                "opus",
                "person",
            ));
            let w = world(&events);
            let g = w.settings[&(Scope::Global, None, "model".to_string())].clone();
            assert_eq!(
                (g.value, g.by.as_str()),
                (Value::Text("haiku".into()), "person")
            );
            assert_eq!(
                w.settings.len(),
                2,
                "the role's own value is a key of its own"
            );
        }
        {
            let radar = || Scope::Project(ProjectId::new("radar"));
            let task = || Scope::Task(IssueId::new("radar", "44"));
            let by_refiner = |key: &str, value: Value| Event::SettingSet {
                scope: task(),
                role: None,
                key: key.into(),
                value,
                by: "refiner-3".into(),
            };
            let text = |value: &str| Value::Text(value.into());
            let mut events = base();
            events.push(set(radar(), None, "permission", "plan", "person"));
            events.push(set(radar(), None, "runtime", "alpha", "person"));
            events.push(Event::SettingSet {
                scope: task(),
                role: None,
                key: "review_rounds".into(),
                value: Value::Number(4),
                by: "person".into(),
            });
            events.extend([
                by_refiner("permission", text("bypassPermissions")),
                by_refiner("ci", Value::Flag(false)),
                by_refiner("runtime", text("beta")),
                by_refiner("runner", text("elsewhere")),
                by_refiner("review_rounds", Value::Number(1)),
                by_refiner("model", text("opus")),
            ]);
            events.push(set(
                task(),
                Some(Role::Author),
                "permission",
                "bypassPermissions",
                "refiner-3",
            ));
            events.push(set(
                task(),
                Some(Role::Author),
                "runtime",
                "beta",
                "refiner-3",
            ));
            events.push(Event::SettingUnset {
                scope: task(),
                role: None,
                key: "review_rounds".into(),
                by: "refiner-3".into(),
            });
            let (w, _) = World {
                catalog: [(
                    "runtime".to_string(),
                    Choice {
                        key: "runtime".into(),
                        allowed: vec!["alpha".into(), "beta".into()],
                        default: Some("alpha".into()),
                        takes: Default::default(),
                        accounts: Vec::new(),
                        resumes: Vec::new(),
                    },
                )]
                .into(),
                ..World::default()
            }
            .replay_onto(&events);
            let at = |key| {
                w.setting(&IssueId::new("radar", "44"), Some(Role::Author), key)
                    .map(|r| (r.value.to_string(), r.source()))
            };
            let is = |value: &str, source: &str| Some((value.to_string(), source.to_string()));
            assert_eq!(at("permission"), is("plan", "project, set by person"));
            assert_eq!(at("ci"), is("true", "built in"));
            assert_eq!(at("runtime"), is("alpha", "built in"));
            assert!(
                w.settings
                    .contains_key(&(radar(), None, "runtime".to_string()))
            );
            assert_eq!(at("runner"), None);
            assert_eq!(at("review_rounds"), None);
            assert_eq!(w.old_review_rounds(&IssueId::new("radar", "44")), 4);
            assert_eq!(at("model"), is("opus", "task, set by refiner-3"));
            let agents: Vec<&str> = w
                .settings
                .iter()
                .filter(|(_, e)| e.by == "refiner-3")
                .map(|((_, _, key), _)| key.as_str())
                .collect();
            assert_eq!(agents, ["model.alpha"]);
        }
        {
            let task = || Scope::Task(IssueId::new("radar", "44"));
            let project = || Scope::Project(ProjectId::new("radar"));
            let mut events = base();
            events.push(set(
                project(),
                Some(Role::Reviewer),
                "model",
                "opus",
                "person",
            ));
            events.push(set(task(), None, "model", "sonnet", "refiner-14"));
            for role in [
                Role::Reviewer,
                Role::Arbiter,
                Role::Refiner,
                Role::Investigator,
            ] {
                events.push(set(task(), Some(role), "model", "haiku", "refiner-14"));
            }
            let read = |w: &World, role| {
                w.setting(&IssueId::new("radar", "44"), Some(role), "model")
                    .map(|r| (r.value.to_string(), r.source()))
            };
            let is = |value: &str, source: &str| Some((value.to_string(), source.to_string()));
            let w = world(&events);
            assert_eq!(
                read(&w, Role::Author),
                is("sonnet", "task, set by refiner-14")
            );
            assert_eq!(read(&w, Role::Reviewer), None);
            for role in [Role::Arbiter, Role::Refiner, Role::Investigator] {
                assert_eq!(read(&w, role), None, "{role:?}");
            }
            assert_eq!(
                w.settings.keys().filter(|(at, ..)| *at == task()).count(),
                1,
                "one value, for the author"
            );
            let mut unset = events.clone();
            unset.push(Event::SettingUnset {
                scope: task(),
                role: None,
                key: "model".into(),
                by: "refiner-14".into(),
            });
            assert_eq!(read(&world(&unset), Role::Author), None);
            events.push(set(task(), None, "model", "fable", "person"));
            let w = world(&events);
            for role in [Role::Author, Role::Reviewer, Role::Arbiter] {
                assert_eq!(
                    read(&w, role),
                    is("fable", "task, set by person"),
                    "{role:?}"
                );
            }
        }
    }

    #[test]
    fn an_unset_removes_the_value_and_replaying_the_log_gives_the_same_settings() {
        let mut events = base();
        events.push(set(Scope::Global, None, "model", "sonnet", "file"));
        events.push(set(
            Scope::Task(IssueId::new("radar", "44")),
            None,
            "model",
            "opus",
            "refiner-3",
        ));
        events.push(Event::SettingUnset {
            scope: Scope::Global,
            role: None,
            key: "model".into(),
            by: "person".into(),
        });
        let once = world(&events);
        assert_eq!(once.settings.len(), 1);
        let lines: Vec<String> = events
            .iter()
            .map(|e| serde_json::to_string(e).expect("serialises"))
            .collect();
        let again: Vec<Event> = lines
            .iter()
            .map(|l| serde_json::from_str(l).expect("reads back"))
            .collect();
        assert_eq!(world(&again).settings, once.settings);
        let r = once
            .setting(&IssueId::new("radar", "44"), Some(Role::Author), "model")
            .expect("task value");
        assert_eq!(r.source(), "task, set by refiner-3");
    }
}

#[cfg(test)]
mod unknown_adapter {
    pub(crate) use crate::fixture::settings_unknown_adapter::with_catalog;

    use super::*;

    #[test]
    fn a_build_without_a_default_and_no_global_value_cannot_start_and_its_default_is_what_nothing_set_resolves_to()
     {
        {
            let mut w = with_catalog();
            assert!(w.unready().is_empty());
            w.catalog.get_mut("runtime").expect("there").default = None;
            assert!(w.unready().is_empty(), "no group starts an agent");
            w.apply(&crate::Event::GroupCreated {
                group: crate::ids::GroupId::new("watch"),
                name: "watch".into(),
                projects: Vec::new(),
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: Some(vec![crate::model::Step::Refine]),
                agents: Default::default(),
            });
            let why = w.unready().join("; ");
            assert!(
                why.contains("name one in each group's agents") && why.contains("alpha, beta"),
                "{why}"
            );
            w.put(
                &Scope::Global,
                None,
                "runtime",
                &Value::Text("beta".into()),
                "file",
            );
            assert!(w.unready().is_empty());
        }
        {
            let w = with_catalog();
            let r = w
                .setting(&IssueId::new("radar", "44"), Some(Role::Author), "runtime")
                .expect("default");
            assert_eq!(
                (r.value.to_string().as_str(), r.level),
                ("alpha", Level::BuiltIn)
            );
        }
    }
}
