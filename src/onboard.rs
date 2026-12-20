//! `temet-work add` and `temet-work new`: a project's two files, from what the
//! repository says and what a person answers ([`files::QUESTIONS`]). `new` creates
//! the repository first, with the project file as its first commit.

use std::path::{Path, PathBuf};
use std::process::Command;

use temet_work_core::files::{
    self, AddAnswers, Authors, File, Lacks, MachineProject, NewAgent, NewGroup, ProjectAnswers,
    QUESTIONS, Question, RepoSays,
};
use temet_work_core::model::Step;
use temet_work_core::role_choice::Offer;

use crate::config::{Config, ProjectConf};

/// The branch `add` proposes the project file on.
pub const BRANCH: &str = "temet-work/config";

/// What `add` and `new` ask of the code host; tests give a fake.
pub trait Host {
    /// Creates the empty repository `repo` (`github:owner/name`), private unless `public`,
    /// and returns its clone address.
    fn create(&self, repo: &str, public: bool) -> Result<String, String>;
    /// The clone address of `repo`.
    fn address(&self, repo: &str) -> String;
    /// Opens a pull request on `repo` from `branch`, pushed already, and returns
    /// its address.
    fn open_pull(
        &self,
        repo: &str,
        branch: &str,
        title: &str,
        body: &str,
    ) -> Result<String, String>;

    /// Whether the runtime `runtime` is signed in here.
    fn signed_in(&self, _runtime: &str) -> bool {
        false
    }
}

/// The code hosts through their own command lines, `gh` and `glab`, signed in
/// as the person running them.
pub struct Cli;

/// `program ARGS`, its standard output, or why it failed.
fn run(program: &str, args: &[&str], dir: Option<&Path>) -> Result<String, String> {
    let mut c = Command::new(program);
    c.args(args);
    if let Some(dir) = dir {
        c.current_dir(dir);
    }
    let out = c
        .output()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(format!(
            "{program} {} failed: {}",
            args.first().copied().unwrap_or_default(),
            err.lines()
                .rfind(|l| !l.trim().is_empty())
                .unwrap_or("no message")
        ))
    }
}

/// `git -C path ARGS`.
fn git(path: &Path, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["-C", path.to_str().unwrap_or_default()];
    all.extend_from_slice(args);
    run("git", &all, None)
}

impl Host for Cli {
    fn signed_in(&self, runtime: &str) -> bool {
        crate::signed_in(runtime).is_ok_and(|said| said.signed_in)
    }

    fn create(&self, repo: &str, public: bool) -> Result<String, String> {
        let (host, name) = split(repo)?;
        let kind = if public { "--public" } else { "--private" };
        match host {
            "github" => run("gh", &["repo", "create", name, kind], None)?,
            "gitlab" => run("glab", &["repo", "create", name, kind], None)?,
            other => return Err(format!("temet-work cannot create a repository on {other}")),
        };
        Ok(self.address(repo))
    }

    fn address(&self, repo: &str) -> String {
        match split(repo) {
            Ok(("gitlab", name)) => format!("https://gitlab.com/{name}.git"),
            Ok((_, name)) => format!("https://github.com/{name}.git"),
            Err(_) => repo.to_string(),
        }
    }

    fn open_pull(
        &self,
        repo: &str,
        branch: &str,
        title: &str,
        body: &str,
    ) -> Result<String, String> {
        let (host, name) = split(repo)?;
        match host {
            "github" => run(
                "gh",
                &[
                    "pr", "create", "--repo", name, "--head", branch, "--title", title, "--body",
                    body,
                ],
                None,
            ),
            "gitlab" => run(
                "glab",
                &[
                    "mr",
                    "create",
                    "--repo",
                    name,
                    "--source-branch",
                    branch,
                    "--title",
                    title,
                    "--description",
                    body,
                    "--yes",
                ],
                None,
            ),
            other => Err(format!("temet-work cannot open a pull request on {other}")),
        }
    }
}

/// `host:name` as its two parts.
fn split(repo: &str) -> Result<(&str, &str), String> {
    repo.split_once(':')
        .filter(|(h, n)| !h.is_empty() && n.contains('/'))
        .ok_or_else(|| {
            format!(
                "{repo} is not a repository: write it as github:owner/name or gitlab:group/name"
            )
        })
}

/// The repository a clone address names, as `host:name`: `github` for
/// github.com, `gitlab` for a host whose name holds gitlab.
pub fn repo_of(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => {
            let (host, path) = rest.split_once('/')?;
            (host.rsplit('@').next()?, path)
        }
        None => {
            let (host, path) = url.split_once(':')?;
            (host.rsplit('@').next()?, path)
        }
    };
    let service = if host.contains("gitlab") {
        "gitlab"
    } else if host.contains("github") {
        "github"
    } else {
        return None;
    };
    Some(format!("{service}:{path}"))
}

/// The setup command a lock file names, with the lock file; none when the
/// repository has none, or its tool fetches as it builds (`Cargo.lock`).
pub fn setup_of(paths: &[String]) -> (Option<String>, Option<String>) {
    const LOCKS: &[(&str, Option<&str>)] = &[
        ("uv.lock", Some("uv sync")),
        ("poetry.lock", Some("poetry install")),
        ("pnpm-lock.yaml", Some("pnpm install --frozen-lockfile")),
        ("package-lock.json", Some("npm ci")),
        ("yarn.lock", Some("yarn install --frozen-lockfile")),
        ("Cargo.lock", None),
    ];
    LOCKS
        .iter()
        .find(|(lock, _)| paths.iter().any(|p| p == lock))
        .map_or((None, None), |(lock, setup)| {
            (setup.map(String::from), Some((*lock).to_string()))
        })
}

