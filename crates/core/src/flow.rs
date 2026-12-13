//! A project's stage file, `.temet/flow.toml`, and the role files it names: the
//! stages a project runs, what each session is told, and the project's facts.
//! A project with none runs on the default set in `stages/default/`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::ids::{IssueId, ProjectId};
use crate::model::{Issue, Role, Stage as LoopStage, Step};
use crate::view::StageWord;
use crate::world::World;

pub(crate) mod workflow;
use workflow::StageForm;

/// Where a project's stage file is in its repository.
pub const FILE: &str = ".temet/flow.toml";

/// The default stage file, for a project that has none.
pub const DEFAULT_FLOW: &str = include_str!("../../../stages/default/flow.toml");

/// The default role files, by name.
pub const DEFAULT_AGENTS: [(&str, &str); 4] = [
    (
        "plan-architect",
        include_str!("../../../stages/default/agents/plan-architect.md"),
    ),
    (
        "plan-specialist",
        include_str!("../../../stages/default/agents/plan-specialist.md"),
    ),
    (
        "code-reviewer",
        include_str!("../../../stages/default/agents/code-reviewer.md"),
    ),
    (
        "arbiter",
        include_str!("../../../stages/default/agents/arbiter.md"),
    ),
];

/// What the prompt of every session of a project with no stage file says.
pub const ON_DEFAULT: &str = "This project has no .temet/flow.toml, so it runs on the default \
stages from temet-work's stages/default/; `temet flow . init` copies them into the project.";

/// What the prompt of a role the project's stage file gives no text says, before
/// the default set's text for that role.
pub fn unnamed_role(role: &str) -> String {
    format!(
        "This project's .temet/flow.toml gives the {role} no instructions, so the {role} is \
         told the default from temet-work's stages/default/."
    )
}

/// What a stage does, by the keys it sets, as TemeT reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// An agent's session.
    Session,
    /// Reviewers' sessions, with an arbiter when they disagree.
    Review,
    /// The merge of the issue's pull requests.
    Merge,
    /// A command.
    Run,
}

/// An issue's current stage in its project's flow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub stage: String,
    pub kind: Kind,
    pub round: u8,
    pub waiting: bool,
    pub with_arbiter: bool,
}

/// A reviewer's overrides for one stage, including its reviewer_models entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReviewerChoice {
    pub program: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub unread: Vec<String>,
}

pub(crate) fn built(program: &str, runtime: Option<&crate::settings::Choice>) -> bool {
    runtime.is_none_or(|c| c.allowed.is_empty() || c.allowed.iter().any(|r| r == program))
}

/// One stage of a stage file.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Stage {
    /// A stable identity for matching stages across edits.
    pub key: Option<String>,
    form: StageForm,
    /// Its name, as the project gives it.
    pub name: String,
    /// Direct predecessors, including the implicit predecessor in file order.
    pub after: Vec<String>,
    /// Longest distance from a root.
    pub column: usize,
    /// What it does.
    pub kind: Kind,
    /// The stage's display color.
    pub color: Option<String>,
    /// What each of its sessions is told.
    pub brief: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<serde_json::Value>,
    /// Its reviewers' role files, by name.
    pub reviewers: Vec<String>,
    pub reviewer_choices: BTreeMap<String, ReviewerChoice>,
    pub program: Option<String>,
    /// Its arbiter's role file, by name.
    pub arbiter: Option<String>,
    /// Maximum review rounds before arbitration; defaults to 1 for review stages.
    pub rounds: Option<u8>,
    /// The earlier stage name a revision returns to; defaults to the preceding session.
    pub on_revise: Option<String>,
    /// Where its sessions work: `worktree` for the issue's own worktree.
    pub checkout: Option<String>,
    /// The model its agents use unless an issue overrides it.
    pub model: Option<String>,
    /// The effort its agents use unless an issue overrides it.
    pub effort: Option<String>,
    /// The command and machine of a run stage.
    pub run: Option<Run>,
    /// The command to check the submitted, rebased or merged change.
    pub check: Option<Run>,
}

impl Stage {
    /// The configured review round cap, defaulting to 1.
    pub fn review_rounds(&self) -> u8 {
        self.rounds.unwrap_or(1)
    }

    /// Whether this stage is a session stage running in a worktree.
    pub fn is_worktree(&self) -> bool {
        self.kind == Kind::Session && self.checkout.as_deref() == Some("worktree")
    }
}

/// A stage command and its execution settings.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Run {
    /// The shell command.
    pub command: String,
    /// The machine on which it runs.
    pub on: crate::ids::MachineId,
    /// Its time limit in minutes, applied separately to each command.
    pub timeout_minutes: u64,
    /// A second command in the same worktree after a successful run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

/// The issue format and checkout settings in a project's stage file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub issue_sections: Vec<String>,
    pub filed_by: bool,
    /// Whether an issue branch follows the default branch before review.
    pub rebase_before_review: Option<bool>,
    /// An issue's branch, with `{n}` for the issue's number.
    pub branch: Option<String>,
    /// The folder under the repository that issue worktrees go in.
    pub worktrees: Option<String>,
    /// The folder under the repository that the role files are in.
    pub agents: Option<String>,
    /// The build command.
    pub build: Option<String>,
    /// The test command.
    pub test: Option<String>,
    /// The check command.
    pub check: Option<String>,
    /// The command that sets up a checkout.
    pub setup: Option<String>,
}

