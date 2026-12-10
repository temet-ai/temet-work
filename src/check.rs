//! `temet-work check`: reads the machine file and each project's own file at
//! the head of its default branch and, starting nothing, prints each project
//! with its checkouts, authors and setup, each agent with the program and
//! arguments it would start, and each group with its stages, milestones and
//! agents. It names every value that is not true of this machine: a checkout
//! that is missing or not a checkout of the project's repository, a runtime
//! whose program does not run here, an effort or permission its runtime does
//! not take. The daemon refuses the same values at start and on each save of
//! the file ([`untrue`]).

use std::path::Path;
use std::process::Command;

use temet_work_core::World;
use temet_work_core::files::{self, Authors};
use temet_work_core::launch::{Brief, Program};
use temet_work_core::model::{Role, Step};
use temet_work_core::settings::Value;

use crate::config::{self, AgentConf, Config};

/// What `check` asks of this machine; tests give a stand-in.
pub trait Here {
    /// The clone address of the checkout at `path`, or why there is none: the
    /// folder is missing, or it is not a git checkout.
    fn origin(&self, path: &Path) -> Result<String, String>;
    /// Whether `program` runs here: it answers `--version`.
    fn runs(&self, program: &str) -> Result<(), String>;
    /// The commit at the head of the default branch of the checkout at `path`,
    /// after a fetch, and its `.temet-work/config.toml` there, none when it has
    /// none; with the text of each file `paths` names at that commit.
    fn project_file(&self, path: &Path) -> Result<(String, Option<String>), String>;
    /// Whether anything is at `path`.
    fn exists(&self, path: &Path) -> bool;
    /// This machine's system, as Rust names it (`linux`, `macos`).
    fn os(&self) -> &'static str;
    /// Whether `program` is in a folder on `PATH`. Nothing is run.
    fn installed(&self, program: &str) -> bool;
}

/// What a runtime's sandbox needs on a system ([`crate::sandbox_programs`]):
/// given the runtime's id and the system, the programs.
pub type Needs<'a> = &'a dyn Fn(&str, &str) -> Vec<String>;

/// This machine.
pub struct Local;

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
    fn exists(&self, path: &Path) -> bool {
        path.exists() || path.is_symlink()
    }

    fn os(&self) -> &'static str {
        std::env::consts::OS
    }

    fn installed(&self, program: &str) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|d| d.join(program).is_file()))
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
        // The address as configured, before any `insteadOf` rewrites it.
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
        // A fetch that fails, as offline, leaves what the checkout last fetched.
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

