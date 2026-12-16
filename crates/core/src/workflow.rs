//! Reading and validating issue workflows.

mod control;
mod merge;
mod review;
mod start;
pub(crate) use control::{Control, Pass};
pub use review::{PullChecks, PullReadiness};
pub use start::START_CLAIM;

pub(crate) fn automatic() -> bool {
    true
}

use crate::command::Command;
use crate::flow::workflow::{Input, check_workflow, decode_workflow_input};
use crate::ids::{IssueId, ProjectId};
use crate::model::{IssueWorkflow, WORKFLOW_BYTES, WORKFLOW_UNTIL_CHARS, WorkflowStages};
use crate::version::{Guard, Refusal, Version};
use crate::world::World;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    #[default]
    Keep,
    Stage(String),
    Clear,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub issue: IssueId,
    pub runs: bool,
    #[serde(default)]
    pub chain: bool,
    #[serde(default)]
    pub stop: Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub issue: IssueId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub workflows: Vec<IssueWorkflow>,
    pub events: Vec<crate::Event>,
}

impl World {
    pub fn workflow_claim_refusal(&self, issue: &IssueId) -> Option<String> {
        let stream = crate::Stream::Issue(issue.clone());
        if self.writes(&stream) {
            return None;
        }
        let holder = self
            .claims
            .as_ref()?
            .others
            .get(&stream)
            .map_or("another daemon", String::as_str);
        Some(format!(
            "{issue} is worked by {holder}, which holds its claim: send this to that daemon"
        ))
    }

    pub(crate) fn workflow_plan(
        &self,
        by: Option<&crate::ids::AgentId>,
        command: &Command,
    ) -> Result<Plan, Refusal> {
        if let Some(agent) = by {
            return Err(format!("only a person can edit workflows: {agent} is an agent").into());
        }
        let mut guards = BTreeMap::new();
        let (edit, apply) = match command {
            Command::PreviewWorkflow { edit } => (edit, false),
            Command::ApplyWorkflow {
                edit,
                members,
                force,
            } => {
                for member in members {
                    let guard = Guard {
                        expect: member.expect.map(Version::Revision),
                        force: *force,
                    };
                    if guards.insert(&member.issue, guard).is_some() {
                        return Err(format!("duplicate workflow member {}", member.issue).into());
                    }
                }
                (edit, true)
            }
            _ => return Err("expected a workflow edit".into()),
        };
        let root = self
            .issues
            .get(&edit.issue)
            .ok_or_else(|| format!("{} has not synced", edit.issue))?;
        if root.stage == crate::model::Stage::Done {
            return Err(format!("{} is closed", edit.issue).into());
        }
        let mut targets = vec![(&root.id, Some(root))];
        if edit.chain {
            self.visit_dependencies(root, |_, id, issue| targets.push((id, issue)));
        }
        let mut plan = Plan::default();
        for (id, issue) in targets {
            let issue = issue.ok_or_else(|| format!("blocker {id} has not synced"))?;
            let kept = self.workflows.get(id);
            if apply {
                let guard = guards
                    .remove(id)
                    .ok_or_else(|| format!("workflow membership changed: added {id}"))?;
                if let Some(why) = self.workflow_claim_refusal(id) {
                    return Err(why.into());
                }
                guard
                    .check(Version::Revision(kept.map_or(0, |w| w.at_ms)))
                    .map_err(|mut refusal| {
                        refusal.why = format!("{id}: {}", refusal.why);
                        refusal
                    })?;
            }
            let mut row = kept.cloned().unwrap_or_else(|| IssueWorkflow {
                issue: id.clone(),
                stages: None,
                agents: Default::default(),
                agents_commit: None,
                planned: false,
                runs: edit.runs,
                until: None,
                at_ms: 0,
            });
            row.runs = edit.runs;
            match &edit.stop {
                Stop::Keep => {}
                Stop::Clear => row.until = None,
                Stop::Stage(stage) => {
                    row.until = Some(stage.clone());
                    let mut flow = self.selected_flow(id);
                    flow.control = self.control_for(id, &flow, &row);
                    if !(1..=WORKFLOW_UNTIL_CHARS).contains(&stage.chars().count())
                        || flow.control.until().is_none()
                    {
                        return Err(format!("{id} has no valid stop stage {stage:?}").into());
                    }
                    if self.stop_state(issue, &flow) == crate::view::StopState::Past {
                        return Err(format!("{id} has already passed {stage}").into());
                    }
                }
            }
            if apply && kept != Some(&row) {
                let next = row
                    .at_ms
                    .checked_add(1)
                    .ok_or_else(|| format!("{id}: workflow version exhausted"))?;
                row.at_ms = self.clock.now_ms.max(next);
                plan.events.push(crate::Event::WorkflowSet {
                    workflow: row.clone(),
                });
            }
            self.show_experiment(&mut row);
            plan.workflows.push(row);
        }
        if let Some((id, _)) = guards.first_key_value() {
            return Err(format!("workflow membership changed: removed {id}").into());
        }
        Ok(plan)
    }

