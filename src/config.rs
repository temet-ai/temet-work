//! The machine file, `~/.config/temet-work/config.toml`: what is true of this machine
//! (`docs/configuration.md`). It is read at start and on each save ([`prepare`]) and
//! becomes events. Every key is in [`temet_work_core::files::KEYS`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use temet_work_core::accounts;
use temet_work_core::disk::Limits as Disk;
use temet_work_core::files::{self, Authors, File};
use temet_work_core::ids::{GroupId, MachineId, MilestoneId, ProjectId};
use temet_work_core::listing::{self, ListedFolder, ListedGroup, ListedProject, Listing};
use temet_work_core::machine::Limits;
use temet_work_core::model::{AccountFolder, AgentSpec, Area, FolderKind, Role, Step};
use temet_work_core::route::{Route, Who};
use temet_work_core::settings::{self, FILE, Key, Scope, Value};
use temet_work_core::variants::{Do, Piece, Place, Variant};
use temet_work_core::world::LOCAL;
use temet_work_core::{Event, Host, World};

mod routes;

pub use routes::{Refused, RouteConf};

/// Why a machine file is refused as it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Its routes.
    Routes(Refused),
    /// Anything else, in words that can hold the file's own.
    Other(String),
}

impl From<String> for Fault {
    fn from(why: String) -> Self {
        Self::Other(why)
    }
}

impl From<&str> for Fault {
    fn from(why: &str) -> Self {
        Self::Other(why.into())
    }
}

impl From<Refused> for Fault {
    fn from(why: Refused) -> Self {
        Self::Routes(why)
    }
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Routes(why) => why.fmt(f),
            Self::Other(why) => f.write_str(why),
        }
    }
}

/// The TCP listener and its optional TLS identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listen {
    pub address: std::net::SocketAddr,
    pub tls: Option<crate::tls::Files>,
}

/// The machine file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    pub schedules: temet_work_core::schedule::Personal,
    /// This machine as other machines reach it over SSH. Needed when a checkout
    /// is on another machine.
    pub daemon_host: Option<String>,
    /// An address and port the daemon listens on as well as its socket, for
    /// clients on other machines that hold its token (`crate::token`). Read
    /// when the daemon starts.
    pub listen: Option<Listen>,
    /// Where the database's address is, from `[store] database`: `env:NAME` or
    /// `file:PATH`. Read when the daemon starts; a daemon without it does not
    /// start.
    pub store_database: Option<String>,
    /// Where the read-only status page is served, as an address and port; no
    /// page and no open port when none. Read at start only.
    pub web: Option<std::net::SocketAddr>,
    /// The budgets of the daemon's health readings, from `[health]`.
    pub health: temet_work_core::health::Budgets,
    /// Projects.
    pub projects: Vec<ProjectConf>,
    /// Areas: projects that work together.
    pub areas: Vec<AreaConf>,
    /// Agents: a runtime, a model and an effort each.
    pub agents: Vec<AgentConf>,
    /// Groups.
    pub groups: Vec<GroupConf>,
    /// Milestones with this machine's settings of their own.
    pub milestones: Vec<MilestoneConf>,
    /// The global settings; a table per role holds that role's.
    pub settings: Option<toml::Table>,
    /// Machines with a limit on their work disk or their build slots.
    pub machines: Vec<MachineConf>,
    /// Runtimes, runners and trackers from outside the repository, each a
    /// program the daemon starts and speaks to through a bridge. Read when the
    /// daemon starts.
    pub extensions: Vec<ExtensionConf>,
    /// Which agents may run which work ([`temet_work_core::route`]).
    pub routes: Vec<RouteConf>,
    /// The accounts agents may start under, each a runtime's config folder.
    pub accounts: Vec<AccountConf>,
    /// The corpus variants sessions may run, each a list of pieces to add,
    /// replace or withhold ([`temet_work_core::variants`]).
    pub variants: Vec<Variant>,
}

/// One `[[extension]]`: a runtime, a runner or a tracker from outside the
/// repository, whose id becomes a value of the `runtime` or `runner` setting,
/// or a tracker a project's own file or an area names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionConf {
    /// `runtime`, `runner` or `tracker`.
    pub family: String,
    /// Its id, a plain name.
    pub id: String,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// For a tracker, where its token is: `env:NAME` or `file:PATH`, never
    /// the token. Read at each call and sent with it alone.
    pub secret: Option<String>,
    /// Its manifest, which takes the place of `command` and `secret`.
    pub manifest: Option<PathBuf>,
    /// The calls held back in a read-only run beside the manifest's own.
    pub acts: Vec<String>,
    /// What it is granted of what its manifest asks for.
    pub grants: ExtensionGrants,
}

/// `[extension.grants]`: what an extension is granted, each item as its manifest writes it
/// or narrower. What is not here is not granted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionGrants {
    /// The hosts it says it reaches.
    pub net: Vec<String>,
    /// The programs it may start, with their arguments.
    pub commands: Vec<Vec<String>>,
    /// What it may read.
    pub read: Vec<String>,
    /// What it may read and change.
    pub write: Vec<String>,
    /// The daemon's variables it gets.
    pub env: Vec<String>,
    /// Where each secret it is sent is, `env:NAME` or `file:PATH`, by its name.
    pub secrets: BTreeMap<String, String>,
}

/// One `[[account]]`: a runtime's sign-in, kept in a config folder of its own
/// on one machine, which the `account` setting names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountConf {
    /// The name the `account` setting uses.
    pub id: String,
    /// The runtime it is a sign-in of.
    pub runtime: String,
    /// `local`, or the `machine` of a `[[project.checkout]]`.
    pub machine: String,
    /// The runtime's config folder for it, a whole path on that machine.
    pub folder: String,
}

/// A machine and the work it accepts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineConf {
    pub id: String,
    pub limits: Limits,
}

impl Config {
    /// The limits of each machine that has any, `local` as `here`.
    pub fn disk_limits(&self, here: &MachineId) -> BTreeMap<MachineId, Disk> {
        self.machines
            .iter()
            .filter_map(|m| {
                let id = if m.id == LOCAL {
                    here.clone()
                } else {
                    MachineId::new(&m.id)
                };
                Some((id, m.limits.disk()?))
            })
            .collect()
    }

    /// Reads the `[[machine]]` tables, refusing an unknown key, a duplicate id, an id that is
    /// neither `local` nor a checkout's machine, a limit below 1, and a `disk_free_stop` above
    /// `disk_free_min` or without one.
    fn machines(table: &toml::Table, projects: &[ProjectConf]) -> Result<Vec<MachineConf>, String> {
        let mut known: Vec<&str> = vec![LOCAL];
        for c in projects.iter().flat_map(|p| &p.checkouts) {
            if !known.contains(&c.machine.as_str()) {
                known.push(&c.machine);
            }
        }
        let mut out: Vec<MachineConf> = Vec::new();
        for m in entries(table, "machine")? {
            let id = id_of(m, "machine")?;
            let at = format!("[[machine]] {id}");
            only(
                m,
                "machine",
                &[
                    "id",
                    "disk_free_min",
                    "disk_free_stop",
                    "slots",
                    "sessions",
                    "commands",
                    "accept",
                    "runtimes",
                    "checkout",
                ],
                &at,
            )?;
            if !known.contains(&id.as_str()) {
                return Err(format!(
                    "{at}: no checkout is on a machine of that name; a [[machine]] is {}",
                    known.join(", ")
                ));
            }
            if out.iter().any(|o| o.id == id) {
                return Err(format!("{at} is listed twice"));
            }
            let disk_free_min = m
                .get("disk_free_min")
                .map(|v| count(v, &format!("{at} disk_free_min")))
                .transpose()?;
            if disk_free_min == Some(0) {
                return Err(format!(
                    "{at} disk_free_min is at least 1 gigabyte; leave it out for no limit"
                ));
            }
            let disk_free_stop = m
                .get("disk_free_stop")
                .map(|v| count(v, &format!("{at} disk_free_stop")))
                .transpose()?;
            match (disk_free_stop, disk_free_min) {
                (Some(0), _) => {
                    return Err(format!(
                        "{at} disk_free_stop is at least 1 gigabyte; leave it out for the default"
                    ));
                }
                (Some(_), None) => {
                    return Err(format!(
                        "{at} disk_free_stop needs a disk_free_min beside it"
                    ));
                }
                (Some(stop), Some(min)) if stop > min => {
                    return Err(format!(
                        "{at} disk_free_stop of {stop} is above its disk_free_min of {min}"
                    ));
                }
                _ => {}
            }
            if m.contains_key("sessions") && m.contains_key("slots") {
                return Err(format!("{at} has both slots and sessions, use sessions"));
            }
            let limit = |key: &str| {
                m.get(key)
                    .map(|v| {
                        let n = count(v, &format!("{at} {key}"))?;
                        if n == 0 {
                            return Err(format!(
                                "{at} {key} is at least 1; leave it out for no limit"
                            ));
                        }
                        usize::try_from(n).map_err(|_| format!("{at} {key} is too large"))
                    })
                    .transpose()
            };
            let accept = m
                .get("accept")
                .map(|v| {
                    let mut ids = BTreeSet::new();
                    for name in words(v, &format!("{at} accept"))? {
                        if !projects.iter().any(|p| p.id == name) {
                            return Err(format!("{at} accept: unknown project {name}"));
                        }
                        if !ids.insert(ProjectId::new(&name)) {
                            return Err(format!("{at} accept lists {name} twice"));
                        }
                    }
                    Ok(ids.into_iter().collect())
                })
                .transpose()?;
            let runtimes = m
                .get("runtimes")
                .map(|v| {
                    let names = words(v, &format!("{at} runtimes"))?;
                    let mut seen = BTreeSet::new();
                    match names.iter().find(|n| !seen.insert(n.as_str())) {
                        Some(twice) => Err(format!("{at} runtimes lists {twice} twice")),
                        None => Ok(names),
                    }
                })
                .transpose()?;
            out.push(MachineConf {
                id,
                limits: Limits {
                    sessions: limit(if m.contains_key("slots") {
                        "slots"
                    } else {
                        "sessions"
                    })?,
                    commands: limit("commands")?,
                    accept,
                    disk_free_min,
                    disk_free_stop,
                    runtimes,
                },
            });
        }
        Ok(out)
    }

