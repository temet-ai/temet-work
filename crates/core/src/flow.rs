//! A project's stage file, `.temet/flow.toml`, and the role files it names: the
//! stages a project runs, what each session is told, and the project's facts.
//! A project with none runs on the default set in `stages/default/`.

use temet_work_model::flow::DEFAULT;
#[cfg(test)]
pub(crate) use temet_work_model::flow::PARSES;
pub(crate) use temet_work_model::flow::built;
pub use temet_work_model::flow::{
    AGENT_SETTING, DEFAULT_AGENTS, DEFAULT_FLOW, FILE, FLOW_SETTING, Facts, Flow, Kind, ON_DEFAULT,
    Place, ReviewerChoice, Run, Stage, body, default_facts, default_set, parse, stage_settings,
    unnamed_role,
};

use std::collections::BTreeMap;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;

use crate::ids::{IssueId, ProjectId};
use crate::model::{Issue, Role, Step};
#[cfg(test)]
use crate::view::StageWord;
use crate::world::World;

pub(crate) mod workflow;

impl World {
    /// An issue's place in its project's flow.
    pub fn place(&self, issue: &Issue) -> Option<Place> {
        self.issue_flow(&issue.id).place(issue)
    }

    /// All current places in dependency order.
    pub fn active_stages(&self, id: &IssueId) -> Vec<Place> {
        let Some(i) = self.issues.get(id) else {
            return Vec::new();
        };
        let mut places: Vec<_> = self.place(i).into_iter().collect();
        if let Some(flow) = &i.flow
            && i.accepts_reviews()
            && flow.review.is_some()
        {
            if !i.in_session() {
                places.clear();
            }
            places.extend(flow.reviews().map(|rev| Place {
                stage: rev.stage.clone(),
                kind: Kind::Review,
                round: flow.stage_rounds.get(&rev.stage).copied().unwrap_or(1),
                waiting: false,
                with_arbiter: rev.arbitrating,
            }));
            if i.in_session() {
                let def = self.issue_flow(id);
                places.sort_by_key(|p| def.stage_index(&p.stage));
            }
        }
        places
    }