/// What a repository called `repo`, whose default branch holds `paths`, says.
pub fn says(repo: &str, paths: &[String]) -> RepoSays {
    let (setup, lock_file) = setup_of(paths);
    let host = repo.split_once(':').map_or(repo, |(h, _)| h);
    RepoSays {
        repo: repo.to_string(),
        id: repo.rsplit('/').next().unwrap_or(repo).to_ascii_lowercase(),
        tracker: host.to_string(),
        ci: paths.iter().any(|p| {
            (p.starts_with(".github/workflows/") && (p.ends_with(".yml") || p.ends_with(".yaml")))
                || p == ".gitlab-ci.yml"
        }),
        setup,
        lock_file,
        has_file: paths.iter().any(|p| p == File::Project.path()),
        path: None,
        groups: Vec::new(),
        agents: Vec::new(),
        no_effort: Vec::new(),
        offers: Vec::new(),
        lacks: None,
        files: None,
        enrolled: None,
        defaults: None,
    }
}

/// The default branch of the checkout at `path`, after a fetch, as
/// `origin/<name>`.
fn default_branch(path: &Path) -> Result<String, String> {
    let _ = git(path, &["fetch", "--quiet", "origin"]);
    if git(
        path,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )
    .is_err()
    {
        git(path, &["remote", "set-head", "origin", "--auto"])
            .map_err(|e| format!("{} has no default branch at origin: {e}", path.display()))?;
    }
    git(
        path,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
}

/// What the checkout at `path` says of its repository, read at the head of its
/// default branch.
pub fn read_folder(path: &Path) -> Result<RepoSays, String> {
    if let Some(lacks) = lacks(path) {
        return Err(format!("{} {}", path.display(), lacks.words()));
    }
    let url = git(path, &["config", "--get", "remote.origin.url"])?;
    let repo = repo_of(&url).ok_or_else(|| Lacks::Host.words().to_string())?;
    read_checkout(path, &repo)
}

/// What the folder at `path` lacks to be enrolled, none when it has everything.
fn lacks(path: &Path) -> Option<Lacks> {
    if git(path, &["rev-parse", "--git-dir"]).is_err() {
        return Some(Lacks::Git);
    }
    let Ok(url) = git(path, &["config", "--get", "remote.origin.url"]) else {
        let begun = git(path, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
        return Some(if begun { Lacks::Remote } else { Lacks::Commit });
    };
    if repo_of(&url).is_none() {
        return Some(Lacks::Host);
    }
    let remote = git(path, &["for-each-ref", "--count=1", "refs/remotes/origin"]);
    if remote.is_ok_and(|refs| !refs.is_empty()) {
        return None;
    }
    let heads = git(path, &["ls-remote", "--heads", "origin"]);
    heads
        .is_ok_and(|heads| heads.is_empty())
        .then_some(Lacks::Push)
}

/// The files making a repository of the folder at `path` would push: those git does not ignore
/// before its first commit, and those of its history after it.
fn pushed(path: &Path, lacks: Lacks) -> Result<Vec<String>, String> {
    let text = match lacks {
        Lacks::Git => {
            let aside =
                std::env::temp_dir().join(format!("temet-work-files-{}", std::process::id()));
            let place = aside.to_string_lossy().into_owned();
            let at = [
                format!("--git-dir={place}"),
                format!("--work-tree={}", path.display()),
            ];
            let read = |args: &[&str]| {
                let mut all: Vec<&str> = at.iter().map(String::as_str).collect();
                all.extend_from_slice(args);
                run("git", &all, Some(path))
            };
            let listed = read(&["init", "--quiet"])
                .and_then(|_| read(&["ls-files", "--others", "--exclude-standard"]));
            let _ = std::fs::remove_dir_all(&aside);
            listed?
        }
        Lacks::Commit => git(
            path,
            &["ls-files", "--cached", "--others", "--exclude-standard"],
        )?,
        _ => git(path, &["log", "--format=", "--name-only", "HEAD"])?,
    };
    let files: std::collections::BTreeSet<String> = text
        .lines()
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect();
    Ok(files.into_iter().collect())
}

fn counted(files: usize) -> String {
    match files {
        1 => "1 file".into(),
        n => format!("{n} files"),
    }
}

/// Whether the file at `path` looks like it holds a secret, by its name alone.
fn secret(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let sample = ["example", "sample", "template"]
        .iter()
        .any(|s| name.ends_with(s));
    let ends = [".pem", ".key", ".p12", ".pfx"]
        .iter()
        .any(|e| name.ends_with(e));
    let is = [
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        ".netrc",
        "credentials.json",
    ];
    !sample && (name == ".env" || name.starts_with(".env.") || ends || is.contains(&name.as_str()))
}

/// Makes the GitHub repository `create` for the folder at `path` from what it lacks, and pushes
/// its files. What an earlier try did is not done again. With `print` it only says what it would.
fn make(
    path: &Path,
    lacks: Lacks,
    a: &AddAnswers,
    host: &dyn Host,
    print: bool,
) -> Result<Vec<String>, String> {
    let files = pushed(path, lacks)?;
    if files.is_empty() {
        return Err(format!("{} has no file to push", path.display()));
    }
    let secrets: Vec<&String> = files.iter().filter(|f| secret(f)).collect();
    if let Some(first) = secrets.first() {
        return Err(format!(
            "{} holds {first}, which looks like a secret{}: add it to .gitignore, or take it out \
             of the history, and run this again; nothing was made or pushed",
            path.display(),
            match secrets.len() {
                1 => String::new(),
                n => format!(", and {} more like it", n - 1),
            }
        ));
    }
    let name = match (&a.create, lacks) {
        (_, Lacks::Push) => None,
        (Some(name), _) if name.split('/').filter(|p| !p.is_empty()).count() == 2 => Some(name),
        (Some(name), _) => return Err(format!("--create takes OWNER/NAME, not {name}")),
        (None, _) => {
            return Err(format!(
                "{} {}; --create OWNER/NAME makes its GitHub repository, private unless --public, \
                 and pushes {}",
                path.display(),
                lacks.words(),
                counted(files.len())
            ));
        }
    };
    let kind = if a.public { "public" } else { "private" };
    let mut said = Vec::new();
    let mut step = |words: String, act: &dyn Fn() -> Result<(), String>| {
        if !print {
            act().map_err(|why| {
                let done = if said.is_empty() {
                    "nothing".to_string()
                } else {
                    said.join(", ")
                };
                format!("{why}; done so far: {done}; run the same command to go on")
            })?;
        }
        said.push(words);
        Ok::<(), String>(())
    };
    if lacks == Lacks::Git {
        step("made a git repository".into(), &|| {
            git(path, &["init", "--quiet", "--initial-branch", "main"]).map(drop)
        })?;
    }
    if matches!(lacks, Lacks::Git | Lacks::Commit) {
        step(format!("committed {}", counted(files.len())), &|| {
            git(path, &["add", "--all"])?;
            commit(path, "Start").map(drop)
        })?;
    }
    if let Some(name) = name {
        step(format!("created github:{name}, {kind}"), &|| {
            let address = host.create(&format!("github:{name}"), a.public)?;
            git(path, &["remote", "add", "origin", &address]).map(drop)
        })?;
    }
    step("pushed its branch".into(), &|| {
        git(path, &["push", "--quiet", "-u", "origin", "HEAD"])?;
        git(path, &["remote", "set-head", "origin", "--auto"]).map(drop)
    })?;
    Ok(said)
}

/// What the checkout at `path` of the repository `repo` says, read at the head
/// of its default branch.
fn read_checkout(path: &Path, repo: &str) -> Result<RepoSays, String> {
    let head = default_branch(path)?;
    let paths: Vec<String> = git(path, &["ls-tree", "-r", "--name-only", &head])?
        .lines()
        .map(String::from)
        .collect();
    Ok(RepoSays {
        path: Some(path.to_string_lossy().into_owned()),
        ..says(repo, &paths)
    })
}

/// What the repository `repo` at `address` says, read at its default branch's
/// head from a shallow bare copy in a folder of its own beside the machine file
/// at `machine_path`, which is removed after.
fn read_shallow(address: &str, repo: &str, machine_path: &Path) -> Result<RepoSays, String> {
    let dir = machine_path
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!(".temet-work-read-{}", std::process::id()));
    let place = dir.to_string_lossy().into_owned();
    let read = run(
        "git",
        &[
            "clone", "--quiet", "--bare", "--depth", "1", address, &place,
        ],
        None,
    )
    .and_then(|_| git(&dir, &["ls-tree", "-r", "--name-only", "HEAD"]));
    let _ = std::fs::remove_dir_all(&dir);
    let paths: Vec<String> = read?.lines().map(String::from).collect();
    Ok(says(repo, &paths))
}

/// What `source`, a folder or a repository, says: a folder's own; a
/// repository's from its checkout at `path`, when there is one.
pub fn read(source: &str, path: Option<&str>) -> Result<RepoSays, String> {
    let folder = Path::new(source);
    if folder.is_dir() {
        return read_folder(&checkout_of(folder)?);
    }
    let repo = repo_of(source).unwrap_or_else(|| source.to_string());
    split(&repo)?;
    match path.map(Path::new).filter(|p| p.is_dir()) {
        Some(p) => read_folder(p),
        None => Ok(says(&repo, &[])),
    }
}

/// Asks a person a question, at a terminal.
pub trait Ask {
    /// The answer to `q`, with `default` offered.
    fn ask(&mut self, q: &Question, default: Option<&str>) -> Result<String, String>;
}

/// Asks on standard input and output.
pub struct Terminal;

impl Ask for Terminal {
    fn ask(&mut self, q: &Question, default: Option<&str>) -> Result<String, String> {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let offered = default.map_or_else(String::new, |d| format!(" [{d}]"));
        let _ = writeln!(out, "{}\n  ({})", q.ask, q.help());
        let _ = write!(out, "{}{offered}: ", q.flag);
        let _ = out.flush();
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .map_err(|e| format!("standard input: {e}"))?;
        let line = line.trim();
        match (line.is_empty(), default) {
            (true, Some(d)) => Ok(d.to_string()),
            (true, None) => Err(format!("{} needs an answer", q.flag)),
            (false, _) => Ok(line.to_string()),
        }
    }
}

/// What `add` or `new` did, or with `--print` would do.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    /// The project's id.
    pub id: String,
    /// The project file it proposes, when the default branch has none.
    pub project_file: Option<String>,
    /// The machine file with the project's entry.
    pub machine_file: String,
    /// The pull request it opened for the project file.
    pub pull: Option<String>,
    /// What it did, in lines.
    pub said: Vec<String>,
}