    /// Reads the `[[account]]` tables, refusing an unknown key, a duplicate or unusable
    /// id, a machine that is neither `local` nor a checkout's, a folder that is not a
    /// whole path, and two accounts in one folder on one machine.
    fn accounts(table: &toml::Table, projects: &[ProjectConf]) -> Result<Vec<AccountConf>, String> {
        let mut known: Vec<&str> = vec![LOCAL];
        for c in projects.iter().flat_map(|p| &p.checkouts) {
            if !known.contains(&c.machine.as_str()) {
                known.push(&c.machine);
            }
        }
        let mut out: Vec<AccountConf> = Vec::new();
        for a in entries(table, "account")? {
            let id = id_of(a, "account")?;
            let at = format!("[[account]] {id}");
            only(a, "account", &["id", "runtime", "machine", "folder"], &at)?;
            if id.is_empty() || id.contains(|c: char| c == ',' || c.is_whitespace()) {
                return Err(format!(
                    "{at}: an account's id is one word, with no comma or space"
                ));
            }
            if out.iter().any(|o| o.id == id) {
                return Err(format!("{at} is listed twice"));
            }
            let machine = a
                .get("machine")
                .map(|v| word(v, &format!("{at} machine")))
                .transpose()?
                .unwrap_or_else(|| LOCAL.to_string());
            if !known.contains(&machine.as_str()) {
                return Err(format!(
                    "{at}: no checkout is on machine {machine}; an account's machine is {}",
                    known.join(", ")
                ));
            }
            let folder = needed(a, "account", "folder", &at)?;
            if !Path::new(&folder).is_absolute() {
                return Err(format!(
                    "{at}: folder is a whole path, such as /home/vimes/.claude-work, not \"{folder}\""
                ));
            }
            let trimmed = |f: &str| f.trim_end_matches('/').to_string();
            if let Some(o) = out
                .iter()
                .find(|o| o.machine == machine && trimmed(&o.folder) == trimmed(&folder))
            {
                return Err(format!(
                    "{at}: account {} has the folder {folder} on {machine} already; one \
                     sign-in lives in one folder only",
                    o.id
                ));
            }
            out.push(AccountConf {
                runtime: needed(a, "account", "runtime", &at)?,
                id,
                machine,
                folder,
            });
        }
        Ok(out)
    }

    /// Reads the `[[variant]]` tables with their `[[variant.piece]]` tables, refusing an
    /// unknown key, a bad id, a piece with both `text` and `from`, an unreadable `from`,
    /// and what [`Variant::check`] refuses, each naming the variant and the piece.
    fn variants(table: &toml::Table) -> Result<Vec<Variant>, String> {
        let mut out: Vec<Variant> = Vec::new();
        for v in entries(table, "variant")? {
            let id = id_of(v, "variant")?;
            let at = format!("[[variant]] {id}");
            only(v, "variant", &["id", "piece"], &at)?;
            if id.contains(|c: char| c == ',' || c.is_whitespace()) {
                return Err(format!(
                    "{at}: a variant's id is one word, with no comma or space"
                ));
            }
            if out.iter().any(|o| o.id == id) {
                return Err(format!("{at} is listed twice"));
            }
            let mut pieces = Vec::new();
            for (n, p) in entries(v, "piece")?.into_iter().enumerate() {
                let at = format!("{at}, piece {}", n + 1);
                only(
                    p,
                    "variant.piece",
                    &["in", "path", "do", "text", "from"],
                    &at,
                )?;
                let place = match needed(p, "variant.piece", "in", &at)?.as_str() {
                    "config" => Place::Config,
                    "work" => Place::Work,
                    "brief" => Place::Brief,
                    other => {
                        return Err(format!(
                            "{at}: in is config, work or brief, not \"{other}\""
                        ));
                    }
                };
                let action = match needed(p, "variant.piece", "do", &at)?.as_str() {
                    "add" => Do::Add,
                    "replace" => Do::Replace,
                    "withhold" => Do::Withhold,
                    other => {
                        return Err(format!(
                            "{at}: do is add, replace or withhold, not \"{other}\""
                        ));
                    }
                };
                let text = match (p.get("text"), p.get("from")) {
                    (Some(_), Some(_)) => {
                        return Err(format!("{at}: give text or from, not both"));
                    }
                    (Some(t), None) => Some(word(t, &format!("{at} text"))?),
                    (None, Some(f)) => {
                        let path = word(f, &format!("{at} from"))?;
                        if !Path::new(&path).is_absolute() {
                            return Err(format!(
                                "{at}: from is a whole path, such as /home/vimes/rules.md, not \"{path}\""
                            ));
                        }
                        Some(
                            std::fs::read_to_string(&path)
                                .map_err(|e| format!("{at}: cannot read from {path}: {e}"))?,
                        )
                    }
                    (None, None) => None,
                };
                pieces.push(Piece {
                    place,
                    path: needed(p, "variant.piece", "path", &at)?,
                    action,
                    text,
                });
            }
            let variant = Variant { id, pieces };
            variant.check()?;
            out.push(variant);
        }
        Ok(out)
    }

    /// Each `[[account]]` whose runtime this build lacks or takes no account.
    fn accounts_refused(&self, runtimes: &settings::Choice) -> Vec<String> {
        let taking: Vec<&str> = runtimes.accounts.iter().map(String::as_str).collect();
        self.accounts
            .iter()
            .filter(|a| !taking.contains(&a.runtime.as_str()))
            .map(|a| {
                let why = if runtimes.allowed.contains(&a.runtime) {
                    format!("runtime {} takes no account", a.runtime)
                } else {
                    format!("runtime {} is not in this build", a.runtime)
                };
                format!(
                    "[[account]] {}: {why}; the runtimes that take one are {}",
                    a.id,
                    if taking.is_empty() {
                        "none in this build".to_string()
                    } else {
                        taking.join(", ")
                    }
                )
            })
            .collect()
    }
}

/// One `[[project]]`: a repository and where its checkouts are.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectConf {
    /// A short id, used in issue ids (`rota#12`).
    pub id: String,
    /// The code-host service that holds the repository (`github`).
    pub host: String,
    /// The code host's name for it (`ankh-morpork/rota`).
    pub name: String,
    /// Its checkout on this machine: the person's own (`path`), or
    /// `<folders_in>/<id>`, which the daemon clones when it is not there.
    pub path: String,
    /// Whether the file gave `folders_in` instead of `path`, so the daemon
    /// clones the checkout when it is not there yet.
    pub clones: bool,
    /// How it is worked on this machine.
    pub authors: Authors,
    /// Whether its automatic work is paused when temet-work first sees it.
    pub start_paused: bool,
    /// The address its webhook deliveries stream from.
    pub webhook_channel: Option<String>,
    /// Where its notices go: `env:NAME` or `file:PATH`.
    pub notify: Option<String>,
    /// The command that runs its eval cases' tests.
    pub case_test: Option<String>,
    /// Its checkouts on other machines.
    pub checkouts: Vec<CheckoutConf>,
    /// This machine's settings for it.
    pub settings: Option<toml::Table>,
}

/// One `[[project.checkout]]`: a checkout on another machine herdr-core knows.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckoutConf {
    /// The machine.
    pub machine: String,
    /// The checkout there: the given `path`, or `<folders_in>/<id>`.
    pub path: String,
    /// Whether the file gave `folders_in` instead of `path`.
    pub clones: bool,
    /// How it is worked there.
    pub authors: Authors,
}

/// One `[[area]]`: projects that work together. `docs/areas.md` says why.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaConf {
    /// A short id, shared with projects.
    pub id: String,
    /// Its name as shown; the id when left out.
    pub name: Option<String>,
    /// The projects in it.
    pub projects: Vec<String>,
    /// The tracker service that holds its own issues.
    pub tracker: Option<String>,
    /// The tracker's name for that project.
    pub tracker_project: Option<String>,
    /// This machine's settings for it.
    pub settings: Option<toml::Table>,
}

/// One `[[milestone]]`: this machine's settings for one milestone's issues.
#[derive(Clone, Debug, PartialEq)]
pub struct MilestoneConf {
    /// The project or area whose tracker names the milestone.
    pub of: String,
    /// The milestone's name.
    pub name: String,
    /// Its settings.
    pub settings: toml::Table,
}

/// One `[[agent]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentConf {
    /// Its id.
    pub id: String,
    /// The runtime that runs it.
    pub runtime: String,
    /// The model.
    pub model: String,
    /// The effort; none for a runtime that takes none.
    pub effort: Option<String>,
    /// The agent an issue's author steps up to once this one, at its highest
    /// effort, sent the issue back again; none where the escalation ladder ends.
    pub escalate_to: Option<String>,
}

/// One `[[group]]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupConf {
    /// A short id.
    pub id: String,
    /// Its name as shown; the id when left out.
    pub name: Option<String>,
    /// The projects it takes issues from.
    pub projects: Vec<String>,
    /// The areas it takes issues from.
    pub areas: Vec<String>,
    /// The milestones it works through, first to last; every issue when empty.
    pub milestones: Vec<String>,
    /// The stages it does, in [`Step::ALL`]'s order.
    pub does: Vec<Step>,
    /// How many issues it refines at once.
    pub refining_at_once: usize,
    /// Below how many issues in its queue it starts an investigator.
    pub queue_low: Option<usize>,
    /// Minutes from the end of its last investigation before another may start.
    pub investigate_every: Option<u64>,
    /// The agent each role it runs is started as.
    pub agent: Option<String>,
    /// The agent of one role, which wins over `agent`.
    pub agents: BTreeMap<Role, String>,
}

/// What the file says a setting is, by where, for which role and which setting.
type Wanted = BTreeMap<Key, Value>;

/// One work folder the file gives: a worktree, or a checkout worked in itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderSpec {
    /// Its id: `rota/2`, `rota/main`, `rota@mac/1`.
    pub id: String,
    /// Its project.
    pub project: String,
    /// Its machine.
    pub machine: String,
    /// Where it is there.
    pub path: String,
    /// What kind it is.
    pub kind: FolderKind,
    /// Whether its checkout is cloned when it is not there yet: the file gave
    /// `folders_in` for it.
    pub clones: bool,
}