    fn show_experiment(&self, row: &mut IssueWorkflow) {
        if row.stages.is_none() {
            row.stages = self
                .experiment_stages(&row.issue)
                .cloned()
                .map(WorkflowStages::from_values);
        }
    }
}

/// The list to edit next, with its saved controls and the identities of loop rows.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EditableWorkflow {
    pub workflow: IssueWorkflow,
    pub inherited: bool,
    pub aliases: BTreeMap<String, String>,
}

impl World {
    pub(crate) fn editable_workflow(
        &self,
        issue: &IssueId,
        project: &crate::flow::Flow,
    ) -> Option<EditableWorkflow> {
        let kept = self.workflows.get(issue);
        let saved = kept.and_then(|w| w.stages.as_ref());
        let inherited = saved.is_none();
        if inherited && (project.stages.is_empty() || project.stages.iter().any(|s| !s.editable()))
        {
            return None;
        }
        let aliases = if inherited {
            crate::view::StageWord::ALL
                .into_iter()
                .filter_map(|word| {
                    let stage = project.stage_at(word)?;
                    let key = stage.key.as_ref().unwrap_or(&stage.name);
                    Some((word.name().into(), key.clone()))
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        let stages = saved
            .cloned()
            .unwrap_or_else(|| WorkflowStages::Checked(project.stages.clone()));
        Some(EditableWorkflow {
            workflow: IssueWorkflow {
                issue: issue.clone(),
                stages: Some(stages),
                agents: Default::default(),
                agents_commit: None,
                planned: !inherited && kept.is_some_and(|w| w.planned),
                runs: kept.is_none_or(|w| w.runs),
                until: kept.and_then(|w| w.until.clone()),
                at_ms: kept.map_or(0, |w| w.at_ms),
            },
            inherited,
            aliases,
        })
    }
}

/// Why a `workflow` read naming `issue` or `project` is refused: it names
/// both or neither.
pub fn read_refusal(issue: Option<&IssueId>, project: Option<&ProjectId>) -> Result<(), String> {
    match (issue, project) {
        (Some(_), None) | (None, Some(_)) => Ok(()),
        (Some(_), Some(_)) => Err("workflow takes an issue or a project, not both".into()),
        (None, None) => Err("workflow needs an issue or a project".into()),
    }
}

fn check_size(stages: &impl serde::Serialize) -> Result<(), String> {
    let bytes = serde_json::to_vec(stages).map_err(|e| e.to_string())?.len();
    if bytes > WORKFLOW_BYTES {
        return Err(format!(
            "an issue's workflow stages take at most {WORKFLOW_BYTES} bytes as JSON, \
             and these take {bytes}"
        ));
    }
    Ok(())
}

/// Checks the submitted list before a client reads the workflow version.
pub fn check_stage_input(stages: &[serde_json::Value]) -> Result<(), String> {
    check_size(&stages)?;
    decode_workflow_input(stages, true).map(|_| ())
}

#[derive(Default)]
struct Baseline {
    names: BTreeMap<String, Vec<usize>>,
    keys: BTreeMap<String, Vec<usize>>,
    stages: Vec<String>,
}

impl Baseline {
    fn add(&mut self, name: &str, key: Option<&str>) {
        let index = self.stages.len();
        self.names.entry(name.into()).or_default().push(index);
        self.keys
            .entry(key.unwrap_or(name).into())
            .or_default()
            .push(index);
        self.stages.push(name.into());
    }

    fn from_saved(saved: &WorkflowStages) -> Self {
        let mut baseline = Self::default();
        match saved {
            WorkflowStages::Checked(stages) => {
                for stage in stages {
                    baseline.add(&stage.name, stage.key.as_deref());
                }
            }
            WorkflowStages::Legacy(raw) => {
                for item in raw.as_array().into_iter().flatten() {
                    let text = |k: &str| {
                        item.get(k)
                            .and_then(serde_json::Value::as_str)
                            .filter(|s| !s.trim().is_empty())
                    };
                    let key = text("key");
                    if let Some(name) = text("name").or(key) {
                        baseline.add(name, key);
                    }
                }
            }
        }
        baseline
    }

    fn renames(&self, inputs: &[Input]) -> Result<BTreeMap<String, String>, String> {
        let mut claimed = BTreeMap::new();
        let mut renames = BTreeMap::new();
        for input in inputs {
            let name = &input.stage.name;
            let unique =
                |entries: Option<&Vec<usize>>, field: &str| match entries.map(Vec::as_slice) {
                    Some([i]) => Ok(Some(*i)),
                    None => Ok(None),
                    _ => Err(format!("{name}: ambiguous {field}")),
                };
            let key = input.stage.key.as_ref();
            let keyed = unique(key.and_then(|k| self.keys.get(k)), "key")?;
            if let (Some(key), Some(i)) = (key, keyed)
                && self
                    .names
                    .get(key)
                    .is_some_and(|indices| indices.as_slice() != [i])
            {
                return Err(format!("{name}: ambiguous key {key:?}"));
            }
            let (index, field) = if let Some(old) = &input.renamed_from {
                let i = unique(self.names.get(old), "renamed_from")?
                    .ok_or_else(|| format!("{name}: renamed_from names unknown stage {old:?}"))?;
                if keyed.is_some_and(|k| k != i) {
                    return Err(format!(
                        "{name}: key and renamed_from name different stages"
                    ));
                }
                (i, "renamed_from")
            } else if let Some(i) = keyed {
                (i, "key")
            } else if let Some(i) = unique(self.names.get(name), "name")? {
                (i, "name")
            } else {
                continue;
            };
            let old = &self.stages[index];
            if let Some((other, previous)) = claimed.insert(old, (name, field)) {
                return Err(format!(
                    "{name} ({field}) and {other} ({previous}) both match stage {old:?}"
                ));
            }
            if old != name {
                if self.names[old].len() != 1 {
                    return Err(format!(
                        "{name}: {field} matches ambiguous prior name {old:?}"
                    ));
                }
                renames.insert(old.clone(), name.clone());
            }
        }
        Ok(renames)
    }
}

type Renames = BTreeMap<String, String>;
type WorkflowFiles = (IssueWorkflow, BTreeMap<String, RoleFile>, Renames);

impl World {
    fn workflow_stages(
        &self,
        issue: &IssueId,
        raw: &[serde_json::Value],
    ) -> Result<(WorkflowStages, Renames), String> {
        let inputs = decode_workflow_input(raw, true)?;
        let baseline = match self.workflows.get(issue).and_then(|w| w.stages.as_ref()) {
            Some(saved) => Baseline::from_saved(saved),
            None => {
                let mut baseline = Baseline::default();
                for stage in self.project_flow(&issue.project).stages {
                    baseline.add(&stage.name, stage.key.as_deref());
                }
                baseline
            }
        };
        let renames = baseline.renames(&inputs)?;
        let mut stages: Vec<_> = inputs.into_iter().map(|i| i.stage).collect();
        if !renames.is_empty() {
            let mut remaining = WORKFLOW_BYTES;
            for stage in &mut stages {
                stage.rename_targets(&renames, &mut remaining)?;
            }
        }
        check_workflow(&mut stages)?;
        let checked = WorkflowStages::Checked(stages);
        check_size(&checked)?;
        Ok((checked, renames))
    }

    /// Builds the next workflow after the command's version is checked.
    fn planned_workflow(
        &self,
        issue: &IssueId,
        stages: &[serde_json::Value],
    ) -> Result<(IssueWorkflow, Renames), String> {
        let kept = self.workflows.get(issue);
        if kept.is_some_and(|w| w.stages.is_some() && !w.planned) {
            return Err(format!(
                "a person set the stages of {issue}; submit a plain plan or ask them to clear the stages"
            ));
        }
        check_size(&stages)?;
        let next = kept
            .map_or(0, |w| w.at_ms)
            .checked_add(1)
            .ok_or("workflow version exhausted")?;
        let (checked, renames) = self.workflow_stages(issue, stages)?;
        Ok((
            IssueWorkflow {
                issue: issue.clone(),
                stages: Some(checked),
                agents: Default::default(),
                agents_commit: None,
                planned: true,
                runs: kept.is_none_or(|w| w.runs),
                until: kept.and_then(|w| w.until.clone()),
                at_ms: self.clock.now_ms.max(next),
            },
            renames,
        ))
    }

    /// The flow of the issue once `command`, a plan with stages, is applied.
    pub(crate) fn planned_flow(
        &self,
        issue: &IssueId,
        stages: &[serde_json::Value],
    ) -> Result<crate::flow::Flow, String> {
        let (workflow, _) = self.planned_workflow(issue, stages)?;
        let stages = workflow.stages.as_ref().and_then(WorkflowStages::checked);
        Ok(self.proposed_flow(issue, stages.unwrap_or_default()))
    }

    pub(crate) fn validate_initial_workflow(&self, command: &Command) -> Result<(), String> {
        self.workflow_draft(command).map(|_| ())
    }

    fn workflow_draft(&self, command: &Command) -> Result<(IssueWorkflow, Renames), String> {
        if let Command::PlanStages { issue, stages, .. } = command {
            return self.planned_workflow(issue, stages);
        }
        let Command::SetWorkflow {
            issue,
            stages,
            planned: _,
            runs,
            until,
            at_ms,
            expect,
            force,
        } = command
        else {
            return Err(format!("{} is not set_workflow", command.name()));
        };
        if *at_ms == 0 {
            return Err(format!(
                "a workflow is set at a time after 1970: the set of {issue} says at_ms 0"
            ));
        }
        let current = self.workflows.get(issue).map_or(0, |kept| kept.at_ms);
        let at_ms = if *force && *at_ms <= current {
            current.checked_add(1).ok_or("workflow version exhausted")?
        } else if expect.is_some() && *at_ms <= current {
            return Err(format!(
                "the set of {issue} at {at_ms} is not after the workflow it read, set at {current}"
            ));
        } else {
            *at_ms
        };
        if let Some(raw) = stages {
            check_size(raw)?;
        }
        if let Some(until) = until {
            let chars = until.chars().count();
            if chars == 0 || chars > WORKFLOW_UNTIL_CHARS {
                return Err(format!(
                    "an issue's workflow stops after a stage named in 1 to \
                     {WORKFLOW_UNTIL_CHARS} characters, and the until of {issue} has {chars}"
                ));
            }
        }
        let (stages, renames) = match stages {
            Some(raw) => {
                let (checked, names) = self.workflow_stages(issue, raw)?;
                (Some(checked), names)
            }
            None => (None, Renames::new()),
        };
        let planned = stages.is_some()
            && self
                .workflows
                .get(issue)
                .is_some_and(|kept| kept.planned && kept.stages == stages);
        Ok((
            IssueWorkflow {
                agents: Default::default(),
                agents_commit: None,
                issue: issue.clone(),
                stages,
                planned,
                runs: *runs,
                until: until.clone(),
                at_ms,
            },
            renames,
        ))
    }

    fn workflow_event(&self, workflow: IssueWorkflow, renames: Renames) -> crate::Event {
        if !renames.is_empty()
            && self
                .issues
                .get(&workflow.issue)
                .is_some_and(|i| i.selection.has_execution())
        {
            crate::Event::WorkflowRenamed { workflow, renames }
        } else {
            crate::Event::WorkflowSet { workflow }
        }
    }

    /// The workflow kept for `issue`, or for every issue of `project`, by issue; empty when none.
    /// An experiment's stages fill in where none is kept, as a record set at 0 that runs nothing
    /// by itself ([`crate::experiment`]); stages a person or the planner set win.
    pub fn workflows_of(
        &self,
        issue: Option<&IssueId>,
        project: Option<&ProjectId>,
    ) -> Vec<IssueWorkflow> {
        let wanted = |id: &IssueId| {
            issue.is_none_or(|i| id == i) && project.is_none_or(|p| id.project == *p)
        };
        let mut out: std::collections::BTreeMap<IssueId, IssueWorkflow> = self
            .workflows
            .values()
            .filter(|w| wanted(&w.issue))
            .map(|w| {
                let mut w = w.clone();
                self.show_experiment(&mut w);
                (w.issue.clone(), w)
            })
            .collect();
        if !self.experiments.is_empty() {
            for id in self.issues.keys().filter(|id| wanted(id)) {
                if out.contains_key(id) || self.workflows.contains_key(id) {
                    continue;
                }
                if let Some(stages) = self.experiment_stages(id) {
                    out.insert(
                        id.clone(),
                        IssueWorkflow {
                            agents: Default::default(),
                            agents_commit: None,
                            issue: id.clone(),
                            stages: Some(WorkflowStages::from_values(stages.clone())),
                            planned: false,
                            runs: false,
                            until: None,
                            at_ms: 0,
                        },
                    );
                }
            }
        }
        out.into_values().collect()
    }
}

/// What the daemon answers a `set_workflow` whose workflow is kept with,
/// whether the set changed it or it was kept already.
pub fn kept(issue: &IssueId) -> String {
    format!("the workflow of {issue} is kept")
}

pub const ROLE_BYTES: usize = 64 * 1024;
pub const ROLES_BYTES: usize = 256 * 1024;
const ROLE_COUNT: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleFile {
    pub stage: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleRead {
    pub issue: IssueId,
    pub commit: String,
    pub files: BTreeMap<String, RoleFile>,
    command: Command,
    by: Option<crate::ids::AgentId>,
    revision: u64,
    version: u64,
    observed: String,
}

pub(crate) fn with_plan(
    mut events: Vec<crate::Event>,
    saved: crate::Event,
) -> Result<Vec<crate::Event>, String> {
    let Some(crate::Event::PlanWritten { issue, .. }) = events.last() else {
        return Err("the stages have no plan".into());
    };
    let workflow = match &saved {
        crate::Event::WorkflowSet { workflow } | crate::Event::WorkflowRenamed { workflow, .. } => {
            workflow
        }
        _ => return Err("expected the stages of the plan".into()),
    };
    if issue != &workflow.issue {
        return Err("the stages belong to another issue".into());
    }
    events.insert(events.len() - 1, saved);
    Ok(events)
}

impl World {
    pub fn finish_role_read(
        &self,
        read: &RoleRead,
        mut texts: BTreeMap<String, String>,
    ) -> Result<Vec<crate::Event>, String> {
        if read.revision != self.updated.revision(&read.issue)
            || read.version != self.workflows.get(&read.issue).map_or(0, |w| w.at_ms)
        {
            return Err(format!(
                "{} changed while reading workflow agents",
                read.issue
            ));
        }
        let state = self.project_files.get(&read.issue.project);
        if state
            .is_none_or(|p| p.commit != read.observed || p.applied.as_ref() != Some(&read.commit))
        {
            return Err(format!(
                "{} project revision changed while reading workflow agents",
                read.issue
            ));
        }
        let plan = self.plan_for_roles(read.by.as_ref(), &read.command)?;
        let (mut workflow, files, renames) = self.workflow_files(&read.command)?;
        if files != read.files {
            return Err(format!(
                "{} workflow roles changed during the read",
                read.issue
            ));
        }
        for (name, file) in files {
            let text = texts
                .remove(&name)
                .ok_or_else(|| format!("{}: missing agent {name} at {}", file.stage, file.path))?;
            keep_role(
                &mut workflow.agents,
                &mut workflow.agents_commit,
                &file.stage,
                &name,
                text,
                &read.commit,
            )?;
        }
        let saved = self.workflow_event(workflow, renames);
        match plan {
            Some(events) => with_plan(events, saved),
            None => Ok(vec![saved]),
        }
    }
}

fn keep_role(
    agents: &mut BTreeMap<String, String>,
    agents_commit: &mut Option<String>,
    stage: &str,
    name: &str,
    text: String,
    commit: &str,
) -> Result<(), String> {
    if text.len() > ROLE_BYTES || crate::flow::body(&text).trim().is_empty() {
        return Err(format!(
            "{stage}: agent {name} needs a nonempty body and at most {ROLE_BYTES} bytes"
        ));
    }
    agents.insert(name.into(), text);
    if agents.values().map(String::len).sum::<usize>() > ROLES_BYTES {
        return Err(format!(
            "{stage}: agent {name} exceeds the {ROLES_BYTES} byte workflow agent limit"
        ));
    }
    *agents_commit = Some(commit.into());
    Ok(())
}

impl World {
    pub(crate) fn issue_instructions(
        &self,
        issue: &IssueId,
        project: &ProjectId,
    ) -> (crate::flow::Flow, BTreeMap<String, String>, bool) {
        let (mut flow, mut agents, default) = self.flow_of(project);
        if let Some(w) = self.workflows.get(issue)
            && let Some(WorkflowStages::Checked(stages)) = &w.stages
        {
            flow.use_stages(stages);
            agents.retain(|_, text| !crate::flow::body(text).is_empty());
            for (name, text) in crate::flow::DEFAULT_AGENTS {
                agents.entry(name.into()).or_insert_with(|| text.into());
            }
            agents.extend(w.agents.clone());
            return (flow, agents, false);
        }
        (flow, agents, default)
    }

    fn workflow_files(&self, command: &Command) -> Result<WorkflowFiles, String> {
        use crate::model::{Role, Step};
        let (mut workflow, renames) = self.workflow_draft(command)?;
        let id = workflow.issue.clone();
        let issue = self
            .issues
            .get(&id)
            .ok_or_else(|| format!("there is no issue {id}"))?;
        let mut files = BTreeMap::new();
        let Some(WorkflowStages::Checked(stages)) = workflow.stages.as_ref() else {
            return Ok((workflow, files, renames));
        };
        let (flow, agents, _) = self.flow_of(&id.project);
        let commit = self
            .project_files
            .get(&id.project)
            .and_then(|p| p.applied.as_deref())
            .filter(|c| !c.is_empty());
        let previous = self
            .workflows
            .get(&id)
            .filter(|w| commit.is_some() && w.agents_commit.as_deref() == commit);
        let author = stages
            .iter()
            .position(crate::flow::Stage::is_worktree)
            .unwrap_or(stages.len());
        for (index, stage) in stages.iter().enumerate() {
            let mut check = |role: Role, name: &str| -> Result<(), String> {
                let group = self.stage_group(issue, Step::of(role));
                let seat = (role == Role::Reviewer).then_some(name);
                let chosen = self.chosen_at(group.as_ref(), role, Some(&id), Some(stage), seat);
                let runtime = chosen
                    .runtime
                    .or_else(|| self.catalog.get("runtime")?.default.clone());
                if runtime.is_some_and(|r| self.native_agents.contains(&r)) {
                    return Ok(());
                }
                let label = format!("{}: agent {name}", stage.name);
                if !name.starts_with(|c: char| c.is_ascii_alphanumeric())
                    || !name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                {
                    return Err(format!("{label} is not a safe role name"));
                }
                if agents
                    .get(name)
                    .is_some_and(|t| !crate::flow::body(t).trim().is_empty())
                    || crate::flow::DEFAULT_AGENTS.iter().any(|(n, _)| *n == name)
                    || workflow.agents.contains_key(name)
                    || files.contains_key(name)
                {
                    return Ok(());
                }
                let commit = commit.ok_or_else(|| {
                    format!("{label} is missing and there is no recorded project commit")
                })?;
                if let Some(text) = previous.and_then(|w| w.agents.get(name)) {
                    return keep_role(
                        &mut workflow.agents,
                        &mut workflow.agents_commit,
                        &stage.name,
                        name,
                        text.clone(),
                        commit,
                    );
                }
                let path = flow.facts.agent_path(name);
                if path.contains(['\\', ':'])
                    || path.chars().any(char::is_control)
                    || path.split('/').any(|s| matches!(s, "" | "." | ".."))
                {
                    return Err(format!("{label} has an unsafe path {path}"));
                }
                if files.len() >= ROLE_COUNT {
                    return Err(format!(
                        "{label} exceeds the limit of {ROLE_COUNT} uncached roles"
                    ));
                }
                files.insert(
                    name.into(),
                    RoleFile {
                        stage: stage.name.clone(),
                        path,
                    },
                );
                Ok(())
            };
            if let Some(name) = stage.agent() {
                check(
                    if index < author {
                        Role::Refiner
                    } else {
                        Role::Author
                    },
                    name,
                )?
            }
            for name in &stage.reviewers {
                check(Role::Reviewer, name)?
            }
            if let Some(name) = &stage.arbiter {
                check(Role::Arbiter, name)?
            }
        }
        Ok((workflow, files, renames))
    }

    pub(crate) fn checked_workflow(&self, command: &Command) -> Result<crate::Event, String> {
        let (workflow, files, renames) = self.workflow_files(command)?;
        if let Some((name, file)) = files.first_key_value() {
            return Err(format!(
                "{}: missing agent {name} at {}",
                file.stage, file.path
            ));
        }
        Ok(self.workflow_event(workflow, renames))
    }

    fn plan_for_roles(
        &self,
        by: Option<&crate::ids::AgentId>,
        command: &Command,
    ) -> Result<Option<Vec<crate::Event>>, String> {
        if !matches!(command, Command::PlanStages { .. }) {
            return Ok(None);
        }
        self.check_version(by, command).map_err(|r| r.why)?;
        self.events_before_workflow(by, command).map(Some)
    }

    pub fn workflow_read(&self, command: &Command) -> Result<Option<RoleRead>, String> {
        self.workflow_read_for(None, command)
    }

    pub fn workflow_read_for(
        &self,
        by: Option<&crate::ids::AgentId>,
        command: &Command,
    ) -> Result<Option<RoleRead>, String> {
        self.plan_for_roles(by, command)?;
        let (workflow, files, _) = self.workflow_files(command)?;
        if files.is_empty() {
            return Ok(None);
        }
        let issue = workflow.issue;
        let project = &self.project_files[&issue.project];
        Ok(Some(RoleRead {
            by: by.cloned(),
            revision: self.updated.revision(&issue),
            version: self.workflows.get(&issue).map_or(0, |w| w.at_ms),
            observed: project.commit.clone(),
            commit: project.applied.clone().ok_or("missing project commit")?,
            command: command.clone(),
            issue,
            files,
        }))
    }
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
