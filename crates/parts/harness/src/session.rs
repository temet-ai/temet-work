use super::*;
pub use crate::probe::effective;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeSet;
use temet_work_world::flow::{self, Kind};
use temet_work_world::launch::Readiness;
use temet_work_world::model::Step;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Selection {
    pub mcp: Vec<String>,
    pub plugins: Vec<String>,
    pub skills: Vec<String>,
    pub kits: Vec<String>,
    pub refuse: Vec<Refusal>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    pub tool: String,
    #[serde(rename = "match")]
    pub pattern: String,
    pub why: String,
}

impl Refusal {
    fn expression(&self) -> Result<regex::Regex, String> {
        regex::RegexBuilder::new(&self.pattern)
            .size_limit(1 << 20)
            .build()
            .map_err(|_| {
                "refuse.match must be a valid regular expression within the size limit".into()
            })
    }

    pub fn matches(&self, tool: &str, text: &str) -> Result<bool, String> {
        Ok(self.tool == tool && self.expression()?.is_match(text))
    }
}

fn parse(table: &Value, adapter: Option<&Adapter>) -> Result<Selection, String> {
    let mut selection = Selection::default();
    let entries = table.as_object().ok_or("session must be a table")?;
    for (key, value) in entries {
        let err = || format!("session.{key} is unsupported");
        if !adapter.is_some_and(|a| a.keys.contains(&key.as_str())) {
            return Err(err());
        }
        let list = value
            .as_array()
            .ok_or_else(|| format!("session.{key} must be a list"))?;
        if key == "refuse" {
            for item in list {
                let rule: Refusal = serde_json::from_value(item.clone())
                    .map_err(|_| "session.refuse needs exactly tool, match and why as text")?;
                if [&rule.tool, &rule.pattern, &rule.why]
                    .iter()
                    .any(|s| s.trim().is_empty())
                {
                    return Err("session.refuse needs nonempty tool, match and why".into());
                }
                rule.expression()?;
                selection.refuse.push(rule);
            }
            continue;
        }
        let out = match key.as_str() {
            "mcp" => &mut selection.mcp,
            "plugins" => &mut selection.plugins,
            "skills" => &mut selection.skills,
            "kits" => &mut selection.kits,
            _ => return Err(err()),
        };
        let mut seen = BTreeSet::new();
        for name in list {
            let name = name
                .as_str()
                .filter(|s| {
                    !s.trim().is_empty()
                        && s.len() <= 128
                        && !s.contains(['*', '/', '?', '\n', '\r', '\0'])
                        && (key != "mcp" || !s.contains('@'))
                })
                .ok_or_else(|| format!("session.{key} needs literal nonempty names"))?;
            if seen.insert(name) {
                out.push(name.into());
            }
        }
    }
    if !selection.kits.is_empty() && !selection.mcp.iter().any(|s| s == "ask") {
        return Err("session.kits needs ask in session.mcp".into());
    }
    if adapter.is_none_or(|a| a.keys.is_empty()) {
        return Err("session is unsupported".into());
    }
    Ok(selection)
}

type Parsed = BTreeMap<(String, String), Result<Selection, String>>;

#[derive(Default)]
pub(super) struct Validation {
    cache: RefCell<Parsed>,
    flows: RefCell<BTreeMap<String, Vec<flow::Stage>>>,
    reports: RefCell<BTreeMap<String, String>>,
    #[cfg(test)]
    pub reads: std::cell::Cell<usize>,
}

pub(super) fn problem(issue: &IssueId, stage: &str, runtime: &str, why: &str) -> (String, String) {
    (
        format!("{issue} {} stage {stage} runtime {runtime}", flow::FILE),
        format!("{why}. Correct the table or select a runtime that supports it."),
    )
}