/// The daemon's worktrees folder when the world names none:
/// `$XDG_STATE_HOME/temet-work/worktrees`, else under `~/.local/state`.
pub fn default_worktrees() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_default()
        .join("temet-work")
        .join("worktrees")
}

/// This machine's file: `$XDG_CONFIG_HOME/temet-work/config.toml`, else under
/// `~/.config`.
pub fn default_config() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
        .join("temet-work")
        .join("config.toml")
}

/// The machine file this process reads: the one the daemon was started with
/// ([`set_machine_file`]), else this machine's ([`default_config`]).
pub fn machine_file() -> PathBuf {
    MACHINE_FILE.get().cloned().unwrap_or_else(default_config)
}

/// Names the machine file the daemon was started with, once at start, so the
/// window's Add project writes to it.
pub fn set_machine_file(path: PathBuf) {
    let _ = MACHINE_FILE.set(path);
}

static MACHINE_FILE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The worktrees folder of `world`, or the default.
pub fn worktrees_of(world: &World) -> PathBuf {
    world.worktrees.clone().unwrap_or_else(default_worktrees)
}

/// The keys a file in the old shape holds, each with what replaced it.
/// Empty for a file in the new shape.
pub fn old_shape(table: &toml::Table) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(toml::Value::Array(folders)) = table.get("folder") {
        let ids: Vec<&str> = folders
            .iter()
            .filter_map(|f| f.get("id").and_then(toml::Value::as_str))
            .collect();
        out.push(format!(
            "[[folder]] ({}): each [[project]] says how many authors work at once with \
             authors = N, each in a git worktree temet-work makes of its path, or \
             authors = \"main\" for one author in path itself",
            ids.join(", ")
        ));
    }
    let entries = |name: &str| -> Vec<&toml::Table> {
        match table.get(name) {
            Some(toml::Value::Array(a)) => a.iter().filter_map(toml::Value::as_table).collect(),
            _ => Vec::new(),
        }
    };
    for p in entries("project") {
        let id = p.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        let name = p.get("name").and_then(toml::Value::as_str);
        let host = p
            .get("code_host")
            .or_else(|| p.get("tracker"))
            .and_then(toml::Value::as_str)
            .unwrap_or("github");
        let repo = p.get("repo").and_then(toml::Value::as_str);
        match (name, repo) {
            (Some(name), None) => out.push(format!(
                "[[project]] {id} name: repo = \"{host}:{name}\", the code host and its name for \
                 the repository, and path, the person's own checkout"
            )),
            (Some(_), Some(repo)) if !repo.contains(':') => out.push(format!(
                "[[project]] {id} name and repo = \"{repo}\": repo = \"{host}:{repo}\", the code \
                 host and its name together; the tracker's name for the project is \
                 [project] tracker_project in its own .temet-work/config.toml"
            )),
            (Some(_), Some(_)) => out.push(format!(
                "[[project]] {id} name: gone; repo names the repository, and the tracker's name \
                 for the project is [project] tracker_project in its own .temet-work/config.toml"
            )),
            (None, _) => {}
        }
        if p.contains_key("tracker") {
            out.push(format!(
                "[[project]] {id} tracker: [project] tracker in the project's own \
                 .temet-work/config.toml; the code host's own tracker when left out"
            ));
        }
        if p.contains_key("code_host") {
            out.push(format!(
                "[[project]] {id} code_host: the host is the first part of repo"
            ));
        }
        if p.contains_key("ci") {
            out.push(format!(
                "[[project]] {id} ci: [checks] ci in the project's own .temet-work/config.toml"
            ));
        }
        for gone in ["deploy", "verify", "run_in"] {
            if p.contains_key(gone) {
                out.push(format!(
                    "[[project]] {id} {gone}: gone; temet-work runs no command after a merge, and \
                     the project's own CI deploys"
                ));
            }
        }
    }
    let mut tables: Vec<(String, &toml::Table)> = Vec::new();
    if let Some(t) = table.get("settings").and_then(toml::Value::as_table) {
        tables.push(("[settings]".into(), t));
    }
    for (name, of) in [("project", "id"), ("area", "id"), ("milestone", "name")] {
        for e in entries(name) {
            let who = e.get(of).and_then(toml::Value::as_str).unwrap_or("?");
            if let Some(t) = e.get("settings").and_then(toml::Value::as_table) {
                tables.push((format!("[{name}.settings] of {who}"), t));
            }
        }
    }
    for (at, t) in tables {
        let mut keys: Vec<(String, &str)> = Vec::new();
        for (key, value) in t {
            match value.as_table() {
                Some(inner) if key != "model" => {
                    keys.extend(inner.keys().map(|k| (format!("{key}.{k}"), k.as_str())));
                }
                _ => keys.push((key.clone(), key.as_str())),
            }
        }
        for (written, key) in keys {
            match key {
                "runtime" | "model" | "effort" => out.push(format!(
                    "{written} in {at}: an [[agent]] with id, runtime, model and effort, which a \
                     group names with agent or agents; a person or a plan sets one for one issue"
                )),
                k => {
                    if let Some(why) = files::misplaced(k, File::Machine) {
                        out.push(format!("{written} in {at}: {why}"));
                    }
                }
            }
        }
    }
    for g in entries("group") {
        let id = g.get("id").and_then(toml::Value::as_str).unwrap_or("?");
        if !g.contains_key("does") {
            out.push(format!(
                "[[group]] {id} has no does: name the stages it runs, such as does = [\"refine\", \
                 \"author\", \"review\", \"arbitrate\"]"
            ));
        }
        if let Some(model) = g.get("model").and_then(toml::Value::as_str) {
            out.push(format!(
                "[[group]] {id} model = \"{model}\": an [[agent]] with id, runtime, model and \
                 effort, which the group names with agent = \"<its id>\""
            ));
        }
    }
    out
}

/// A list of words.
fn words(v: &toml::Value, at: &str) -> Result<Vec<String>, String> {
    let toml::Value::Array(items) = v else {
        return Err(format!("{at} is a list of words in quotes"));
    };
    items
        .iter()
        .map(|i| match i {
            toml::Value::String(s) if !s.trim().is_empty() => Ok(s.clone()),
            _ => Err(format!("{at} is a list of words in quotes")),
        })
        .collect()
}

/// Whether `id` is a plain name: ASCII letters, digits, `-`, `_` and `.`,
/// starting with a letter or a digit, so it is one folder's name and never
/// `.`, `..` or a path.
pub fn plain_name(id: &str) -> bool {
    id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A word.
fn word(v: &toml::Value, at: &str) -> Result<String, String> {
    match v {
        toml::Value::String(s) if !s.trim().is_empty() => Ok(s.clone()),
        _ => Err(format!("{at} takes a word in quotes")),
    }
}

/// `[store]` as written: a table whose one key, `database`, says where the
/// database's address is, as `env:NAME` or `file:PATH`, never the address,
/// which carries a password.
fn store(v: &toml::Value) -> Result<Option<String>, String> {
    let table = v
        .as_table()
        .ok_or("[store] is a table: [store] database = \"file:PATH\"")?;
    let mut database = None;
    for (key, value) in table {
        if key != "database" {
            return Err(files::unknown(File::Machine, "store", key));
        }
        let text = value
            .as_str()
            .ok_or("[store] database takes env:NAME or file:PATH in quotes")?;
        let named = |rest: Option<&str>| rest.is_some_and(|r| !r.trim().is_empty());
        if !(named(text.strip_prefix("env:")) || named(text.strip_prefix("file:"))) {
            return Err(
                "[store] database takes env:NAME or file:PATH, the environment variable or the \
                 file that holds the database's address, never the address itself: it carries \
                 a password"
                    .into(),
            );
        }
        database = Some(text.to_string());
    }
    Ok(database)
}

/// An `[[extension]]`'s secret as written: where it is, as `env:NAME` or `file:PATH`,
/// never the secret, which the refusal does not repeat.
pub(crate) fn secret_reference(v: &toml::Value, at: &str) -> Result<String, String> {
    let text = v.as_str().unwrap_or_default();
    let named = |rest: Option<&str>| rest.is_some_and(|r| !r.trim().is_empty());
    if named(text.strip_prefix("env:")) || named(text.strip_prefix("file:")) {
        return Ok(text.to_string());
    }
    Err(format!(
        "{at} secret takes env:NAME or file:PATH in quotes, the environment variable or the file \
         only you may read that holds the token, never the token itself"
    ))
}

/// A plain TCP address or a TLS listener with both PEM files.
fn listen(v: &toml::Value) -> Result<Listen, String> {
    let (address, tls) = if let Some(table) = v.as_table() {
        if let Some(key) = table
            .keys()
            .find(|k| !matches!(k.as_str(), "address" | "certificate" | "key"))
        {
            return Err(format!(
                "listen has no {key}: use address, certificate and key"
            ));
        }
        let field = |k: &str| {
            table
                .get(k)
                .ok_or_else(|| format!("listen needs {k}: give address, certificate and key"))
        };
        let path = |k: &str| -> Result<PathBuf, String> {
            let path = word(field(k)?, &format!("listen.{k}"))?;
            match path.strip_prefix("~/") {
                Some(rest) => std::env::home_dir()
                    .map(|home| home.join(rest))
                    .ok_or_else(|| format!("listen.{k}: cannot expand ~, give the full path")),
                None => Ok(path.into()),
            }
        };
        (
            field("address")?,
            Some(crate::tls::Files {
                certificate: path("certificate")?,
                key: path("key")?,
            }),
        )
    } else {
        (v, None)
    };
    let address = address.as_str().and_then(|s| s.trim().parse().ok()).ok_or_else(|| {
        format!("listen takes an address and a port in quotes, such as \"100.64.0.2:7420\", not {address}")
    })?;
    Ok(Listen { address, tls })
}

/// A whole number.
fn count(v: &toml::Value, at: &str) -> Result<u64, String> {
    v.as_integer()
        .and_then(|n| u64::try_from(n).ok())
        .ok_or_else(|| format!("{at} takes a whole number"))
}

/// `authors` as written: a count or "main".
fn authors(v: &toml::Value, at: &str) -> Result<Authors, String> {
    match v {
        toml::Value::Integer(n) => Authors::parse(&n.to_string()).map_err(|e| format!("{at}: {e}")),
        toml::Value::String(s) => Authors::parse(s).map_err(|e| format!("{at}: {e}")),
        _ => Err(format!(
            "{at}: authors is a count of at least 1, or \"main\""
        )),
    }
}

/// The entries of the array of tables `name` in `table`.
fn entries<'a>(table: &'a toml::Table, name: &str) -> Result<Vec<&'a toml::Table>, String> {
    match table.get(name) {
        None => Ok(Vec::new()),
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|i| {
                i.as_table()
                    .ok_or_else(|| format!("[[{name}]] is a list of tables"))
            })
            .collect(),
        Some(_) => Err(format!("{name} is a list of [[{name}]] tables")),
    }
}