/// The facts the default stage file gives, which a project's own file may set
/// in their place.
pub fn default_facts() -> Facts {
    parse(DEFAULT_FLOW).map(|f| f.facts).unwrap_or_default()
}

impl Facts {
    pub fn rebase_before_review(&self) -> bool {
        self.rebase_before_review.unwrap_or(true)
    }

    /// Fills in checkout settings from the shipped flow and preserves the project issue format.
    pub fn or_defaults(&self) -> Facts {
        let d = default_facts();
        let pick = |own: &Option<String>, d: Option<String>| own.clone().or(d);
        Facts {
            issue_sections: self.issue_sections.clone(),
            filed_by: self.filed_by,
            rebase_before_review: self.rebase_before_review.or(d.rebase_before_review),
            branch: pick(&self.branch, d.branch),
            worktrees: pick(&self.worktrees, d.worktrees),
            agents: pick(&self.agents, d.agents),
            build: pick(&self.build, d.build),
            test: pick(&self.test, d.test),
            check: pick(&self.check, d.check),
            setup: pick(&self.setup, d.setup),
        }
    }

    /// The branch of issue `n`.
    pub fn branch(&self, n: &str) -> String {
        self.or_defaults()
            .branch
            .unwrap_or_default()
            .replace("{n}", n)
    }

    /// The worktree of issue `n` in the repository at `repo`, and its branch.
    pub fn worktree(&self, repo: &Path, n: &str) -> (PathBuf, String) {
        let branch = self.branch(n);
        let folder = self.or_defaults().worktrees.unwrap_or_default();
        (repo.join(folder).join(&branch), branch)
    }

    /// The path in the repository of role file `name`.
    pub fn agent_path(&self, name: &str) -> String {
        let folder = self.or_defaults().agents.unwrap_or_default();
        format!("{folder}/{name}.md")
    }

    /// The sentence giving each of the build, test, check and setup commands the
    /// project's file sets; none when it sets none.
    pub fn commands_line(&self) -> Option<String> {
        let set: Vec<String> = [
            (&self.build, "build"),
            (&self.test, "test"),
            (&self.check, "check"),
            (&self.setup, "setup"),
        ]
        .into_iter()
        .filter_map(|(c, what)| Some(format!("{what} `{}`", c.as_ref()?)))
        .collect();
        (!set.is_empty())
            .then(|| format!("From the project's .temet/flow.toml: {}.", set.join(", ")))
    }

    /// The sentence naming each fact of issue `n` that came from the defaults,
    /// the worktree folder only when `worktree`; none when the file sets every one.
    pub fn defaults_line(&self, n: &str, worktree: bool) -> Option<String> {
        let mut used = Vec::new();
        let given = self.or_defaults();
        if self.branch.is_none() {
            used.push(format!("branch {}", self.branch(n)));
        }
        if worktree && self.worktrees.is_none() {
            used.push(format!(
                "worktree folder {}",
                given.worktrees.unwrap_or_default()
            ));
        }
        for (set, what) in [
            (&self.build, "build"),
            (&self.test, "test"),
            (&self.check, "check"),
            (&self.setup, "setup"),
        ] {
            if set.is_none() {
                used.push(format!("no {what} command"));
            }
        }
        (!used.is_empty()).then(|| {
            format!(
                "From the defaults, as the project's .temet/flow.toml sets none: {}.",
                used.join(", ")
            )
        })
    }
}

/// A stage file read: its stages in order and its facts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flow {
    pub(crate) control: crate::workflow::Control,
    pub schedules: crate::schedule::Book,
    /// The stages in dependency order, with file order breaking ties.
    pub stages: Vec<Stage>,
    /// The project's facts.
    pub facts: Facts,
    /// Stage names and keys neither workflow driver reads.
    pub unread: Vec<(String, String)>,
    pub engine_keys: Vec<String>,
}

const STAGE_KEYS: &[&str] = &[
    "name",
    "key",
    "reviewers",
    "merge",
    "run",
    "check",
    "on",
    "timeout_minutes",
    "brief",
    "session",
    "arbiter",
    "checkout",
    "model",
    "effort",
    "on_revise",
    "rounds",
    "reviewer_models",
    "program",
    "after",
    "agent",
    "after_fix",
    "color",
    "mcp",
    "plugins",
    "skills",
    "kits",
];

static DEFAULT: std::sync::LazyLock<Flow> =
    std::sync::LazyLock::new(|| parse(DEFAULT_FLOW).expect("the built-in flow"));

fn word(t: &toml::Table, k: &str) -> Result<Option<String>, String> {
    match t.get(k) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{k} must be text")),
    }
}