impl Validation {
    pub fn parse(
        &self,
        runtime: &str,
        adapter: Option<&Adapter>,
        table: &Value,
    ) -> Result<Selection, String> {
        let mut cache = self.cache.borrow_mut();
        if cache.len() > 1024 {
            cache.clear();
        }
        cache
            .entry((runtime.to_owned(), table.to_string()))
            .or_insert_with(|| {
                #[cfg(test)]
                self.reads.set(self.reads.get() + 1);
                parse(table, adapter)
            })
            .clone()
    }

    pub fn report(&self, (key, why): (String, String)) {
        self.reports.borrow_mut().insert(key, why);
    }
}

impl Harnesses {
    pub(super) fn session_problems(&self, world: &World) -> Vec<(String, String)> {
        let mut errors = self.validation.reports.take();
        let mut flows = self.validation.flows.borrow_mut();
        let mut active = BTreeSet::new();
        for project in world.projects.keys() {
            let Some(text) = world.flow_text(project).filter(|s| s.contains("session")) else {
                continue;
            };
            active.insert(text);
            if !flows.contains_key(text) {
                let stages = flow::parse(text)
                    .map(|f| {
                        f.stages
                            .into_iter()
                            .filter(|s| s.session.is_some())
                            .collect()
                    })
                    .unwrap_or_default();
                flows.insert(text.to_owned(), stages);
            }
            for stage in &flows[text] {
                let roles: &[Role] = match stage.kind {
                    Kind::Review => &[Role::Reviewer, Role::Arbiter],
                    Kind::Session if stage.is_worktree() => &[Role::Author],
                    Kind::Session => &[Role::Refiner],
                    _ => {
                        errors.insert(
                            format!("{project} {} stage {}", flow::FILE, stage.name),
                            "Remove session from a stage without agents".into(),
                        );
                        continue;
                    }
                };
                for g in world.groups.values().filter(|g| {
                    g.projects.contains(project)
                        || g.areas.iter().any(|a| {
                            a == project
                                || world
                                    .areas
                                    .get(a)
                                    .is_some_and(|a| a.projects.contains(project))
                        })
                }) {
                    for &role in roles.iter().filter(|r| g.does(Step::of(**r))) {
                        let default = stage
                            .program
                            .as_deref()
                            .or_else(|| g.agents.get(&role).map(|a| a.runtime.as_str()))
                            .or_else(|| self.default_id());
                        let mut runtimes = BTreeSet::new();
                        if role == Role::Reviewer && !stage.reviewers.is_empty() {
                            for name in &stage.reviewers {
                                runtimes.insert(
                                    stage
                                        .reviewer_choices
                                        .get(name)
                                        .and_then(|c| c.program.as_deref())
                                        .or(default),
                                );
                            }
                        } else {
                            runtimes.insert(default);
                        }
                        for runtime in runtimes.into_iter().flatten() {
                            let adapter = self.checks.get(runtime);
                            if let Err(why) = self.validation.parse(
                                runtime,
                                adapter,
                                stage.session.as_ref().unwrap(),
                            ) {
                                errors.insert(format!("{project} {} stage {} runtime {runtime}",flow::FILE,stage.name),format!("{why}. Correct the table or select a runtime that supports it."));
                            }
                        }
                    }
                }
            }
        }
        flows.retain(|text, _| active.contains(text.as_str()));
        errors.into_iter().collect()
    }
}

pub type PreTool = fn(&[u8], &[u8]) -> String;

#[derive(Clone, Copy)]
pub struct Adapter {
    pub keys: &'static [&'static str],
    pub configure: Option<fn(&mut Program, &Path) -> Value>,
    pub resolve: fn(&Request) -> Result<Targets, String>,
    pub pre_tool: Option<PreTool>,
    pub checks_sign_in: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub model: Option<String>,
    pub selection: Option<Selection>,
    pub directory: Option<PathBuf>,
    pub settings: Value,
}

pub struct Targets {
    pub endpoint: String,
    pub servers: BTreeMap<String, Value>,
}

impl Targets {
    pub fn check(&self, names: &[String], start: std::time::Instant) -> Result<(), String> {
        probe::run(self, names, start)
    }