/// Refuses a key of `entry`, an entry of `table`, that `known` does not list.
fn only(entry: &toml::Table, table: &str, known: &[&str], at: &str) -> Result<(), String> {
    match entry.keys().find(|k| !known.contains(&k.as_str())) {
        Some(k) => Err(format!("{at}: {}", files::unknown(File::Machine, table, k))),
        None => Ok(()),
    }
}

/// The id of an entry of `table`.
fn id_of(entry: &toml::Table, table: &str) -> Result<String, String> {
    entry
        .get("id")
        .ok_or_else(|| format!("a [[{table}]] has no id"))
        .and_then(|v| word(v, &format!("a [[{table}]]'s id")))
}

/// A key `key` of `entry` that must be there, with its comment when it is not.
fn needed(entry: &toml::Table, table: &str, key: &str, at: &str) -> Result<String, String> {
    entry
        .get(key)
        .ok_or_else(|| {
            format!(
                "{at} has no {key}: {}",
                files::comment(File::Machine, table, key)
            )
        })
        .and_then(|v| word(v, &format!("{at} {key}")))
}

/// The checkout a `[[project]]` or `[[project.checkout]]` `entry` of project `id`
/// names, and whether the daemon clones it: its `path`, which must exist, or
/// `<folders_in>/<id>`, which the daemon clones. Exactly one of the two is given.
fn checkout_path(entry: &toml::Table, id: &str, at: &str) -> Result<(String, bool), String> {
    match (entry.get("path"), entry.get("folders_in")) {
        (Some(path), None) => Ok((word(path, &format!("{at} path"))?, false)),
        (None, Some(folders_in)) => {
            let folders_in = word(folders_in, &format!("{at} folders_in"))?;
            if !Path::new(&folders_in).is_absolute() {
                return Err(format!(
                    "{at} folders_in {folders_in} is not a whole path; it starts at /"
                ));
            }
            let parent = match folders_in.trim_end_matches('/') {
                "" => "/",
                trimmed => trimmed,
            };
            let path = Path::new(parent).join(id).to_string_lossy().into_owned();
            Ok((path, true))
        }
        (Some(_), Some(_)) => Err(format!(
            "{at} has both path and folders_in: give path for a checkout that exists, or \
             folders_in for one the daemon clones, not both"
        )),
        (None, None) => Err(format!(
            "{at} has neither path nor folders_in: path is {}; folders_in is {}",
            files::comment(File::Machine, "project", "path"),
            files::comment(File::Machine, "project", "folders_in")
        )),
    }
}

/// Reads the settings table `table` of the file at `scope`: scalars are the settings
/// for every role, a table named for a role holds that role's. A setting that belongs
/// in another file is refused naming where it belongs.
fn read_settings(table: &toml::Table, scope: &Scope, out: &mut Wanted) -> Result<(), String> {
    let mut read = |role: Option<Role>, key: &str, value: &toml::Value| {
        let at = table_name(scope, role);
        let name = key.split('.').next().unwrap_or(key);
        if let Some(why) = files::misplaced(name, File::Machine) {
            return Err(format!("{at}: {why}"));
        }
        settings::spec(key).map_err(|e| format!("{at}: {e}"))?;
        settings::check_level(key, scope.level()).map_err(|e| format!("{at}: {e}"))?;
        if role.is_some() {
            settings::check_role(key, "role table").map_err(|e| format!("{at}: {e}"))?;
        }
        let value = value_of(key, value).map_err(|e| format!("{at}: {e}"))?;
        out.insert((scope.clone(), role, key.to_string()), value);
        Ok::<(), String>(())
    };
    for (key, value) in table {
        if let (accounts::ACCOUNT, toml::Value::Table(inner)) = (key.as_str(), value) {
            for (runtime, value) in inner {
                read(None, &format!("{key}.{runtime}"), value)?;
            }
            continue;
        }
        if let toml::Value::Table(inner) = value {
            let role = Role::parse(key).map_err(|_| {
                format!(
                    "{}: {key} is not a setting, and is not a role either; the roles are \
                     refiner, author, reviewer, arbiter, investigator",
                    table_name(scope, None)
                )
            })?;
            for (key, value) in inner {
                match (key.as_str(), value) {
                    (accounts::ACCOUNT, toml::Value::Table(lists)) => {
                        for (runtime, value) in lists {
                            read(Some(role), &format!("{key}.{runtime}"), value)?;
                        }
                    }
                    _ => read(Some(role), key, value)?,
                }
            }
            continue;
        }
        read(None, key, value)?;
    }
    Ok(())
}

/// The table of the file that holds `scope`'s settings for `role`, as an error
/// names it.
fn table_name(scope: &Scope, role: Option<Role>) -> String {
    let role = role.map_or_else(String::new, |r| format!(".{}", r.name()));
    match scope {
        Scope::Global => format!("[settings{role}]"),
        Scope::Project(id) => format!("[project.settings{role}] of {id}"),
        Scope::Area(id) => format!("[area.settings{role}] of {id}"),
        Scope::Milestone { .. } | Scope::Task(_) => {
            format!("[milestone.settings{role}] of {scope}")
        }
    }
}