fn read_reviewers(
    stage: &str,
    t: &toml::Table,
) -> Result<(Vec<String>, BTreeMap<String, ReviewerChoice>), String> {
    let mut names = Vec::new();
    let mut choices = BTreeMap::new();
    if let Some(items) = t.get("reviewers") {
        let invalid = || format!("{stage}: reviewers must be names or tables");
        for item in items.as_array().ok_or_else(invalid)? {
            let (seat, choice) = match item {
                toml::Value::String(name) => (name.clone(), ReviewerChoice::default()),
                toml::Value::Table(r) => {
                    let name = word(r, "agent")
                        .map_err(|why| format!("{stage}: reviewer {why}"))?
                        .ok_or_else(|| format!("{stage}: reviewer table needs an agent"))?;
                    let value =
                        |key| word(r, key).map_err(|why| format!("{stage} reviewer {name}: {why}"));
                    let choice = ReviewerChoice {
                        program: value("program")?,
                        model: value("model")?,
                        effort: value("effort")?,
                        unread: r
                            .keys()
                            .filter(|k| {
                                !matches!(k.as_str(), "agent" | "program" | "model" | "effort")
                            })
                            .cloned()
                            .collect(),
                    };
                    (name, choice)
                }
                _ => return Err(invalid()),
            };
            if seat.trim().is_empty() || choices.insert(seat.clone(), choice).is_some() {
                return Err(format!(
                    "{stage}: reviewers must have distinct nonempty names"
                ));
            }
            names.push(seat);
        }
    }
    if let Some(models) = t.get("reviewer_models") {
        for (seat, model) in models
            .as_table()
            .ok_or_else(|| format!("{stage}: reviewer_models must be a table"))?
        {
            let model = model
                .as_str()
                .ok_or_else(|| format!("{stage}: reviewer_models for {seat} must be text"))?;
            choices
                .entry(seat.clone())
                .or_default()
                .model
                .get_or_insert_with(|| model.into());
        }
    }
    Ok((names, choices))
}

/// Reads a stage file's text.
pub fn parse(text: &str) -> Result<Flow, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let facts = match table.get("project") {
        None => Facts::default(),
        Some(toml::Value::Table(p)) => Facts {
            issue_sections: match p.get("issue_sections") {
                None => Vec::new(),
                Some(toml::Value::Array(items)) => items
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty() && !s.contains(['\n', '\r']))
                            .map(str::to_owned)
                            .ok_or("issue_sections needs nonempty headings")
                    })
                    .collect::<Result<_, _>>()?,
                Some(_) => return Err("issue_sections must be a list of headings".into()),
            },
            filed_by: p
                .get("filed_by")
                .map(|v| v.as_bool().ok_or("filed_by must be true or false"))
                .transpose()?
                .unwrap_or(false),
            rebase_before_review: p
                .get("rebase_before_review")
                .map(|v| {
                    v.as_bool()
                        .ok_or("rebase_before_review must be true or false")
                })
                .transpose()?,
            branch: word(p, "branch")?,
            worktrees: word(p, "worktrees")?,
            agents: word(p, "agents")?,
            build: word(p, "build")?,
            test: word(p, "test")?,
            check: word(p, "check")?,
            setup: word(p, "setup")?,
        },
        Some(_) => return Err("[project] must be a table".into()),
    };
    let mut stages: Vec<Stage> = Vec::new();
    let mut unread = Vec::new();
    let listed = match table.get("stage") {
        None => &Vec::new(),
        Some(toml::Value::Array(a)) => a,
        Some(_) => return Err("stage must be [[stage]] tables".into()),
    };
    for (n, s) in listed.iter().enumerate() {
        let s = s
            .as_table()
            .ok_or_else(|| format!("stage {} is not a table", n + 1))?;
        let name = word(s, "name")?.ok_or_else(|| format!("stage {} has no name", n + 1))?;
        for key in s.keys().filter(|k| !STAGE_KEYS.contains(&k.as_str())) {
            unread.push((name.clone(), key.clone()));
        }
        let mut stage = decode_stage(&name, s, stages.last().map(|s| s.name.as_str()))?;
        stage.form = StageForm::project(&name, s);
        stages.push(stage);
    }
    let order = validate_stage_graph(&mut stages, Source::Project)?;
    Ok(Flow {
        engine_keys: [
            ("worktrees", "set worktree_cap in the project's settings"),
            ("free_min_gb", "set disk_free_min in [[machine]]"),
            ("sync_s", "set sync_every in the project's settings"),
            (
                "workflow",
                "use [[stage]] for stages and [[group]] for the roles that run them",
            ),
            (
                "warm",
                "set sessions in [[machine]] and authors on the checkout",
            ),
            ("shepherd", "shepherd configuration has been dropped"),
        ]
        .into_iter()
        .filter(|(k, _)| table.contains_key(*k))
        .map(|(k, help)| format!("top-level {k} is ignored. {help}"))
        .collect(),
        control: Default::default(),
        schedules: crate::schedule::project(&table),
        stages: order.into_iter().map(|n| stages[n].clone()).collect(),
        facts,
        unread,
    })
}

