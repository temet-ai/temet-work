//! `temet-work check` reads the machine and project files, checks local
//! readiness and reports what would run and what needs fixing.

use std::path::Path;
use std::process::Command;

use temet_work_core::World;
use temet_work_core::files::{self, Authors};
use temet_work_core::launch::{Brief, Program, SignIn};
use temet_work_core::model::{Group, Role, Step};
use temet_work_core::settings::{Level, Scope, Value};

use crate::config::{self, AgentConf, Config};

#[derive(Clone, Copy, Debug)]
pub enum TokenError {
    Missing,
    Refused,
    Limited,
    Unavailable,
    Unsupported,
}

#[derive(Clone, Copy, Debug)]
pub enum DatabaseError {
    Configuration,
    Unavailable,
    Missing(&'static str),
    Incompatible,
    Unsupported,
}

/// What `check` asks of this machine; tests give a stand-in.
pub trait Here {
    /// Whether the runner answers, or None for a runner without a probe.
    fn runner(&self, id: &str) -> Option<bool>;
    fn github(&self) -> Result<(), TokenError>;
    /// Local sign-in status, or None when the runtime needs a manual check.
    fn sign_in(&self, runtime: &str) -> Result<Option<SignIn>, String>;
    fn database(&self, config: &Config, path: &Path) -> Result<(), DatabaseError>;
    /// The clone address of the checkout at `path`, or why there is none: the
    /// folder is missing, or it is not a git checkout.
    fn origin(&self, path: &Path) -> Result<String, String>;
    /// Whether `program` runs here: it answers `--version`.
    fn runs(&self, program: &str) -> Result<(), String>;
    /// The programs this platform needs for sandboxed commands.
    fn sandbox_needs(&self) -> &'static [&'static str];
    /// Whether an executable named `program` is on the search path.
    fn found(&self, program: &str) -> bool;
    /// The commit at the head of the default branch of the checkout at `path`,
    /// after a fetch, and its `.temet-work/config.toml` there, none when it has
    /// none; with the text of each file `paths` names at that commit.
    fn project_file(&self, path: &Path) -> Result<(String, Option<String>), String>;
    /// Whether anything is at `path`.
    fn exists(&self, path: &Path) -> bool;
}

/// This machine.
#[derive(Default)]
pub struct Local {
    pub extensions: crate::ext::Extensions,
}

/// `git -C path ARGS`, its standard output, or the first line it wrote to
/// standard error.
fn git(path: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .next()
            .unwrap_or("git failed")
            .to_string())
    }
}

impl Here for Local {
    fn runner(&self, id: &str) -> Option<bool> {
        match id {
            #[cfg(feature = "runner-herdr")]
            "herdr" => Some(herdr::runner::Herdr::default().ready().is_ok()),
            #[cfg(feature = "runner-tmux")]
            "tmux" => Some(tmux::runner::Tmux::default().server().version().is_ok()),
            _ => None,
        }
    }

    #[cfg(any(
        feature = "tracker-github",
        feature = "codehost-github",
        feature = "mirror-github"
    ))]
    fn github(&self) -> Result<(), TokenError> {
        use github::rest::{Api, Kind};
        let api = Api::from_env().map_err(|_| TokenError::Unavailable)?;
        let rt = api.rt().handle().map_err(|_| TokenError::Unavailable)?;
        match rt.block_on(api.sign_in_probe()) {
            Ok(true) => Ok(()),
            Ok(false) => Err(TokenError::Missing),
            Err(e) => Err(match e.kind {
                Kind::Denied => TokenError::Refused,
                Kind::RateLimit => TokenError::Limited,
                _ => TokenError::Unavailable,
            }),
        }
    }

    #[cfg(not(any(
        feature = "tracker-github",
        feature = "codehost-github",
        feature = "mirror-github"
    )))]
    fn github(&self) -> Result<(), TokenError> {
        Err(TokenError::Unsupported)
    }

    fn sign_in(&self, runtime: &str) -> Result<Option<SignIn>, String> {
        #[cfg(feature = "harness")]
        {
            crate::harnesses_with(&self.extensions)?.probe_sign_in(runtime)
        }
        #[cfg(not(feature = "harness"))]
        {
            Err(format!("no runtime {runtime} in this build"))
        }
    }

    #[cfg(feature = "store-postgres")]
    fn database(&self, config: &Config, path: &Path) -> Result<(), DatabaseError> {
        crate::database::ready(config, path)
    }

    #[cfg(not(feature = "store-postgres"))]
    fn database(&self, _: &Config, _: &Path) -> Result<(), DatabaseError> {
        Err(DatabaseError::Unsupported)
    }

    fn sandbox_needs(&self) -> &'static [&'static str] {
        if cfg!(target_os = "linux") {
            &["bwrap", "socat"]
        } else {
            &[]
        }
    }

    fn found(&self, program: &str) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| {
                dir.join(program)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
        })
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists() || path.is_symlink()
    }

    fn origin(&self, path: &Path) -> Result<String, String> {
        if !path.is_dir() {
            return Err("is not there".into());
        }
        if git(path, &["rev-parse", "--show-toplevel"]).map(|top| Path::new(&top) != path)
            != Ok(false)
        {
            return Err("is not the top of a git checkout".into());
        }
        git(path, &["config", "--get", "remote.origin.url"])
            .map_err(|_| "has no remote origin".into())
    }

    fn runs(&self, program: &str) -> Result<(), String> {
        let out = Command::new(program)
            .arg("--version")
            .output()
            .map_err(|e| format!("cannot start it: {e}"))?;
        if out.status.success() {
            return Ok(());
        }
        Err(String::from_utf8_lossy(&out.stderr)
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("it ended with an error")
            .to_string())
    }

    fn project_file(&self, path: &Path) -> Result<(String, Option<String>), String> {
        let _ = git(path, &["fetch", "--quiet", "origin"]);
        if git(
            path,
            &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
        )
        .is_err()
        {
            let _ = git(path, &["remote", "set-head", "origin", "--auto"]);
        }
        let commit = git(path, &["rev-parse", "origin/HEAD"])
            .map_err(|e| format!("has no default branch at origin: {e}"))?;
        let text = git(
            path,
            &["show", &format!("{commit}:{}", files::File::Project.path())],
        )
        .ok();
        Ok((commit, text))
    }
}