/// `items` in words: `a`, `a and b`, `a, b and c`.
fn and_list(items: &[String]) -> String {
    match items {
        [] => "roles".to_string(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// A setting's value from TOML, checked against what the setting takes.
fn value_of(key: &str, value: &toml::Value) -> Result<Value, String> {
    let ratio = matches!(settings::spec(key)?.kind, settings::Kind::Ratio);
    let value = match value {
        toml::Value::Boolean(b) => Value::Flag(*b),
        toml::Value::Float(f) if ratio => Value::Text(f.to_string()),
        toml::Value::Integer(n) if ratio => Value::Text(n.to_string()),
        toml::Value::Integer(n) => {
            Value::Number(u64::try_from(*n).map_err(|_| format!("{key} cannot be {n}"))?)
        }
        toml::Value::String(t) => Value::Text(t.clone()),
        toml::Value::Array(items) if key.split('.').next() == Some(accounts::ACCOUNT) => {
            let names = items
                .iter()
                .map(|v| v.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| format!("{key} takes a list of account names"))?;
            Value::Text(names.join(", "))
        }
        other => return Err(format!("{key} takes a single value, not {other}")),
    };
    settings::check_value(key, &value)?;
    Ok(value)
}

impl Config {
    /// Reads a machine file and checks what it can without the world or the
    /// disk: what it names exists, no key is in the wrong file, and every group
    /// says what it does with an agent for each role.
    pub fn parse(text: &str) -> Result<Self, String> {
        Self::read(text).map_err(|why| why.to_string())
    }

    /// [`Self::parse`], with what is refused kept apart from the file's own words where
    /// that is known.
    pub fn read(text: &str) -> Result<Self, Fault> {
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| e.to_string().trim().replace('\n', " "))?;
        let old = old_shape(&table);
        if !old.is_empty() {
            return Err(format!(
                "this file is in the shape before temet-work#271, which this build no longer \
                 reads; docs/configuration.md shows the new one. Replace:\n- {}",
                old.join("\n- ")
            )
            .into());
        }
        let mut config = Self {
            schedules: temet_work_core::schedule::personal(&table)?,
            ..Self::default()
        };
        for (key, value) in &table {
            match key.as_str() {
                "daemon_host" => config.daemon_host = Some(word(value, "daemon_host")?),
                "listen" => config.listen = Some(listen(value)?),
                "store" => config.store_database = store(value)?,
                "health" => {
                    config.health = value.clone().try_into().map_err(|e| {
                        format!("[health] takes the budgets docs/configuration.md lists: {e}")
                    })?;
                }
                "web" => {
                    let text = word(value, "web")?;
                    config.web = Some(text.parse().map_err(|e| {
                        format!(
                            "web takes an address and port, such as \"100.64.0.1:8040\", not \"{text}\": {e}"
                        )
                    })?);
                }
                "settings" => {
                    config.settings = Some(
                        value
                            .as_table()
                            .ok_or("[settings] is a table of settings")?
                            .clone(),
                    );
                }
                "project" | "area" | "milestone" | "agent" | "group" | "machine" | "extension"
                | "account" | "variant" | "schedules" | "schedule" | "route" => {}
                other => return Err(files::unknown(File::Machine, "", other).into()),
            }
        }
        let mut projects: Vec<_> = entries(&table, "project")?.into_iter().cloned().collect();
        for machine in entries(&table, "machine")? {
            let id = id_of(machine, "machine")?;
            for checkout in entries(machine, "checkout")? {
                let at = format!("[[machine]] {id} checkout");
                only(
                    checkout,
                    "machine.checkout",
                    &["project", "path", "folders_in", "authors"],
                    &at,
                )?;
                let name = needed(checkout, "machine.checkout", "project", &at)?;
                let project = projects
                    .iter_mut()
                    .find(|p| p.get("id").and_then(toml::Value::as_str) == Some(&name))
                    .ok_or_else(|| format!("{at}: unknown project {name}"))?;
                let mut fields = checkout.clone();
                fields.remove("project");
                checkout_path(&fields, &name, &at)?;
                if id == LOCAL {
                    if ["path", "folders_in", "authors"]
                        .iter()
                        .any(|k| project.contains_key(*k))
                    {
                        return Err(format!("project {name} lists two checkouts on {id}").into());
                    }
                    project.extend(fields);
                } else {
                    fields.insert("machine".into(), toml::Value::String(id.clone()));
                    project
                        .entry("checkout")
                        .or_insert_with(|| toml::Value::Array(Vec::new()))
                        .as_array_mut()
                        .ok_or("project checkout must be an array")?
                        .push(toml::Value::Table(fields));
                }
            }
        }
        for p in &projects {
            config.projects.push(Self::project(p)?);
        }
        for a in entries(&table, "area")? {
            config.areas.push(Self::area(a)?);
        }
        for m in entries(&table, "milestone")? {
            only(
                m,
                "milestone",
                &["of", "name", "settings"],
                "a [[milestone]]",
            )?;
            config.milestones.push(MilestoneConf {
                of: needed(m, "milestone", "of", "a [[milestone]]")?,
                name: m
                    .get("name")
                    .map(|v| word(v, "a [[milestone]]'s name"))
                    .transpose()?
                    .unwrap_or_default(),
                settings: m
                    .get("settings")
                    .and_then(toml::Value::as_table)
                    .cloned()
                    .unwrap_or_default(),
            });
        }
        for a in entries(&table, "agent")? {
            let id = id_of(a, "agent")?;
            let at = format!("[[agent]] {id}");
            only(
                a,
                "agent",
                &["id", "runtime", "model", "effort", "escalate_to"],
                &at,
            )?;
            config.agents.push(AgentConf {
                runtime: needed(a, "agent", "runtime", &at)?,
                model: needed(a, "agent", "model", &at)?,
                effort: a
                    .get("effort")
                    .map(|v| word(v, &format!("{at} effort")))
                    .transpose()?,
                escalate_to: a
                    .get("escalate_to")
                    .map(|v| word(v, &format!("{at} escalate_to")))
                    .transpose()?,
                id,
            });
        }
        for g in entries(&table, "group")? {
            config.groups.push(Self::group(g)?);
        }
        config.machines = Self::machines(&table, &config.projects)?;
        config.extensions = Self::extensions(&table)?;
        config.accounts = Self::accounts(&table, &config.projects)?;
        config.variants = Self::variants(&table)?;
        config.routes = routes::read(&table)?;
        config.check()?;
        config.check_routes()?;
        Ok(config)
    }

    /// The `[[extension]]` entries: a family of `runtime`, `runner` or
    /// `tracker`, a plain id given once, a command of at least the program,
    /// and, for a tracker only, where its secret is.
    fn extensions(table: &toml::Table) -> Result<Vec<ExtensionConf>, String> {
        let mut out: Vec<ExtensionConf> = Vec::new();
        for e in entries(table, "extension")? {
            let id = id_of(e, "extension")?;
            let at = format!("[[extension]] {id}");
            only(
                e,
                "extension",
                &[
                    "family", "id", "command", "secret", "manifest", "acts", "grants",
                ],
                &at,
            )?;
            if !plain_name(&id) {
                return Err(format!(
                    "{at}: the id is not a plain name: it is a value of the runtime or runner \
                     setting, or a tracker's id, so it takes letters, digits, -, _ and ., and \
                     starts with a letter or digit"
                ));
            }
            if out.iter().any(|o| o.id == id) {
                return Err(format!("{at} is listed twice"));
            }
            let family = needed(e, "extension", "family", &at)?;
            if !matches!(family.as_str(), "runtime" | "runner" | "tracker") {
                return Err(format!(
                    "{at} family is runtime, runner or tracker, not \"{family}\""
                ));
            }
            let manifest = Self::extension_manifest(e, &at)?;
            if manifest.is_some() {
                out.push(ExtensionConf {
                    family,
                    id,
                    manifest,
                    acts: e
                        .get("acts")
                        .map(|v| words(v, &format!("{at} acts")))
                        .transpose()?
                        .unwrap_or_default(),
                    grants: Self::extension_grants(e, &at)?,
                    ..ExtensionConf::default()
                });
                continue;
            }
            let secret = match e.get("secret") {
                None => None,
                Some(_) if family != "tracker" => {
                    return Err(format!(
                        "{at}: secret is for a tracker only; a {family} extension is given no \
                         secret"
                    ));
                }
                Some(v) => Some(secret_reference(v, &at)?),
            };
            let command: Vec<String> = match e.get("command") {
                Some(toml::Value::Array(items)) => items
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(String::from)
                            .ok_or_else(|| format!("{at} command is a list of strings"))
                    })
                    .collect::<Result<_, _>>()?,
                Some(_) => return Err(format!("{at} command is a list of strings")),
                None => {
                    return Err(format!(
                        "{at} has no manifest and no command: {}",
                        files::comment(File::Machine, "extension", "manifest")
                    ));
                }
            };
            if command.first().is_none_or(|p| p.is_empty()) {
                return Err(format!(
                    "{at} command names no program: it is the program and its arguments, \
                     such as [\"/home/vimes/bin/nobby\"]"
                ));
            }
            out.push(ExtensionConf {
                family,
                id,
                command,
                secret,
                ..ExtensionConf::default()
            });
        }
        Ok(out)
    }

    /// The `manifest` of the `[[extension]]` `e`, a whole path, refused beside a key it takes
    /// the place of; an entry without one has no `acts` and no `grants`.
    fn extension_manifest(e: &toml::Table, at: &str) -> Result<Option<PathBuf>, String> {
        let Some(manifest) = e.get("manifest") else {
            return match ["acts", "grants"].iter().find(|k| e.contains_key(**k)) {
                Some(key) => Err(format!("{at}: {key} needs a manifest")),
                None => Ok(None),
            };
        };
        if let Some(key) = ["command", "secret"].iter().find(|k| e.contains_key(**k)) {
            let instead = match *key {
                "command" => "its run names the program",
                _ => "[extension.grants] secrets says where each secret is",
            };
            return Err(format!(
                "{at}: {key} and manifest are not given together: {instead}"
            ));
        }
        let manifest = PathBuf::from(word(manifest, &format!("{at} manifest"))?);
        if !manifest.is_absolute() {
            return Err(format!(
                "{at} manifest {} is not a whole path; it starts at /",
                manifest.display()
            ));
        }
        Ok(Some(manifest))
    }

    /// The `[extension.grants]` of the `[[extension]]` `e`; nothing granted without one.
    fn extension_grants(e: &toml::Table, at: &str) -> Result<ExtensionGrants, String> {
        let Some(grants) = e.get("grants") else {
            return Ok(ExtensionGrants::default());
        };
        let grants = grants
            .as_table()
            .ok_or_else(|| format!("{at} grants is a table, [extension.grants]"))?;
        let at = format!("{at} grants");
        let keys = ["net", "commands", "read", "write", "env", "secrets"];
        only(grants, "extension.grants", &keys, &at)?;
        let list = |key: &str| match grants.get(key) {
            Some(v) => words(v, &format!("{at} {key}")),
            None => Ok(Vec::new()),
        };
        let commands = match grants.get("commands") {
            None => Vec::new(),
            Some(v) => v
                .as_array()
                .ok_or_else(|| format!("{at} commands is a list of lists of strings"))?
                .iter()
                .map(|c| words(c, &format!("{at}: each of commands")))
                .collect::<Result<_, _>>()?,
        };
        let secrets = match grants.get("secrets") {
            None => BTreeMap::new(),
            Some(v) => v
                .as_table()
                .ok_or_else(|| format!("{at} secrets is a table of NAME = \"file:PATH\""))?
                .iter()
                .map(|(name, v)| Ok((name.clone(), secret_reference(v, &format!("{at} {name}:"))?)))
                .collect::<Result<_, String>>()?,
        };
        Ok(ExtensionGrants {
            net: list("net")?,
            commands,
            read: list("read")?,
            write: list("write")?,
            env: list("env")?,
            secrets,
        })
    }

    fn project(p: &toml::Table) -> Result<ProjectConf, String> {
        let id = id_of(p, "project")?;
        let at = format!("[[project]] {id}");
        only(
            p,
            "project",
            &[
                "id",
                "repo",
                "path",
                "folders_in",
                "authors",
                "start_paused",
                "webhook_channel",
                "notify",
                "case_test",
                "settings",
                "checkout",
            ],
            &at,
        )?;
        let repo = needed(p, "project", "repo", &at)?;
        let Some((host, name)) = repo
            .split_once(':')
            .filter(|(h, n)| !h.is_empty() && !n.is_empty())
        else {
            return Err(format!(
                "{at} repo is the code host and its name for the repository, such as \
                 github:ankh-morpork/rota, not {repo}"
            ));
        };
        let mut checkouts = Vec::new();
        for c in entries(p, "checkout")? {
            let cat = format!("{at}, a [[project.checkout]]");
            only(
                c,
                "project.checkout",
                &["machine", "path", "folders_in", "authors"],
                &cat,
            )?;
            let machine = needed(c, "project.checkout", "machine", &cat)?;
            if machine == LOCAL {
                return Err(format!(
                    "{cat}: machine {LOCAL} is this one, whose checkout is the project's path"
                ));
            }
            let (path, clones) = checkout_path(c, &id, &format!("{cat} on {machine}"))?;
            checkouts.push(CheckoutConf {
                path,
                clones,
                authors: c
                    .get("authors")
                    .map(|v| authors(v, &format!("{cat} on {machine}")))
                    .transpose()?
                    .unwrap_or(Authors::Worktrees(1)),
                machine,
            });
        }
        let (path, clones) = checkout_path(p, &id, &at)?;
        Ok(ProjectConf {
            host: host.to_string(),
            name: name.to_string(),
            path,
            clones,
            authors: p
                .get("authors")
                .map(|v| authors(v, &at))
                .transpose()?
                .unwrap_or(Authors::Worktrees(1)),
            start_paused: match p.get("start_paused") {
                None => false,
                Some(toml::Value::Boolean(on)) => *on,
                Some(v) => return Err(format!("{at} start_paused is true or false, not {v}")),
            },
            webhook_channel: p
                .get("webhook_channel")
                .map(|v| word(v, &format!("{at} webhook_channel")))
                .transpose()?,
            notify: p
                .get("notify")
                .map(|v| word(v, &format!("{at} notify")))
                .transpose()?,
            case_test: p
                .get("case_test")
                .map(|v| word(v, &format!("{at} case_test")))
                .transpose()?,
            checkouts,
            settings: p.get("settings").and_then(toml::Value::as_table).cloned(),
            id,
        })
    }

    fn area(a: &toml::Table) -> Result<AreaConf, String> {
        let id = id_of(a, "area")?;
        let at = format!("[[area]] {id}");
        only(
            a,
            "area",
            &[
                "id",
                "name",
                "projects",
                "tracker",
                "tracker_project",
                "settings",
            ],
            &at,
        )?;
        let text = |key: &str| {
            a.get(key)
                .map(|v| word(v, &format!("{at} {key}")))
                .transpose()
        };
        Ok(AreaConf {
            name: text("name")?,
            projects: a
                .get("projects")
                .map(|v| words(v, &format!("{at} projects")))
                .transpose()?
                .unwrap_or_default(),
            tracker: text("tracker")?,
            tracker_project: text("tracker_project")?,
            settings: a.get("settings").and_then(toml::Value::as_table).cloned(),
            id,
        })
    }

    fn group(g: &toml::Table) -> Result<GroupConf, String> {
        let id = id_of(g, "group")?;
        let at = format!("[[group]] {id}");
        only(
            g,
            "group",
            &[
                "id",
                "name",
                "projects",
                "areas",
                "milestones",
                "does",
                "refining_at_once",
                "queue_low",
                "investigate_every",
                "agent",
                "agents",
            ],
            &at,
        )?;
        let list = |key: &str| {
            g.get(key)
                .map(|v| words(v, &format!("{at} {key}")))
                .transpose()
                .map(Option::unwrap_or_default)
        };
        let does = list("does")?
            .iter()
            .map(|s| Step::parse(s).map_err(|e| format!("{at} does: {e}")))
            .collect::<Result<Vec<Step>, String>>()?;
        if does.is_empty() {
            return Err(format!(
                "{at} does nothing: name its stages, from refine, author, review, arbitrate, \
                 investigate and analyse"
            ));
        }
        let mut agents = BTreeMap::new();
        if let Some(v) = g.get("agents") {
            let t = v.as_table().ok_or_else(|| {
                format!("{at} agents is a table of roles, such as {{ author = \"coder\" }}")
            })?;
            for (role, agent) in t {
                let role = Role::parse(role).map_err(|e| format!("{at} agents: {e}"))?;
                agents.insert(role, word(agent, &format!("{at} agents.{}", role.name()))?);
            }
        }
        let number = |key: &str| {
            g.get(key)
                .map(|v| count(v, &format!("{at} {key}")))
                .transpose()
        };
        Ok(GroupConf {
            name: g
                .get("name")
                .map(|v| word(v, &format!("{at} name")))
                .transpose()?,
            projects: list("projects")?,
            areas: list("areas")?,
            milestones: list("milestones")?,
            does: Step::ALL.into_iter().filter(|s| does.contains(s)).collect(),
            refining_at_once: number("refining_at_once")?
                .map_or(1, |n| usize::try_from(n).unwrap_or(usize::MAX).max(1)),
            queue_low: number("queue_low")?.map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
            investigate_every: number("investigate_every")?,
            agent: g
                .get("agent")
                .map(|v| word(v, &format!("{at} agent")))
                .transpose()?,
            agents,
            id,
        })
    }

    fn check(&self) -> Result<(), String> {
        for project in self.schedules.keys() {
            if !self.projects.iter().any(|p| p.id == project.0) {
                return Err(format!("personal schedule names unknown project {project}"));
            }
        }
        let mut projects = BTreeSet::new();
        for p in &self.projects {
            if !plain_name(&p.id) {
                return Err(format!(
                    "project id \"{}\" is not a plain name: it names the folder of its worktrees, \
                     so it takes letters, digits, -, _ and ., and starts with a letter or digit",
                    p.id
                ));
            }
            if !projects.insert(p.id.as_str()) {
                return Err(format!("project {} is listed twice", p.id));
            }
            for path in std::iter::once(&p.path).chain(p.checkouts.iter().map(|c| &c.path)) {
                if !Path::new(path).is_absolute() {
                    return Err(format!(
                        "project {}: {path} is not a whole path; a checkout's path starts at /",
                        p.id
                    ));
                }
            }
            let mut machines = BTreeSet::new();
            for c in &p.checkouts {
                if !machines.insert(c.machine.as_str()) {
                    return Err(format!(
                        "project {} lists two checkouts on {}",
                        p.id, c.machine
                    ));
                }
            }
        }
        let mut areas = BTreeSet::new();
        let mut in_area = BTreeSet::new();
        for a in &self.areas {
            if projects.contains(a.id.as_str()) || !areas.insert(a.id.as_str()) {
                return Err(format!(
                    "{} names both an area and a project, or two areas",
                    a.id
                ));
            }
            for p in &a.projects {
                if !projects.contains(p.as_str()) {
                    return Err(format!(
                        "area {} names project {p}, which is not listed",
                        a.id
                    ));
                }
                if !in_area.insert(p.as_str()) {
                    return Err(format!("project {p} is in two areas"));
                }
            }
            if a.tracker.is_some() != a.tracker_project.is_some() {
                return Err(format!(
                    "area {} needs both tracker and tracker_project, or neither",
                    a.id
                ));
            }
        }
        let mut seen = BTreeSet::new();
        for m in &self.milestones {
            if !projects.contains(m.of.as_str()) && !areas.contains(m.of.as_str()) {
                return Err(format!(
                    "a milestone names {}, which is not a listed project or area",
                    m.of
                ));
            }
            if m.name.trim().is_empty() {
                return Err(format!("a milestone of {} has no name", m.of));
            }
            if !seen.insert((&m.of, &m.name)) {
                return Err(format!("milestone {}:{} is listed twice", m.of, m.name));
            }
        }
        let mut agents = BTreeSet::new();
        for a in &self.agents {
            if !agents.insert(a.id.as_str()) {
                return Err(format!("agent {} is listed twice", a.id));
            }
        }
        for a in &self.agents {
            self.ladder(a)?;
        }
        let mut groups = BTreeSet::new();
        for g in &self.groups {
            if !groups.insert(g.id.as_str()) {
                return Err(format!("group {} is listed twice", g.id));
            }
            if g.investigate_every == Some(0) {
                return Err(format!(
                    "group {} has investigate_every 0: it takes at least 1 minute, so a group with \
                     nothing left to plan does not investigate in a loop",
                    g.id
                ));
            }
            if let Some(p) = g.projects.iter().find(|p| !projects.contains(p.as_str())) {
                return Err(format!(
                    "group {} names project {p}, which is not listed",
                    g.id
                ));
            }
            if let Some(a) = g.areas.iter().find(|a| !areas.contains(a.as_str())) {
                return Err(format!(
                    "group {} names area {a}, which is not listed",
                    g.id
                ));
            }
            let mut runs: BTreeMap<&str, Vec<String>> = BTreeMap::new();
            for step in &g.does {
                let role = step.role();
                if let Some(id) = g.agents.get(&role).or(g.agent.as_ref()) {
                    runs.entry(id.as_str())
                        .or_default()
                        .push(format!("{}s", role.name()));
                }
            }
            for named in g.agent.iter().chain(g.agents.values()) {
                if !agents.contains(named.as_str()) {
                    let roles = runs.get(named.as_str()).cloned().unwrap_or_default();
                    return Err(format!(
                        "group {}'s {} run as agent {named}, which no [[agent]] is",
                        g.id,
                        and_list(&roles)
                    ));
                }
            }
            for step in &g.does {
                let role = step.role();
                if g.agents.get(&role).or(g.agent.as_ref()).is_none() {
                    return Err(format!(
                        "group {} does {} with no agent for its {}s: name one with agent = \
                         \"<id>\", or agents = {{ {} = \"<id>\" }}",
                        g.id,
                        step.name(),
                        role.name(),
                        role.name()
                    ));
                }
            }
            if let Some(role) = g.agents.keys().find(|r| !g.does.contains(&Step::of(**r))) {
                return Err(format!(
                    "group {} names an agent for its {}s, but does not {}",
                    g.id,
                    role.name(),
                    Step::of(*role).name()
                ));
            }
        }
        self.check_overlap()?;
        self.wanted()?;
        Ok(())
    }

    /// Refuses two groups that do one stage for the same project and
    /// milestone: only one group's agent can run it.
    fn check_overlap(&self) -> Result<(), String> {
        let covered = |g: &GroupConf| -> BTreeSet<String> {
            let mut out: BTreeSet<String> = g.projects.iter().cloned().collect();
            for a in &g.areas {
                out.insert(a.clone());
                if let Some(area) = self.areas.iter().find(|x| &x.id == a) {
                    out.extend(area.projects.iter().cloned());
                }
            }
            out
        };
        for (i, a) in self.groups.iter().enumerate() {
            for b in &self.groups[i + 1..] {
                let shared: Vec<String> = covered(a).intersection(&covered(b)).cloned().collect();
                if shared.is_empty() {
                    continue;
                }
                let milestones: Option<Vec<&String>> =
                    match (a.milestones.is_empty(), b.milestones.is_empty()) {
                        (true, true) => Some(Vec::new()),
                        (true, false) => Some(b.milestones.iter().collect()),
                        (false, true) => Some(a.milestones.iter().collect()),
                        (false, false) => {
                            let both: Vec<&String> = a
                                .milestones
                                .iter()
                                .filter(|m| b.milestones.contains(m))
                                .collect();
                            (!both.is_empty()).then_some(both)
                        }
                    };
                let Some(milestones) = milestones else {
                    continue;
                };
                if let Some(step) = a.does.iter().find(|s| b.does.contains(s)) {
                    let which = if milestones.is_empty() {
                        "issues".to_string()
                    } else {
                        let m: Vec<&str> = milestones.iter().map(|m| m.as_str()).collect();
                        format!("{} issues", m.join(", "))
                    };
                    return Err(format!(
                        "groups {} and {} both {} {}'s {which}, but only one group's agent can \
                         run a stage: take {} out of one's does, or give them other projects or \
                         milestones",
                        a.id,
                        b.id,
                        step.name(),
                        shared.join(", "),
                        step.name()
                    ));
                }
            }
        }
        Ok(())
    }

    /// The work folders the file gives, with the daemon's worktrees folder at
    /// `root`: for `authors = N` on a machine, N worktrees `<root>/<project>/<n>`
    /// of its checkout there, and for `authors = "main"`, the checkout itself.
    pub fn folders(&self, root: &Path) -> Vec<FolderSpec> {
        let mut out = Vec::new();
        for p in &self.projects {
            let here = (
                LOCAL.to_string(),
                p.path.clone(),
                p.authors,
                String::new(),
                p.clones,
            );
            let there = p.checkouts.iter().map(|c| {
                (
                    c.machine.clone(),
                    c.path.clone(),
                    c.authors,
                    format!("@{}", c.machine),
                    c.clones,
                )
            });
            for (machine, path, authors, at, clones) in std::iter::once(here).chain(there) {
                match authors {
                    Authors::Main => out.push(FolderSpec {
                        id: format!("{}{at}/main", p.id),
                        project: p.id.clone(),
                        machine,
                        path,
                        kind: FolderKind::Main,
                        clones,
                    }),
                    Authors::Worktrees(n) => {
                        for k in 1..=n {
                            out.push(FolderSpec {
                                id: format!("{}{at}/{k}", p.id),
                                project: p.id.clone(),
                                machine: machine.clone(),
                                path: root
                                    .join(&p.id)
                                    .join(k.to_string())
                                    .to_string_lossy()
                                    .into_owned(),
                                kind: FolderKind::Worktree {
                                    checkout: path.clone(),
                                },
                                clones,
                            });
                        }
                    }
                }
            }
        }
        out
    }

    /// Refuses checkouts that would have two authors share a path: two on one
    /// machine with one path, one inside another's, or one inside the
    /// worktrees folder `root`. Each refusal names both entries or the path.
    pub fn check_paths(&self, root: &Path) -> Result<(), String> {
        let all = self.paths_refused(root);
        if all.is_empty() {
            Ok(())
        } else {
            Err(all.join("; "))
        }
    }

    /// Each refusal [`Config::check_paths`] makes, all of them.
    pub fn paths_refused(&self, root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut by_machine: BTreeMap<&str, Vec<(String, &str)>> = BTreeMap::new();
        for p in &self.projects {
            by_machine
                .entry(LOCAL)
                .or_default()
                .push((format!("project {}", p.id), p.path.as_str()));
            for c in &p.checkouts {
                by_machine.entry(c.machine.as_str()).or_default().push((
                    format!("project {}'s checkout on {}", p.id, c.machine),
                    c.path.as_str(),
                ));
            }
        }
        for (machine, list) in &by_machine {
            let place = if *machine == LOCAL {
                "this machine".to_string()
            } else {
                (*machine).to_string()
            };
            for (i, (a, pa)) in list.iter().enumerate() {
                let pa = Path::new(pa);
                if pa.starts_with(root) || root.starts_with(pa) {
                    out.push(format!(
                        "{a}: {} and {}, the folder temet-work makes and removes worktrees in on \
                         {place}, must not lie one inside the other",
                        pa.display(),
                        root.display()
                    ));
                }
                for (b, pb) in &list[i + 1..] {
                    let pb = Path::new(pb);
                    if pa == pb {
                        out.push(format!(
                            "{a} and {b} share the path {} on {place}: two authors would work in \
                             one folder",
                            pa.display()
                        ));
                    } else if pa.starts_with(pb) || pb.starts_with(pa) {
                        let (inner, outer) = if pa.starts_with(pb) { (a, b) } else { (b, a) };
                        out.push(format!(
                            "{inner}'s path lies inside {outer}'s on {place}: an author in one \
                             would change the other"
                        ));
                    }
                }
            }
        }
        out
    }

    /// Every setting the file's tables give.
    fn wanted(&self) -> Result<Wanted, String> {
        let mut out = Wanted::new();
        if let Some(t) = &self.settings {
            read_settings(t, &Scope::Global, &mut out)?;
        }
        for p in &self.projects {
            let scope = Scope::Project(ProjectId::new(&p.id));
            if let Some(t) = &p.settings {
                read_settings(t, &scope, &mut out)?;
            }
            if let Some(channel) = &p.webhook_channel {
                out.insert(
                    (scope.clone(), None, "webhook_channel".into()),
                    value_of("webhook_channel", &toml::Value::String(channel.clone()))?,
                );
            }
            if let Some(reference) = &p.notify {
                out.insert(
                    (scope.clone(), None, "notify".into()),
                    value_of("notify", &toml::Value::String(reference.clone()))?,
                );
            }
            if let Some(command) = &p.case_test {
                out.insert(
                    (scope.clone(), None, "case_test".into()),
                    value_of("case_test", &toml::Value::String(command.clone()))?,
                );
            }
        }
        for a in &self.areas {
            if let Some(t) = &a.settings {
                read_settings(t, &Scope::Area(ProjectId::new(&a.id)), &mut out)?;
            }
        }
        for m in &self.milestones {
            let scope = Scope::Milestone {
                of: ProjectId::new(&m.of),
                name: m.name.clone(),
            };
            read_settings(&m.settings, &scope, &mut out)?;
        }
        Ok(out)
    }

    /// The agent each role of `g` is started as, with the agents it escalates
    /// to.
    pub fn agents_of(&self, g: &GroupConf) -> BTreeMap<Role, AgentSpec> {
        g.does
            .iter()
            .map(|s| s.role())
            .filter_map(|role| {
                let id = g.agents.get(&role).or(g.agent.as_ref())?;
                let a = self.agents.iter().find(|a| &a.id == id)?;
                Some((role, self.spec(a)))
            })
            .collect()
    }

    /// `a` as a group's role is started as, with the agents it escalates to;
    /// [`Config::check`] has refused a ladder that names an unknown agent or
    /// comes back on itself.
    fn spec(&self, a: &AgentConf) -> AgentSpec {
        let plain = |a: &AgentConf| AgentSpec {
            id: a.id.clone(),
            runtime: a.runtime.clone(),
            model: a.model.clone(),
            effort: a.effort.clone(),
            escalate_to: None,
        };
        self.ladder(a)
            .unwrap_or_else(|_| vec![a])
            .into_iter()
            .rev()
            .map(plain)
            .reduce(|above, mut below| {
                below.escalate_to = Some(Box::new(above));
                below
            })
            .unwrap_or_else(|| plain(a))
    }

    /// `a` and the agents its `escalate_to` leads to, in order. An agent it
    /// names that is not listed, or one met twice, is refused.
    fn ladder<'a>(&'a self, a: &'a AgentConf) -> Result<Vec<&'a AgentConf>, String> {
        let mut ladder = vec![a];
        let mut at = a;
        while let Some(next) = &at.escalate_to {
            let Some(found) = self.agents.iter().find(|x| &x.id == next) else {
                return Err(format!(
                    "agent {} escalates to agent {next}, which is not listed",
                    at.id
                ));
            };
            if ladder.iter().any(|x| x.id == found.id) {
                let ids: Vec<&str> = ladder.iter().map(|x| x.id.as_str()).collect();
                return Err(format!(
                    "agent {}'s escalate_to comes back to agent {}: {} -> {}; a ladder ends",
                    a.id,
                    found.id,
                    ids.join(" -> "),
                    found.id
                ));
            }
            ladder.push(found);
            at = found;
        }
        Ok(ladder)
    }

    /// Every reason this build cannot run with the file: a setting that names a runner
    /// it lacks, an agent whose runtime it lacks, or a model, effort or permission an
    /// agent's runtime does not take.
    pub fn check_build(&self, world: &World) -> Result<(), String> {
        let all = self.build_refused(world);
        if all.is_empty() {
            Ok(())
        } else {
            Err(all.join("; "))
        }
    }

    /// Each refusal [`Config::check_build`] makes, all of them.
    pub fn build_refused(&self, world: &World) -> Vec<String> {
        let wanted = match self.wanted() {
            Ok(w) => w,
            Err(e) => return vec![e],
        };
        let mut world = world.clone();
        let own = self.listing(&world);
        world.account_folders.extend(own.accounts);
        world.variants.extend(own.variants);
        let mut out: Vec<String> = wanted
            .iter()
            .filter_map(|((scope, _, key), value)| {
                temet_work_core::settings::check_choice(&world, key, value)
                    .err()
                    .map(|e| format!("the settings of {scope}: {e}"))
            })
            .collect();
        if let Some(c) = world.catalog.get("runtime") {
            out.extend(self.agents.iter().flat_map(|a| agent_refused(a, c)));
            out.extend(self.permissions_refused(&wanted, c));
            out.extend(self.accounts_refused(c));
            out.extend(self.runtimes_refused(c));
            out.extend(self.writers_refused(&world.small_models));
        }
        out
    }

    /// Each `permission` the file sets that the runtime of an agent it reaches
    /// does not take.
    fn permissions_refused(&self, wanted: &Wanted, runtimes: &settings::Choice) -> Vec<String> {
        let mut out = Vec::new();
        for ((scope, role, key), value) in wanted {
            if key != "permission" {
                continue;
            }
            for g in &self.groups {
                let reached = self.agents_of(g).into_iter().flat_map(|(r, a)| {
                    std::iter::successors(Some(a), |a| a.escalate_to.as_deref().cloned())
                        .map(move |a| (r, a))
                });
                for (r, a) in reached {
                    if role.is_some_and(|role| role != r) {
                        continue;
                    }
                    let Some(takes) = runtimes.takes.get(&a.runtime) else {
                        continue;
                    };
                    if let Err(e) = takes.check_permission(&a.runtime, &value.to_string()) {
                        out.push(format!(
                            "{}: group {}'s {}s run agent {}: {e}",
                            table_name(scope, *role),
                            g.id,
                            r.name(),
                            a.id
                        ));
                    }
                }
            }
            let every = Step::ALL.map(|s| Who::Role(s.role()));
            for who in every.into_iter().chain([Who::Schedule]) {
                if role.is_some_and(|role| who != Who::Role(role)) {
                    continue;
                }
                for (route, a) in self.route_agents(who) {
                    let refused = runtimes.takes.get(&a.runtime).and_then(|takes| {
                        takes.check_permission(&a.runtime, &value.to_string()).err()
                    });
                    if let Some(e) = refused {
                        out.push(format!(
                            "{}: route {route} lets {}s run agent {}: {e}",
                            table_name(scope, *role),
                            who.name(),
                            a.id
                        ));
                    }
                }
            }
        }
        out
    }

    /// What this file lists, for the machine `world` is kept on: `local` is that
    /// machine's name, and worktrees go in the folder that world names.
    pub fn listing(&self, world: &World) -> Listing {
        let here = world.here();
        let on = |machine: &str| {
            if machine == LOCAL {
                here.clone()
            } else {
                MachineId::new(machine)
            }
        };
        let ids = |names: &[String]| names.iter().map(ProjectId::new).collect::<Vec<_>>();
        Listing {
            since_ms: world.listings.get(here).map_or(0, |l| l.since_ms),
            projects: self
                .projects
                .iter()
                .map(|p| ListedProject {
                    id: ProjectId::new(&p.id),
                    host: p.host.clone(),
                    name: p.name.clone(),
                    paused: p.start_paused,
                })
                .collect(),
            folders: self
                .folders(&worktrees_of(world))
                .into_iter()
                .map(|f| ListedFolder {
                    project: ProjectId::new(&f.project),
                    machine: on(&f.machine),
                    slot: f.id.rsplit('/').next().unwrap_or_default().to_string(),
                    path: f.path,
                    kind: f.kind,
                    clones: f.clones,
                })
                .collect(),
            areas: self
                .areas
                .iter()
                .map(|a| Area {
                    id: ProjectId::new(&a.id),
                    name: a.name.clone().unwrap_or_else(|| a.id.clone()),
                    projects: ids(&a.projects),
                    tracker: a.tracker.clone().unwrap_or_default(),
                    tracker_name: a.tracker_project.clone().unwrap_or_default(),
                })
                .collect(),
            groups: self
                .groups
                .iter()
                .map(|g| ListedGroup {
                    id: GroupId::new(&g.id),
                    name: g.name.clone().unwrap_or_else(|| g.id.clone()),
                    projects: ids(&g.projects),
                    areas: ids(&g.areas),
                    milestones: g.milestones.iter().map(MilestoneId::new).collect(),
                    refining_at_once: g.refining_at_once,
                    queue_low: g.queue_low,
                    investigate_every: g.investigate_every,
                    does: g.does.clone(),
                    agents: self.agents_of(g),
                })
                .collect(),
            routes: self
                .routes
                .iter()
                .map(|r| Route {
                    machines: r.when.machines.iter().map(|m| on(&m.0)).collect(),
                    agents: self.agents_on(r),
                    ..r.when.clone()
                })
                .collect(),
            limits: self
                .machines
                .iter()
                .map(|m| (on(&m.id), m.limits.clone()))
                .collect(),
            accounts: self
                .accounts
                .iter()
                .map(|a| {
                    let folder = AccountFolder {
                        runtime: a.runtime.clone(),
                        machine: on(&a.machine),
                        folder: a.folder.clone(),
                    };
                    (a.id.clone(), folder)
                })
                .collect(),
            variants: self
                .variants
                .iter()
                .map(|v| (v.id.clone(), v.clone()))
                .collect(),
            schedules: self.schedules.clone(),
            settings: self.wanted().unwrap_or_default().into_iter().collect(),
        }
    }

    /// The events that bring `world` in line with this file and the other machines'
    /// lists it holds, as [`listing::events`] gives them.
    pub fn events(&self, world: &World) -> Vec<Event> {
        let mut listings = world.listings.clone();
        listings.insert(world.here().clone(), self.listing(world));
        listing::events(world, &listings)
    }
}

