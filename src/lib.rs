//! Wires the compiled-in parts together. A part is one feature in Cargo.toml,
//! one optional dependency and one `#[cfg]` block here; a service adds itself
//! to each part it serves inside that part's block. `tests/parts.rs` checks all three.

/// Runs each named case of one test, then fails naming every case that failed.
#[cfg(test)]
macro_rules! cases {
    ($($case:ident),+ $(,)?) => {
        $crate::run_cases(&[$((stringify!($case), $case as fn())),+])
    };
}

/// Runs every case, each caught on its own, and fails naming those that panicked.
#[cfg(test)]
pub(crate) fn run_cases(cases: &[(&str, fn())]) {
    let failed: Vec<&str> = cases
        .iter()
        .filter(|(_, case)| std::panic::catch_unwind(*case).is_err())
        .map(|(name, _)| *name)
        .collect();
    assert!(failed.is_empty(), "failed cases: {failed:?}");
}

#[cfg(test)]
#[path = "../tests/short_dir/mod.rs"]
mod short_dir;

#[cfg(all(test, feature = "codehost"))]
#[path = "../tests/common/git_history.rs"]
mod git_history;

pub mod briefs;
pub mod check;
#[cfg(feature = "store")]
pub mod claimer;
pub mod cli;
pub mod config;
pub mod daemon;
#[cfg(feature = "store-postgres")]
pub mod database;
pub mod ext;
#[cfg(feature = "store")]
mod follow;
pub mod health;
pub mod history;
pub mod labels;
mod listeners;
pub mod manage;
pub mod mcp;
mod notices;
pub mod offering_replay;
pub mod onboard;
mod progress;
pub mod replay;
mod retry;
#[cfg(feature = "store")]
pub mod shared;
pub mod socket;
pub mod stagecheck;
pub mod starts;
pub mod tls;
pub mod token;
pub mod watch;
pub mod web;
pub mod writer;

use std::path::Path;

pub use writer::Keep;

use temet_work_core::host::Host;
use temet_work_core::{Part, World};

/// The parts compiled into this build, in a fixed order: the parts services
/// plug into first, then the rest.
pub fn parts() -> Vec<Box<dyn Part>> {
    parts_with(None)
}

/// [`parts_with_extensions`] with no extension, which cannot fail.
pub fn parts_with(log: Option<&Path>) -> Vec<Box<dyn Part>> {
    parts_with_extensions(log, &ext::Extensions::none()).unwrap_or_default()
}

/// The id of this build: the commit it was built from, `-dirty` when the
/// checkout had changes, or `unknown` outside a git checkout.
pub const BUILD: &str = env!("TEMET_WORK_BUILD");

/// The parts, with the code-host part's copies of each repository beside `log`, and
/// the runtimes, runners and trackers of `extensions` beside the compiled-in ones.
/// An extension whose id is one of this build's own is refused, naming it.
pub fn parts_with_extensions(
    log: Option<&Path>,
    extensions: &ext::Extensions,
) -> Result<Vec<Box<dyn Part>>, String> {
    parts_with_listener(log, extensions, None)
}