    pub fn endpoint(url: &str) -> Self {
        Self {
            endpoint: url.into(),
            servers: BTreeMap::new(),
        }
    }
}

const REQUEST: &str = "TEMET_WORK_READINESS";

pub fn directory(id: &str) -> PathBuf {
    PathBuf::from(format!("/tmp/temet-work-session-{id}"))
}

pub fn discard(id: &str) -> Result<(), String> {
    if !is_uuid(id) {
        return Err("invalid session directory".into());
    }
    match std::fs::remove_dir_all(directory(id)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("cannot remove private session directory".into()),
    }
}

impl Adapter {
    pub fn endpoint(resolve: fn(&Request) -> Result<Targets, String>) -> Self {
        Self {
            keys: &[],
            configure: None,
            resolve,
            pre_tool: None,
            checks_sign_in: false,
        }
    }

    pub fn attach(
        &self,
        effect: &mut Effect,
        table: Option<(Value, Selection)>,
        allocate: impl FnOnce() -> Option<String>,
    ) -> Result<(), String> {
        let Effect::Run {
            launch,
            runtime,
            program,
            resume,
            ..
        } = effect
        else {
            return Ok(());
        };
        let (session, selection) = table.unzip();
        let id = selection
            .as_ref()
            .map(|_| allocate().ok_or("cannot allocate a private session directory"))
            .transpose()?;
        let dir = id.as_deref().map(directory);
        let make = |p: &mut Program| {
            let settings = self
                .configure
                .zip(dir.as_deref())
                .map_or(Value::Null, |(configure, directory)| {
                    configure(p, directory)
                });
            let request = Request {
                model: launch.brief.model.clone(),
                selection: selection.clone(),
                directory: dir.clone(),
                settings,
            };
            Program {
                argv: vec!["temet-work".into(), "readiness".into(), runtime.clone()],
                env: vec![(REQUEST.into(), serde_json::to_string(&request).unwrap())],
            }
        };
        let resuming = match resume.as_deref_mut() {
            Some(ResumeRun::Try { program, .. } | ResumeRun::Fork { program, .. }) => {
                Some(make(program))
            }
            _ => None,
        };
        let cleanup = id.map(|id| Program {
            argv: vec!["temet-work".into(), "discard-session".into(), id],
            env: Vec::new(),
        });
        launch.check = Some(Box::new(Readiness {
            program: make(program),
            resuming,
            cleanup,
            session,
        }));
        Ok(())
    }
}

pub(super) fn schedule_check(runtime: &str, brief: &ScheduleBrief, program: &Program) -> Program {
    let request = Request {
        model: brief.model.clone(),
        selection: None,
        directory: None,
        settings: Value::Null,
    };
    let mut env = program.env.clone();
    env.push((REQUEST.into(), serde_json::to_string(&request).unwrap()));
    env.push((
        "TEMET_WORK_CHECK_CWD".into(),
        brief.folder.display().to_string(),
    ));
    Program {
        argv: vec!["temet-work".into(), "readiness".into(), runtime.into()],
        env,
    }
}

impl Harnesses {
    pub fn readiness(&self, id: &str) -> Result<(), String> {
        let adapter = self.checks.get(id).ok_or("endpoint unavailable")?;
        let request: Request = std::env::var(REQUEST)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .ok_or("missing readiness request")?;
        let cwd = std::env::var_os("TEMET_WORK_CHECK_CWD").ok_or("missing work folder")?;
        std::env::set_current_dir(cwd).map_err(|_| "cannot enter work folder")?;
        let start = std::time::Instant::now();
        let targets = (adapter.resolve)(&request)?;
        targets.check(
            request.selection.as_ref().map_or(&[], |s| s.mcp.as_slice()),
            start,
        )
    }

    pub fn pre_tool(&self, runtime: &str, input: &[u8], rules: &[u8]) -> Result<String, String> {
        let hook = self
            .checks
            .get(runtime)
            .and_then(|a| a.pre_tool)
            .ok_or("no pre-tool hook")?;
        Ok(hook(input, rules))
    }
}