/// Refuses an agent whose runtime the build lacks, or whose model or effort
/// that runtime does not take; gemini takes no effort, and one names the
/// runtimes that take one.
pub fn check_agent(a: &AgentConf, runtimes: &settings::Choice) -> Result<(), String> {
    let all = agent_refused(a, runtimes);
    if all.is_empty() {
        Ok(())
    } else {
        Err(all.join("; "))
    }
}

/// Each refusal [`check_agent`] makes of `a`, all of them: a model and an
/// effort its runtime does not take are both named in the one run.
pub fn agent_refused(a: &AgentConf, runtimes: &settings::Choice) -> Vec<String> {
    let at = format!("agent {}", a.id);
    if !runtimes.allowed.contains(&a.runtime) {
        return vec![format!(
            "{at}: runtime \"{}\" is not in this build; this build has: {}",
            a.runtime,
            runtimes.allowed.join(", ")
        )];
    }
    let Some(takes) = runtimes.takes.get(&a.runtime) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Err(e) = takes.check_model(&a.runtime, &a.model) {
        out.push(format!("{at}: {e}"));
    }
    let effort = match (&a.effort, takes.efforts.is_empty()) {
        (Some(_), true) => {
            let taking: Vec<&str> = runtimes
                .takes
                .iter()
                .filter(|(_, t)| !t.efforts.is_empty())
                .map(|(r, _)| r.as_str())
                .collect();
            Err(format!(
                "{at}: {} takes no effort; the runtimes that take one are {}",
                a.runtime,
                taking.join(", ")
            ))
        }
        (Some(e), false) => takes
            .check_effort(&a.runtime, e)
            .map_err(|e| format!("{at}: {e}")),
        (None, false) => Err(format!(
            "{at} has no effort: {} takes {}",
            a.runtime,
            takes.efforts.join(", ")
        )),
        (None, true) => Ok(()),
    };
    out.extend(effort.err());
    out
}