/// The question with the flag `flag`.
fn question(flag: &str) -> &'static Question {
    QUESTIONS
        .iter()
        .find(|q| q.flag == flag)
        .unwrap_or(&QUESTIONS[0])
}

/// The answers still missing from `a`, given what the repository says and
/// what the machine file holds, in [`QUESTIONS`] order.
fn missing(a: &AddAnswers, says: &RepoSays, machine: &Config) -> Vec<&'static str> {
    let mut out = Vec::new();
    if a.path.is_none() && says.path.is_none() {
        out.push("path");
    }
    if a.authors.is_none() {
        out.push("authors");
    }
    match &a.group {
        _ if a.no_group => {}
        None => out.push("group"),
        Some(g) if !machine.groups.iter().any(|x| &x.id == g) => {
            if a.does.is_empty() {
                out.push("does");
            }
            match &a.agent {
                None => out.push("agent"),
                Some(id) if !machine.agents.iter().any(|x| &x.id == id) => {
                    for (flag, given) in [("runtime", &a.runtime), ("model", &a.model)] {
                        if given.is_none() {
                            out.push(flag);
                        }
                    }
                    if a.effort.is_none() && a.runtime.as_deref().is_none_or(takes_effort) {
                        out.push("effort");
                    }
                }
                Some(_) => {}
            }
        }
        Some(_) => {}
    }
    out
}

