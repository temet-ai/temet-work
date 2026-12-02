//! Wires the compiled-in parts together. A part is one feature in Cargo.toml,
//! one optional dependency and one `#[cfg]` block here; a service adds itself
//! to each part it serves inside that part's block. `tests/parts.rs` checks all three.

pub mod check;
pub mod cli;
pub mod config;
pub mod daemon;
pub mod mcp;
pub mod onboard;
pub mod socket;
pub mod token;
pub mod watch;
pub mod web;

use std::path::Path;

use temet_work_core::host::Host;
use temet_work_core::{Journal, Part, World};

/// The parts compiled into this build, in a fixed order: the parts services
/// plug into first, then the rest.
pub fn parts() -> Vec<Box<dyn Part>> {
    parts_with(None)
}

/// The id of this build: the commit it was built from, `-dirty` when the
/// checkout had changes, or `unknown` outside a git checkout.
pub const BUILD: &str = env!("TEMET_WORK_BUILD");

/// The parts, with `log`, the daemon's event log, beside which the code-host
/// part keeps its one copy of each repository (`copies`).
#[cfg_attr(not(feature = "codehost"), allow(unused_variables))]
pub fn parts_with(log: Option<&Path>) -> Vec<Box<dyn Part>> {
    #[allow(unused_mut)]
    let mut parts: Vec<Box<dyn Part>> = Vec::new();
    // One GitHub for its tracker and code host: one client, one store of
    // answers, one set of webhook channels.
    #[cfg(any(
        feature = "tracker-github",
        feature = "codehost-github",
        feature = "mirror-github"
    ))]
    let github = github::GitHub::from_env();
    #[cfg(feature = "tracker")]
    {
        #[allow(unused_mut)]
        let mut part = tracker::Trackers::default();
        #[cfg(feature = "tracker-github")]
        part.add_async(std::sync::Arc::new(github.tracker()));
        #[cfg(feature = "tracker-jira")]
        part.add(Box::new(jira::tracker::Jira::default()));
        parts.push(Box::new(part));
    }
    #[cfg(feature = "runner")]
    {
        #[allow(unused_mut)]
        let mut part = runner::Runners::default();
        #[cfg(feature = "runner-herdr")]
        part.add(Box::new(herdr::runner::Herdr::default().build(BUILD)));
        // Agents in tmux, for a `runner = "tmux"` setting: a tmux server named
        // from the log, and start scripts in `tmux` beside it.
        #[cfg(feature = "runner-tmux")]
        part.add(Box::new(match log {
            Some(log) => tmux::runner::Tmux::default()
                .log(log)
                .scripts(&log.with_file_name("tmux")),
            None => tmux::runner::Tmux::default(),
        }));
        parts.push(Box::new(part));
    }
    #[cfg(feature = "harness")]
    parts.push(Box::new(harnesses()));
    #[cfg(feature = "codehost")]
    {
        #[allow(unused_mut)]
        let mut part = codehost::CodeHosts::default();
        if let Some(log) = log {
            part = part.copies(log.with_file_name("copies"));
        }
        #[cfg(feature = "codehost-github")]
        part.add_async(std::sync::Arc::new(github.codehost()));
        #[cfg(feature = "codehost-gitlab")]
        part.add(Box::new(gitlab::codehost::GitLab::default()));
        parts.push(Box::new(part));
    }
    #[cfg(feature = "store")]
    parts.push(Box::new(store::Store));
    #[cfg(feature = "mike")]
    parts.push(Box::new(mike::Mike));
    #[cfg(feature = "mirror")]
    {
        #[allow(unused_mut)]
        let mut part = mirror::Mirrors::default();
        #[cfg(feature = "mirror-github")]
        part.add(std::sync::Arc::new(github.mirror()));
        parts.push(Box::new(part));
    }
    #[cfg(feature = "notify")]
    {
        #[allow(unused_mut)]
        let mut part = notify::Notices::default();
        #[cfg(feature = "notify-webhook")]
        part.add(std::sync::Arc::new(webhook::notify::Webhook::default()));
        parts.push(Box::new(part));
    }
    parts
}

/// What this build's runtimes offer, from the harness part alone: the
/// `runtime` choice with what each runtime takes. `temet-work add` checks a new
/// agent against it without making the other parts.
pub fn runtimes() -> Catalog {
    #[cfg(feature = "harness")]
    {
        temet_work_core::host::catalog(&[Box::new(harnesses()) as Box<dyn Part>])
    }
    #[cfg(not(feature = "harness"))]
    {
        Catalog::new()
    }
}

/// The harness part, with each harness compiled into this build.
#[cfg(feature = "harness")]
fn harnesses() -> harness::Harnesses {
    #[allow(unused_mut)]
    let mut part = harness::Harnesses::default();
    #[cfg(feature = "harness-claude")]
    part.add(Box::new(claude::harness::Claude));
    #[cfg(feature = "harness-codex")]
    part.add(Box::new(codex::harness::Codex));
    #[cfg(feature = "harness-gemini")]
    part.add(Box::new(gemini::harness::Gemini));
    #[cfg(feature = "harness-opencode")]
    part.add(Box::new(opencode::harness::Opencode));
    part
}