/// The program as a shell line.
fn line(p: &Program) -> String {
    p.argv
        .iter()
        .map(|a| {
            if a.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_./=:#".contains(c))
            {
                a.clone()
            } else {
                format!("'{}'", a.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether the daemon holds its machine file to this machine at start and on
/// each save: not under `TEMET_WORK_SANDBOX`, where tests start daemons on
/// made-up checkouts and start no third-party program (`.cargo/config.toml`),
/// unless [`CHECK_HERE`] asks for it. `temet-work check` always does.
pub fn checks_here() -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    !set("TEMET_WORK_SANDBOX") || set(CHECK_HERE)
}

/// Set, the daemon holds its file to this machine under the sandbox too: a
/// test of the refusal at start sets it.
pub const CHECK_HERE: &str = "TEMET_WORK_CHECK_HERE";

/// Each value of `config` that is not true of this machine: a checkout that is
/// missing or not the project's repository, an agent whose program does not
/// run here, or a role whose agents run in their runtime's sandbox here when a
/// program that sandbox needs is not installed. `program` gives the program a
/// brief would start, and `needs` the programs a runtime's sandbox needs.
pub fn untrue(
    config: &Config,
    here: &dyn Here,
    program: &dyn Fn(&Brief) -> Result<Program, String>,
    needs: Needs,
) -> Vec<String> {
    let mut out = Vec::new();
    for p in &config.projects {
        // A checkout the daemon clones may be missing; once there, it is held
        // to the project's repository like any other.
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
                if let Err(e) = here.runs(&name) {
                    out.push(format!(
                        "agent {}: its runtime {}'s program {name} does not run here: {e}",
                        a.id, a.runtime
                    ));
                }
            }
        }
    }
    out.extend(sandbox_untrue(config, here, needs));
    out
}

/// One line for each program a role's sandbox needs on this machine that is
/// not installed, for each group whose agents of that role run in their
/// runtime's sandbox (`sandbox`) on this machine: where `machine` is unset or
/// `local` for the role. The settings are read as the machine file gives them,
/// at each of the group's projects and areas and each of its milestones there;
/// one set by a person or a project's own file is not seen, and an agent whose
/// sandbox cannot start ends at its start instead.
fn sandbox_untrue(config: &Config, here: &dyn Here, needs: Needs) -> Vec<String> {
    use temet_work_core::ids::ProjectId;
    use temet_work_core::settings::{SANDBOX, Scope};
    use temet_work_core::world::LOCAL;
    let world = World::default()
        .replay_onto(&config.events(&World::default()))
        .0;
    let os = here.os();
    let mut out = Vec::new();
    for g in &config.groups {
        let mut scopes: Vec<Scope> = Vec::new();
        for (id, area) in g
            .projects
            .iter()
            .map(|p| (p, false))
            .chain(g.areas.iter().map(|a| (a, true)))
        {
            let of = ProjectId::new(id);
            scopes.extend(g.milestones.iter().map(|m| Scope::Milestone {
                of: of.clone(),
                name: m.clone(),
            }));
            scopes.push(if area {
                Scope::Area(of)
            } else {
                Scope::Project(of)
            });
        }
        if scopes.is_empty() {
            scopes.push(Scope::Global);
        }
        for (role, agent) in config.agents_of(g) {
            let here_in_sandbox = scopes.iter().any(|s| {
                let on = matches!(
                    world.resolve(s, Some(role), SANDBOX).map(|r| r.value),
                    Some(Value::Flag(true))
                );
                let machine = world.text_at(s, Some(role), "machine");
                on && machine.as_deref().is_none_or(|m| m == LOCAL)
            });
            if !here_in_sandbox {
                continue;
            }
            for program in needs(&agent.runtime, os)
                .iter()
                .filter(|p| !here.installed(p))
            {
                out.push(format!(
                    "group {}: its {} agents run in their runtime's sandbox (sandbox) on this \
                     machine, which needs {program}; it is not on PATH",
                    g.id,
                    role.name()
                ));
            }
        }
    }
    out
}

/// Reads the machine file `text` against `world` (the build's catalog) and
/// this machine, and says what would run and what is not true.
pub fn check(
    text: &str,
    world: &World,
    here: &dyn Here,
    program: &dyn Fn(&Brief) -> Result<Program, String>,
    needs: Needs,
) -> Report {
    let mut r = Report::default();
    let config = match Config::parse(text) {
        Ok(c) => c,
        Err(e) => {
            r.untrue.push(e);
            return r;
        }
    };
    let root = config::worktrees_of(world);
    // Every value that is not true, not only the first.
    r.untrue.extend(config.paths_refused(&root));
    r.untrue.extend(config.build_refused(world));
    let permission = config
        .settings
        .as_ref()
        .and_then(|s| s.get("permission"))
        .and_then(toml::Value::as_str)
        .unwrap_or("auto")
        .to_string();
    let mut text = String::from("Projects\n");
    for p in &config.projects {
        text.push_str(&format!("  {}: {}:{}\n", p.id, p.host, p.name));
        let mut places = vec![("this machine".to_string(), &p.path, p.authors, p.clones)];
        places.extend(
            p.checkouts
                .iter()
                .map(|c| (c.machine.clone(), &c.path, c.authors, c.clones)),
        );
        // Only this machine's checkout can be looked at from here.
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
    r.untrue.extend(untrue(&config, here, program, needs));
    if r.untrue.is_empty() {
        text.push_str("Every value is true of this machine.\n");
    } else {
        text.push_str("Not true of this machine:\n");
        for u in &r.untrue {
            text.push_str(&format!("  - {}\n", u.replace('\n', "\n    ")));
        }
    }
    r.text = text;
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A machine where `checkouts` are checkouts of the named repositories and
    /// `programs` run.
    struct Fake {
        checkouts: BTreeMap<&'static str, &'static str>,
        programs: Vec<&'static str>,
        file: Option<&'static str>,
    }

    impl Here for Fake {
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
        fn os(&self) -> &'static str {
            "linux"
        }
        fn installed(&self, program: &str) -> bool {
            self.programs.contains(&program)
        }
    }

    /// [`Fake`] on the system `os`, with only `installed` on `PATH`.
    struct On {
        fake: Fake,
        os: &'static str,
        installed: Vec<&'static str>,
    }

    impl Here for On {
        fn exists(&self, path: &Path) -> bool {
            self.fake.exists(path)
        }
        fn origin(&self, path: &Path) -> Result<String, String> {
            self.fake.origin(path)
        }
        fn runs(&self, program: &str) -> Result<(), String> {
            self.fake.runs(program)
        }
        fn project_file(&self, path: &Path) -> Result<(String, Option<String>), String> {
            self.fake.project_file(path)
        }
        fn os(&self) -> &'static str {
            self.os
        }
        fn installed(&self, program: &str) -> bool {
            self.installed.contains(&program)
        }
    }

    /// Claude's sandbox needs bubblewrap and socat on Linux; nothing else
    /// needs anything.
    fn needs(runtime: &str, os: &str) -> Vec<String> {
        if runtime == "claude" && os == "linux" {
            vec!["bwrap".into(), "socat".into()]
        } else {
            Vec::new()
        }
    }

    #[test]
    fn names_this_machine_without_bwrap_when_a_group_runs_sandboxed_agents() {
        let rota = || Fake {
            checkouts: [(
                "/home/vimes/src/rota",
                "git@github.com:ankh-morpork/rota.git",
            )]
            .into(),
            programs: vec!["claude", "gemini"],
            file: None,
        };
        let on = |os, installed: &[&'static str]| On {
            fake: rota(),
            os,
            installed: installed.to_vec(),
        };
        let sandboxed = format!("{FILE}\n[settings.author]\nsandbox = true\n");
        let lines = |file: &str, here: &On| -> Vec<String> {
            check(file, &world(), here, &program, &needs)
                .untrue
                .into_iter()
                .filter(|u| u.contains("sandbox"))
                .collect()
        };
        assert_eq!(
            lines(&sandboxed, &on("linux", &["socat"])),
            [
                "group watch: its author agents run in their runtime's sandbox (sandbox) on this \
                 machine, which needs bwrap; it is not on PATH"
            ]
        );
        assert_eq!(
            lines(&sandboxed, &on("linux", &["bwrap", "socat"])),
            [""; 0]
        );
        assert_eq!(lines(&sandboxed, &on("macos", &[])), [""; 0], "Seatbelt");
        assert_eq!(
            lines(FILE, &on("linux", &[])),
            [""; 0],
            "the sandbox is off"
        );
        // Set at the group's milestone, it is seen there.
        let milestone = format!(
            "{FILE}\n[[milestone]]\nof = \"rota\"\nname = \"Next\"\n\
             [milestone.settings.author]\nsandbox = true\n"
        );
        assert_eq!(lines(&milestone, &on("linux", &["socat"])).len(), 1);
        // The authors run on another machine, which this one cannot look at.
        let elsewhere = sandboxed
            .replace(
                "authors = 3\n",
                "authors = 3\n\n[[project.checkout]]\nmachine = \"lancre\"\npath = \"/srv/rota\"\n",
            )
            .replace("sandbox = true\n", "sandbox = true\nmachine = \"lancre\"\n");
        assert_eq!(lines(&elsewhere, &on("linux", &[])), [""; 0]);
        // The reviewers run gemini, whose sandbox needs nothing here.
        let reviewers = format!("{FILE}\n[settings.reviewer]\nsandbox = true\n");
        assert_eq!(lines(&reviewers, &on("linux", &[])), [""; 0]);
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
            ..World::default()
        }
    }

    #[test]
    fn prints_each_project_agent_and_group_and_names_nothing_when_all_is_true() {
        let here = Fake {
            checkouts: [(
                "/home/vimes/src/rota",
                "git@github.com:ankh-morpork/rota.git",
            )]
            .into(),
            programs: vec!["claude", "gemini"],
            file: Some("[checkout]\nsetup = \"uv sync\"\n"),
        };
        let r = check(FILE, &world(), &here, &program, &needs);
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

    #[test]
    fn names_an_accounts_folder_that_is_not_on_this_machine() {
        let file = format!(
            "{FILE}\n[[account]]\nid = \"work\"\nruntime = \"claude\"\nfolder = \"/home/vimes/.claude-work\"\n\n\
             [[account]]\nid = \"far\"\nruntime = \"claude\"\nmachine = \"lancre\"\nfolder = \"/home/vimes/.claude-far\"\n"
        )
        .replace(
            "authors = 3\n",
            "authors = 3\n\n[[project.checkout]]\nmachine = \"lancre\"\npath = \"/srv/rota\"\n",
        );
        let here = Fake {
            checkouts: [(
                "/home/vimes/src/rota",
                "git@github.com:ankh-morpork/rota.git",
            )]
            .into(),
            programs: vec!["claude", "gemini"],
            file: None,
        };
        let r = check(&file, &world(), &here, &program, &needs);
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

    #[test]
    fn names_a_missing_or_wrong_checkout_and_a_program_that_does_not_run() {
        let here = Fake {
            checkouts: [("/home/vimes/src/rota", "https://github.com/klatch/rota")].into(),
            programs: vec!["claude"],
            file: Some("[checks]\nretries = 2\n"),
        };
        let r = check(FILE, &world(), &here, &program, &needs);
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
            programs: vec!["claude", "gemini"],
            file: None,
        };
        let r = check(FILE, &world(), &gone, &program, &needs);
        assert_eq!(
            r.untrue,
            ["project rota: /home/vimes/src/rota is not there"]
        );
    }

    #[test]
    fn a_missing_checkout_the_daemon_clones_is_not_refused_and_one_there_is_checked() {
        let file = FILE.replace(
            "path = \"/home/vimes/src/rota\"",
            "folders_in = \"/home/vimes/src\"",
        );
        let gone = Fake {
            checkouts: BTreeMap::new(),
            programs: vec!["claude", "gemini"],
            file: Some("[checks]\nretries = 2\n"),
        };
        let r = check(&file, &world(), &gone, &program, &needs);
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
        // Once there, it is held to the project's repository like any other.
        let other = Fake {
            checkouts: [("/home/vimes/src/rota", "https://github.com/klatch/rota")].into(),
            programs: vec!["claude", "gemini"],
            file: None,
        };
        let r = check(&file, &world(), &other, &program, &needs);
        assert_eq!(
            r.untrue,
            [
                "project rota: /home/vimes/src/rota is a checkout of https://github.com/klatch/rota, not of github:ankh-morpork/rota"
            ]
        );
    }

    #[test]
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

    #[test]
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
        let here = Fake {
            checkouts: [(
                "/home/vimes/src/rota",
                "git@github.com:ankh-morpork/rota.git",
            )]
            .into(),
            programs: vec!["claude", "gemini"],
            file: None,
        };
        let r = check(&file, &w, &here, &program, &needs);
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

    #[test]
    fn names_every_path_refused_in_one_run() {
        let file = format!(
            "{FILE}\n[[project]]\nid = \"klatch\"\nrepo = \"github:klatch/klatch\"\npath = \"/home/vimes/src/rota\"\n\n\
             [[project]]\nid = \"ephebe\"\nrepo = \"github:ephebe/ephebe\"\npath = \"/srv/worktrees/ephebe\"\n"
        );
        let here = Fake {
            checkouts: [(
                "/home/vimes/src/rota",
                "git@github.com:ankh-morpork/rota.git",
            )]
            .into(),
            programs: vec!["claude", "gemini"],
            file: None,
        };
        let r = check(&file, &world(), &here, &program, &needs);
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