/// Whether `url`, a clone address, is the repository the code host calls `name`.
pub fn same_repo(url: &str, name: &str) -> bool {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = url
        .split_once("://")
        .map(|(_, rest)| rest.split_once('/').map_or("", |(_, p)| p))
        .or_else(|| url.split_once(':').map(|(_, p)| p))
        .unwrap_or(url);
    path.eq_ignore_ascii_case(name)
}

/// What `check` found: the text it prints, and each value that is not true
/// of this machine.
#[derive(Debug, Default)]
pub struct Report {
    /// The projects, agents and groups, in words.
    pub text: String,
    /// What is not true of this machine.
    pub untrue: Vec<String>,
}

impl Report {
    pub fn exit_code(&self) -> u8 {
        u8::from(!self.untrue.is_empty())
    }

    fn outcome(&mut self, label: &str, result: Result<&str, String>) {
        match result {
            Ok(message) => self.text.push_str(&format!("  {label}: {message}\n")),
            Err(message) => self.untrue.push(format!("{label}: {message}")),
        }
    }

    fn readiness(
        &mut self,
        config: &Config,
        path: &Path,
        world: &World,
        here: &dyn Here,
        github: bool,
    ) {
        self.text.push_str("Readiness\n");
        let runners = world.catalog.get("runner");
        let runner = config
            .settings
            .as_ref()
            .and_then(|s| s.get("runner"))
            .and_then(toml::Value::as_str)
            .or_else(|| runners?.default.as_deref());
        if let Some(id) = runner {
            let result = match here.runner(id) {
                Some(true) => Ok("ready"),
                Some(false) if id == "herdr" => Err(
                    "herdr-core did not answer. Run hc server start and hc server status".into(),
                ),
                Some(false) => Err("tmux -V failed. Install tmux and put it on PATH".into()),
                None if runners.is_some_and(|r| r.allowed.iter().any(|name| name == id)) => {
                    Ok("verify the runner manually on this machine")
                }
                None => Err(
                    "unavailable in this build. Choose an installed runner in [settings]".into(),
                ),
            };
            self.outcome(&format!("Runner {id}"), result);
        } else {
            self.outcome(
                "Runner",
                Err("no default. Set runner in [settings] to a runner in this build".into()),
            );
        }
        if github {
            self.outcome(
                "GitHub token",
                here.github().map(|()| "accepted").map_err(|e| {
                    match e {
                        TokenError::Missing => "missing. Set GITHUB_TOKEN or GH_TOKEN",
                        TokenError::Refused => "refused. Replace GITHUB_TOKEN or GH_TOKEN",
                        TokenError::Limited => {
                            "rate limited. Retry after the GitHub rate limit resets"
                        }
                        TokenError::Unavailable => {
                            "could not verify. Check the network and GH_HOST, then retry"
                        }
                        TokenError::Unsupported => "use a build with GitHub support",
                    }
                    .into()
                }),
            );
        }
        let runtimes: std::collections::BTreeSet<_> =
            started_here(config).map(|a| a.runtime.as_str()).collect();
        for runtime in runtimes {
            let result = match here.sign_in(runtime) {
                Ok(None) => Ok("verify sign-in manually on this machine"),
                Ok(Some(answer)) if answer.signed_in => Ok("signed in"),
                other => {
                    let why = if other.is_err() {
                        "could not verify"
                    } else {
                        "signed out"
                    };
                    let fix = match runtime {
                        "claude" => "Start claude and run /login",
                        "codex" => "Run codex login",
                        _ => "Check the runtime installation and sign in",
                    };
                    Err(format!("{why}. {fix}"))
                }
            };
            self.outcome(&format!("Sign-in {runtime}"), result);
        }
        let database = here.database(config, path).map(|()| "ready").map_err(|error| {
            match error {
                DatabaseError::Configuration => "check [store] database and its file:PATH or env:NAME in docs/user-guide/setup.md".into(),
                DatabaseError::Unavailable => "cannot connect or read migrations. Start PostgreSQL and check [store] database in docs/user-guide/setup.md".into(),
                DatabaseError::Missing(file) => format!(
                    "missing {file}. Run temet-workd migrate --config {}",
                    shell_word(&path.to_string_lossy())
                ),
                DatabaseError::Incompatible => "incompatible migration history. Check [store] database and use the build that applied the migrations".into(),
                DatabaseError::Unsupported => "use a build with PostgreSQL support".into(),
            }
        });
        self.outcome("Database", database);
    }
}

/// The brief `check` asks a runtime's program for: the agent's own runtime,
/// model and effort, and `permission`.
fn sample(a: &AgentConf, permission: &str) -> Brief {
    Brief {
        role: Role::Author,
        issue: None,
        task: "<the agent's brief>".into(),
        runtime: Some(a.runtime.clone()),
        model: Some(a.model.clone()),
        effort: a.effort.clone(),
        permission: permission.into(),
        folder: None,
        session_id: None,
        compact_at: None,
        subagent_model: None,
        sandbox: None,
    }
}

fn shell_word(a: &str) -> String {
    if !a.starts_with('#')
        && a.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:#".contains(c))
    {
        a.to_string()
    } else {
        format!("'{}'", a.replace('\'', "'\\''"))
    }
}