fn decode_stage(name: &str, s: &toml::Table, previous: Option<&str>) -> Result<Stage, String> {
    let bad_after = || format!("{name}: after must be a name or list of nonempty names");
    let after = match s.get("after") {
        None => previous.into_iter().map(str::to_owned).collect(),
        Some(toml::Value::String(s)) => vec![s.clone()],
        Some(toml::Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(bad_after))
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err(bad_after()),
    };
    if after.iter().any(|s| s.trim().is_empty()) {
        return Err(bad_after());
    }
    let (reviewers, reviewer_choices) = read_reviewers(name, s)?;
    let kind = if s.contains_key("merge") {
        Kind::Merge
    } else if s.contains_key("run") {
        Kind::Run
    } else if !reviewers.is_empty() {
        Kind::Review
    } else {
        Kind::Session
    };
    let text = |key: &str| word(s, key).map_err(|why| format!("{name}: {why}"));
    if kind == Kind::Run && s.contains_key("machine") {
        return Err(format!("{name}: use on instead of machine"));
    }
    let command = |key: &str| -> Result<Run, String> {
        let command = text(key)?.ok_or_else(|| format!("{name}: {key} needs a command"))?;
        let on = text("on")?.unwrap_or_else(|| crate::world::LOCAL.to_owned());
        if command.trim().is_empty() || on.trim().is_empty() {
            return Err(format!("{name}: {key} and on must not be empty"));
        }
        let timeout_minutes = match s.get("timeout_minutes") {
            None => 60,
            Some(toml::Value::Integer(n)) if *n > 0 => *n as u64,
            _ => {
                return Err(format!(
                    "{name}: timeout_minutes must be a positive integer"
                ));
            }
        };
        Ok(Run {
            command,
            on: crate::ids::MachineId::new(on),
            timeout_minutes,
            check: if key == "run" { text("check")? } else { None },
        })
    };
    let rounds = match s.get("rounds") {
        None => None,
        Some(toml::Value::Integer(n)) if *n >= 1 && *n <= i64::from(u8::MAX) => Some(*n as u8),
        Some(_) => {
            return Err(format!(
                "{name}: rounds must be a positive integer between 1 and {}",
                u8::MAX
            ));
        }
    };
    let on_revise = match text("on_revise")? {
        None => None,
        Some(t) if t.trim().is_empty() => {
            return Err(format!("{name}: on_revise must not be empty"));
        }
        Some(t) => Some(t),
    };
    let key = text("key")?;
    if key.as_ref().is_some_and(|key| key.trim().is_empty()) {
        return Err(format!("{name}: key must be nonempty text"));
    }
    Ok(Stage {
        name: name.to_owned(),
        key,
        form: StageForm::default(),
        kind,
        after,
        column: 0,
        color: text("color")?,
        run: (kind == Kind::Run).then(|| command("run")).transpose()?,
        check: s
            .contains_key("check")
            .then(|| command("check"))
            .transpose()?,
        brief: text("brief")?,
        session: s.get("session").map(|v| serde_json::json!(v)),
        reviewers,
        reviewer_choices,
        program: text("program")?,
        arbiter: text("arbiter")?,
        rounds,
        on_revise,
        checkout: text("checkout")?,
        model: text("model")?,
        effort: text("effort")?,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Project,
    Issue,
}

fn validate_stage_graph(stages: &mut [Stage], source: Source) -> Result<Vec<usize>, String> {
    let mut indices = BTreeMap::new();
    for (n, stage) in stages.iter().enumerate() {
        let name = &stage.name;
        if name.trim().is_empty() || indices.insert(name.clone(), n).is_some() {
            return Err(format!(
                "stage {}: empty or duplicate stage name {name:?}",
                n + 1
            ));
        }
    }
    let mut children = vec![Vec::new(); stages.len()];
    let mut remaining = Vec::new();
    let mut ready = BTreeSet::new();
    for (n, stage) in stages.iter().enumerate() {
        remaining.push(stage.after.len());
        if stage.after.is_empty() {
            ready.insert(n);
        }
        for parent in &stage.after {
            let Some(&index) = indices.get(parent) else {
                return Err(format!(
                    "{}: after names unknown stage {parent:?}",
                    stage.name
                ));
            };
            children[index].push(n);
        }
    }
    let mut ordered = Vec::new();
    while let Some(n) = ready.pop_first() {
        let column = stages[n].column + 1;
        for &child in &children[n] {
            stages[child].column = stages[child].column.max(column);
            remaining[child] -= 1;
            if remaining[child] == 0 {
                ready.insert(child);
            }
        }
        ordered.push(n);
    }
    if let Some(n) = remaining.iter().position(|&count| count > 0) {
        return Err(format!("{}: cycle in after dependencies", stages[n].name));
    }
    for stage in stages.iter() {
        let Some(target) = &stage.on_revise else {
            continue;
        };
        let invalid = || format!("{}: on_revise {target:?} must name an ancestor", stage.name);
        let &target_index = indices.get(target).ok_or_else(invalid)?;
        if source == Source::Issue && stages[target_index].kind != Kind::Session {
            return Err(format!(
                "{}: on_revise {target:?} must name a session",
                stage.name
            ));
        }
        let mut pending: Vec<_> = stage.after.iter().map(|p| indices[p]).collect();
        let mut seen = BTreeSet::new();
        loop {
            let parent = pending.pop().ok_or_else(invalid)?;
            if parent == target_index {
                break;
            }
            if seen.insert(parent) {
                pending.extend(stages[parent].after.iter().map(|p| indices[p]));
            }
        }
    }
    Ok(ordered)
}

/// A role file's text after its `---` header, trimmed.
pub fn body(file: &str) -> &str {
    let text = file.trim_start();
    let Some(rest) = text.strip_prefix("---") else {
        return text.trim();
    };
    rest.split_once("\n---")
        .map_or(text, |(_, after)| after)
        .trim()
}

impl Flow {
    pub(crate) fn use_stages(&mut self, stages: &[Stage]) {
        let mut stages = stages.to_vec();
        let order = validate_stage_graph(&mut stages, Source::Issue).expect("checked workflow");
        if order.iter().copied().eq(0..stages.len()) {
            self.stages = stages;
        } else {
            self.stages = order.into_iter().map(|n| stages[n].clone()).collect();
        }
    }

    pub(crate) fn check_problems(&self) -> impl Iterator<Item = String> + '_ {
        self.engine_keys.iter().cloned().chain(
            self.stages
                .iter()
                .filter(|s| {
                    s.check.is_some()
                        && match s.kind {
                            Kind::Session => !s.is_worktree(),
                            Kind::Review => {
                                self.author_index().is_none() || self.is_pre_worktree(&s.name)
                            }
                            _ => false,
                        }
                })
                .map(|s| {
                    format!(
                        "stage {} has no issue worktree for its check, so the check is ignored",
                        s.name
                    )
                }),
        )
    }

    /// Stage values refused by the runtimes of the roles `group` runs.
    pub fn problems(
        &self,
        group: &crate::model::Group,
        runtime: Option<&crate::settings::Choice>,
    ) -> Vec<String> {
        let mut problems: Vec<_> = self.check_problems().collect();
        for stage in &self.stages {
            for (seat, choice) in &stage.reviewer_choices {
                if !stage.reviewers.contains(seat) {
                    problems.push(format!(
                        "stage {} reviewer_models names unknown reviewer {seat}",
                        stage.name
                    ));
                }
                for key in &choice.unread {
                    problems.push(format!(
                        "stage {} reviewer {seat} has an unknown key {key}",
                        stage.name
                    ));
                }
            }
        }
        let mut check_stage = |role: Role, stage: &Stage| {
            let base = group
                .agents
                .get(&role)
                .map(|a| a.runtime.as_str())
                .or_else(|| runtime?.default.as_deref());
            let mut check = |seat: Option<&str>,
                             program: Option<&str>,
                             model: Option<&str>,
                             effort: Option<&str>,
                             fallback: Option<&str>| {
                let place = seat.map_or_else(
                    || format!("stage {}", stage.name),
                    |name| format!("stage {} reviewer {name}", stage.name),
                );
                let mut report = |key: &str, why: String| {
                    let source = if seat.is_some() { "reviewer" } else { "stage" };
                    problems.push(format!(
                        "{place} {key}, {} of {}: {why}; this {source} value is ignored",
                        role.name(),
                        group.id
                    ));
                };
                let valid = program.filter(|p| built(p, runtime));
                if let (Some(p), None, Some(c)) = (program, valid, runtime) {
                    report(
                        "program",
                        format!(
                            "{p} is not in this build, which has {}",
                            c.allowed.join(", ")
                        ),
                    );
                }
                let Some((runs, takes)) = valid
                    .or(fallback)
                    .and_then(|r| Some((r, runtime?.takes.get(r)?)))
                else {
                    return;
                };
                if let Some(value) = model
                    && let Err(why) = takes.check_model(runs, value)
                {
                    report("model", why);
                }
                if let Some(value) = effort
                    && let Err(why) = takes.check_effort(runs, value)
                {
                    report("effort", why);
                }
            };
            check(
                None,
                stage.program.as_deref(),
                stage.model.as_deref(),
                stage.effort.as_deref(),
                base,
            );
            if role == Role::Reviewer {
                let runs = stage
                    .program
                    .as_deref()
                    .filter(|p| built(p, runtime))
                    .or(base);
                for seat in &stage.reviewers {
                    if let Some(r) = stage.reviewer_choices.get(seat) {
                        check(
                            Some(seat),
                            r.program.as_deref(),
                            r.model.as_deref(),
                            r.effort.as_deref(),
                            runs,
                        );
                    }
                }
            }
        };
        for role in [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter] {
            let step = Step::of(role);
            if !group.does(step) {
                continue;
            }
            match role {
                Role::Reviewer | Role::Arbiter => {
                    let mut checked = false;
                    for stage in self.executed_review_stages() {
                        checked = true;
                        check_stage(role, stage);
                    }
                    if !checked && let Some(stage) = self.stage_of(step) {
                        check_stage(role, stage);
                    }
                }
                _ => {
                    if let Some(stage) = self.stage_of(step) {
                        check_stage(role, stage);
                    }
                }
            }
        }
        problems
    }

    /// The index of the first session stage with `checkout = "worktree"`.
    pub fn author_index(&self) -> Option<usize> {
        self.stages.iter().position(Stage::is_worktree)
    }

    /// The index of the first stage with `name`.
    pub fn stage_index(&self, name: &str) -> Option<usize> {
        self.stages.iter().position(|s| s.name == name)
    }

    /// The stage named `name`, if any.
    pub fn stage_by_name(&self, name: &str) -> Option<&Stage> {
        self.stages.iter().find(|s| s.name == name)
    }

    /// Whether the stage can run without the worktree session's result.
    pub fn is_pre_worktree(&self, stage_name: &str) -> bool {
        self.stage_of(Step::Author).is_some_and(|author| {
            author.name != stage_name && !self.ancestors(stage_name).contains(author.name.as_str())
        })
    }

    /// Every review stage executed by this flow, before or after the worktree stage.
    pub fn executed_review_stages(&self) -> Vec<&Stage> {
        let Some(author) = self.author_index() else {
            return Vec::new();
        };
        let refine = self.stages[..author]
            .iter()
            .position(|s| s.kind == Kind::Session);
        self.stages
            .iter()
            .enumerate()
            .filter(|(idx, s)| {
                s.kind == Kind::Review
                    && (*idx > author || refine.is_some_and(|r| *idx > r && *idx < author))
            })
            .map(|(_, s)| s)
            .collect()
    }

    /// Transitive predecessors of a stage.
    pub fn ancestors(&self, name: &str) -> BTreeSet<&str> {
        let mut found = BTreeSet::new();
        for stage in self.stages.iter().rev() {
            if stage.name == name || found.contains(stage.name.as_str()) {
                found.extend(stage.after.iter().map(String::as_str));
            }
        }
        found
    }

    /// Transitive successors of a stage.
    pub fn descendants(&self, name: &str) -> BTreeSet<&str> {
        let mut found = BTreeSet::new();
        for stage in &self.stages {
            if stage
                .after
                .iter()
                .any(|p| p == name || found.contains(p.as_str()))
            {
                found.insert(stage.name.as_str());
            }
        }
        found
    }

    /// The ancestor that a REVISE returns to.
    pub fn revise_target(&self, stage_name: &str) -> Option<&Stage> {
        if let Some(target) = &self.stage_by_name(stage_name)?.on_revise {
            return self.stage_by_name(target);
        }
        let ancestors = self.ancestors(stage_name);
        self.stages
            .iter()
            .rev()
            .find(|s| s.kind == Kind::Session && ancestors.contains(s.name.as_str()))
    }

    pub(crate) fn source_note(
        &self,
        state: &crate::model::FlowState,
        name: &str,
    ) -> Option<String> {
        let ancestors = self.ancestors(name);
        self.stages
            .iter()
            .rev()
            .filter(|s| ancestors.contains(s.name.as_str()))
            .find_map(|s| state.stage_results.get(&s.name))
            .map(|r| r.note_id.clone())
    }

    pub(crate) fn has_parallel_stages(&self) -> bool {
        self.stages.iter().enumerate().any(|(n, s)| n != s.column)
    }

    pub(crate) fn restart_reviews(&self, state: &mut crate::model::FlowState) {
        let Some(author) = self.stage_of(Step::Author) else {
            return;
        };
        let downstream = self.descendants(&author.name);
        state
            .completed
            .retain(|name| !downstream.contains(name.as_str()));
        state.retain_reviews(|r| !downstream.contains(r.stage.as_str()));
        state.waived_reviews.clear();
        self.activate_reviews(state, false);
    }

    pub(crate) fn activate_reviews(&self, state: &mut crate::model::FlowState, new_round: bool) {
        let mut active: BTreeMap<_, _> = state
            .review
            .take()
            .into_iter()
            .chain(state.siblings.drain(..))
            .map(|r| (r.stage.clone(), r))
            .collect();
        for stage in &self.stages {
            if let Some(review) = active.remove(&stage.name) {
                state.push_review(review);
                continue;
            }
            if state.completed.contains(&stage.name)
                || !self.control.allows(&stage.name)
                || !stage.after.iter().all(|p| state.completed.contains(p))
            {
                continue;
            }
            if stage.kind == Kind::Run {
                self.queue_command(state, stage);
            } else if state.waived_reviews.contains(&stage.name) {
                state.completed.insert(stage.name.clone());
            } else if stage.kind == Kind::Review {
                let round = state
                    .review_budgets
                    .get(&stage.name)
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(1);
                state.enter_review(
                    stage,
                    self.is_pre_worktree(&stage.name),
                    self.source_note(state, &stage.name),
                    round,
                    new_round,
                );
            }
        }
    }

    /// The check on the first merge stage.
    pub fn merge_check(&self) -> Option<Run> {
        self.merge_stage()?.check.clone()
    }

    /// The command stages downstream of the merge, in dependency order.
    pub fn after_merge(&self) -> Vec<Run> {
        self.named_after_merge()
            .into_iter()
            .map(|(_, run)| run)
            .collect()
    }

    pub(crate) fn named_after_merge(&self) -> Vec<(String, Run)> {
        let Some(merge) = self.merge_stage() else {
            return Vec::new();
        };
        let after = self.descendants(&merge.name);
        self.stages
            .iter()
            .filter(|s| after.contains(s.name.as_str()))
            .filter_map(|s| Some((s.name.clone(), s.run.clone()?)))
            .collect()
    }

    /// The stage temet-workd runs as `step`: the author's is the first session
    /// stage with `checkout = "worktree"`, the refiner's the first session stage
    /// before it, review the first review stage after it, and the merge the first.
    pub fn stage_of(&self, step: Step) -> Option<&Stage> {
        let author = self.author_index();
        let before = &self.stages[..author.unwrap_or(self.stages.len())];
        let after = author.map_or(&self.stages[..0], |a| &self.stages[a + 1..]);
        match step {
            Step::Refine => before.iter().find(|s| s.kind == Kind::Session),
            Step::Author => author.map(|a| &self.stages[a]),
            Step::Review | Step::Arbitrate => after.iter().find(|s| s.kind == Kind::Review),
            _ => None,
        }
    }

    /// The first merge stage in the file.
    pub fn merge_stage(&self) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.kind == Kind::Merge)
    }

    /// The stage for a loop position, including the stage a move to new or ready starts.
    pub(crate) fn stage_at(&self, word: StageWord) -> Option<&Stage> {
        fn at(flow: &Flow, word: StageWord) -> Option<&Stage> {
            match word {
                StageWord::New | StageWord::Refining => flow.stage_of(Step::Refine),
                StageWord::Ready | StageWord::Working | StageWord::Fixing => {
                    flow.stage_of(Step::Author)
                }
                StageWord::InReview | StageWord::Arbitration => flow.stage_of(Step::Review),
                StageWord::Merging => flow.merge_stage(),
                StageWord::Done | StageWord::Unknown => None,
            }
        }
        at(self, word).or_else(|| at(&DEFAULT, word))
    }

    pub(crate) fn stage_name(&self, word: StageWord) -> &str {
        self.stage_at(word).map_or(word.name(), |stage| &stage.name)
    }

    /// The command spelling of a stage whose name may also be a loop word.
    pub(crate) fn stage_input(&self, word: StageWord) -> String {
        let name = self.stage_name(word);
        if name.starts_with("flow:")
            || StageWord::ALL
                .iter()
                .any(|&w| w != word && w.name() == name)
        {
            format!("flow:{name}")
        } else {
            name.to_owned()
        }
    }

    pub(crate) fn resolve_stage(&self, name: &str, choices: &[StageWord]) -> Option<StageWord> {
        StageWord::parse(name).ok().or_else(|| {
            choices
                .iter()
                .copied()
                .find(|&word| self.stage_input(word) == name)
        })
    }

    /// The stage and round an issue is at, from the start of planning through merge.
    pub fn place(&self, issue: &Issue) -> Option<Place> {
        if matches!(issue.stage, LoopStage::New | LoopStage::Merging)
            && let Some(f) = &issue.flow
            && f.last_move.as_ref().is_some_and(|m| m.1 == f.stage)
            && let Some(node) = self.stage_by_name(&f.stage)
            && (issue.stage == LoopStage::New || node.kind == Kind::Merge)
        {
            return Some(Place {
                stage: f.stage.clone(),
                kind: node.kind,
                round: f.current_round(),
                waiting: issue.stage == LoopStage::New,
                with_arbiter: false,
            });
        }
        if matches!(issue.stage, LoopStage::New | LoopStage::Done) {
            return None;
        }
        if let Some(job) = issue.pending_command() {
            let round = issue
                .flow
                .as_ref()?
                .stage_rounds
                .get(&job.stage)
                .copied()
                .unwrap_or(1);
            return Some(Place {
                stage: job.stage.clone(),
                kind: Kind::Run,
                round,
                waiting: job.step.is_none() || job.problem.is_some(),
                with_arbiter: false,
            });
        }
        if let Some(flow_state) = &issue.flow
            && issue.stage != LoopStage::Merging
            && !flow_state.stage.is_empty()
        {
            let stage = self
                .stage_by_name(&flow_state.stage)
                .or_else(|| DEFAULT.stage_by_name(&flow_state.stage))
                .or_else(|| self.stage_at(issue.stage.into()))?;
            let round = flow_state.current_round();
            return Some(Place {
                stage: flow_state.stage.clone(),
                kind: stage.kind,
                round,
                waiting: issue.stage == LoopStage::Ready,
                with_arbiter: flow_state.review.as_ref().is_some_and(|r| r.arbitrating),
            });
        }
        let round = match issue.stage {
            LoopStage::New | LoopStage::Done => return None,
            LoopStage::Refining | LoopStage::Merging => 1,
            LoopStage::Ready | LoopStage::Working | LoopStage::Fixing { .. } => issue.next_round(),
            LoopStage::InReview { round } | LoopStage::Arbitration { round } => round,
        };
        let stage = self.stage_at(issue.stage.into())?;
        Some(Place {
            stage: stage.name.clone(),
            kind: stage.kind,
            round,
            waiting: issue.stage == LoopStage::Ready,
            with_arbiter: matches!(issue.stage, LoopStage::Arbitration { .. }),
        })
    }

    /// The stages temet-workd runs, in dependency order, each with its step;
    /// commands and a merge stage have none.
    pub fn runs(&self) -> Vec<(&str, Option<Step>)> {
        let author = self.author_index();
        let refine = self.stages[..author.unwrap_or(self.stages.len())]
            .iter()
            .position(|s| s.kind == Kind::Session);
        self.stages
            .iter()
            .enumerate()
            .filter_map(|(idx, s)| {
                if s.kind == Kind::Merge || s.kind == Kind::Run && self.before_merge(&s.name) {
                    return Some((s.name.as_str(), None));
                }
                if Some(idx) == refine {
                    return Some((s.name.as_str(), Some(Step::Refine)));
                }
                if Some(idx) == author {
                    return Some((s.name.as_str(), Some(Step::Author)));
                }
                if s.kind == Kind::Review
                    && author.is_some_and(|a| idx > a || refine.is_some_and(|r| idx > r && idx < a))
                {
                    return Some((s.name.as_str(), Some(Step::Review)));
                }
                None
            })
            .collect()
    }

    /// Whether the file has a stage for `step`.
    pub fn has(&self, step: Step) -> bool {
        self.stage_of(step).is_some()
    }

    /// The role files the stages name, by name and path in the repository.
    pub fn agent_files(&self) -> BTreeMap<String, String> {
        self.stages
            .iter()
            .flat_map(|s| s.reviewers.iter().chain(s.arbiter.iter()))
            .map(|n| (n.clone(), self.facts.agent_path(n)))
            .collect()
    }

    /// The role files the stages name, as paths in the repository.
    pub fn agent_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.agent_files().into_values().collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// What a session of `role` is told, from the stage it runs and the role
    /// files in `agents` (by name): see docs/architecture.md.
    pub fn instruction(&self, role: Role, agents: &BTreeMap<String, String>) -> String {
        self.instruction_for(None, role, None, agents)
    }

    /// What a session of `role` in `stage_name` (and reviewer `seat`) is told.
    pub fn instruction_for(
        &self,
        stage_name: Option<&str>,
        role: Role,
        seat: Option<&str>,
        agents: &BTreeMap<String, String>,
    ) -> String {
        self.instruction_parts_for(stage_name, role, seat, agents)
            .into_iter()
            .map(|(_, text)| text)
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// [`Self::instruction`] as its parts, each with its source: the role file's path or the
    /// stage file and the stage's name.
    pub fn instruction_parts(
        &self,
        role: Role,
        agents: &BTreeMap<String, String>,
    ) -> Vec<(String, String)> {
        self.instruction_parts_for(None, role, None, agents)
    }

    /// Instruction parts for a named stage and optional reviewer seat.
    pub fn instruction_parts_for(
        &self,
        stage_name: Option<&str>,
        role: Role,
        seat: Option<&str>,
        agents: &BTreeMap<String, String>,
    ) -> Vec<(String, String)> {
        let Some(stage) = self.role_stage(stage_name, role) else {
            return Vec::new();
        };
        let file = |name: &str| {
            agents
                .get(name)
                .map(|t| (self.facts.agent_path(name), body(t).to_string()))
        };
        let brief = || {
            stage
                .brief
                .as_ref()
                .map(|b| (format!("{FILE} stage {}", stage.name), b.trim().to_string()))
        };
        Self::role_name(stage, role, seat)
            .and_then(file)
            .into_iter()
            .chain((role != Role::Arbiter).then(brief).flatten())
            .filter(|(_, text)| !text.is_empty())
            .collect()
    }

    fn role_stage(&self, name: Option<&str>, role: Role) -> Option<&Stage> {
        let step = match role {
            Role::Refiner => Step::Refine,
            Role::Author => Step::Author,
            Role::Reviewer => Step::Review,
            Role::Arbiter => Step::Arbitrate,
            Role::Investigator | Role::Analyst => return None,
        };
        name.and_then(|name| self.stage_by_name(name))
            .or_else(|| self.stage_of(step))
    }

    fn role_name<'a>(stage: &'a Stage, role: Role, seat: Option<&'a str>) -> Option<&'a str> {
        match role {
            Role::Arbiter => stage.arbiter.as_deref(),
            Role::Reviewer => seat.or_else(|| stage.reviewers.first().map(String::as_str)),
            _ => stage.agent(),
        }
    }
}

/// The default set: its stage file and its role files.
pub fn default_set() -> (Flow, BTreeMap<String, String>) {
    let flow = DEFAULT.clone();
    let agents = DEFAULT_AGENTS
        .iter()
        .map(|(n, t)| ((*n).to_string(), (*t).to_string()))
        .collect();
    (flow, agents)
}

/// The setting a project's stage file is kept under.
pub const FLOW_SETTING: &str = "flow";

/// The start of the settings a project's role files are kept under, before the name.
pub const AGENT_SETTING: &str = "agent.";

/// The settings a project's own file read keeps of its stage file and role
/// files, from the files read (`briefs`, by path in the repository).
pub fn stage_settings(briefs: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let Some(flow) = briefs.get(FILE) else {
        return Vec::new();
    };
    let named = parse(flow).map(|f| f.agent_files()).unwrap_or_default();
    let mut kept = vec![(FLOW_SETTING.to_string(), flow.clone())];
    kept.extend(named.into_iter().filter_map(|(name, path)| {
        let text = briefs.get(&path)?;
        Some((format!("{AGENT_SETTING}{name}"), text.clone()))
    }));
    kept
}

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
        parse(self.flow_text(project)?).ok()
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