/// Marks `folder` trusted for the runtime `runtime` in its user files on this
/// machine, as the daemon does before an agent starts in a folder on its own
/// machine. `temet-work trust-folder` runs this; the daemon runs that on the
/// machine a folder on another machine is on.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn trust_folder(runtime: &str, folder: &Path) -> Result<(), String> {
    #[cfg(feature = "harness")]
    {
        harnesses().trust(runtime, folder)
    }
    #[cfg(not(feature = "harness"))]
    {
        Err(format!(
            "no runtime \"{runtime}\" in this build: it was built without runtimes"
        ))
    }
}

/// The program the runtime `brief` names (the build's default when it names
/// none) would start for it, as `temet-work check` prints it.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn agent_program(
    brief: &temet_work_core::launch::Brief,
) -> Result<temet_work_core::launch::Program, String> {
    #[cfg(feature = "harness")]
    {
        let part = harnesses();
        let id = brief
            .runtime
            .clone()
            .or_else(|| part.default_id().map(String::from))
            .ok_or("this build has no default runtime")?;
        part.program(&id, brief)
    }
    #[cfg(not(feature = "harness"))]
    {
        Err("this build has no runtimes".into())
    }
}

/// Whether the runtime `runtime` can resume its session `id` in `folder` on this
/// machine: the id has the runtime's form and the session's own file is where
/// a resume there looks. `temet-work has-session` runs this; the daemon runs
/// that on the agent's machine before it resumes a lost agent's session.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn has_session(runtime: &str, folder: &Path, id: &str) -> Result<(), String> {
    #[cfg(feature = "harness")]
    {
        harnesses().has_session(runtime, folder, id)
    }
    #[cfg(not(feature = "harness"))]
    {
        Err(format!(
            "no runtime \"{runtime}\" in this build: it was built without runtimes"
        ))
    }
}

/// An agent's session as `temet-work agent-usage` is told it: what the daemon
/// knows that finds the session's own file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentSession {
    /// The folder the agent runs in.
    pub folder: Option<std::path::PathBuf>,
    /// When it started, in milliseconds since 1970.
    pub started_ms: Option<u64>,
    /// The SHA-256 of its task, as 64 lower-case hex digits.
    pub task_sha256: Option<String>,
    /// The id its runtime was told to give its session.
    pub session_id: Option<String>,
}

/// The latest reading of an agent's session for the runtime `runtime`, from
/// the runtime's own files on this machine, as one line of JSON; `None` when
/// they say nothing about it. For a session started with no id, the line also
/// gives the id the runtime's files hold for it (`session_id`), when they hold
/// one. `temet-work agent-usage` runs this; the daemon runs that on the agent's
/// machine. It reads only the fields that count tokens and the session's id,
/// and writes nothing.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn agent_usage(runtime: &str, session: &AgentSession) -> Result<Option<String>, String> {
    #[cfg(feature = "harness")]
    {
        let session = harness::Session {
            folder: session.folder.clone(),
            started_ms: session.started_ms,
            task_sha256: session.task_sha256.clone(),
            session_id: session.session_id.clone(),
        };
        let part = harnesses();
        let reading = part.usage(runtime, &session)?;
        let found = part.found_session_id(runtime, &session)?;
        let mut line = match reading {
            Some(r) => serde_json::to_value(r).map_err(|e| e.to_string())?,
            None if found.is_some() => serde_json::json!({}),
            None => return Ok(None),
        };
        if let (Some(id), Some(fields)) = (found, line.as_object_mut()) {
            fields.insert("session_id".into(), id.into());
        }
        Ok(Some(line.to_string()))
    }
    #[cfg(not(feature = "harness"))]
    {
        Err(format!(
            "no runtime \"{runtime}\" in this build: it was built without runtimes"
        ))
    }
}

/// The daemon's host: the event log at `path` replayed onto a world that
/// already holds what `parts` offer, so an older log's plain model is bound to
/// the build's default runtime where the log set no global one. Readers run in
/// `readers`, beside the log.
pub fn start(path: &Path, parts: Vec<Box<dyn Part>>) -> Result<Host, String> {
    let (journal, mut world) = journal(path, temet_work_core::host::catalog(&parts))?;
    world.readers = Some(path.with_file_name("readers"));
    world.worktrees = Some(path.with_file_name("worktrees"));
    Ok(Host::new(world, parts, journal))
}

/// Opens the event log at `path` and rebuilds the state from it, onto a world
/// that holds `catalog`. A build without the store keeps events in memory, so
/// nothing survives a restart.
#[cfg(feature = "store")]
pub fn journal(path: &Path, catalog: Catalog) -> Result<(Box<dyn Journal>, World), String> {
    let (log, entries) = store::Log::open(path).map_err(|e| e.to_string())?;
    // Each entry at the time it was logged with, so a restart gives each issue
    // the same time it last changed.
    let world = store::replay_onto(
        World {
            catalog,
            ..World::default()
        },
        &entries,
    );
    Ok((Box::new(log), world))
}

/// Opens the event log at `path` and rebuilds the state from it, onto a world
/// that holds `catalog`. A build without the store keeps events in memory, so
/// nothing survives a restart.
#[cfg(not(feature = "store"))]
pub fn journal(path: &Path, catalog: Catalog) -> Result<(Box<dyn Journal>, World), String> {
    let _ = path;
    Ok((
        Box::new(temet_work_core::host::Memory::default()),
        World {
            catalog,
            ..World::default()
        },
    ))
}

/// What a build's parts offer for the settings that name a service.
pub type Catalog = std::collections::BTreeMap<String, temet_work_core::settings::Choice>;
