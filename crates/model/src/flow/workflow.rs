//! The explicit fields of an issue's stages and their flat JSON form.

use super::{Kind, STAGE_KEYS, Source, Stage, decode_stage, validate_stage_graph};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum After {
    #[default]
    Implicit,
    One,
    Many,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Merge {
    Flag(bool),
    Text(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct StageForm {
    #[serde(default)]
    uneditable: bool,
    after: After,
    agent: Option<String>,
    explicit_kind: bool,
    merge: Option<Merge>,
    after_fix: Option<std::num::NonZeroU64>,
    on: bool,
    timeout: bool,
    reviewer_tables: BTreeMap<String, Option<String>>,
    reviewer_models: Option<BTreeMap<String, String>>,
    tools: BTreeMap<String, Vec<String>>,
}

impl Stage {
    pub fn plugins(&self) -> Vec<String> {
        let mut names = self.form.tools.get("plugins").cloned().unwrap_or_default();
        if let Some(list) = self
            .session
            .as_ref()
            .and_then(|v| v.get("plugins"))
            .and_then(|v| v.as_array())
        {
            names.extend(list.iter().filter_map(|s| s.as_str().map(str::to_owned)));
        }
        names.retain(|n| n != "*");
        names.sort();
        names.dedup();
        names
    }

    pub fn editable(&self) -> bool {
        !self.form.uneditable
    }

    pub fn agent(&self) -> Option<&str> {
        self.form.agent.as_deref()
    }

    pub(crate) fn to_value(&self) -> Value {
        let f = &self.form;
        let mut value = json!({
            "name": self.name, "key": self.key, "kind": f.explicit_kind.then_some(self.kind),
            "agent": f.agent, "brief": self.brief, "session": self.session,
            "checkout": self.checkout, "color": self.color, "program": self.program,
            "model": self.model, "effort": self.effort, "arbiter": self.arbiter,
            "rounds": self.rounds, "on_revise": self.on_revise, "after_fix": f.after_fix,
            "merge": f.merge, "reviewer_models": f.reviewer_models,
        });
        let fields = value.as_object_mut().unwrap();
        fields.retain(|_, v| !v.is_null());
        if self.started_by_person {
            fields.insert(STARTED_BY.into(), json!("person"));
        }
        for (key, names) in &f.tools {
            fields.insert(key.clone(), json!(names));
        }
        match f.after {
            After::Implicit => {}
            After::One => value["after"] = json!(self.after[0]),
            After::Many => value["after"] = json!(self.after),
        }
        if !self.reviewers.is_empty() {
            value["reviewers"] = self.reviewers.iter().map(|seat| {
                let Some(model) = f.reviewer_tables.get(seat) else { return json!(seat) };
                let choice = &self.reviewer_choices[seat];
                let mut item = json!({"agent":seat, "model":model, "program":choice.program, "effort":choice.effort});
                item.as_object_mut().unwrap().retain(|_, v| !v.is_null());
                item
            }).collect();
        }
        for (key, command) in [("run", &self.run), ("check", &self.check)] {
            if let Some(run) = command {
                value[key] = json!(run.command);
                if f.on {
                    value["on"] = json!(run.on);
                }
                if f.timeout {
                    value["timeout_minutes"] = json!(run.timeout_minutes);
                }
            }
        }
        value
    }

    pub fn rename_targets(
        &mut self,
        renames: &BTreeMap<String, String>,
        remaining: &mut usize,
    ) -> Result<(), String> {
        let mut copy_target = |target: &str, field: &str| -> Result<String, String> {
            *remaining = remaining.checked_sub(target.len()).ok_or_else(|| {
                format!(
                    "{}: {field} expands workflow stages beyond {} bytes",
                    self.name,
                    crate::model::WORKFLOW_BYTES
                )
            })?;
            Ok(target.to_owned())
        };
        if self.form.after != After::Implicit {
            let mut seen = BTreeSet::new();
            let mut after = Vec::new();
            for target in &self.after {
                let new = renames.get(target).unwrap_or(target);
                if seen.insert(new) {
                    after.push(copy_target(new, "after")?);
                }
            }
            self.after = after;
        }
        if let Some(target) = &mut self.on_revise
            && let Some(new) = renames.get(target)
        {
            *target = copy_target(new, "on_revise")?;
        }
        Ok(())
    }
}

/// The key of an issue's own `run` stage that says who starts it.
const STARTED_BY: &str = "started_by";

fn check_kind(stage: &Stage, s: &toml::Table) -> Result<(), String> {
    let name = &stage.name;
    let has = |k: &str| s.contains_key(k);
    if let Some(value) = s.get("kind") {
        let kind = match value.as_str() {
            Some("session") => Kind::Session,
            Some("review") => Kind::Review,
            Some("merge") => Kind::Merge,
            Some("run") => Kind::Run,
            _ => {
                return Err(format!(
                    "{name}: kind must be session, review, merge or run"
                ));
            }
        };
        if kind != stage.kind {
            let why = match kind {
                Kind::Session => "session cannot set reviewers, merge or run",
                Kind::Review => "review requires nonempty reviewers",
                Kind::Merge => "merge requires the merge field",
                Kind::Run => "run requires run and on",
            };
            return Err(format!("{name}: kind {why}"));
        }
    }
    if stage.kind == Kind::Run && !has("on") {
        return Err(format!("{name}: run requires on"));
    }
    if let Some(by) = s.get(STARTED_BY) {
        if by.as_str() != Some("person") {
            return Err(format!("{name}: {STARTED_BY} must be person"));
        }
        if stage.kind != Kind::Run {
            return Err(format!("{name}: {STARTED_BY} requires run"));
        }
    }
    if has("agent") && stage.kind != Kind::Session {
        return Err(format!("{name}: agent is only valid on a session"));
    }
    if !matches!(stage.kind, Kind::Session | Kind::Review) {
        for key in [
            "brief", "checkout", "program", "model", "effort", "mcp", "plugins", "skills", "kits",
        ] {
            if has(key) {
                return Err(format!("{name}: {key} requires a session or review"));
            }
        }
    }
    if let Some(checkout) = stage.checkout.as_deref()
        && !matches!(checkout, "worktree" | "folder")
    {
        return Err(format!("{name}: checkout must be worktree or folder"));
    }
    if stage.color.as_ref().is_some_and(|c| c.trim().is_empty()) {
        return Err(format!("{name}: color must be nonblank"));
    }
    if has("check") && !stage.is_worktree() && !matches!(stage.kind, Kind::Review | Kind::Merge) {
        return Err(format!(
            "{name}: check requires checkout = worktree, reviewers or merge"
        ));
    }
    if (has("on") || has("timeout_minutes")) && !has("run") && !has("check") {
        return Err(format!(
            "{name}: on and timeout_minutes require run or check"
        ));
    }
    if (has("merge") && has("run")) || (has("reviewers") && (has("merge") || has("run"))) {
        return Err(format!(
            "{name}: reviewers, merge and run select different stage kinds"
        ));
    }
    for key in [
        "reviewers",
        "arbiter",
        "rounds",
        "on_revise",
        "after_fix",
        "reviewer_models",
    ] {
        if has(key) && stage.kind != Kind::Review {
            return Err(format!("{name}: {key} requires nonempty reviewers"));
        }
    }
    let seats: BTreeSet<_> = stage.reviewers.iter().collect();
    for (seat, choice) in &stage.reviewer_choices {
        if let Some(key) = choice.unread.first() {
            return Err(format!(
                "{name}: reviewers entry {seat} has unknown field {key}"
            ));
        }
        if !seats.contains(seat) {
            return Err(format!(
                "{name}: reviewer_models names unknown reviewer {seat}"
            ));
        }
    }
    Ok(())
}

pub struct Input {
    pub stage: Stage,
    pub renamed_from: Option<String>,
}

pub fn decode_workflow_input(raw: &[Value], editing: bool) -> Result<Vec<Input>, String> {
    if raw.is_empty() {
        return Err("stages must be nonempty, use null to clear the list".into());
    }
    let mut inputs: Vec<Input> = Vec::new();
    let mut keys = BTreeMap::new();
    for (index, item) in raw.iter().enumerate() {
        let label = format!("stage {}", index + 1);
        let fields = item
            .as_object()
            .ok_or_else(|| format!("{label}: stages must contain objects"))?;
        let identity = |key: &str| {
            fields
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        };
        let name = identity("name").ok_or_else(|| {
            let stage = identity("key").unwrap_or(&label);
            format!("{stage}: name must be nonempty text")
        })?;
        let mut table = toml::Table::new();
        for (key, value) in fields {
            if editing && key == "renamed_from" {
                if identity(key).is_none() {
                    return Err(format!("{name}: {key} must be nonempty text"));
                }
                continue;
            }
            if !["kind", STARTED_BY].contains(&key.as_str()) && !STAGE_KEYS.contains(&key.as_str())
            {
                return Err(format!("{name}: unknown stage field {key}"));
            }
            let field =
                serde_json::from_value(value.clone()).map_err(|e| format!("{name}: {key}: {e}"))?;
            table.insert(key.clone(), field);
        }
        if let Some(key) = identity("key")
            && let Some(other) = keys.insert(key, name)
        {
            return Err(format!(
                "{name}: duplicate key {key:?} also used by {other}"
            ));
        }
        let previous = inputs.last().map(|i| i.stage.name.as_str());
        let mut stage = decode_stage(name, &table, previous)?;
        check_kind(&stage, &table)?;
        stage.form = StageForm::read(name, &table)?;
        stage.started_by_person = table.contains_key(STARTED_BY);
        inputs.push(Input {
            stage,
            renamed_from: identity("renamed_from").map(str::to_owned),
        });
    }
    for input in &inputs {
        let name = input.stage.name.as_str();
        if let Some(&owner) = keys.get(name)
            && owner != name
        {
            return Err(format!("{owner}: key {name:?} is another stage's name"));
        }
    }
    Ok(inputs)
}

impl StageForm {
    pub(super) fn project(name: &str, fields: &toml::Table) -> Self {
        Self::read(name, fields).unwrap_or_else(|_| Self {
            uneditable: true,
            ..Self::default()
        })
    }

    fn read(name: &str, s: &toml::Table) -> Result<Self, String> {
        fn field<T: serde::de::DeserializeOwned>(
            s: &toml::Table,
            name: &str,
            key: &str,
        ) -> Result<Option<T>, String> {
            s.get(key)
                .map(|v| {
                    v.clone()
                        .try_into()
                        .map_err(|e| format!("{name}: {key}: {e}"))
                })
                .transpose()
        }
        let merge = field(s, name, "merge")?;
        if let Some(value) = &merge
            && !matches!(value, Merge::Flag(true))
            && !matches!(value, Merge::Text(method) if matches!(method.as_str(), "squash" | "merge" | "rebase"))
        {
            return Err(format!(
                "{name}: merge must be true, squash, merge or rebase"
            ));
        }
        let mut tools = BTreeMap::new();
        for key in ["mcp", "plugins", "skills", "kits"] {
            if let Some(names) = field::<Vec<String>>(s, name, key)? {
                let mut seen = BTreeSet::new();
                for tool in &names {
                    if tool.trim().is_empty() || !seen.insert(tool) {
                        return Err(format!("{name}: {key} requires distinct nonblank names"));
                    }
                    if tool == "*" && names.len() > 1 {
                        return Err(format!("{name}: {key} cannot mix * with tool names"));
                    }
                }
                tools.insert(key.to_owned(), names);
            }
        }
        let mut reviewer_tables = BTreeMap::new();
        if let Some(items) = s.get("reviewers").and_then(toml::Value::as_array) {
            for item in items.iter().filter_map(toml::Value::as_table) {
                let seat = item["agent"].as_str().unwrap();
                reviewer_tables.insert(seat.to_owned(), field(item, name, "model")?);
            }
        }
        Ok(Self {
            uneditable: false,
            after: match s.get("after") {
                None => After::Implicit,
                Some(toml::Value::String(_)) => After::One,
                Some(_) => After::Many,
            },
            agent: field(s, name, "agent")?,
            explicit_kind: s.contains_key("kind"),
            merge,
            after_fix: field(s, name, "after_fix")
                .map_err(|_| format!("{name}: after_fix must be a positive integer"))?,
            on: s.contains_key("on"),
            timeout: s.contains_key("timeout_minutes"),
            reviewer_tables,
            reviewer_models: field(s, name, "reviewer_models")?,
            tools,
        })
    }
}

pub fn check_workflow(stages: &mut [Stage]) -> Result<(), String> {
    let order = validate_stage_graph(stages, Source::Issue)?;
    if !stages.iter().any(|s| s.started_by_person) {
        return Ok(());
    }
    let flow = super::Flow {
        stages: order.into_iter().map(|n| stages[n].clone()).collect(),
        ..Default::default()
    };
    match stages
        .iter()
        .find(|s| s.started_by_person && flow.before_merge(&s.name))
    {
        Some(s) => Err(format!(
            "{}: {STARTED_BY} requires a stage after the merge",
            s.name
        )),
        None => Ok(()),
    }
}