/// The project of `machine` that has the repository or the checkout `says` names.
fn enrolled<'a>(machine: &'a Config, says: &RepoSays) -> Option<&'a ProjectConf> {
    let real = |path: &str| {
        Path::new(path)
            .canonicalize()
            .unwrap_or_else(|_| path.into())
    };
    let path = says.path.as_deref().map(real);
    machine.projects.iter().find(|p| {
        format!("{}:{}", p.host, p.name).eq_ignore_ascii_case(&says.repo)
            || path.as_ref().is_some_and(|path| *path == real(&p.path))
    })
}

/// `a` with each answer it lacks but the checkout's place given its default: one author, and a
/// group of the project's own that takes every milestone, run by the machine's first agent, else
/// by a new one on the first runtime signed in here.
fn defaults(
    mut a: AddAnswers,
    says: &RepoSays,
    machine: &Config,
    host: &dyn Host,
) -> Result<AddAnswers, String> {
    let id = a.id.clone().unwrap_or_else(|| says.id.clone());
    a.authors.get_or_insert_with(|| "1".into());
    if a.no_group {
        return Ok(a);
    }
    let group = a.group.get_or_insert_with(|| {
        let taken = |name: &String| machine.groups.iter().any(|g| g.id == *name);
        std::iter::once(id.clone())
            .chain((2..).map(|n| format!("{id}-{n}")))
            .find(|name| !taken(name))
            .unwrap_or(id)
    });
    if machine.groups.iter().any(|g| g.id == *group) {
        return Ok(a);
    }
    if a.does.is_empty() {
        a.does = vec![Step::Refine, Step::Author, Step::Review, Step::Arbitrate];
    }
    if a.agent.is_none() && a.runtime.is_none() && a.model.is_none() {
        a.agent = machine.agents.first().map(|x| x.id.clone());
    }
    let listed = |id: &String| machine.agents.iter().any(|x| x.id == *id);
    if a.agent.as_ref().is_some_and(listed) {
        return Ok(a);
    }
    let offers = offers();
    let named = |o: &&Offer| o.models.iter().find(|m| !m.contains('*')).cloned();
    let runtime = a.runtime.get_or_insert_with(|| {
        let mut able = offers.iter().filter(|o| named(o).is_some());
        let first = able.find(|o| host.signed_in(&o.runtime));
        first.map_or_else(|| "claude".into(), |o| o.runtime.clone())
    });
    let model = offers.iter().find(|o| o.runtime == *runtime);
    let model = model.as_ref().and_then(named);
    if a.model.is_none() {
        a.model = Some(model.ok_or_else(|| {
            format!("{runtime} lists no model to take by itself: give one with --model")
        })?);
    }
    if a.effort.is_none() && takes_effort(runtime) {
        a.effort = Some(offered_effort(Some(runtime)));
    }
    let runtime = runtime.clone();
    a.agent.get_or_insert(runtime);
    Ok(a)
}

/// The runtimes of this build with the models and efforts each takes.
fn offers() -> Vec<Offer> {
    temet_work_core::World {
        catalog: build().catalog,
        ..temet_work_core::World::default()
    }
    .runtime_offers()
}

/// The folder `add` takes for `folder`: the top of its checkout, the main one for a worktree.
pub fn checkout_of(folder: &Path) -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let top = match git(
        folder,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    ) {
        Ok(common) if Path::new(&common).file_name().is_some_and(|n| n == ".git") => {
            Path::new(&common).parent().unwrap_or(folder).to_path_buf()
        }
        _ => match git(folder, &["rev-parse", "--show-toplevel"]) {
            Ok(top) => top.into(),
            Err(_) => folder.to_path_buf(),
        },
    };
    if home.is_some_and(|home| home == top) {
        return Err(format!(
            "{} is your home folder: name a project's folder in it",
            top.display()
        ));
    }
    Ok(top)
}