/// The runtime, model and effort settings set anywhere but one issue, which the
/// groups' agents replace and which are no longer read, each with where it is.
pub fn replaced(world: &World) -> Vec<String> {
    world
        .settings
        .iter()
        .filter(|((scope, _, key), _)| {
            let name = key.split('.').next().unwrap_or(key);
            matches!(name, "runtime" | "model" | "effort") && !matches!(scope, Scope::Task(_))
        })
        .map(|((scope, role, key), e)| {
            let role = role.map_or_else(String::new, |r| format!(" for {}s", r.name()));
            format!("{key} = {} at {scope}{role}, set by {}", e.value, e.by)
        })
        .collect()
}

/// A machine file checked whole against the world, with the events that bring
/// the world in line with it ([`prepare`]).
#[derive(Debug)]
pub struct Prepared {
    config: Config,
    events: Vec<Event>,
}

/// The machine file `text` at `path`, checked whole against `world` without applying
/// it. Refused when it does not parse, is in the old shape, has two authors share a
/// path, names what this build lacks, or leaves a world that cannot start.
pub fn prepare(world: &World, path: &Path, text: &str) -> Result<Prepared, String> {
    prepare_from(world, path, text, false)
}

/// [`prepare`] for a text the daemon wrote from what it holds: the settings, accounts,
/// machines and variants the file would otherwise remove stay as the world has them.
pub fn prepare_listed(world: &World, path: &Path, text: &str) -> Result<Prepared, String> {
    prepare_from(world, path, text, true)
}