/// The parts with the pathname of the daemon's Unix listener for local agents.
#[cfg_attr(
    not(all(feature = "codehost", feature = "runner")),
    allow(unused_variables)
)]
pub fn parts_with_listener(
    log: Option<&Path>,
    extensions: &ext::Extensions,
    listener: Option<&Path>,
) -> Result<Vec<Box<dyn Part>>, String> {
    #[allow(unused_mut)]
    let mut parts: Vec<Box<dyn Part>> = Vec::new();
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
        #[cfg(feature = "tracker-gitlab")]
        part.add(Box::new(gitlab::tracker::GitLab::default()));
        #[cfg(feature = "tracker-local")]
        part.add(Box::new(local::tracker::Local::default()));
        add_tracker_extensions(&mut part, extensions)?;
        parts.push(Box::new(part));
    }
    #[cfg(feature = "runner")]
    {
        let dir = log
            .map(|p| p.with_added_extension("prompts"))
            .unwrap_or_else(|| state_dir().join("prompts"));
        #[allow(unused_mut)]
        let mut part = runner::Runners::default()
            .local_socket(listener)
            .prompt_dir(dir);
        #[cfg(any(
            feature = "runner-herdr",
            feature = "runner-tmux",
            feature = "runner-bridge"
        ))]
        let endpoint = |address: &str| {
            format!(
                "{}:{}:{address}",
                rustix::system::uname().nodename().to_string_lossy(),
                rustix::process::getuid().as_raw()
            )
        };
        #[cfg(feature = "runner-herdr")]
        {
            let address = herdr::runner::socket_path().unwrap_or_default();
            part.schedule_endpoint("herdr", endpoint(&address.to_string_lossy()));
            part.add_remote(Box::new(herdr::runner::Herdr::default().build(BUILD)));
        }
        #[cfg(feature = "runner-tmux")]
        {
            let tmux = match log {
                Some(log) => tmux::runner::Tmux::default()
                    .log(log)
                    .scripts(&log.with_file_name("tmux")),
                None => tmux::runner::Tmux::default(),
            };
            part.schedule_endpoint(runner::Runner::id(&tmux), endpoint(&tmux.socket_name()));
            part.add(Box::new(tmux));
        }
        #[cfg(feature = "runner-bridge")]
        for r in &extensions.runners {
            let id = runner::Runner::id(r);
            if part.ids().contains(&id) {
                return Err(taken("runner", id, &part.ids()));
            }
            part.schedule_endpoint(
                id,
                endpoint(&log.unwrap_or_else(|| Path::new("")).to_string_lossy()),
            );
            part.add_acting(Box::new(r.clone()), r.acts());
        }
        parts.push(Box::new(part));
    }
    #[cfg(feature = "harness")]
    parts.push(Box::new(harnesses_with(extensions)?));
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
        #[cfg(feature = "codehost-local")]
        part.add(Box::new(local::codehost::Local::default()));
        parts.push(Box::new(part));
    }
    #[cfg(feature = "store")]
    parts.push(Box::new(store::Stores));
    #[cfg(feature = "store")]
    parts.push(Box::new(offering_replay::Replays::new(
        std::sync::Arc::new(offering_replay::Child),
    )));
    #[cfg(feature = "store")]
    parts.push(Box::new(stagecheck::StageChecks::new(std::sync::Arc::new(
        briefs::Temet,
    ))));
    #[cfg(feature = "mike")]
    {
        #[cfg(feature = "mike-inspect")]
        let part = match inspect::mike::Inspect::from_env() {
            Some(api) => mike::Mike::with(std::sync::Arc::new(api)),
            None => mike::Mike::default(),
        };
        #[cfg(not(feature = "mike-inspect"))]
        let part = mike::Mike::default();
        parts.push(Box::new(part));
    }
    #[cfg(feature = "mirror")]
    {
        #[cfg(feature = "mirror-github")]
        let service = std::sync::Arc::new(github.mirror());
        parts.push(Box::new(mirror::global::GlobalWrites::new(move || {
            #[allow(unused_mut)]
            let mut part = mirror::Mirrors::default();
            #[cfg(feature = "mirror-github")]
            part.add(service.clone());
            part
        })));
    }
    #[cfg(feature = "notify")]
    {
        #[allow(unused_mut)]
        let mut part = notify::Notices::default();
        #[cfg(feature = "notify-webhook")]
        part.add(std::sync::Arc::new(webhook::notify::Webhook::default()));
        parts.push(Box::new(part));
    }
    Ok(parts)
}

/// Adds each tracker of `extensions` to `part`, after the trackers compiled into
/// this build. One whose id is one of those is refused, naming it.
#[cfg(feature = "tracker")]
#[cfg_attr(not(feature = "tracker-bridge"), allow(unused_variables))]
pub fn add_tracker_extensions(
    part: &mut tracker::Trackers,
    extensions: &ext::Extensions,
) -> Result<(), String> {
    #[cfg(feature = "tracker-bridge")]
    for t in &extensions.trackers {
        let id = tracker::Tracker::id(t);
        if part.ids().contains(&id) {
            return Err(taken("tracker", id, &part.ids()));
        }
        part.add_async(std::sync::Arc::new(t.clone()));
    }
    Ok(())
}