/// Fills the answers `a` lacks: at a terminal, by asking; without one,
/// refused naming the flags it lacks.
fn complete(
    mut a: AddAnswers,
    says: &RepoSays,
    machine: &Config,
    mut ask: Option<&mut dyn Ask>,
) -> Result<AddAnswers, String> {
    if a.no_group {
        let given: Vec<&str> = [
            ("--group", a.group.is_some()),
            ("--does", !a.does.is_empty()),
            ("--agent", a.agent.is_some()),
            ("--runtime", a.runtime.is_some()),
            ("--model", a.model.is_some()),
            ("--effort", a.effort.is_some()),
        ]
        .into_iter()
        .filter_map(|(flag, set)| set.then_some(flag))
        .collect();
        if !given.is_empty() {
            return Err(format!(
                "--no-group adds a project no group takes, so {} cannot go with it: leave {} out, or leave --no-group out",
                given.join(", "),
                if given.len() == 1 { "it" } else { "them" }
            ));
        }
    }
    loop {
        let lacking = missing(&a, says, machine);
        let Some(first) = lacking.first() else {
            return Ok(a);
        };
        let Some(ask) = ask.as_deref_mut() else {
            let flags: Vec<String> = lacking.iter().map(|f| format!("--{f}")).collect();
            return Err(format!(
                "there is no terminal to ask at, so give {}: {}",
                if flags.len() == 1 {
                    "the flag"
                } else {
                    "the flags"
                },
                flags.join(", ")
            ));
        };
        let q = question(first);
        let answer = match *first {
            "path" => ask.ask(q, None)?,
            "authors" => ask.ask(q, Some("1"))?,
            "group" => ask.ask(q, machine.groups.first().map(|g| g.id.as_str()))?,
            "does" => ask.ask(q, Some("refine, author, review, arbitrate"))?,
            "agent" => ask.ask(q, machine.agents.first().map(|g| g.id.as_str()))?,
            "runtime" => ask.ask(q, Some("claude"))?,
            "model" => ask.ask(q, None)?,
            "effort" => ask.ask(q, Some(&offered_effort(a.runtime.as_deref())))?,
            _ => ask.ask(q, None)?,
        };
        match *first {
            "path" => a.path = Some(answer),
            "authors" => a.authors = Some(answer),
            "group" => a.group = Some(answer),
            "does" => {
                a.does = answer
                    .split([',', ' '])
                    .filter(|s| !s.is_empty())
                    .map(Step::parse)
                    .collect::<Result<_, _>>()?;
            }
            "agent" => a.agent = Some(answer),
            "runtime" => a.runtime = Some(answer),
            "model" => a.model = Some(answer),
            "effort" => a.effort = Some(answer),
            _ => {}
        }
    }
}

/// `text` with `id` added to the `projects` list of the group `group`.
fn join_group(text: &str, group: &str, id: &str) -> Result<String, String> {
    let mut out = Vec::new();
    let mut in_group = false;
    let mut this = false;
    let mut done = false;
    let quoted = files::quote(id);
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if this && !done {
                return Err(format!("group {group} lists no projects to add {id} to"));
            }
            in_group = t == "[[group]]";
            this = false;
        } else if in_group && t.starts_with("id") && t.contains(&files::quote(group)) {
            this = true;
        } else if this
            && !done
            && t.starts_with("projects")
            && let (Some(open), Some(close)) = (line.find('['), line.find(']'))
        {
            let inside = line[open + 1..close].trim();
            let joined = if inside.is_empty() {
                quoted.clone()
            } else {
                format!("{inside}, {quoted}")
            };
            out.push(format!("{}[{joined}]{}", &line[..open], &line[close + 1..]));
            done = true;
            continue;
        }
        out.push(line.to_string());
    }
    if !done {
        return Err(format!(
            "group {group} in the machine file has no projects line to add {id} to; add it by hand"
        ));
    }
    Ok(out.join("\n") + "\n")
}

/// The machine file `machine` with the project and, for a new group, its
/// group and agent added, read back to check it.
fn machine_with(
    machine: &str,
    config: &Config,
    a: &AddAnswers,
    p: &MachineProject,
) -> Result<String, String> {
    if a.no_group {
        let mut text = machine.to_string();
        if !text.ends_with('\n') && !text.is_empty() {
            text.push('\n');
        }
        text.push('\n');
        text.push_str(&files::write_machine_project(p));
        let refused = |e: String| format!("the machine file would not read: {e}");
        let read = Config::parse(&text).map_err(refused)?;
        read.check_paths(&crate::config::default_worktrees())
            .map_err(refused)?;
        read.check_build(&build()).map_err(refused)?;
        return Ok(text);
    }
    let group = a.group.clone().unwrap_or_default();
    let mut text = if config.groups.iter().any(|g| g.id == group) {
        join_group(machine, &group, &p.id)?
    } else {
        machine.to_string()
    };
    if !text.ends_with('\n') && !text.is_empty() {
        text.push('\n');
    }
    text.push('\n');
    text.push_str(&files::write_machine_project(p));
    if !config.groups.iter().any(|g| g.id == group) {
        let agent = a.agent.clone().unwrap_or_default();
        if !config.agents.iter().any(|x| x.id == agent) {
            text.push('\n');
            text.push_str(&files::write_agent(&NewAgent {
                id: agent.clone(),
                runtime: a.runtime.clone().unwrap_or_default(),
                model: a.model.clone().unwrap_or_default(),
                effort: a.effort.clone(),
            }));
        }
        text.push('\n');
        text.push_str(&files::write_group(&NewGroup {
            id: group,
            projects: vec![p.id.clone()],
            does: a.does.clone(),
            agent,
        }));
    }
    let refused = |e: String| format!("the machine file would not read: {e}");
    let read = Config::parse(&text).map_err(refused)?;
    read.check_paths(&crate::config::default_worktrees())
        .map_err(refused)?;
    read.check_build(&build()).map_err(refused)?;
    Ok(text)
}