/// Gives `listing`, read from a text with no settings, machines, accounts, variants or
/// schedules, those `world` keeps for this machine's file.
fn keep_stored(listing: &mut Listing, world: &World) {
    if let Some(own) = world.listings.get(world.here()) {
        listing.settings.clone_from(&own.settings);
        listing.limits.clone_from(&own.limits);
        listing.accounts.clone_from(&own.accounts);
        listing.variants.clone_from(&own.variants);
        listing.schedules.clone_from(&own.schedules);
    } else if !world.shared() {
        listing.settings = world
            .settings
            .iter()
            .filter(|(_, e)| e.by == FILE)
            .map(|(k, e)| (k.clone(), e.value.clone()))
            .collect();
        listing.limits.clone_from(&world.slots);
        listing.accounts.clone_from(&world.account_folders);
        listing.variants.clone_from(&world.variants);
        listing.schedules.clone_from(&world.personal_schedules);
    }
}

fn prepare_from(
    world: &World,
    path: &Path,
    text: &str,
    listed_only: bool,
) -> Result<Prepared, String> {
    let at = |e: String| format!("{}: {e}", path.display());
    let config = Config::parse(text).map_err(at)?;
    config.check_paths(&worktrees_of(world)).map_err(at)?;
    config.check_build(world).map_err(at)?;
    let mut listing = config.listing(world);
    if listed_only {
        keep_stored(&mut listing, world);
    }
    let here = world.here();
    let mut events = Vec::new();
    if !world.lists_as(here, &listing) {
        events.push(Event::MachineListed {
            machine: here.clone(),
            listing: Box::new(listing),
        });
    }
    let (after, _) = world.clone().replay_onto(&events);
    let changes = after.listing_events();
    let (after, _) = after.replay_onto(&changes);
    events.extend(changes);
    let unready = after.unready();
    if !unready.is_empty() {
        return Err(at(unready.join("; ")));
    }
    Ok(Prepared { config, events })
}

impl Prepared {
    /// Brings `host` in line with the file: its `daemon_host` and every machine's disk
    /// limit, then its events; the host makes those a new list leads to. The only
    /// error is an event that cannot be logged.
    pub fn apply(self, host: &mut Host, _path: &Path, now_ms: u64) -> Result<(), String> {
        host.set_daemon_host(self.config.daemon_host.clone());
        let world = host.world();
        let mut limits = self.config.disk_limits(world.here());
        for (_, other) in world.listings.iter().filter(|(m, _)| *m != world.here()) {
            for (machine, l) in &other.limits {
                if let Some(disk) = l.disk() {
                    limits.entry(machine.clone()).or_insert(disk);
                }
            }
        }
        host.set_disk_limits(limits);
        host.set_listed_agents(
            self.config
                .agents
                .iter()
                .map(|a| temet_work_core::machine::ListedAgent {
                    id: a.id.clone(),
                    runtime: a.runtime.clone(),
                    model: a.model.clone(),
                    effort: a.effort.clone(),
                    escalate_to: a.escalate_to.clone(),
                })
                .collect(),
        );
        let listed = self
            .events
            .iter()
            .any(|e| matches!(e, Event::MachineListed { .. }));
        for event in self.events {
            if !listed || matches!(event, Event::MachineListed { .. }) {
                host.handle(now_ms, event)?;
            }
        }
        Ok(())
    }

    /// The events it leads to: the machine's list when it changed, then what the world
    /// holds differently for it.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// The file it was read from.
    pub fn config(&self) -> &Config {
        &self.config
    }
}

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