/// Why an extension may not have `id`: it is one of this build's own.
#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn taken(family: &str, id: &str, ids: &[&str]) -> String {
    format!(
        "[[extension]] {id}: {id} is a {family} of this build's own; give the extension another \
         id. This build has: {}",
        ids.join(", ")
    )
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
    harnesses_with(&ext::Extensions::none()).unwrap_or_default()
}

/// The harness part, with each harness compiled into this build and each
/// runtime of `extensions`, whose programs it makes away from the loop.
#[cfg(feature = "harness")]
#[cfg_attr(not(feature = "harness-bridge"), allow(unused_variables))]
fn harnesses_with(extensions: &ext::Extensions) -> Result<harness::Harnesses, String> {
    #[allow(unused_mut)]
    let mut part = harness::Harnesses::default();
    #[cfg(feature = "harness-claude")]
    part.add_checked(
        Box::new(claude::harness::Claude),
        claude::harness::readiness(),
    );
    #[cfg(feature = "harness-claude")]
    part.add_status_lines(Box::new(claude::harness::Claude));
    #[cfg(feature = "harness-claude")]
    part.add_corpus(Box::new(claude::harness::Claude));
    #[cfg(feature = "harness-claude")]
    part.add_warm(Box::new(claude::harness::Claude));
    #[cfg(feature = "harness-codex")]
    part.add_checked(Box::new(codex::harness::Codex), codex::harness::readiness());
    #[cfg(feature = "harness-codex")]
    part.add_corpus(Box::new(codex::harness::Codex));
    #[cfg(feature = "harness-gemini")]
    part.add_checked(
        Box::new(gemini::harness::Gemini),
        gemini::harness::readiness(),
    );
    #[cfg(feature = "harness-opencode")]
    part.add_checked(
        Box::new(opencode::harness::Opencode),
        opencode::harness::readiness(),
    );
    #[cfg(feature = "harness-agy")]
    part.add_checked(Box::new(agy::harness::Agy), agy::harness::readiness());
    #[cfg(feature = "harness-agy")]
    part.add_status_lines(Box::new(agy::harness::Agy));
    #[cfg(feature = "harness-bridge")]
    for r in &extensions.runtimes {
        let id = harness::Harness::id(r);
        if part.ids().contains(&id) {
            return Err(taken("runtime", id, &part.ids()));
        }
        part.add_blocking(std::sync::Arc::new(r.clone()));
    }
    Ok(part)
}

/// Marks `folder` trusted for the runtime `runtime` in its user files on this
/// machine. `temet-work trust-folder` runs this.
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

/// Whether the account whose config folder the runtime `runtime`'s variable
/// names on this machine is signed in, or why it could not be asked.
/// `temet-work signed-in` runs this.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn signed_in(runtime: &str) -> Result<temet_work_core::launch::SignIn, String> {
    #[cfg(feature = "harness")]
    {
        harnesses().signed_in(runtime)
    }
    #[cfg(not(feature = "harness"))]
    {
        Err(format!(
            "no runtime \"{runtime}\" in this build: it was built without runtimes"
        ))
    }
}

/// The runner a replay starts its sessions in: `herdr` (the default) or `tmux`.
#[cfg(feature = "runner")]
pub fn replay_runner(id: Option<&str>) -> Result<std::sync::Arc<dyn runner::Runner>, String> {
    match id.unwrap_or("herdr") {
        #[cfg(feature = "runner-herdr")]
        "herdr" => Ok(std::sync::Arc::new(
            herdr::runner::Herdr::default().build(BUILD),
        )),
        #[cfg(feature = "runner-tmux")]
        "tmux" => Ok(std::sync::Arc::new(tmux::runner::Tmux::default())),
        other => Err(format!("this build has no runner {other} for a replay")),
    }
}