/// A world holding what this build's parts offer, such as the efforts each
/// runtime takes.
fn build() -> temet_work_core::World {
    static CATALOG: std::sync::OnceLock<crate::Catalog> = std::sync::OnceLock::new();
    temet_work_core::World {
        catalog: CATALOG.get_or_init(crate::runtimes).clone(),
        ..temet_work_core::World::default()
    }
}

/// Whether `runtime` takes an effort, as this build's harness says; a runtime
/// the build lacks counts as taking one, and is refused by its own check.
fn takes_effort(runtime: &str) -> bool {
    build()
        .catalog
        .get("runtime")
        .and_then(|c| c.takes.get(runtime))
        .is_none_or(|t| !t.efforts.is_empty())
}

/// The effort a new agent on `runtime` is offered at a terminal: high when the
/// runtime takes it, else its first, else none.
fn offered_effort(runtime: Option<&str>) -> String {
    let efforts = runtime
        .and_then(|r| {
            build()
                .catalog
                .get("runtime")
                .and_then(|c| c.takes.get(r).map(|t| t.efforts.clone()))
        })
        .unwrap_or_default();
    if efforts.iter().any(|e| e == "high") {
        "high".into()
    } else {
        efforts.first().cloned().unwrap_or_else(|| "none".into())
    }
}

/// The message of the commit that adds the project file.
const FIRST: &str = "Add temet-work's project file";

/// Commits what is staged in `dir` with `message`, as the person git knows there;
/// on a machine where git knows no one, as temet-work, which staged it,
/// rather than failing on an empty name.
fn commit(dir: &Path, message: &str) -> Result<String, String> {
    let known = |key: &str| git(dir, &["config", key]).is_ok_and(|v| !v.is_empty());
    let mut args: Vec<&str> = Vec::new();
    if !known("user.name") {
        args.extend(["-c", "user.name=temet-work"]);
    }
    if !known("user.email") {
        args.extend(["-c", "user.email=temet-work@localhost"]);
    }
    args.extend(["commit", "--quiet", "-m", message]);
    git(dir, &args)
}