    pub fn flow_text(&self, project: &ProjectId) -> Option<&str> {
        use crate::settings::{Scope, Value};
        let key = (
            Scope::Project(project.clone()),
            None,
            FLOW_SETTING.to_string(),
        );
        match &self.settings.get(&key)?.value {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    fn own_flow(&self, project: &ProjectId) -> Option<Flow> {
        self.once(
            |m| &mut m.flows,
            project.clone(),
            || parse(self.flow_text(project)?).ok(),
        )
    }

    pub(crate) fn work_limits(
        &self,
        project: &ProjectId,
    ) -> (crate::work_health::Limits, Vec<&'static str>) {
        use crate::work_health::Limits;
        let mut limits = Limits::default();
        let mut invalid = Vec::new();
        let Some(table) = self
            .flow_text(project)
            .and_then(|t| toml::from_str::<toml::Table>(t).ok())
        else {
            return (limits, invalid);
        };
        if let Some(project) = table.get("project").and_then(toml::Value::as_table) {
            for (key, limit) in [
                ("session_requests_per_hour", &mut limits.requests),
                ("review_rounds", &mut limits.rounds),
                ("worktree_gb", &mut limits.gb),
            ] {
                if let Some(value) = project.get(key) {
                    match value.as_integer().and_then(|v| u64::try_from(v).ok()) {
                        Some(n) => *limit = n,
                        None => invalid.push(key),
                    }
                }
            }
        }
        (limits, invalid)
    }

    pub fn session_stage(&self, launch: &crate::launch::Launch) -> Option<Stage> {
        let id = launch.brief.issue.as_ref()?;
        let role = launch.brief.role;
        let selected = self.instruction_stage(id, role, launch.stage.as_deref());
        let name = selected
            .map(|s| s.current.as_str())
            .or(launch.stage.as_deref());
        let flow = self.latest_flow(id, &id.project);
        name.and_then(|n| flow.stage_by_name(n))
            .or_else(|| selected.map(|s| &s.stage))
            .filter(|s| !matches!(role, Role::Reviewer | Role::Arbiter) || s.kind == Kind::Review)
            .or_else(|| flow.stage_of(Step::of(role)))
            .cloned()
    }

    pub(crate) fn issue_format(&self, project: &ProjectId) -> Facts {
        if self.projects.contains_key(project) {
            self.project_flow(project).facts
        } else {
            Facts::default()
        }
    }

    pub(crate) fn project_flow(&self, project: &ProjectId) -> Flow {
        self.project_flow_with_fallback(project).0
    }

    pub(crate) fn project_flow_with_fallback(&self, project: &ProjectId) -> (Flow, bool) {
        match self.own_flow(project) {
            Some(flow) => (flow, false),
            None => (DEFAULT.clone(), true),
        }
    }

    /// `project`'s stage file and role files as last read, or the default set
    /// when it has none; with whether it is the default.
    pub fn flow_of(&self, project: &ProjectId) -> (Flow, BTreeMap<String, String>, bool) {
        use crate::settings::{Scope, Value};
        let at = Scope::Project(project.clone());
        let text = |e: &crate::settings::Entry| match &e.value {
            Value::Text(t) => Some(t.clone()),
            _ => None,
        };
        match self.own_flow(project) {
            Some(flow) => {
                let agents = self
                    .settings
                    .iter()
                    .filter(|((s, r, _), _)| *s == at && r.is_none())
                    .filter_map(|((_, _, k), e)| {
                        Some((k.strip_prefix(AGENT_SETTING)?.to_string(), text(e)?))
                    })
                    .collect();
                (flow, agents, false)
            }
            None => {
                let (flow, agents) = default_set();
                (flow, agents, true)
            }
        }
    }

    /// Whether `project`'s stages have an author's stage and no review after it,
    /// so a ready goes straight to the merge.
    pub fn skips_review(&self, project: &ProjectId) -> bool {
        let flow = self.flow_of(project).0;
        flow.has(Step::Author) && !flow.has(Step::Review) && !flow.has_commands()
    }

    /// What a session of `role` on `issue` is told by `project`'s stage file,
    /// with the default sentence and the facts that came from the defaults.
    pub fn stage_text(&self, issue: &IssueId, project: &ProjectId, role: Role) -> String {
        self.stage_text_for(issue, project, role, None, None)
    }

    pub(crate) fn stage_source(
        &self,
        issue: &IssueId,
        project: &ProjectId,
        role: Role,
        stage: Option<&str>,
    ) -> (Flow, BTreeMap<String, String>, bool, Option<String>) {
        let node = self.instruction_stage(issue, role, stage);
        let (flow, agents, default) = if let Some(node) = node
            && let Some(input) = node.inputs.get(project)
        {
            let mut flow = self.project_flow(project);
            let mut selected = input.local.as_ref().unwrap_or(&node.stage).clone();
            selected.name.clone_from(&node.stage.name);
            flow.stages = vec![selected];
            (flow, input.agents.clone(), input.default)
        } else {
            self.issue_instructions(issue, project)
        };
        let stage = node.map(|s| s.stage.name.as_str()).or(stage);
        (flow, agents, default, stage.map(str::to_owned))
    }

    /// The project definition and source checkout on this launch's machine.
    pub fn stage_agent(
        &self,
        launch: &crate::launch::Launch,
    ) -> Option<(PathBuf, Option<PathBuf>)> {
        launch.brief.folder.as_ref()?;
        let issue = launch.brief.issue.as_ref()?;
        let held = launch.folder.as_ref().and_then(|id| self.folders.get(id));
        let reader = self.readers_checkout(launch);
        let project = held
            .map(|f| &f.project)
            .or_else(|| reader.as_ref().map(|r| &r.project))
            .unwrap_or(&issue.project);
        let role = launch.brief.role;
        let (flow, agents, default, stage) =
            self.stage_source(issue, project, role, launch.stage.as_deref());
        if default {
            return None;
        }
        let selected = flow.role_stage(stage.as_deref(), role)?;
        let name = Flow::role_name(selected, role, launch.seat.as_deref())?;
        if DEFAULT_AGENTS
            .iter()
            .any(|(n, text)| *n == name && agents.get(name).is_some_and(|t| t == text))
            && self.own_flow(project).is_none()
        {
            return None;
        }
        let checkout = match held {
            Some(f) if f.machine == launch.machine => match &f.kind {
                crate::model::FolderKind::Worktree { checkout } => Some(PathBuf::from(checkout)),
                _ => None,
            },
            _ => reader.map(|r| PathBuf::from(r.checkout.path)),
        };
        Some((flow.facts.agent_path(name).into(), checkout))
    }

    /// What a session of `role` in a named stage and reviewer seat is told.
    pub fn stage_text_for(
        &self,
        issue: &IssueId,
        project: &ProjectId,
        role: Role,
        stage: Option<&str>,
        seat: Option<&str>,
    ) -> String {
        let (flow, agents, default, selected) = self.stage_source(issue, project, role, stage);
        let stage = selected.as_deref();
        let mut parts = Vec::new();
        if default {
            parts.push(ON_DEFAULT.to_string());
        }
        let said = flow.instruction_for(stage, role, seat, &agents);
        if !said.is_empty() {
            parts.push(said);
        } else if default {
            let fallback = flow.instruction(role, &agents);
            if !fallback.is_empty() {
                parts.push(fallback);
            }
        } else {
            let (default_flow, default_agents) = default_set();
            let said = default_flow.instruction_for(stage, role, seat, &default_agents);
            let said = if said.is_empty() {
                default_flow.instruction(role, &default_agents)
            } else {
                said
            };
            if !said.is_empty() {
                parts.push(unnamed_role(role.name()));
                parts.push(said);
            }
        }
        if matches!(
            role,
            Role::Refiner | Role::Author | Role::Reviewer | Role::Arbiter
        ) {
            let mut facts = if default {
                Facts::default()
            } else {
                flow.facts.clone()
            };
            let template = facts.branch(&issue.key);
            let selected = self.issue_branch(issue, project, template.clone());
            if selected != template {
                facts.branch = Some(selected.clone());
            }
            if role == Role::Author {
                parts.push(format!("This issue's branch is {}.", selected));
            }
            parts.extend(facts.commands_line());
            parts.extend(facts.defaults_line(&issue.key, false));
        }
        parts.join("\n\n")
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
pub(crate) mod tests;