/// Builds the config folder `dest` for a session that runs a corpus variant
/// (`temet-work corpus-folder RUNTIME DEST`), from `TEMET_WORK_VARIANT`,
/// `TEMET_WORK_CORPUS_BASE` and `TEMET_WORK_CORPUS_WORK`, and fails unless it is signed in.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn build_variant(runtime: &str, dest: &Path) -> Result<(), String> {
    #[cfg(feature = "harness")]
    {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let pieces: Vec<harness::Piece> = match std::env::var(harness::VARIANT_VAR) {
            Ok(json) => serde_json::from_str(&json).map_err(|e| {
                format!("{} is not the variant's pieces: {e}", harness::VARIANT_VAR)
            })?,
            Err(_) => return Err(format!("{} is not set", harness::VARIANT_VAR)),
        };
        let home = var("HOME").ok_or("HOME is not set")?;
        let base = harness::corpus::Base {
            folder: var(harness::CORPUS_BASE_VAR).map(std::path::PathBuf::from),
            home: std::path::PathBuf::from(home),
        };
        let work = var(harness::CORPUS_WORK_VAR).map(std::path::PathBuf::from);
        let part = harnesses();
        part.build_variant(runtime, dest, &base, &pieces, work.as_deref())?;
        let Some(account_var) = part.account_var_of(runtime) else {
            return Ok(());
        };
        let exe = std::env::current_exe().map_err(|e| format!("cannot find myself: {e}"))?;
        let out = std::process::Command::new(exe)
            .args(["signed-in", runtime])
            .env(&account_var, dest)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("cannot check the sign-in of {}: {e}", dest.display()))?;
        let said: temet_work_core::launch::SignIn =
            serde_json::from_slice(&out.stdout).map_err(|_| {
                format!(
                    "cannot check the sign-in of {}: {}",
                    dest.display(),
                    String::from_utf8_lossy(&out.stderr).trim()
                )
            })?;
        if said.signed_in {
            Ok(())
        } else {
            Err(format!(
                "the variant folder {} is not signed in{}",
                dest.display(),
                said.why.map_or_else(String::new, |w| format!(": {w}"))
            ))
        }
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
    agent_program_with(&ext::Extensions::none(), brief)
}