/// Writes `text` to `path` whole: a temporary file, then a rename.
pub(crate) fn write_whole(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let temp = path.with_extension(format!("toml.tmp{}", std::process::id()));
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Proposes `text` as the project file of the checkout at `path`, on a
/// branch of its own pushed to origin, in a pull request; returns its address.
fn propose(host: &dyn Host, repo: &str, path: &Path, text: &str) -> Result<String, String> {
    let base = git(
        path,
        &[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ],
    )
    .or_else(|_| default_branch(path))?;
    let common = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let temp = PathBuf::from(common).join(format!("temet-work-add-{}", std::process::id()));
    let place = temp.to_string_lossy().into_owned();
    git(
        path,
        &["worktree", "add", "--quiet", "-B", BRANCH, &place, &base],
    )?;
    let result = (|| {
        let file = temp.join(File::Project.path());
        std::fs::create_dir_all(file.parent().unwrap_or(&temp))
            .and_then(|()| std::fs::write(&file, text))
            .map_err(|e| format!("{}: {e}", file.display()))?;
        git(&temp, &["add", File::Project.path()])?;
        commit(&temp, FIRST)?;
        git(
            &temp,
            &["push", "--quiet", "--force", "-u", "origin", BRANCH],
        )?;
        host.open_pull(
            repo,
            BRANCH,
            "Add temet-work's project file",
            "How temet-work works on this project, true on any machine: its tracker, whether \
             its CI gates a merge, how it merges and the setup its checkouts need. Each key says \
             what it does. Only a person changes this file (docs/configuration.md).",
        )
    })();
    let _ = git(path, &["worktree", "remove", "--force", &place]);
    result
}

/// The id of a folder with no repository: its name in lower case, with a `-` for what an id lacks.
fn name_of(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    name.to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// `temet-work add`: the project `a.source` names into the machine file at
/// `machine_path`, with a pull request adding its project file when its default
/// branch has none. With `print`, writes nothing and returns both files.
pub fn add(
    a: AddAnswers,
    machine_path: &Path,
    machine: &str,
    host: &dyn Host,
    ask: Option<&mut dyn Ask>,
    print: bool,
) -> Result<Added, String> {
    let config = Config::parse(machine).map_err(|e| format!("{}: {e}", machine_path.display()))?;
    let given = RepoSays {
        path: Path::new(&a.source).is_dir().then(|| a.source.clone()),
        ..RepoSays::default()
    };
    let mut made = Vec::new();
    if Path::new(&a.source).is_dir() {
        let folder = checkout_of(Path::new(&a.source))?;
        if let Some(lacks) = lacks(&folder).filter(|lacks| lacks.made()) {
            made = make(&folder, lacks, &a, host, print)?;
            if print {
                return Ok(Added {
                    id: name_of(&folder),
                    machine_file: machine.to_string(),
                    said: made,
                    ..Added::default()
                });
            }
        }
    }
    let says = match &a.create {
        Some(name) if !made.is_empty() => read_checkout(
            &checkout_of(Path::new(&a.source))?,
            &format!("github:{name}"),
        )?,
        _ => read(&a.source, a.path.as_deref())?,
    };
    if let Some(p) = enrolled(&config, &says) {
        return Ok(Added {
            id: p.id.clone(),
            machine_file: machine.to_string(),
            said: vec![format!(
                "{} is enrolled already, as project {} in {}; nothing changed",
                says.repo, p.id, p.path
            )],
            ..Added::default()
        });
    }
    let a = match ask {
        Some(ask) => complete(a, &given, &config, Some(ask))?,
        None => complete(defaults(a, &says, &config, host)?, &given, &config, None)?,
    };
    let id = a.id.clone().unwrap_or_else(|| says.id.clone());
    if config.projects.iter().any(|p| p.id == id) {
        return Err(format!(
            "{} lists project {id} already; give another with --id",
            machine_path.display()
        ));
    }
    let path = a
        .path
        .clone()
        .or_else(|| says.path.clone())
        .unwrap_or_default();
    let mut said = made;
    let mut says = says;
    if !Path::new(&path).is_dir() {
        let address = host.address(&says.repo);
        if print {
            says = read_shallow(&address, &says.repo, machine_path)?;
        } else {
            run("git", &["clone", "--quiet", &address, &path], None)?;
            said.push(format!("cloned {} into {path}", says.repo));
            says = read_checkout(Path::new(&path), &says.repo)?;
        }
    }
    let p = MachineProject {
        id: id.clone(),
        repo: says.repo.clone(),
        path: path.clone(),
        authors: Authors::parse(a.authors.as_deref().unwrap_or("1"))?,
        start_paused: !a.start && !a.no_group,
    };
    let machine_file = machine_with(machine, &config, &a, &p)?;
    let project_file = (!says.has_file).then(|| {
        files::write_project(&ProjectAnswers {
            tracker: None,
            ci: says.ci,
            setup: says.setup.clone(),
        })
    });
    let mut out = Added {
        id,
        project_file,
        machine_file,
        pull: None,
        said,
    };
    if print {
        return Ok(out);
    }
    if let Some(text) = &out.project_file {
        let pull = propose(host, &says.repo, Path::new(&path), text)?;
        out.said.push(format!(
            "opened {pull}, adding {}; it applies once it merges",
            File::Project.path()
        ));
        out.pull = Some(pull);
    }
    write_whole(machine_path, &out.machine_file)?;
    out.said.push(format!(
        "added project {} to {}",
        out.id,
        machine_path.display()
    ));
    out.said.extend(worked_by(&out.id, &a));
    Ok(out)
}

/// `temet-work new`: creates the repository `a.source` names on its code host,
/// with its project file as the first commit, in a checkout at `a.path`, and
/// adds it to the machine file as `add` does.
pub fn new(
    a: AddAnswers,
    machine_path: &Path,
    machine: &str,
    host: &dyn Host,
    ask: Option<&mut dyn Ask>,
    print: bool,
) -> Result<Added, String> {
    let config = Config::parse(machine).map_err(|e| format!("{}: {e}", machine_path.display()))?;
    let repo = repo_of(&a.source).unwrap_or_else(|| a.source.clone());
    split(&repo)?;
    let fresh = says(&repo, &[]);
    let a = match ask {
        Some(ask) => complete(a, &fresh, &config, Some(ask))?,
        None => complete(defaults(a, &fresh, &config, host)?, &fresh, &config, None)?,
    };
    let path = a.path.clone().unwrap_or_default();
    if Path::new(&path).exists() {
        return Err(format!(
            "{path} is there already: a new repository's checkout is made there"
        ));
    }
    let id = a.id.clone().unwrap_or_else(|| fresh.id.clone());
    let p = MachineProject {
        id: id.clone(),
        repo: repo.clone(),
        path: path.clone(),
        authors: Authors::parse(a.authors.as_deref().unwrap_or("1"))?,
        start_paused: !a.start && !a.no_group,
    };
    let machine_file = machine_with(machine, &config, &a, &p)?;
    let project_file = files::write_project(&ProjectAnswers {
        tracker: None,
        ci: false,
        setup: None,
    });
    let mut out = Added {
        id,
        project_file: Some(project_file.clone()),
        machine_file,
        pull: None,
        said: Vec::new(),
    };
    if print {
        return Ok(out);
    }
    let address = host.create(&repo, a.public)?;
    out.said.push(format!("created {repo}"));
    let dir = PathBuf::from(&path);
    std::fs::create_dir_all(dir.join(".temet-work"))
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join(File::Project.path()), &project_file)
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    git(&dir, &["init", "--quiet", "--initial-branch", "main"])?;
    git(&dir, &["add", File::Project.path()])?;
    commit(&dir, FIRST)?;
    git(&dir, &["remote", "add", "origin", &address])?;
    git(&dir, &["push", "--quiet", "-u", "origin", "main"])?;
    out.said.push(format!(
        "committed {} as its first commit, in {path}",
        File::Project.path()
    ));
    write_whole(machine_path, &out.machine_file)?;
    out.said.push(format!(
        "added project {} to {}",
        out.id,
        machine_path.display()
    ));
    out.said.extend(worked_by(&out.id, &a));
    Ok(out)
}

/// Who works the project `id` as `a` answers, and whether it begins by itself.
fn worked_by(id: &str, a: &AddAnswers) -> Vec<String> {
    let Some(group) = a.group.as_ref().filter(|_| !a.no_group) else {
        return vec!["no group takes its issues".into()];
    };
    let state = if a.start {
        format!("its automatic work starts now; temet-work pause {id} pauses it")
    } else {
        format!("its automatic work is paused; temet-work start {id} starts it")
    };
    vec![format!("group {group} takes its issues"), state]
}

/// The text `add` or `new` prints: what it did, or with `--print` both files.
pub fn printed(added: &Added, print: bool) -> String {
    if !print {
        return added.said.join("\n");
    }
    if !added.said.is_empty() {
        return format!(
            "It would do this, in order:\n{}\nThen it enrolls the folder as any other.",
            added.said.join("\n")
        );
    }
    let project = added.project_file.as_deref().map_or_else(
        || {
            format!(
                "# its default branch has {} already\n",
                File::Project.path()
            )
        },
        String::from,
    );
    format!(
        "# {} of the repository\n{project}\n# {}\n{}",
        File::Project.path(),
        File::Machine.path(),
        added.machine_file
    )
}

/// The daemon's answer to the window's `read_repo` and `add_project`, through `host`:
/// what a repository says, as JSON, or what `add` did to the machine file the daemon
/// reads, as [`printed`] gives it.
pub fn answer(command: &temet_work_core::Command, host: &dyn Host) -> Result<String, String> {
    match command {
        temet_work_core::Command::ReadRepo { source, path } => {
            if Path::new(source).is_dir() {
                let folder = checkout_of(Path::new(source))?;
                if let Some(lacks) = lacks(&folder) {
                    let says = RepoSays {
                        id: name_of(&folder),
                        path: Some(folder.to_string_lossy().into_owned()),
                        files: lacks
                            .made()
                            .then(|| pushed(&folder, lacks).map(|f| f.len()))
                            .transpose()?,
                        lacks: Some(lacks),
                        ..RepoSays::default()
                    };
                    return serde_json::to_string(&says).map_err(|e| e.to_string());
                }
            }
            let machine = crate::config::machine_file();
            let listed = std::fs::read_to_string(&machine)
                .ok()
                .and_then(|t| Config::parse(&t).ok())
                .unwrap_or_default();
            let says = RepoSays {
                groups: listed.groups.iter().map(|g| g.id.clone()).collect(),
                agents: listed.agents.iter().map(|a| a.id.clone()).collect(),
                no_effort: build()
                    .catalog
                    .get("runtime")
                    .map(|c| {
                        c.allowed
                            .iter()
                            .filter(|r| !takes_effort(r))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default(),
                offers: offers(),
                ..read(source, path.as_deref())?
            };
            let given = AddAnswers {
                source: source.clone(),
                path: path.clone(),
                ..AddAnswers::default()
            };
            let says = RepoSays {
                enrolled: enrolled(&listed, &says).map(|p| p.id.clone()),
                defaults: Some(Box::new(defaults(given, &says, &listed, host)?)),
                ..says
            };
            serde_json::to_string(&says).map_err(|e| e.to_string())
        }
        temet_work_core::Command::AddProject { answers, print } => {
            let path = crate::config::machine_file();
            let machine = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(format!("{}: {e}", path.display())),
            };
            let added = add(answers.clone(), &path, &machine, host, None, *print)?;
            Ok(printed(&added, *print))
        }
        other => Err(format!("{} is not answered here", other.name())),
    }
}

/// Reads `add`'s and `new`'s flags into answers: the first word is the
/// source, then `--flag value` for each question, and `--print`.
pub fn answers(args: &[String]) -> Result<(AddAnswers, bool), String> {
    let mut a = AddAnswers::default();
    let mut print = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--print" {
            print = true;
            continue;
        }
        if arg == "--start" {
            a.start = true;
            continue;
        }
        if arg == "--public" {
            a.public = true;
            continue;
        }
        if arg == "--no-group" {
            a.no_group = true;
            continue;
        }
        let Some(flag) = arg.strip_prefix("--") else {
            if !a.source.is_empty() {
                return Err(format!(
                    "one folder or repository, not {} and {arg}",
                    a.source
                ));
            }
            a.source.clone_from(arg);
            continue;
        };
        let value = it
            .next()
            .ok_or_else(|| format!("--{flag} needs a value"))?
            .clone();
        match flag {
            "path" => a.path = Some(value),
            "id" => a.id = Some(value),
            "create" => a.create = Some(value),
            "authors" => a.authors = Some(value),
            "group" => a.group = Some(value),
            "does" => {
                a.does = value
                    .split([',', ' '])
                    .filter(|s| !s.is_empty())
                    .map(Step::parse)
                    .collect::<Result<_, _>>()?;
            }
            "agent" => a.agent = Some(value),
            "runtime" => a.runtime = Some(value),
            "model" => a.model = Some(value),
            "effort" => a.effort = Some(value),
            other => {
                let flags: Vec<String> =
                    QUESTIONS.iter().map(|q| format!("--{}", q.flag)).collect();
                return Err(format!(
                    "no flag --{other}; the flags are {}, --id, --create, --public, --start, --no-group and --print",
                    flags.join(", ")
                ));
            }
        }
    }
    if a.source.is_empty() {
        a.source = ".".into();
    }
    if Path::new(&a.source).is_dir() {
        let whole = std::path::absolute(&a.source).map_err(|e| format!("{}: {e}", a.source))?;
        a.source = whole.to_string_lossy().into_owned();
    }
    Ok((a, print))
}