/// The program as a shell line.
fn line(p: &Program) -> String {
    p.argv
        .iter()
        .map(|a| shell_word(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether the daemon holds its machine file to this machine at start and on each
/// save: not under `TEMET_WORK_SANDBOX`, unless [`CHECK_HERE`] asks for it.
/// `temet-work check` always does.
pub fn checks_here() -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    !set("TEMET_WORK_SANDBOX") || set(CHECK_HERE)
}

/// Set, the daemon holds its file to this machine under the sandbox too: a
/// test of the refusal at start sets it.
pub const CHECK_HERE: &str = "TEMET_WORK_CHECK_HERE";

fn sandboxed(world: &World, group: &Group, role: Role) -> bool {
    let enabled = |scope: &Scope| {
        world
            .resolve(scope, Some(role), "sandbox")
            .is_some_and(|s| s.value == Value::Flag(true))
    };
    if matches!(role, Role::Investigator | Role::Analyst) {
        return enabled(&world.agent_scope(&group.id, None));
    }
    let repos = world.group_repos(group);
    let sources = world.group_sources(group);
    if group.milestones.is_empty() {
        return repos.into_iter().any(|p| enabled(&Scope::Project(p)))
            || world.settings.keys().any(|(scope, _, key)| {
                key == "sandbox"
                    && matches!(scope, Scope::Milestone { of, .. } if sources.contains(of))
                    && enabled(scope)
            });
    }
    group.milestones.iter().any(|m| {
        sources.iter().any(|source| {
            let milestone = Scope::Milestone {
                of: source.clone(),
                name: m.0.clone(),
            };
            let Some(setting) = world.resolve(&milestone, Some(role), "sandbox") else {
                return false;
            };
            if setting.level != Level::Milestone
                && let Some(area) = world.areas.get(source)
            {
                return area
                    .projects
                    .iter()
                    .any(|p| repos.contains(p) && enabled(&Scope::Project(p.clone())));
            }
            setting.value == Value::Flag(true)
        })
    })
}

/// The agents this machine may start.
fn started_here(config: &Config) -> impl Iterator<Item = &AgentConf> {
    config
        .agents
        .iter()
        .filter(|a| config.may_start(temet_work_core::world::LOCAL, &a.runtime))
}

fn sandbox_missing(config: &Config, here: &dyn Here) -> Vec<String> {
    let needs = here.sandbox_needs();
    if needs.is_empty() || !started_here(config).any(|a| a.runtime == "claude") {
        return Vec::new();
    }
    let events = config.events(&World::default());
    if !events.iter().any(|e| {
        matches!(
            e,
            temet_work_core::Event::SettingSet { key, value: Value::Flag(true), .. }
                if key == "sandbox"
        )
    }) {
        return Vec::new();
    }
    let (world, _) = World::replay(&events);
    let groups: Vec<_> = world
        .groups
        .values()
        .filter(|g| {
            g.agents.iter().any(|(&role, agent)| {
                let mut ladder = std::iter::successors(agent.escalate_to.as_deref(), |a| {
                    a.escalate_to.as_deref()
                });
                let claude = agent.runtime == "claude"
                    || (role == Role::Author && ladder.any(|a| a.runtime == "claude"))
                    || config
                        .route_agents(temet_work_core::route::Who::Role(role))
                        .iter()
                        .any(|(_, a)| a.runtime == "claude");
                claude && sandboxed(&world, g, role)
            })
        })
        .collect();
    let mut out = Vec::new();
    if groups.is_empty() {
        return out;
    }
    for program in needs.iter().filter(|p| !here.found(p)) {
        for group in &groups {
            out.push(format!(
                "group {} runs claude agents with the sandbox on, but {program} is missing from PATH. Install bubblewrap and socat",
                group.id
            ));
        }
    }
    out
}

/// Each value of `config` that is not true of this machine: a checkout that is
/// missing or not the project's repository, or an agent whose program does not
/// run here. `program` gives the program a brief would start.
pub fn untrue(
    config: &Config,
    here: &dyn Here,
    program: &dyn Fn(&Brief) -> Result<Program, String>,
) -> Vec<String> {
    let mut out = Vec::new();
    for p in &config.projects {
        if p.clones && !here.exists(Path::new(&p.path)) {
            continue;
        }
        match here.origin(Path::new(&p.path)) {
            Err(e) => out.push(format!("project {}: {} {e}", p.id, p.path)),
            Ok(url) if !same_repo(&url, &p.name) => out.push(format!(
                "project {}: {} is a checkout of {url}, not of {}:{}",
                p.id, p.path, p.host, p.name
            )),
            Ok(_) => {}
        }
    }
    for a in config
        .accounts
        .iter()
        .filter(|a| a.machine == temet_work_core::world::LOCAL)
    {
        if !here.exists(Path::new(&a.folder)) {
            out.push(format!(
                "account {}: its folder {} does not exist; sign in there first with its \
                 runtime's folder variable set to it",
                a.id, a.folder
            ));
        }
    }
    for a in &config.agents {
        match program(&sample(a, "auto")) {
            Err(e) => out.push(format!("agent {}: {e}", a.id)),
            Ok(p) => {
                let name = p.argv.first().cloned().unwrap_or_default();
                if !config.may_start(temet_work_core::world::LOCAL, &a.runtime) {
                    continue;
                }
                if let Err(e) = here.runs(&name) {
                    out.push(format!(
                        "agent {}: its runtime {}'s program {name} does not run here: {e}",
                        a.id, a.runtime
                    ));
                }
            }
        }
    }
    out.extend(sandbox_missing(config, here));
    out
}

/// Reads the machine file `text` against `world` (the build's catalog) and
/// this machine, and says what would run and what is not true.
pub fn check(
    path: &Path,
    text: &str,
    world: &World,
    here: &dyn Here,
    program: &dyn Fn(&Brief) -> Result<Program, String>,
    extension_error: Option<String>,
) -> Report {
    let mut r = Report::default();
    r.untrue.extend(extension_error);
    let config = match Config::read(text) {
        Ok(c) => c,
        Err(e) => {
            let fix = match &e {
                config::Fault::Routes(why) => {
                    format!("{}. See Routes in docs/configuration.md", why.said)
                }
                config::Fault::Other(why) if why.starts_with("[store]") => {
                    "Check [store] database and its file:PATH or env:NAME in docs/user-guide/setup.md".into()
                }
                config::Fault::Other(_) => "Cannot parse the machine file. Check its syntax and settings in docs/configuration.md".into(),
            };
            r.text = format!("Not true of this machine:\n  - {fix}\n");
            r.untrue.push(e.to_string());
            return r;
        }
    };
    let root = config::worktrees_of(world);
    r.untrue.extend(config.paths_refused(&root));
    r.untrue.extend(config.build_refused(world));
    let permission = config
        .settings
        .as_ref()
        .and_then(|s| s.get("permission"))
        .and_then(toml::Value::as_str)
        .unwrap_or("auto")
        .to_string();
    let mut github = false;
    let text = &mut r.text;
    text.push_str("Projects\n");
    for p in &config.projects {
        github |= p.host == "github";
        text.push_str(&format!("  {}: {}:{}\n", p.id, p.host, p.name));
        let mut places = vec![("this machine".to_string(), &p.path, p.authors, p.clones)];
        places.extend(
            p.checkouts
                .iter()
                .map(|c| (c.machine.clone(), &c.path, c.authors, c.clones)),
        );
        let missing = p.clones && !here.exists(Path::new(&p.path));
        for (n, (machine, path, authors, clones)) in places.into_iter().enumerate() {
            let how = match authors {
                Authors::Main => "one author in it, while it is clean on its default branch".into(),
                Authors::Worktrees(n) => format!(
                    "{n} author{}, each in a worktree of it under {}",
                    if n == 1 { "" } else { "s" },
                    root.join(&p.id).display()
                ),
            };
            let clone = match (clones, n == 0 && missing) {
                (true, true) => format!(
                    "; not there yet: the daemon clones {}:{} into it before the first author",
                    p.host, p.name
                ),
                (true, false) => format!(
                    "; the daemon clones {}:{} into it when it is not there",
                    p.host, p.name
                ),
                _ => String::new(),
            };
            text.push_str(&format!("    {path} on {machine}: {how}{clone}\n"));
        }
        if missing {
            continue;
        }
        match here.project_file(Path::new(&p.path)) {
            Err(e) => text.push_str(&format!("    its own file: not read: {e}\n")),
            Ok((commit, None)) => text.push_str(&format!(
                "    no {} at {}: every key takes its default (setup none)\n",
                files::File::Project.path(),
                &commit[..commit.len().min(12)]
            )),
            Ok((commit, Some(file))) => match files::parse_project(&file) {
                Err(e) => r.untrue.push(format!(
                    "project {}: its {} at {}: {e}",
                    p.id,
                    files::File::Project.path(),
                    &commit[..commit.len().min(12)]
                )),
                Ok(f) => {
                    github |= f.tracker.as_deref() == Some("github");
                    let value = |key: &str| {
                        f.settings
                            .iter()
                            .find(|(_, k, _)| k == key)
                            .map(|(_, _, v)| v.to_string())
                    };
                    let builtin = |key: &str| {
                        temet_work_core::settings::builtin(key)
                            .map_or_else(|| "none".to_string(), |v: Value| v.to_string())
                    };
                    let briefs: Vec<&str> = f.briefs.keys().map(|r| r.name()).collect();
                    text.push_str(&format!(
                        "    its {} at {}: tracker {}, ci {}, merge {}, setup {}, briefs {}\n",
                        files::File::Project.path(),
                        &commit[..commit.len().min(12)],
                        f.tracker.as_deref().unwrap_or(&p.host),
                        value("ci").unwrap_or_else(|| builtin("ci")),
                        value("merge").unwrap_or_else(|| builtin("merge")),
                        value("setup").unwrap_or_else(|| "none".into()),
                        if briefs.is_empty() {
                            "none".to_string()
                        } else {
                            briefs.join(", ")
                        }
                    ));
                }
            },
        }
    }
    text.push_str("Agents\n");
    for a in &config.agents {
        let effort = a
            .effort
            .as_ref()
            .map_or_else(String::new, |e| format!(" {e}"));
        let started = program(&sample(a, &permission))
            .map_or_else(|e| format!("cannot start: {e}"), |p| line(&p));
        text.push_str(&format!(
            "  {}: {} {}{effort}: {started}\n",
            a.id, a.runtime, a.model
        ));
    }
    text.push_str("Groups\n");
    for g in &config.groups {
        let does: Vec<&str> = g.does.iter().map(|s| s.name()).collect();
        let milestones = if g.milestones.is_empty() {
            "every milestone".to_string()
        } else {
            format!("milestones {}", g.milestones.join(", "))
        };
        let agents: Vec<String> = config
            .agents_of(g)
            .iter()
            .map(|(role, a)| format!("{} {}", role.name(), a.id))
            .collect();
        let refining = if g.does.contains(&Step::Refine) {
            format!("; {} refining at once", g.refining_at_once)
        } else {
            String::new()
        };
        let mut from: Vec<&str> = g.projects.iter().map(String::as_str).collect();
        from.extend(g.areas.iter().map(String::as_str));
        text.push_str(&format!(
            "  {}: does {} for {}; {milestones}{refining}; {}\n",
            g.id,
            does.join(", "),
            from.join(", "),
            agents.join(", ")
        ));
    }
    if !config.routes.is_empty() {
        text.push_str("Routes\n");
        text.push_str(&config.routes_text(&|id| {
            let agent = config.agents.iter().find(|a| a.id == id);
            agent.map_or_else(String::new, |a| {
                program(&sample(a, &permission))
                    .map_or_else(|e| format!("cannot start: {e}"), |p| line(&p))
            })
        }));
    }
    text.push_str(&config.summaries_text(world));
    if !config.accounts.is_empty() {
        text.push_str("Accounts\n");
        for a in &config.accounts {
            text.push_str(&format!(
                "  {}: {} on {}, folder {}\n",
                a.id, a.runtime, a.machine, a.folder
            ));
        }
    }
    if !config.variants.is_empty() {
        text.push_str("Variants\n");
        for v in &config.variants {
            let pieces: Vec<String> = v
                .pieces
                .iter()
                .map(|p| format!("{} {} {}", p.place.word(), p.action.word(), p.path))
                .collect();
            text.push_str(&format!("  {}: {}\n", v.id, pieces.join("; ")));
        }
    }
    r.untrue.extend(untrue(&config, here, program));
    r.readiness(&config, path, world, here, github);
    let text = &mut r.text;
    if r.untrue.is_empty() {
        text.push_str("Every value is true of this machine.\n");
    } else {
        text.push_str("Not true of this machine:\n");
        for u in &r.untrue {
            text.push_str(&format!("  - {}\n", u.replace('\n', "\n    ")));
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const CONFIG: &str = "/home/vimes/watch config.toml";

    fn check(
        text: &str,
        world: &World,
        here: &dyn Here,
        program: &dyn Fn(&Brief) -> Result<Program, String>,
    ) -> Report {
        super::check(Path::new(CONFIG), text, world, here, program, None)
    }

    /// A machine where `checkouts` are checkouts of the named repositories and
    /// `programs` run.
    struct Fake {
        checkouts: BTreeMap<&'static str, &'static str>,
        programs: Vec<&'static str>,
        file: Option<&'static str>,
        lookups: std::cell::RefCell<Vec<String>>,
        calls: std::cell::RefCell<Vec<String>>,
        runner: Option<bool>,
        token: Result<(), TokenError>,
        auth: BTreeMap<&'static str, Result<Option<SignIn>, String>>,
        database: Result<(), DatabaseError>,
    }

    impl Here for Fake {
        fn runner(&self, id: &str) -> Option<bool> {
            self.calls.borrow_mut().push(format!("runner {id}"));
            self.runner
        }

        fn github(&self) -> Result<(), TokenError> {
            self.calls.borrow_mut().push("github".into());
            self.token
        }

        fn sign_in(&self, runtime: &str) -> Result<Option<SignIn>, String> {
            self.calls.borrow_mut().push(format!("sign-in {runtime}"));
            self.auth.get(runtime).cloned().unwrap_or(Ok(None))
        }

        fn database(&self, config: &Config, path: &Path) -> Result<(), DatabaseError> {
            self.calls.borrow_mut().push(format!(
                "database {} {}",
                path.display(),
                config.store_database.as_deref().unwrap_or_default()
            ));
            self.database
        }

        fn sandbox_needs(&self) -> &'static [&'static str] {
            &["bwrap", "socat"]
        }
        fn found(&self, program: &str) -> bool {
            self.lookups.borrow_mut().push(program.into());
            self.programs.contains(&program)
        }

        fn exists(&self, path: &Path) -> bool {
            self.checkouts
                .contains_key(path.to_str().unwrap_or_default())
        }
        fn origin(&self, path: &Path) -> Result<String, String> {
            self.checkouts
                .get(path.to_str().unwrap_or_default())
                .map(|u| (*u).to_string())
                .ok_or_else(|| "is not there".into())
        }
        fn runs(&self, program: &str) -> Result<(), String> {
            if self.programs.contains(&program) {
                Ok(())
            } else {
                Err("No version is set for shim".into())
            }
        }
        fn project_file(&self, _: &Path) -> Result<(String, Option<String>), String> {
            Ok(("4f1c0a2e9b7d3c5a1e0f".into(), self.file.map(String::from)))
        }
    }

    fn program(b: &Brief) -> Result<Program, String> {
        let mut argv = vec![b.runtime.clone().unwrap_or_default()];
        argv.extend(b.model.iter().map(|m| format!("--model={m}")));
        argv.push(b.task.clone());
        Ok(Program {
            argv,
            env: Vec::new(),
        })
    }

    const FILE: &str = r#"
[[project]]
id = "rota"
repo = "github:ankh-morpork/rota"
path = "/home/vimes/src/rota"
authors = 3

[[agent]]
id = "deep"
runtime = "claude"
model = "opus"
effort = "high"

[[agent]]
id = "wide"
runtime = "gemini"
model = "gemini-2.5-pro"

[[group]]
id = "watch"
projects = ["rota"]
milestones = ["Next"]
does = ["refine", "author", "review", "arbitrate"]
agent = "deep"
agents = { reviewer = "wide" }
"#;

    fn world() -> World {
        World {
            worktrees: Some("/srv/worktrees".into()),
            catalog: [(
                "runner".into(),
                temet_work_core::settings::Choice {
                    key: "runner".into(),
                    allowed: vec!["herdr".into(), "tmux".into(), "clacks".into()],
                    default: Some("herdr".into()),
                    takes: Default::default(),
                    accounts: vec![],
                    resumes: vec![],
                },
            )]
            .into(),
            ..World::default()
        }
    }

    #[test]
    fn check_prints_what_is_true_and_names_everything_that_is_not() {
        cases![
            prints_each_project_agent_and_group_and_names_nothing_when_all_is_true,
            names_an_accounts_folder_that_is_not_on_this_machine,
            names_a_missing_or_wrong_checkout_and_a_program_that_does_not_run,
            a_missing_checkout_the_daemon_clones_is_not_refused_and_one_there_is_checked,
            a_clone_address_is_matched_to_the_repository_in_any_form,
            names_every_effort_and_permission_a_runtime_does_not_take_in_one_run,
            names_every_path_refused_in_one_run,
            requires_sandbox_programs_only_for_sandboxed_claude_agents,
            routes_show_what_starts_on_each_machine_and_what_is_never_used,
            check_reports_local_readiness_and_fixes,
        ];
    }

    fn routes_show_what_starts_on_each_machine_and_what_is_never_used() {
        let text = format!(
            "{FILE}
[settings]
summary_model = \"gemini:flash-lite\"

[[agent]]
id = \"spare\"
runtime = \"claude\"
model = \"haiku\"
escalate_to = \"deep\"

[[project]]
id = \"post\"
repo = \"github:ankh-morpork/post\"
path = \"/home/vimes/src/post\"

[[project.checkout]]
machine = \"quirm\"
path = \"/srv/post\"

[[machine]]
id = \"local\"
runtimes = [\"claude\"]

[[route]]
id = \"reviews\"
roles = [\"reviewer\"]
use = [\"spare\", \"wide\", \"deep\"]

[[route]]
id = \"all-reviews\"
priority = 1
roles = [\"reviewer\", \"arbiter\"]
use = [\"wide\", \"deep\"]

[[route]]
id = \"authors\"
roles = [\"author\"]
stages = [\"mend\"]
use = [\"spare\", \"wide\", \"deep\"]

[[route]]
id = \"notes\"
roles = [\"summary\"]
machines = [\"local\"]
use = [\"spare\"]
"
        );
        let here = Fake {
            programs: vec!["claude"],
            ..watch()
        };
        let tied = text.replace("priority = 1\n", "");
        let names = text.replace("stages = [\"mend\"]", "projects = [\"hush-hush\"]");
        for (bad, said, hidden) in [
            (
                tied,
                "routes reviews and all-reviews can both match the same start, and both have \
                 priority 0: give the one to follow a higher priority",
                "hush",
            ),
            (
                names,
                "route authors names a project that the file does not list",
                "hush-hush",
            ),
            (
                text.replace("id = \"authors\"", "id = \"hush hush\""),
                "a [[route]]'s id takes letters, digits, -, _ and ., and starts with a letter or \
                 digit",
                "hush hush",
            ),
        ] {
            let report = check(&bad, &world(), &here, &program);
            assert_eq!(
                report.text,
                format!(
                    "Not true of this machine:\n  - {said}. See Routes in docs/configuration.md\n"
                )
            );
            assert!(!report.text.contains(hidden) && report.untrue.len() == 1);
        }
        let report = check(&text, &world(), &here, &program);
        let routes = report.text.split("Routes\n").nth(1).unwrap();
        let routes = routes.split("Readiness").next().unwrap();
        for said in [
            "  all-reviews: priority 1; roles reviewer, arbiter; use wide, then deep\n    \
             on this machine: deep: claude --model=opus",
            "    on quirm: wide: gemini --model=gemini-2.5-pro",
            "      deep: only for an issue, workflow or experiment that names claude\n",
            "  reviews: priority 0; roles reviewer; use spare, then wide, then deep\n    \
             never used: route all-reviews matches all of it with a higher priority\n",
            "      deep: never used there, spare runs claude before it\n",
            "    spare escalates to deep\n",
            "  notes: priority 0; roles summary; machines local; use spare\n    on this machine: \
             spare: claude haiku\n",
            "    stage and reviewer names are not checked here; temet-work settings ISSUE says",
        ] {
            assert!(routes.contains(said), "{said}\nin\n{routes}");
        }
        assert!(
            report.text.contains(
                "Summaries\n  summary_model gemini:flash-lite: cannot start: this machine may \
                 not start gemini\n"
            ),
            "{}",
            report.text
        );
        assert!(
            !report.untrue.iter().any(|u| u.contains("gemini")),
            "gemini is not for this machine: {:?}",
            report.untrue
        );
    }

    fn watch() -> Fake {
        Fake {
            checkouts: [(
                "/home/vimes/src/rota",
                "git@example.com:ankh-morpork/rota.git",
            )]
            .into(),
            programs: vec!["claude", "gemini"],
            file: None,
            lookups: Default::default(),
            calls: Default::default(),
            runner: Some(true),
            token: Ok(()),
            auth: [
                ("claude", Ok(Some(SignIn::yes()))),
                ("codex", Ok(Some(SignIn::yes()))),
            ]
            .into(),
            database: Ok(()),
        }
    }

    fn check_reports_local_readiness_and_fixes() {
        const STORE: &str = "\n[store]\ndatabase = \"env:WATCH_DATABASE\"\n";
        const AGENTS: &str = r#"
[[agent]]
id = "carrot"
runtime = "codex"
model = "gpt-5-codex"

[[agent]]
id = "angua"
runtime = "claude"
model = "opus"
"#;
        const CLACKS: &str = r#"
[[project]]
id = "clacks"
repo = "github:ankh-morpork/clacks"

[[machine]]
id = "local"
sessions = 2
commands = 1

[[machine.checkout]]
project = "clacks"
folders_in = "/home/vimes/src"
"#;
        let base = format!("{FILE}{AGENTS}{CLACKS}{STORE}");
        let unavailable = || Fake {
            runner: Some(false),
            ..watch()
        };
        let mut claude = watch();
        claude
            .auth
            .insert("claude", Ok(Some(SignIn::no("private"))));
        let mut codex = watch();
        codex.auth.insert("codex", Ok(Some(SignIn::no("private"))));
        let mut error = watch();
        error.auth.insert("codex", Err("private".into()));
        let mut several = watch();
        several.runner = Some(false);
        several.token = Err(TokenError::Refused);
        several
            .auth
            .insert("claude", Ok(Some(SignIn::no("private"))));
        several.database = Err(DatabaseError::Unavailable);
        const HERDR: &str =
            "Runner herdr: herdr-core did not answer. Run hc server start and hc server status";
        const REFUSED: &str = "GitHub token: refused. Replace GITHUB_TOKEN or GH_TOKEN";
        const CLAUDE: &str = "Sign-in claude: signed out. Start claude and run /login";
        const DATABASE: &str = "Database: cannot connect or read migrations. Start PostgreSQL and check [store] database in docs/user-guide/setup.md";
        for (case, runner, mut here, failures) in [
            ("all pass", "herdr", watch(), vec![]),
            ("tmux ready", "tmux", watch(), vec![]),
            ("no socket", "herdr", unavailable(), vec![HERDR]),
            (
                "no tmux",
                "tmux",
                unavailable(),
                vec!["Runner tmux: tmux -V failed. Install tmux and put it on PATH"],
            ),
            (
                "no token",
                "herdr",
                Fake {
                    token: Err(TokenError::Missing),
                    ..watch()
                },
                vec!["GitHub token: missing. Set GITHUB_TOKEN or GH_TOKEN"],
            ),
            (
                "refused",
                "herdr",
                Fake {
                    token: Err(TokenError::Refused),
                    ..watch()
                },
                vec![REFUSED],
            ),
            ("claude signed out", "herdr", claude, vec![CLAUDE]),
            (
                "codex signed out",
                "herdr",
                codex,
                vec!["Sign-in codex: signed out. Run codex login"],
            ),
            (
                "probe failed",
                "herdr",
                error,
                vec!["Sign-in codex: could not verify. Run codex login"],
            ),
            (
                "database refused",
                "herdr",
                Fake {
                    database: Err(DatabaseError::Unavailable),
                    ..watch()
                },
                vec![DATABASE],
            ),
            (
                "migration",
                "herdr",
                Fake {
                    database: Err(DatabaseError::Missing("20261202180000_initial.sql")),
                    ..watch()
                },
                vec![
                    "Database: missing 20261202180000_initial.sql. Run temet-workd migrate --config '/home/vimes/watch config.toml'",
                ],
            ),
            (
                "all fail",
                "herdr",
                several,
                vec![HERDR, REFUSED, CLAUDE, DATABASE],
            ),
            (
                "extension",
                "clacks",
                Fake {
                    runner: None,
                    ..watch()
                },
                vec![],
            ),
        ] {
            here.programs.push("codex");
            let file = if runner == "herdr" {
                base.clone()
            } else {
                format!("{base}\n[settings]\nrunner = \"{runner}\"\n")
            };
            let report = check(&file, &world(), &here, &program);
            assert_eq!(
                report.exit_code(),
                u8::from(!failures.is_empty()),
                "{case}: {}",
                report.text
            );
            assert_eq!(report.untrue, failures, "{case}: {}", report.text);
            assert_eq!(
                here.calls.take(),
                [
                    format!("runner {runner}"),
                    "github".into(),
                    "sign-in claude".into(),
                    "sign-in codex".into(),
                    "sign-in gemini".into(),
                    format!("database {CONFIG} env:WATCH_DATABASE")
                ],
                "{case}"
            );
            assert!(!report.text.contains("private"), "{case}");
            for success in [
                if runner == "clacks" {
                    "Runner clacks: verify the runner manually on this machine"
                } else if runner == "tmux" {
                    "Runner tmux: ready"
                } else {
                    "Runner herdr: ready"
                },
                "GitHub token: accepted",
                "Sign-in claude: signed in",
                "Sign-in codex: signed in",
                "Sign-in gemini: verify sign-in manually on this machine",
                "Database: ready",
            ] {
                let key = success.split_once(':').unwrap().0;
                let expected = failures
                    .iter()
                    .copied()
                    .find(|f| f.starts_with(key))
                    .unwrap_or(success);
                assert_eq!(
                    report.text.matches(&format!("{key}:")).count(),
                    1,
                    "{case}: {}",
                    report.text
                );
                assert!(
                    report.text.lines().any(|line| line.ends_with(expected)),
                    "{case}: {expected}\n{}",
                    report.text
                );
            }
        }
        let gitlab = FILE.replace("github:", "gitlab:");
        let uncloned = format!("{CLACKS}{STORE}");
        for (case, text, file, expected) in [
            ("no GitHub", gitlab.as_str(), None, 0),
            (
                "tracker only",
                gitlab.as_str(),
                Some("[project]\ntracker = \"github\""),
                1,
            ),
            ("not cloned", uncloned.as_str(), None, 1),
        ] {
            let here = Fake { file, ..watch() };
            let report = check(text, &world(), &here, &program);
            assert_eq!(report.exit_code(), 0, "{case}: {}", report.text);
            assert_eq!(
                here.calls.take().iter().filter(|s| *s == "github").count(),
                expected,
                "{case}"
            );
            assert_eq!(
                report.text.matches("GitHub token:").count(),
                expected,
                "{case}"
            );
        }
    }

    fn requires_sandbox_programs_only_for_sandboxed_claude_agents() {
        let on = format!("{FILE}\n[settings]\nsandbox = true");
        let rota = FILE.replace(
            "authors = 3",
            "authors = 3\n[project.settings.author]\nsandbox = true",
        );
        let with_city = format!(
            r#"{rota}
areas = ["city"]

[[milestone]]
of = "rota"
name = "Next"
[milestone.settings.author]
sandbox = false

[[area]]
id = "city"
projects = ["clacks"]
tracker = "github"
tracker_project = "ankh-morpork/city"

[[project]]
id = "clacks"
repo = "github:ankh-morpork/clacks"
path = "/home/vimes/src/clacks"
"#
        );
        let mut here = watch();
        here.checkouts.insert(
            "/home/vimes/src/clacks",
            "git@example.com:ankh-morpork/clacks.git",
        );
        for file in [
            format!("{FILE}\n[settings]\nsandbox = false"),
            format!("{FILE}\n[settings.reviewer]\nsandbox = true"),
            with_city.clone(),
            format!(
                "{on}\n[[milestone]]\nof = \"rota\"\nname = \"Next\"\n[milestone.settings]\nsandbox = false"
            ),
            on.replace("agent = \"deep\"", "agent = \"wide\""),
        ] {
            let report = check(&file, &world(), &here, &program);
            assert!(report.untrue.is_empty(), "{file}: {:?}", report.untrue);
            assert!(here.lookups.take().is_empty(), "{file}");
        }
        let report = check(&on, &world(), &here, &program);
        assert_eq!(here.lookups.take(), ["bwrap", "socat"]);
        assert_eq!(report.untrue.len(), 2, "{:?}", report.untrue);
        for (line, name) in report.untrue.iter().zip(["bwrap", "socat"]) {
            assert!(
                line.contains("group watch") && line.contains(name),
                "{line}"
            );
        }
        here.programs.push("socat");
        for file in [
            format!("{FILE}\n[settings.author]\nsandbox = true"),
            format!(
                "{FILE}\n[[milestone]]\nof = \"rota\"\nname = \"Next\"\n[milestone.settings.author]\nsandbox = true"
            ),
            rota,
            format!("{with_city}\n[project.settings.author]\nsandbox = true"),
        ] {
            let report = check(&file, &world(), &here, &program);
            assert_eq!(here.lookups.take(), ["bwrap", "socat"], "{file}");
            assert_eq!(report.untrue.len(), 1, "{file}: {:?}", report.untrue);
            assert!(report.untrue[0].contains("bwrap"), "{}", report.text);
        }
        here.programs.push("bwrap");
        let report = check(&on, &world(), &here, &program);
        assert_eq!(here.lookups.take(), ["bwrap", "socat"]);
        assert!(report.untrue.is_empty(), "{:?}", report.untrue);
    }

    fn prints_each_project_agent_and_group_and_names_nothing_when_all_is_true() {
        let here = Fake {
            file: Some("[checkout]\nsetup = \"uv sync\"\n"),
            ..watch()
        };
        let r = check(FILE, &world(), &here, &program);
        assert!(r.untrue.is_empty(), "{:?}", r.untrue);
        for said in [
            "rota: github:ankh-morpork/rota",
            "/home/vimes/src/rota on this machine: 3 authors, each in a worktree of it under /srv/worktrees/rota",
            "setup uv sync",
            "deep: claude opus high: claude --model=opus '<the agent'\\''s brief>'",
            "watch: does refine, author, review, arbitrate for rota; milestones Next; 1 refining at once; refiner deep, author deep, reviewer wide, arbiter deep",
            "Every value is true of this machine.",
        ] {
            assert!(r.text.contains(said), "{said}:\n{}", r.text);
        }
    }

    fn names_an_accounts_folder_that_is_not_on_this_machine() {
        let file = format!(
            "{FILE}\n[[account]]\nid = \"work\"\nruntime = \"claude\"\nfolder = \"/home/vimes/.claude-work\"\n\n\
             [[account]]\nid = \"far\"\nruntime = \"claude\"\nmachine = \"lancre\"\nfolder = \"/home/vimes/.claude-far\"\n"
        )
        .replace(
            "authors = 3\n",
            "authors = 3\n\n[[project.checkout]]\nmachine = \"lancre\"\npath = \"/srv/rota\"\n",
        );
        let here = watch();
        let r = check(&file, &world(), &here, &program);
        assert!(
            r.text.contains(
                "Accounts\n  work: claude on local, folder /home/vimes/.claude-work\n  \
                 far: claude on lancre, folder /home/vimes/.claude-far\n"
            ),
            "{}",
            r.text
        );
        assert_eq!(
            r.untrue,
            [
                "account work: its folder /home/vimes/.claude-work does not exist; sign in there \
              first with its runtime's folder variable set to it"
            ],
            "an account on another machine is not looked for here"
        );
    }

    fn names_a_missing_or_wrong_checkout_and_a_program_that_does_not_run() {
        let here = Fake {
            checkouts: [("/home/vimes/src/rota", "https://github.com/klatch/rota")].into(),
            programs: vec!["claude"],
            file: Some("[checks]\nretries = 2\n"),
            ..watch()
        };
        let r = check(FILE, &world(), &here, &program);
        for said in [
            "project rota: /home/vimes/src/rota is a checkout of https://github.com/klatch/rota, not of github:ankh-morpork/rota",
            "agent wide: its runtime gemini's program gemini does not run here: No version is set for shim",
            "project rota: its .temet-work/config.toml at 4f1c0a2e9b7d: [checks] retries",
        ] {
            assert!(
                r.untrue.iter().any(|u| u.contains(said)),
                "{said}: {:?}",
                r.untrue
            );
        }
        assert!(r.text.contains("Not true of this machine:"), "{}", r.text);
        let gone = Fake {
            checkouts: BTreeMap::new(),
            ..watch()
        };
        let r = check(FILE, &world(), &gone, &program);
        assert_eq!(
            r.untrue,
            ["project rota: /home/vimes/src/rota is not there"]
        );
    }

    fn a_missing_checkout_the_daemon_clones_is_not_refused_and_one_there_is_checked() {
        let file = FILE.replace(
            "path = \"/home/vimes/src/rota\"",
            "folders_in = \"/home/vimes/src\"",
        );
        let gone = Fake {
            checkouts: BTreeMap::new(),
            file: Some("[checks]\nretries = 2\n"),
            ..watch()
        };
        let r = check(&file, &world(), &gone, &program);
        assert!(r.untrue.is_empty(), "{:?}", r.untrue);
        assert!(
            r.text.contains(
                "/home/vimes/src/rota on this machine: 3 authors, each in a worktree of it under \
                 /srv/worktrees/rota; not there yet: the daemon clones \
                 github:ankh-morpork/rota into it before the first author"
            ),
            "{}",
            r.text
        );
        let other = Fake {
            checkouts: [("/home/vimes/src/rota", "https://github.com/klatch/rota")].into(),
            ..watch()
        };
        let r = check(&file, &world(), &other, &program);
        assert_eq!(
            r.untrue,
            [
                "project rota: /home/vimes/src/rota is a checkout of https://github.com/klatch/rota, not of github:ankh-morpork/rota"
            ]
        );
    }

    fn a_clone_address_is_matched_to_the_repository_in_any_form() {
        for url in [
            "https://github.com/ankh-morpork/rota.git",
            "https://github.com/ankh-morpork/rota",
            "git@github.com:ankh-morpork/rota.git",
            "ssh://git@github.com/ankh-morpork/rota",
        ] {
            assert!(same_repo(url, "ankh-morpork/rota"), "{url}");
        }
        assert!(!same_repo(
            "https://github.com/klatch/rota",
            "ankh-morpork/rota"
        ));
    }

    fn names_every_effort_and_permission_a_runtime_does_not_take_in_one_run() {
        use temet_work_core::settings::{Choice, Takes};
        let mut w = world();
        w.catalog.insert(
            "runtime".into(),
            Choice {
                key: "runtime".into(),
                allowed: vec!["claude".into(), "gemini".into()],
                default: Some("claude".into()),
                takes: [
                    (
                        "claude".to_string(),
                        Takes {
                            models: vec!["opus".into()],
                            efforts: vec!["low".into(), "high".into()],
                            permissions: vec!["auto".into(), "plan".into()],
                        },
                    ),
                    ("gemini".to_string(), Takes::default()),
                ]
                .into(),
                accounts: Vec::new(),
                resumes: Vec::new(),
            },
        );
        let file = FILE
            .replace("effort = \"high\"", "effort = \"turbo\"")
            .replace(
                "model = \"gemini-2.5-pro\"",
                "model = \"gemini-2.5-pro\"\neffort = \"high\"",
            )
            + "\n[settings]\npermission = \"bypassPermissions\"\n";
        let here = watch();
        let r = check(&file, &w, &here, &program);
        for said in [
            "agent deep: turbo is not an effort claude takes; it takes low, high",
            "agent wide: gemini takes no effort",
            "permission bypassPermissions is not one claude takes",
        ] {
            assert!(
                r.untrue.iter().any(|u| u.contains(said)),
                "{said}: {:?}",
                r.untrue
            );
        }
        assert!(r.untrue.len() >= 3, "{:?}", r.untrue);
    }

    fn names_every_path_refused_in_one_run() {
        let file = format!(
            "{FILE}\n[[project]]\nid = \"klatch\"\nrepo = \"github:klatch/klatch\"\npath = \"/home/vimes/src/rota\"\n\n\
             [[project]]\nid = \"ephebe\"\nrepo = \"github:ephebe/ephebe\"\npath = \"/srv/worktrees/ephebe\"\n"
        );
        let here = watch();
        let r = check(&file, &world(), &here, &program);
        for said in [
            "project rota and project klatch share the path /home/vimes/src/rota",
            "project ephebe: /srv/worktrees/ephebe and /srv/worktrees",
        ] {
            assert!(
                r.untrue.iter().any(|u| u.contains(said)),
                "{said}: {:?}",
                r.untrue
            );
        }
    }
}