/// [`agent_program`], with the runtimes of `extensions` too.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn agent_program_with(
    extensions: &ext::Extensions,
    brief: &temet_work_core::launch::Brief,
) -> Result<temet_work_core::launch::Program, String> {
    #[cfg(feature = "harness")]
    {
        let part = harnesses_with(extensions)?;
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
/// machine: its file is where a resume looks, and its context holds fewer tokens than
/// `too_large`, when given. `temet-work has-session` runs this.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn has_session(
    runtime: &str,
    folder: &Path,
    id: &str,
    too_large: Option<u64>,
) -> Result<(), String> {
    #[cfg(feature = "harness")]
    {
        let part = harnesses();
        part.has_session(runtime, folder, id)?;
        let Some(limit) = too_large else {
            return Ok(());
        };
        let session = harness::Session {
            folder: Some(folder.to_path_buf()),
            session_id: Some(id.to_owned()),
            ..Default::default()
        };
        harness::too_large(part.usage(runtime, &session)?.as_ref(), limit)
    }
    #[cfg(not(feature = "harness"))]
    {
        Err(format!(
            "no runtime \"{runtime}\" in this build: it was built without runtimes"
        ))
    }
}

pub fn project_read(request: &str) -> Result<String, String> {
    #[cfg(feature = "runner")]
    {
        runner::project_reads::helper(request, |machine, roots| {
            #[cfg(feature = "harness")]
            {
                harnesses().project_sessions(machine, roots)
            }
            #[cfg(not(feature = "harness"))]
            {
                let _ = (machine, roots);
                Err("no session readers in this build".into())
            }
        })
    }
    #[cfg(not(feature = "runner"))]
    {
        let _ = request;
        Err("no project helper in this build".into())
    }
}

pub fn step_session(request: &str) -> Result<String, String> {
    #[cfg(feature = "harness")]
    {
        harnesses().step_session(request)
    }
    #[cfg(not(feature = "harness"))]
    {
        let _ = request;
        Err("session reads are not offered".into())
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
    /// The SHA-256 of the secret its launch was given, as 64 lower-case hex digits.
    pub launch_sha256: Option<String>,
    /// The id its runtime was told to give its session.
    pub session_id: Option<String>,
}

/// The latest reading of an agent's session for the runtime `runtime`, from the
/// runtime's own files as JSON, or the files opened since `opened_since`.
/// None when unread; writes nothing.
#[cfg_attr(not(feature = "harness"), allow(unused_variables))]
pub fn agent_usage(
    runtime: &str,
    session: &AgentSession,
    opened_since: Option<u64>,
) -> Result<Option<String>, String> {
    #[cfg(feature = "harness")]
    {
        let session = harness::Session {
            folder: session.folder.clone(),
            started_ms: session.started_ms,
            task_sha256: session.task_sha256.clone(),
            launch_sha256: session.launch_sha256.clone(),
            session_id: session.session_id.clone(),
        };
        let part = harnesses();
        if let Some(since) = opened_since {
            return Ok(part
                .opened(runtime, &session, since)?
                .map(|opened| serde_json::json!({"opened": opened}).to_string()));
        }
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

/// The folder temet-work keeps the files agents and their commands share on this
/// machine: `$XDG_STATE_HOME/temet-work`, else `~/.local/state/temet-work`.
pub fn state_dir() -> std::path::PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("temet-work")
}

/// What the status line command of the runtime `runtime` gives for `input`:
/// the person's own command's output and exit code
/// (`Harness::status_line`). `temet-work statusline` runs this.
#[cfg(feature = "harness")]
pub fn status_line(runtime: &str, input: &[u8]) -> Result<harness::StatusLine, String> {
    harnesses().status_line(runtime, input, &state_dir(), now_ms())
}

pub fn readiness(runtime: &str) -> Result<(), String> {
    #[cfg(feature = "harness")]
    {
        harnesses().readiness(runtime)
    }
    #[cfg(not(feature = "harness"))]
    {
        Err(format!("no runtime {runtime} in this build"))
    }
}

pub fn discard_session(id: &str) -> Result<(), String> {
    #[cfg(feature = "harness")]
    {
        harness::session::discard(id)
    }
    #[cfg(not(feature = "harness"))]
    {
        let _ = id;
        Err("built without runtimes".into())
    }
}

pub fn report_refusal(
    transport: &dyn socket::Transport,
    by: Option<String>,
    secret: Option<String>,
) -> bool {
    let (Some(by), Some(secret)) = (by, secret) else {
        return false;
    };
    let request = temet_work_core::Request {
        secret: Some(secret),
        ..temet_work_core::Request::new(
            Some(temet_work_core::ids::AgentId::new(by)),
            temet_work_core::Command::Refusal,
        )
    };
    matches!(
        socket::send_request(transport, &request),
        Ok(socket::Reply::Done { .. })
    )
}

pub fn pre_tool(
    runtime: &str,
    input: &[u8],
    rules: &[u8],
    out: &mut dyn std::io::Write,
    report: impl FnOnce() -> bool,
) -> Result<(), String> {
    #[cfg(feature = "harness")]
    {
        let printed = harnesses().pre_tool(runtime, input, rules)?;
        if printed.is_empty() {
            return Ok(());
        }
        out.write_all(printed.as_bytes())
            .and_then(|()| out.flush())
            .map_err(|_| "cannot write refusal")?;
        if !report() {
            return Err("call denied but the daemon could not record the refusal".into());
        }
        Ok(())
    }
    #[cfg(not(feature = "harness"))]
    {
        let _ = (input, rules, out, report);
        Err(format!("no runtime {runtime} in this build"))
    }
}

/// Writes to `out` what the hook of `runtime` prints for `input` when agent `by` runs it: the
/// messages one `hear` over `transport` hands out. After the text is written and flushed, one
/// `heard` confirms them. `temet-work hook` runs this.
#[cfg(feature = "harness")]
pub fn hook(
    runtime: &str,
    input: &[u8],
    by: Option<&str>,
    secret: Option<String>,
    transport: &dyn socket::Transport,
    out: &mut dyn std::io::Write,
) -> Result<(), String> {
    let send = |command| {
        let request = temet_work_core::Request {
            secret: secret.clone(),
            ..temet_work_core::Request::new(Some(temet_work_core::ids::AgentId::new(by?)), command)
        };
        match socket::send_request(transport, &request) {
            Ok(reply @ socket::Reply::Done { .. } | reply @ socket::Reply::Heard { .. }) => {
                Some(reply)
            }
            Ok(socket::Reply::Refused { why, .. }) => {
                eprintln!("temet-work hook: refused: {why}");
                None
            }
            Ok(_) => None,
            Err(e) => {
                eprintln!("temet-work hook: {e}");
                None
            }
        }
    };
    let mut handed = Vec::new();
    let mut hear = || match send(temet_work_core::Command::Hear)? {
        socket::Reply::Heard { text, messages } => {
            handed = messages;
            Some(text)
        }
        _ => None,
    };
    let printed = harnesses().hook(runtime, input, &mut hear)?;
    if printed.is_empty() || handed.is_empty() {
        return Ok(());
    }
    out.write_all(printed.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| format!("the hook's text was not written: {e}"))?;
    send(temet_work_core::Command::Heard { messages: handed });
    Ok(())
}

/// Without runtimes there is no hook.
#[cfg(not(feature = "harness"))]
pub fn hook(
    runtime: &str,
    _input: &[u8],
    _by: Option<&str>,
    _secret: Option<String>,
    _transport: &dyn socket::Transport,
    _out: &mut dyn std::io::Write,
) -> Result<(), String> {
    Err(format!(
        "no runtime \"{runtime}\" in this build: it was built without runtimes"
    ))
}

/// Without runtimes there is no status line.
#[cfg(not(feature = "harness"))]
pub fn status_line(runtime: &str, _input: &[u8]) -> Result<StatusLineOut, String> {
    Err(format!(
        "no runtime \"{runtime}\" in this build: it was built without runtimes"
    ))
}

/// What a status line command gave, in a build without runtimes.
#[cfg(not(feature = "harness"))]
pub struct StatusLineOut {
    /// Its standard output.
    pub output: Vec<u8>,
    /// Its exit code.
    pub code: i32,
}

/// This machine's clock, in milliseconds since 1970.
#[cfg_attr(not(feature = "harness"), allow(dead_code))]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The host on the event log at `path` (or on nothing, in a build without
/// the log), and the store, for the writer: what tests start from. The daemon
/// starts on the database ([`start_on`]).
pub fn start(path: &Path, parts: Vec<Box<dyn Part>>) -> Result<(Host, Keep), String> {
    let keep = keep(path, temet_work_core::host::catalog(&parts))?;
    let host = start_on(&keep, path, parts)?;
    Ok((host, keep))
}

/// The store at `path`: the event log, replayed onto a world that holds
/// `catalog` at each load. It fails when another daemon has the log open.
#[cfg(feature = "store-jsonl")]
pub fn keep(path: &Path, catalog: Catalog) -> Result<Keep, String> {
    let log = jsonl::store::LogStore::open(path, catalog).map_err(|e| e.to_string())?;
    Ok(Keep::store(std::sync::Arc::new(log)))
}

/// The daemon's host on `keep`, started from what it loads onto a world that
/// already holds what `parts` offer. Readers and worktrees go beside `path`,
/// the state folder's log file, whether or not the log is the store.
pub fn start_on(keep: &Keep, path: &Path, parts: Vec<Box<dyn Part>>) -> Result<Host, String> {
    let (host, _) = start_after(keep, path, parts)?;
    #[cfg(feature = "store")]
    let host = {
        let mut host = host;
        keep.fold_steps(&mut host, now_ms())?;
        host
    };
    Ok(host)
}

/// [`start_on`], with where the load left the events, from which a daemon
/// that shares its store reads what other daemons commit.
pub fn start_after(
    keep: &Keep,
    path: &Path,
    parts: Vec<Box<dyn Part>>,
) -> Result<(Host, temet_work_core::AfterLoad), String> {
    let mut parts = parts;
    for part in &mut parts {
        part.schedule_history(keep.schedule_history());
        part.schedule_texts(keep.schedule_texts());
    }
    let catalog = temet_work_core::host::catalog(&parts);
    let loaded = temet_work_core::work::block_on(keep.load())?;
    let from_store = loaded.is_some();
    let after = loaded.as_ref().map(|l| l.after.clone()).unwrap_or_default();
    let mut world = match loaded {
        Some(loaded) => World::from_loaded(loaded, catalog),
        None => World {
            catalog,
            ..World::default()
        },
    };
    world.readers = Some(path.with_file_name("readers"));
    world.worktrees = Some(path.with_file_name("worktrees"));
    world.variant_folders = Some(path.with_file_name("variants"));
    let mut host = Host::new(world, parts);
    if from_store {
        host.rows_left_in_store();
        host.seed(&after.facts);
    }
    Ok((host, after))
}

/// A daemon's start up to its claims: the host loaded from its store, and its
/// machine file checked against what the store holds.
pub struct Starting {
    #[cfg(feature = "store")]
    keep: Keep,
    host: Host,
    #[cfg_attr(not(feature = "store"), allow(dead_code))]
    after: temet_work_core::AfterLoad,
    prepared: config::Prepared,
    written: Option<String>,
}

/// [`starting_as`] on a machine with no name but `local`.
pub fn starting(
    keep: &Keep,
    log_path: &Path,
    parts: Vec<Box<dyn Part>>,
    config_path: &Path,
    text: Option<&str>,
) -> Result<Starting, String> {
    starting_as(None, keep, log_path, parts, config_path, text)
}

/// Loads the host from `keep` ([`start_after`]) for the daemon of `machine` and checks the
/// machine file `text` against it ([`config::prepare`]) before the daemon claims or logs
/// anything. With no file it starts on its store and writes [`Starting::written`].
pub fn starting_as(
    machine: Option<temet_work_core::ids::MachineId>,
    keep: &Keep,
    log_path: &Path,
    parts: Vec<Box<dyn Part>>,
    config_path: &Path,
    text: Option<&str>,
) -> Result<Starting, String> {
    let (mut host, after) = start_after(keep, log_path, parts)?;
    let named = machine.map(|machine| {
        host.set_here(machine.clone());
        let mut world = host.world().clone();
        if world.counters.local.is_none() {
            world.apply(&temet_work_core::Event::LocalNamed { machine });
        }
        world
    });
    let world = named.as_ref().unwrap_or(host.world());
    let (prepared, written) = match text {
        Some(text) => (config::prepare(world, config_path, text)?, None),
        None => {
            let written = manage::from_world(world);
            (
                config::prepare_listed(world, config_path, &written)?,
                Some(written),
            )
        }
    };
    Ok(Starting {
        #[cfg(feature = "store")]
        keep: keep.clone(),
        host,
        after,
        prepared,
        written,
    })
}

impl Starting {
    /// The machine file the daemon writes at start when it was given none, from what its
    /// store holds; none when it was given one.
    pub fn written(&self) -> Option<&str> {
        self.written.as_deref()
    }

    /// The claims of a daemon whose store other daemons may share: the global stream
    /// and its projects when no daemon holds them, and its share of the open issues
    /// ([`claimer`]), set on its host. None for a store one daemon keeps alone.
    #[cfg(feature = "store")]
    pub async fn share(&mut self, keep: &Keep) -> Result<Option<shared::Shared>, String> {
        use claimer::{Claimer, Wants, boot_ms};
        let Some(store) = keep.handle() else {
            return Ok(None);
        };
        if store.daemon().is_empty() {
            return Ok(None);
        }
        let mut claimer = Claimer::new(std::sync::Arc::clone(&store), boot_ms);
        let claims = claimer.turn(&Wants::of(self.host.world())).await?;
        if !claims.global {
            let holder = claims
                .others
                .get(&temet_work_core::Stream::Global)
                .map_or("another daemon", String::as_str);
            eprintln!(
                "temet-workd: {holder} holds this store's global claim, so it brings the store in \
                 line with what this daemon's machine file lists, and starts the \
                 investigations; this daemon works the projects and issues it holds"
            );
        }
        eprintln!(
            "temet-workd: working as {} on {} project(s) and {} open issue(s) of this store",
            claims.daemon,
            claims.projects.len(),
            claims.issues.len()
        );
        self.host.set_claims(Some(claims.clone()));
        let after = std::mem::take(&mut self.after);
        let last = shared::Shared::last_followed(&claims.daemon, &after.facts);
        let mut shared = shared::Shared::new(claimer, claims, after, self.host.world());
        if let Some(mut from) = last {
            loop {
                let page = store
                    .events_after(from, vec!["IssueSynced".into()], 1_000)
                    .await
                    .map_err(|e| format!("reading the syncs since the last commit: {}", e.0))?;
                let more = page.more && page.unread.is_none();
                from = page.next;
                shared.missed(self.host.world(), page);
                if !more {
                    break;
                }
            }
        }
        Ok(Some(shared))
    }

    /// Logs the start and applies the machine file at `config_path`, after a hold when
    /// `hold` asks for one. With `once` the work runs in place to its end, otherwise
    /// away from the loop ([`Host::defer`]). Returns the host and the replaced settings.
    pub fn begin(
        self,
        once: bool,
        hold: bool,
        config_path: &Path,
        now_ms: u64,
    ) -> Result<(Host, Vec<String>), String> {
        let mut host = if once { self.host } else { self.host.defer() };
        if host.world().log.is_none() {
            let id = format!("{now_ms:x}{:x}", std::process::id());
            host.handle(now_ms, temet_work_core::Event::LogStarted { id })?;
        }
        if let Some(machine) = host.world().here.clone()
            && host.world().counters.local.is_none()
        {
            host.handle(now_ms, temet_work_core::Event::LocalNamed { machine })?;
        }
        if !host.world().one_round() {
            host.handle(now_ms, temet_work_core::Event::LoopRulesChanged)?;
        }
        if !host.world().issue_flows_enabled() {
            host.handle(now_ms, temet_work_core::Event::IssueFlowsEnabled)?;
        }
        if !host.world().after_merge_stages_enabled() {
            host.handle(now_ms, temet_work_core::Event::AfterMergeStagesEnabled)?;
        }
        host.keep_stage_models(now_ms)?;
        if hold && !host.world().held {
            host.handle(now_ms, temet_work_core::Event::Held)?;
        }
        #[cfg(feature = "store")]
        self.keep.fold_steps(&mut host, now_ms)?;
        self.prepared.apply(&mut host, config_path, now_ms)?;
        let replaced = config::replaced(host.world());
        Ok((host, replaced))
    }
}

/// One round, as `temet-workd --once` runs it: each part asked once what is
/// due, that work run here, and every event of the run committed to `keep`.
/// Returns what `temet-work status` prints after it.
pub fn round(host: &mut Host, keep: &Keep, now_ms: u64) -> Result<String, String> {
    let flushed = host.flush(now_ms)?;
    temet_work_core::work::block_on(keep.commit(vec![flushed.batch]))?;
    Ok(temet_work_core::text::text(host.world(), host.problems()))
}

/// No store: a build without one keeps nothing between runs.
#[cfg(not(feature = "store-jsonl"))]
pub fn keep(path: &Path, catalog: Catalog) -> Result<Keep, String> {
    let _ = (path, catalog);
    Ok(Keep::nothing())
}

/// What a build's parts offer for the settings that name a service.
pub type Catalog = std::collections::BTreeMap<String, temet_work_core::settings::Choice>;
