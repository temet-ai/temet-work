//! Harnesses: the programs that do the work. A harness turns a brief into
//! the program a runner starts. This crate holds the [`Harness`] contract, its
//! [`wire`] types and the schema made from them, and a [`FakeHarness`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use temet_work_world::model::AgentState;
use temet_work_world::settings::Choice;
use temet_work_world::{Note, Outcome, Work, World};

pub mod corpus;
pub mod oneshot;
pub use oneshot::{CommandLine, Execute, Process};
pub use temet_work_world::summary::Failure;

pub mod wire;

pub use temet_work_world::launch::Launch;
pub use temet_work_world::variants::{Do, Piece, Place, Variant};
/// What a service that builds a variant's config folder, and its tests, name
/// without a dependency on the core: the variant and its pieces, the launch a
/// start carries and the effect it comes to.
pub use temet_work_world::{Effect, Part};

/// The core types this contract uses, re-exported so services need no other crate.
pub use temet_work_world::corpus::{Ask, Dir, Rule, Spec, Subject};
pub use temet_work_world::ids::{AgentId, IssueId, MachineId, ProjectId};
pub use temet_work_world::launch::{
    BIN_VAR, Brief, InitialInput, InputBox, InputCheck, Program, Resume, ResumeRun, SECRET_VAR,
    Sandbox, ScheduleBrief, ScheduleProgram, WarmBrief,
};

pub mod history;
pub mod input;
mod probe;
pub mod session;
pub mod transcript;
pub use temet_work_world::launch::SignIn;
pub use temet_work_world::model::{Account, AgentAccount, Reading, Role, SessionRequests};
pub use temet_work_world::settings::Takes;

/// An agent's session, as a reader of its runtime's own files finds it
/// ([`Harness::usage`]).
#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Session {
    /// The folder it runs in.
    pub folder: Option<PathBuf>,
    /// When it started, in milliseconds since 1970.
    pub started_ms: Option<u64>,
    /// The SHA-256 of its task, the first prompt it was given, as 64 lower-case
    /// hex digits ([`task_sha256`]); none for an agent this daemon did not
    /// start, as after a restart.
    pub task_sha256: Option<String>,
    /// The digest of its launch's secret ([`launch_sha256`]); none when it had none. A
    /// runtime outside this process is not sent it, and [`usage_program`] leaves it out.
    #[serde(skip)]
    pub launch_sha256: Option<String>,
    /// The id its runtime was told to give its session, for a runtime that
    /// takes one.
    pub session_id: Option<String>,
}

/// The SHA-256 of `task` with the white space at its ends left out, as 64
/// lower-case hex digits: how [`Session::task_sha256`] names a task.
pub fn task_sha256(task: &str) -> String {
    sha256(task.trim())
}

/// The SHA-256 of an agent's secret ([`SECRET_VAR`]) as it is, as 64 lower-case hex
/// digits: how the log and [`Session::launch_sha256`] name one launch of an agent.
pub fn launch_sha256(secret: &str) -> String {
    sha256(secret)
}

fn sha256(text: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One harness, added by a service.
pub trait Harness: Send + Sync {
    fn small_model(&self) -> Option<&str> {
        None
    }

    fn one_shot(&self, _model: &str, _prompt: &str, _run: &dyn Execute) -> Result<String, Failure> {
        Err(Failure::NotOffered)
    }

    fn project_sessions(
        &self,
        _roots: &history::Roots,
    ) -> Option<Result<history::History, String>> {
        None
    }

    fn transcript(&self) -> Option<transcript::Adapter> {
        None
    }

    /// A short, stable id: the name of the service that adds it (`claude`).
    fn id(&self) -> &'static str;

    /// Whether this is the harness used when neither the issue nor its group's
    /// agent names one. The build's first default one wins.
    fn is_default(&self) -> bool {
        false
    }

    /// The program that starts an agent with this brief: its task as the first
    /// prompt, and the model, effort, compact size and subagent model the brief
    /// names, where this runtime takes them ([`Harness::takes`]).
    fn program(&self, brief: &Brief) -> Program;
    fn schedule_program(&self, _brief: &ScheduleBrief) -> Result<Program, String> {
        Err(format!("{} does not offer scheduled sessions", self.id()))
    }

    /// A fresh terminal whose task arrives through its input box.
    fn interactive(&self, _brief: &Brief) -> Option<Program> {
        None
    }

    /// The option for adding a checkout that contains this discoverable role file.
    fn agent_directory(&self, _file: &Path) -> Option<&'static str> {
        None
    }

    /// What an agent of this runtime may name: model patterns where `*` is any run
    /// of characters, efforts (with none, a brief's effort is not passed on) and
    /// `permission` values. The default takes any model and permission, no effort.
    fn takes(&self) -> Takes {
        Takes::default()
    }

    /// Marks `folder` trusted for agents in the harness's user files under `home`
    /// (the person's home, or the settings folder they name), changing nothing
    /// already set and nothing else. The default does nothing.
    fn trust(&self, _folder: &Path, _home: &Path) -> Result<(), String> {
        Ok(())
    }

    /// What this runtime loads, for the manifest of the corpus an agent runs
    /// under: its config folder and the rules for the instruction files in the
    /// config and work folders. The default loads nothing the daemon knows of.
    fn corpus(&self, _ask: &temet_work_world::corpus::Ask) -> temet_work_world::corpus::Spec {
        temet_work_world::corpus::Spec::default()
    }

    /// The program that does what [`Harness::trust`] does, run on the machine
    /// `folder` is on before the agent starts. `None`, the default, when the
    /// harness needs no folder trusted.
    fn trust_program(&self, _folder: &Path) -> Option<Program> {
        None
    }

    /// Whether this runtime takes the id its session is to have, as Claude Code's
    /// `--session-id` does; each agent then gets a fresh one in its brief
    /// ([`Brief::session_id`]), which the program must pass on. The default: no.
    fn takes_session_id(&self) -> bool {
        false
    }

    /// Files opened since `since_ms` in a session, or none when unread.
    /// The default has no reader.
    fn opened(&self, _session: &Session, _since_ms: u64) -> Option<Vec<String>> {
        None
    }

    /// The latest reading of `session` from this runtime's own files on this
    /// machine: how full its context is and what it has used, or `None` when
    /// they say nothing about it. The default has no reader.
    fn usage(&self, _session: &Session) -> Option<Reading> {
        None
    }

    /// The program that runs [`Harness::usage`] on the agent's machine, this
    /// one or another: the loop does no file work, so the runner runs it as
    /// work. `None`, the default, for a runtime with no reader.
    fn usage_program(&self, _session: &Session) -> Option<Program> {
        None
    }

    /// The arguments that start a session as the agent file `agent`, put after the
    /// program's name; `None`, the default, for a runtime that takes no agent file.
    fn agent_args(&self, _agent: &str) -> Option<Vec<String>> {
        None
    }

    /// Whether [`Harness::usage`] gives the session's cost while it runs; false, the
    /// default, for a runtime that does not.
    fn reports_cost(&self) -> bool {
        false
    }

    /// The id `session` has in this runtime's own files on this machine, for a
    /// runtime that cannot be given one at the start; `None`, the default, when
    /// it is not found or the runtime has no way to find it.
    fn found_session_id(&self, _session: &Session) -> Option<String> {
        None
    }

    /// The program that carries on the session `resume` names, in place of an
    /// agent whose program was lost, with `brief`'s permission, model and effort
    /// and `resume`'s message as its prompt. `None`, the default, resumes none.
    fn resume_program(&self, _brief: &Brief, _resume: &Resume) -> Option<Program> {
        None
    }

    /// Whether the session `id` can be resumed in `folder` on this machine: the
    /// id has this runtime's form and its file is where a resume in `folder` looks,
    /// so a resume never takes another folder's session. The default resumes none.
    fn has_session(&self, _folder: &Path, _id: &str) -> Result<(), String> {
        Err(format!("{} resumes no session", self.id()))
    }

    /// The program that runs [`Harness::has_session`] on the agent's machine,
    /// before a resume starts there. `None`, the default, for a runtime that
    /// resumes no session.
    fn has_session_program(&self, _folder: &Path, _id: &str) -> Option<Program> {
        None
    }

    /// Whether this runtime carries on a session by its id, which is whether
    /// it gives the check a resume runs first ([`Harness::has_session_program`]).
    fn resumes(&self) -> bool {
        self.has_session_program(Path::new("."), "").is_some()
    }

    /// The variable naming the folder of this runtime's sign-in and user files,
    /// such as `CLAUDE_CONFIG_DIR`, which the part sets to the account's folder in
    /// every program for an agent under an account. `None`, the default: no accounts.
    fn account_var(&self) -> Option<String> {
        None
    }

    /// Where this runtime's user files are on this machine, as the process
    /// that asks finds it: the folder [`Harness::trust`] is given. The default
    /// is [`user_home`].
    fn home(&self) -> Option<PathBuf> {
        user_home()
    }

    /// Whether this runtime trusts a folder only for an agent under an account,
    /// never writing the person's own user files for an agent on the daemon's
    /// sign-in. False, the default, trusts every agent's folder.
    fn trusts_only_accounts(&self) -> bool {
        false
    }

    /// Whether the account whose folder [`Harness::account_var`] names on this
    /// machine is signed in, or `Err` with why the runtime could not be asked.
    /// The default says yes.
    fn signed_in(&self) -> Result<SignIn, String> {
        Ok(SignIn::yes())
    }

    /// This runtime's check of what an agent's input box shows from its screen's
    /// text, called before and after typing: empty, a draft, a dialog, or not
    /// recognised. `None`, the default: its agents are typed into unchecked.
    fn input_check(&self) -> Option<InputCheck> {
        None
    }
}

/// What builds a corpus variant's config folder for a runtime on the session's
/// machine, registered with [`Harnesses::add_corpus`]. A runtime with none takes
/// no config or work piece: a start whose variant has one fails, naming the piece.
pub trait Corpus: Send {
    /// The runtime it builds for, as its [`Harness::id`].
    fn id(&self) -> &'static str;

    /// Where each thing of this runtime's config folder goes in a variant's,
    /// from where the login folder is.
    fn corpus_layout(&self, base: &corpus::Base) -> Result<corpus::Layout, String>;

    /// The edits `pieces` come to in a folder laid out as `layout`: the config
    /// pieces, and for each work piece what makes this runtime read it, leaving
    /// `work_folder` unchanged. A piece it cannot carry is refused, with why.
    fn variant_edits(
        &self,
        layout: &corpus::Layout,
        work_folder: Option<&Path>,
        pieces: &[Piece],
    ) -> Result<Vec<corpus::Edit>, String>;

    /// The environment variable that names the login folder this runtime reads
    /// its sign-in from in a session that runs a variant. `None`, the default,
    /// when the sign-in is linked into the variant's folder.
    fn credential_var(&self) -> Option<String> {
        None
    }
}

/// A runtime whose agents can start as forks of a warm session, beside its [`Harness`] and
/// registered with [`Harnesses::add_warm`]. A runtime with none starts every agent fresh.
pub trait Warm: Send + Sync {
    /// The runtime it serves, as its [`Harness::id`].
    fn id(&self) -> &'static str;

    /// A terminal whose session reads the project as `brief` says and can do nothing else: no
    /// commands, edits, agents or outside tools.
    fn warm_program(&self, brief: &WarmBrief) -> Program;

    /// [`Harness::interactive`] as a fork of the session `warm`, with the same model, effort,
    /// permission, settings and session id of its own, and nothing of the warm session's setup.
    fn fork_program(&self, brief: &Brief, warm: &str) -> Program;

    /// [`Warm::fork_program`] of the session of another stage that `resume` names, with
    /// `resume`'s message as its prompt.
    fn continue_program(&self, brief: &Brief, resume: &Resume) -> Program;
}

/// A runtime's status line command, beside its [`Harness`]. It runs only
/// inside `temet-work statusline` on the agent's machine.
pub trait StatusLines: Send {
    /// The runtime it serves, as its [`Harness::id`].
    fn id(&self) -> &'static str;

    /// Keeps what the status line `input` gives that temet-work reads later in
    /// `state`, and runs the person's own status line command, giving back its
    /// output and exit code. `None`, the default, for a runtime with no status line.
    fn status_line(&self, _input: &[u8], _state: &Path, _now_ms: u64) -> Option<StatusLine> {
        None
    }

    /// What the runtime's hook command prints for `input` so told messages reach the agent
    /// mid-turn; `hear` takes their text, at most once. `None`, the default, for a runtime
    /// with no such hook.
    fn hook(&self, _input: &[u8], _hear: &mut dyn FnMut() -> Option<String>) -> Option<String> {
        None
    }
}

/// What a person's own status line command gave ([`StatusLines::status_line`]): its
/// standard output and its exit code, passed on as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusLine {
    /// What it wrote to standard output.
    pub output: Vec<u8>,
    /// Its exit code.
    pub code: i32,
}

/// A harness whose answers come from another process, such as a runtime a bridge speaks to, asked
/// for programs away from the daemon's loop ([`Harnesses::add_blocking`]). Only `id`, `takes` and
/// `takes_session_id` are called on the loop, so those three must not block.
pub trait Blocking: Harness + Sync {
    /// The program that starts an agent with this brief, as
    /// [`Harness::program`] gives it, or why there is none in one line: the
    /// other process could not be reached or answered with an error.
    fn try_program(&self, brief: &Brief) -> Result<Program, String>;
}

/// A [`Blocking`] harness shared with the work that asks it, as the part holds
/// it among the others.
struct Shared(std::sync::Arc<dyn Blocking>);

impl Harness for Shared {
    fn small_model(&self) -> Option<&str> {
        self.0.small_model()
    }
    fn one_shot(&self, model: &str, prompt: &str, run: &dyn Execute) -> Result<String, Failure> {
        self.0.one_shot(model, prompt, run)
    }

    fn schedule_program(&self, brief: &ScheduleBrief) -> Result<Program, String> {
        self.0.schedule_program(brief)
    }
    fn account_var(&self) -> Option<String> {
        self.0.account_var()
    }

    fn id(&self) -> &'static str {
        self.0.id()
    }
    fn is_default(&self) -> bool {
        self.0.is_default()
    }
    fn program(&self, brief: &Brief) -> Program {
        self.0.program(brief)
    }
    fn takes(&self) -> Takes {
        self.0.takes()
    }
    fn trust(&self, folder: &Path, home: &Path) -> Result<(), String> {
        self.0.trust(folder, home)
    }
    fn trust_program(&self, folder: &Path) -> Option<Program> {
        self.0.trust_program(folder)
    }
    fn takes_session_id(&self) -> bool {
        self.0.takes_session_id()
    }
    fn corpus(&self, ask: &temet_work_world::corpus::Ask) -> temet_work_world::corpus::Spec {
        self.0.corpus(ask)
    }
    fn project_sessions(&self, roots: &history::Roots) -> Option<Result<history::History, String>> {
        self.0.project_sessions(roots)
    }
    fn opened(&self, session: &Session, since_ms: u64) -> Option<Vec<String>> {
        self.0.opened(session, since_ms)
    }
    fn usage(&self, session: &Session) -> Option<Reading> {
        self.0.usage(session)
    }
    fn usage_program(&self, session: &Session) -> Option<Program> {
        self.0.usage_program(session)
    }
    fn agent_args(&self, agent: &str) -> Option<Vec<String>> {
        self.0.agent_args(agent)
    }
    fn reports_cost(&self) -> bool {
        self.0.reports_cost()
    }
    fn found_session_id(&self, session: &Session) -> Option<String> {
        self.0.found_session_id(session)
    }
    fn resume_program(&self, brief: &Brief, resume: &Resume) -> Option<Program> {
        self.0.resume_program(brief, resume)
    }
    fn has_session(&self, folder: &Path, id: &str) -> Result<(), String> {
        self.0.has_session(folder, id)
    }
    fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
        self.0.has_session_program(folder, id)
    }
    fn input_check(&self) -> Option<InputCheck> {
        self.0.input_check()
    }
}

/// The hidden command `temet-work has-session RUNTIME FOLDER ID`, which exits 0
/// when the session can be resumed in the folder and 1 with the reason
/// otherwise, with `CLAUDE_CONFIG_DIR` from the daemon's environment when set.
pub fn has_session_program(runtime: &str, folder: &Path, id: &str) -> Program {
    Program {
        argv: vec![
            "temet-work".into(),
            "has-session".into(),
            runtime.into(),
            folder.to_string_lossy().into_owned(),
            id.into(),
        ],
        env: passed_on_env()
            .into_iter()
            .filter(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .collect(),
    }
}

/// The option of [`has_session_program`] that refuses a session with that many tokens of
/// context or more, or with none known.
pub const TOO_LARGE: &str = "--too-large";

/// Why a session with the reading `usage` is too large to carry on, when `limit` is its limit.
pub fn too_large(usage: Option<&Reading>, limit: u64) -> Result<(), String> {
    match usage.map(|u| u.context_tokens) {
        None => Err("the size of its context is not known".into()),
        Some(n) if n >= limit => Err(format!(
            "its context holds {n} tokens, and a session of {limit} or more starts new"
        )),
        Some(_) => Ok(()),
    }
}

/// Whether `id` is a UUID as runtimes write them: 32 hex digits in groups of
/// 8, 4, 4, 4 and 12, joined by `-`. Such an id can name no other file.
pub fn is_uuid(id: &str) -> bool {
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.chars().all(|c| c.is_ascii_hexdigit()))
}

/// The variable that gives the usage program the start of a forked session's own work, in
/// milliseconds since 1970.
pub const FORKED_MS: &str = "TEMET_WORK_FORKED_MS";

/// The start [`FORKED_MS`] gives.
pub fn forked_ms() -> Option<u64> {
    std::env::var(FORKED_MS).ok()?.parse().ok()
}

/// The continued review step whose requests the usage program counts.
pub fn review_started_ms() -> Option<u64> {
    std::env::var(temet_work_world::review_requests::REVIEW_STARTED_MS)
        .ok()?
        .parse()
        .ok()
}

/// The hidden command `temet-work agent-usage RUNTIME`, which prints the latest
/// reading of an agent's session from its folder, start, task digest and id,
/// with `CLAUDE_CONFIG_DIR` from the daemon's environment when it is set.
pub fn usage_program(runtime: &str, session: &Session) -> Program {
    let mut argv: Vec<String> = vec!["temet-work".into(), "agent-usage".into(), runtime.into()];
    let mut flag = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            argv.push(format!("--{name}"));
            argv.push(value);
        }
    };
    flag(
        "folder",
        session
            .folder
            .as_ref()
            .map(|f| f.to_string_lossy().into_owned()),
    );
    flag("started", session.started_ms.map(|t| t.to_string()));
    flag("task-sha256", session.task_sha256.clone());
    flag("session-id", session.session_id.clone());
    Program {
        argv,
        env: passed_on_env()
            .into_iter()
            .filter(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .collect(),
    }
}

/// The hidden command `temet-work trust-folder RUNTIME PATH`, which marks a
/// folder trusted for a harness, with `CLAUDE_CONFIG_DIR` from the daemon's
/// environment when it is set.
pub fn trust_folder_program(runtime: &str, folder: &Path) -> Program {
    Program {
        argv: vec![
            "temet-work".into(),
            "trust-folder".into(),
            runtime.into(),
            folder.to_string_lossy().into_owned(),
        ],
        env: passed_on_env()
            .into_iter()
            .filter(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .collect(),
    }
}

/// The variable that carries a variant's pieces, as JSON, to the program that
/// builds the variant's config folder.
pub const VARIANT_VAR: &str = "TEMET_WORK_VARIANT";

/// The variable that names the login folder the variant folder is built from;
/// empty means the runtime's own folder under the home folder.
pub const CORPUS_BASE_VAR: &str = "TEMET_WORK_CORPUS_BASE";

/// The variable that names the work folder a variant's work pieces are for.
pub const CORPUS_WORK_VAR: &str = "TEMET_WORK_CORPUS_WORK";

/// The hidden command `temet-work corpus-folder RUNTIME DEST`, which builds a
/// variant's config folder from [`VARIANT_VAR`], [`CORPUS_BASE_VAR`] and
/// [`CORPUS_WORK_VAR`].
pub fn variant_program(
    runtime: &str,
    dest: &Path,
    login: &str,
    pieces: &[Piece],
    work: Option<&Path>,
) -> Program {
    Program {
        argv: vec![
            "temet-work".into(),
            "corpus-folder".into(),
            runtime.into(),
            dest.to_string_lossy().into_owned(),
        ],
        env: vec![
            (
                VARIANT_VAR.to_string(),
                serde_json::to_string(pieces).unwrap_or_default(),
            ),
            (CORPUS_BASE_VAR.to_string(), login.to_string()),
            (
                CORPUS_WORK_VAR.to_string(),
                work.map(|w| w.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
        ],
    }
}

/// The shell script [`built_then`] runs: the variant folder's build, which is
/// its first two arguments, then the rest as a program when there is one.
const BUILD_THEN: &str =
    r#"temet-work corpus-folder "$1" "$2" && shift 2 && { [ $# -eq 0 ] || exec "$@"; }"#;

/// The program that builds a variant folder, then runs `then` (the program
/// that trusts the work folder) with `var`, the runtime's account variable,
/// set to the folder just built.
fn built_then(build: Program, var: &str, dest: &Path, then: Option<Program>) -> Program {
    let runtime = build.argv.get(2).cloned().unwrap_or_default();
    let mut argv: Vec<String> = vec![
        "sh".into(),
        "-c".into(),
        BUILD_THEN.into(),
        "sh".into(),
        runtime,
        dest.to_string_lossy().into_owned(),
    ];
    let mut env = build.env;
    if let Some(then) = then {
        argv.push("env".into());
        argv.push(format!("{var}={}", dest.to_string_lossy()));
        argv.extend(then.argv);
        for (k, v) in then.env {
            if !env.iter().any(|(e, _)| *e == k) {
                env.push((k, v));
            }
        }
    }
    Program { argv, env }
}

/// What a session that runs a variant with config or work pieces starts with:
/// the folder the part builds, the login folder everything else about the
/// session is read from, and the pieces.
struct Building<'a> {
    /// The variant folder.
    dest: &'a Path,
    /// The login folder: the account's folder, else the start program's own
    /// value of the runtime's account variable, else empty.
    login: String,
    /// The variant's pieces.
    pieces: &'a [Piece],
    /// The variable the runtime reads its sign-in through, when it has one
    /// ([`Corpus::credential_var`]).
    credential_var: Option<String>,
}

pub fn plugin_files(
    dir: &Path,
    name: impl Fn(&Path) -> Option<String>,
) -> Result<Vec<String>, String> {
    match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot list plugins: {e}")),
        Ok(entries) => entries
            .map(|e| {
                e.map(|entry| name(&entry.path()))
                    .map_err(|e| format!("cannot read plugin entry: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|names| names.into_iter().flatten().collect()),
    }
}

/// The hidden command `temet-work signed-in RUNTIME`, with `var` set to the
/// account's `folder`, which prints one [`temet_work_world::launch::SignIn`]
/// as JSON.
pub fn signed_in_program(runtime: &str, var: &str, folder: &str) -> Program {
    Program {
        argv: vec!["temet-work".into(), "signed-in".into(), runtime.into()],
        env: vec![(var.to_string(), folder.to_string())],
    }
}

/// Sets `var` to `folder` in `program`'s environment, in place of any value it
/// had: how an agent's programs reach the account it started under.
pub fn with_account(program: &mut Program, var: &str, folder: &str) {
    program.env.retain(|(k, _)| k != var);
    program.env.push((var.to_string(), folder.to_string()));
}

/// Where a harness's user files are: the folder `CLAUDE_CONFIG_DIR` names when it
/// is set, else the person's home folder.
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

/// Variables every harness passes on to its sessions from the daemon's
/// environment: the proxy variables, the code host's sign-in and
/// `CLAUDE_CONFIG_DIR`.
pub const PASSED_ON: [&str; 6] = [
    "CLAUDE_CONFIG_DIR",
    "HTTPS_PROXY",
    "NO_PROXY",
    "NODE_EXTRA_CA_CERTS",
    "GITHUB_TOKEN",
    "GH_TOKEN",
];

/// The [`PASSED_ON`] variables the daemon has, as `(name, value)` pairs.
pub fn passed_on_env() -> Vec<(String, String)> {
    passed_on_from(|k| std::env::var(k).ok())
}

/// The [`PASSED_ON`] variables `get` finds and that are not empty.
pub fn passed_on_from(get: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    PASSED_ON
        .iter()
        .filter_map(|k| get(k).filter(|v| !v.is_empty()).map(|v| (k.to_string(), v)))
        .collect()
}

/// A harness for tests: `fake-agent [--model M] [--effort E] --permission P
/// TASK`. It takes the efforts `low` and `high`.
#[derive(Default)]
pub struct FakeHarness;

impl Harness for FakeHarness {
    fn small_model(&self) -> Option<&str> {
        Some("imp")
    }
    fn one_shot(&self, model: &str, prompt: &str, run: &dyn Execute) -> Result<String, Failure> {
        run.execute(
            CommandLine::new("fake", &["print", "--model", model]),
            prompt,
        )
    }

    fn schedule_program(&self, brief: &ScheduleBrief) -> Result<Program, String> {
        Ok(Program {
            argv: vec![self.id().into(), brief.task.clone()],
            env: vec![],
        })
    }
    fn id(&self) -> &'static str {
        "fake"
    }

    fn is_default(&self) -> bool {
        true
    }

    fn takes(&self) -> Takes {
        Takes {
            efforts: vec!["low".into(), "high".into()],
            ..Takes::default()
        }
    }

    fn program(&self, brief: &Brief) -> Program {
        let mut argv = vec!["fake-agent".to_string()];
        if let Some(model) = &brief.model {
            argv.push("--model".into());
            argv.push(model.clone());
        }
        if let Some(effort) = &brief.effort {
            argv.push("--effort".into());
            argv.push(effort.clone());
        }
        argv.push("--permission".into());
        argv.push(brief.permission.clone());
        argv.push(brief.task.clone());
        Program {
            argv,
            env: Vec::new(),
        }
    }

    fn trust_program(&self, folder: &Path) -> Option<Program> {
        Some(Program {
            argv: vec!["fake-trust".into(), folder.to_string_lossy().into_owned()],
            env: Vec::new(),
        })
    }
}

/// The harness part: the harnesses compiled into this build, in the order they were added.
#[derive(Default)]
pub struct Harnesses {
    validation: session::Validation,
    checks: BTreeMap<&'static str, session::Adapter>,
    adapters: Vec<std::sync::Arc<dyn Harness>>,
    /// The runtimes' status line commands, by runtime.
    status_lines: Vec<Box<dyn StatusLines>>,
    /// The builders of variants' config folders, by runtime.
    corpora: Vec<Box<dyn Corpus>>,
    /// The runtimes that can fork a session.
    warms: Vec<std::sync::Arc<dyn Warm>>,
    /// Where the harnesses' user files are, for [`Harness::trust`], when a test
    /// gives one; each runtime's own [`Harness::home`] otherwise.
    home: Option<PathBuf>,
    /// Where fresh session ids come from.
    ids: SessionIds,
    /// The digest of the task of each agent this part started and that has not
    /// ended, for its reader ([`Session::task_sha256`]). It is not logged, so
    /// an agent started before a restart has none.
    tasks: BTreeMap<AgentId, String>,
    /// The harnesses whose programs are made away from the loop
    /// ([`Blocking`]), also among `adapters`.
    blocking: Vec<std::sync::Arc<dyn Blocking>>,
    /// The starts whose program is being made away from the loop, by
    /// [`starting_key`]. A start offered again while its program is made starts
    /// nothing more; the entry goes when the work comes back, whatever it brought.
    starting: std::collections::BTreeSet<Starting>,
}

/// Fresh session ids, as random version 4 UUIDs, each made from the SHA-256 of
/// a count and 256 random bits read once when the part is made, so making an id
/// reads no file.
struct SessionIds {
    seed: Option<[u8; 32]>,
    made: u64,
}

impl Default for SessionIds {
    fn default() -> Self {
        use std::io::Read;
        let mut seed = [0u8; 32];
        let seed = std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut seed))
            .ok()
            .map(|()| seed);
        Self { seed, made: 0 }
    }
}

impl SessionIds {
    /// The next id, such as `1b4e28ba-2fa1-41d2-883f-0016d3cca427`; none when
    /// the random source could not be read.
    fn next(&mut self) -> Option<String> {
        use sha2::Digest as _;
        let seed = self.seed?;
        self.made += 1;
        let mut hash = sha2::Sha256::new();
        hash.update(seed);
        hash.update(self.made.to_le_bytes());
        let mut b: [u8; 16] = hash.finalize()[..16].try_into().ok()?;
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
        Some(format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        ))
    }
}

impl Harnesses {
    /// Uses `home` as where the harnesses' user files are, instead of the
    /// environment's.
    pub fn with_home(mut self, home: impl Into<PathBuf>) -> Self {
        self.home = Some(home.into());
        self
    }

    /// Adds a harness. The root package calls this once per compiled-in service.
    pub fn add(&mut self, adapter: Box<dyn Harness>) {
        self.adapters.push(adapter.into());
    }

    pub fn add_checked(&mut self, adapter: Box<dyn Harness>, check: session::Adapter) {
        self.checks.insert(adapter.id(), check);
        self.add(adapter);
    }

    /// Adds a runtime's status line command. The root package calls this for
    /// each compiled-in service that has one.
    pub fn add_status_lines(&mut self, lines: Box<dyn StatusLines>) {
        self.status_lines.push(lines);
    }

    /// Adds a runtime's builder of variants' config folders. The root package
    /// calls this for each compiled-in service that has one.
    pub fn add_corpus(&mut self, corpus: Box<dyn Corpus>) {
        self.corpora.push(corpus);
    }

    /// Adds a runtime's warm sessions. The root package calls this for each compiled-in
    /// service that has them.
    pub fn add_warm(&mut self, warm: Box<dyn Warm>) {
        self.warms.push(warm.into());
    }

    /// The builder of the runtime `id`, when it has one.
    fn corpus(&self, id: &str) -> Option<&dyn Corpus> {
        self.corpora
            .iter()
            .find(|c| c.id() == id)
            .map(AsRef::as_ref)
    }

    /// The status line command of the runtime `id`, or why there is none.
    fn status_lines_of(&self, id: &str) -> Result<&dyn StatusLines, String> {
        self.status_lines
            .iter()
            .find(|r| r.id() == id)
            .map(AsRef::as_ref)
            .ok_or_else(|| format!("{id} runs no status line of temet-work's"))
    }

    /// Adds a harness whose answers come from another process: the part makes
    /// its agents' programs as work, away from the loop ([`Blocking`]). The
    /// root package calls this once per runtime extension.
    pub fn add_blocking(&mut self, adapter: std::sync::Arc<dyn Blocking>) {
        self.adapters
            .push(std::sync::Arc::new(Shared(std::sync::Arc::clone(&adapter))));
        self.blocking.push(adapter);
    }

    /// Marks `folder` trusted for the harness `id`, in its user files under the
    /// home this part was given, else the runtime's own ([`Harness::home`]).
    pub fn trust(&self, id: &str, folder: &Path) -> Result<(), String> {
        let runtime = self.runtime(id)?;
        let home = self
            .home
            .clone()
            .or_else(|| runtime.home())
            .ok_or_else(|| {
                format!(
                    "{id} finds no user files here: neither its folder variable nor HOME is set"
                )
            })?;
        runtime.trust(folder, &home)
    }

    /// Builds the config folder `dest` for a session of the harness `id` that
    /// runs a variant with `pieces`, from the login folder `base` names, for a
    /// session whose work folder is `work_folder`.
    pub fn build_variant(
        &self,
        id: &str,
        dest: &Path,
        base: &corpus::Base,
        pieces: &[Piece],
        work_folder: Option<&Path>,
    ) -> Result<(), String> {
        let Some(builder) = self.corpus(id) else {
            return Err(format!("{id} takes no corpus pieces"));
        };
        let layout = builder.corpus_layout(base)?;
        let edits = builder.variant_edits(&layout, work_folder, pieces)?;
        corpus::build(&layout, dest, &edits)
    }

    /// The variables a runtime's sign-in check takes to look at the folder
    /// `dest`: its account variable set to `dest`. `None` for a runtime that
    /// takes no account.
    pub fn account_var_of(&self, id: &str) -> Option<String> {
        self.runtime(id).ok().and_then(|r| r.account_var())
    }

    /// Whether the account signed in where the harness `id`'s user files are
    /// on this machine is signed in ([`Harness::signed_in`]). `temet-work
    /// signed-in` runs this on the account's machine.
    pub fn signed_in(&self, id: &str) -> Result<SignIn, String> {
        self.runtime(id)?.signed_in()
    }

    /// The local sign-in result for a runtime that offers a check.
    pub fn probe_sign_in(&self, id: &str) -> Result<Option<SignIn>, String> {
        let runtime = self.runtime(id)?;
        self.checks
            .get(id)
            .is_some_and(|a| a.checks_sign_in)
            .then(|| runtime.signed_in())
            .transpose()
    }

    /// Files opened since `since_ms` for a session on this machine, or unread.
    pub fn opened(
        &self,
        id: &str,
        session: &Session,
        since_ms: u64,
    ) -> Result<Option<Vec<String>>, String> {
        Ok(self.runtime(id)?.opened(session, since_ms))
    }

    /// The latest reading of `session` for the harness `id`, from its own
    /// files on this machine; `Ok(None)` when they say nothing about it.
    /// `temet-work agent-usage` runs this on the agent's machine.
    pub fn usage(&self, id: &str, session: &Session) -> Result<Option<Reading>, String> {
        Ok(self.runtime(id)?.usage(session))
    }

    /// The id the harness `id` finds for `session` in its own files on this
    /// machine, for a runtime that cannot be given one; none when the session
    /// already has one, or none is found.
    pub fn found_session_id(&self, id: &str, session: &Session) -> Result<Option<String>, String> {
        if session.session_id.is_some() {
            return Ok(None);
        }
        Ok(self.runtime(id)?.found_session_id(session))
    }

    /// Whether the harness `id` can resume the session `session_id` in
    /// `folder` on this machine ([`Harness::has_session`]). `temet-work
    /// has-session` runs this on the agent's machine.
    pub fn has_session(&self, id: &str, folder: &Path, session_id: &str) -> Result<(), String> {
        self.runtime(id)?.has_session(folder, session_id)
    }

    /// What the harness `id`'s status line command gives for `input`
    /// ([`StatusLines::status_line`]): an error for a runtime that runs
    /// none. `temet-work statusline` runs this.
    pub fn status_line(
        &self,
        id: &str,
        input: &[u8],
        state: &Path,
        now_ms: u64,
    ) -> Result<StatusLine, String> {
        self.status_lines_of(id)?
            .status_line(input, state, now_ms)
            .ok_or_else(|| format!("{id} runs no status line of temet-work's"))
    }

    /// What the hook command of the harness `id` prints for `input`
    /// ([`StatusLines::hook`]): an error for a runtime that runs none.
    /// `temet-work hook` runs this.
    pub fn hook(
        &self,
        id: &str,
        input: &[u8],
        hear: &mut dyn FnMut() -> Option<String>,
    ) -> Result<String, String> {
        self.status_lines_of(id)?
            .hook(input, hear)
            .ok_or_else(|| format!("{id} runs no hook of temet-work's"))
    }

    /// The program the runtime `id` starts for `brief`, with no session id
    /// given. An id this build lacks is refused, naming the ids it has.
    pub fn program(&self, id: &str, brief: &Brief) -> Result<Program, String> {
        Ok(self.runtime(id)?.program(brief))
    }

    /// The program that starts the harness `id` with `brief` as the agent file `agent`,
    /// or why it cannot: the harness takes no agent file.
    pub fn program_as(&self, id: &str, brief: &Brief, agent: &str) -> Result<Program, String> {
        let runtime = self.runtime(id)?;
        let args = agent_options(runtime, agent)?;
        let mut program = runtime.program(brief);
        program.insert_options(args);
        Ok(program)
    }

    /// What the harness `id` loads for `ask`: its config folder and the rules of each
    /// half ([`Harness::corpus`]).
    pub fn corpus_spec(
        &self,
        id: &str,
        ask: &temet_work_world::corpus::Ask,
    ) -> Result<temet_work_world::corpus::Spec, String> {
        Ok(self.runtime(id)?.corpus(ask))
    }

    /// Whether the harness `id` gives a session's cost while it runs.
    pub fn reports_cost(&self, id: &str) -> bool {
        self.runtime(id).is_ok_and(|r| r.reports_cost())
    }

    /// What the runtime `id` takes ([`Harness::takes`]); none when this build
    /// lacks it.
    pub fn takes(&self, id: &str) -> Option<Takes> {
        self.runtime(id).ok().map(|r| r.takes())
    }

    /// The runtime `id`, or why there is none: this build lacks it, and has
    /// these.
    fn runtime(&self, id: &str) -> Result<&dyn Harness, String> {
        self.adapters
            .iter()
            .find(|a| a.id() == id)
            .map(|a| a.as_ref())
            .ok_or_else(|| {
                format!(
                    "no runtime \"{id}\" in this build; this build has: {}",
                    list(&self.ids())
                )
            })
    }

    /// Puts the folder of `account`, the account an agent of the runtime `id`
    /// started under, in that runtime's variable in `program` ([`Harness::account_var`]).
    /// The daemon's own sign-in, or a runtime with no accounts, leaves it as it is.
    fn under_account(&self, id: &str, account: Option<&AgentAccount>, program: &mut Program) {
        if let Ok(runtime) = self.runtime(id) {
            put_account(runtime, account, program);
        }
    }

    /// Answers a corpus read: the runtime's own rules ([`Harness::corpus`])
    /// turned into the read of each half, or into a half that says why it was not
    /// read; nothing for a runtime this build lacks or one that loads nothing known.
    fn read_corpus(&self, ask: &temet_work_world::corpus::Ask) -> Outcome {
        use temet_work_world::Event;
        use temet_work_world::corpus::{Half, Side};
        let Ok(runtime) = self.runtime(&ask.runtime) else {
            return Outcome::done();
        };
        let spec = runtime.corpus(ask);
        let mut events = Vec::new();
        let mut effects = Vec::new();
        if !spec.config.is_empty() {
            match spec.dir {
                Some(dir) => effects.push(Effect::ReadConfig {
                    subject: ask.subject.clone(),
                    project: ask.project.clone(),
                    machine: ask.machine.clone(),
                    dir,
                    rules: spec.config,
                }),
                None => events.push(Event::CorpusRead {
                    subject: ask.subject.clone(),
                    side: Side::Config,
                    half: Half {
                        from: "no config folder".into(),
                        files: Vec::new(),
                        why: Some("the runtime names no config folder".into()),
                    },
                }),
            }
        }
        if !spec.work.is_empty() {
            match &ask.base {
                Some(commit) => effects.push(Effect::ReadWork {
                    subject: ask.subject.clone(),
                    project: ask.project.clone(),
                    commit: commit.clone(),
                    rules: spec.work,
                }),
                None => events.push(Event::CorpusRead {
                    subject: ask.subject.clone(),
                    side: Side::Work,
                    half: Half {
                        from: "no base commit".into(),
                        files: Vec::new(),
                        why: Some("no base commit is known for the work folder".into()),
                    },
                }),
            }
        }
        Outcome::Done { events, effects }
    }

    /// The ids of the harnesses in this build.
    pub fn ids(&self) -> Vec<&'static str> {
        self.adapters.iter().map(|a| a.id()).collect()
    }

    /// The id of the harness used when no setting names one.
    pub fn default_id(&self) -> Option<&'static str> {
        self.adapters
            .iter()
            .find(|a| a.is_default())
            .map(|a| a.id())
    }

    /// The harness `launch` runs: the runtime its brief names, else this
    /// build's default. A runtime this build lacks is refused, naming the ones
    /// it has.
    fn pick(&self, launch: &temet_work_world::launch::Launch) -> Result<&dyn Harness, String> {
        let brief = &launch.brief;
        let id = brief
            .runtime
            .as_deref()
            .or_else(|| self.default_id())
            .ok_or_else(|| {
                let whose = match &brief.issue {
                    Some(issue) => format!("{issue}'s {}", brief.role.name()),
                    None => format!("{}'s {}", launch.group, brief.role.name()),
                };
                format!(
                    "no runtime is named for {whose} and this build has no default; name one \
                     in the [[agent]] its group gives the role. This build has: {}",
                    list(&self.ids())
                )
            })?;
        self.runtime(id)
    }
}

/// The shell script [`made_then`] runs: it makes the folder its first argument
/// names, then runs the rest as a program when there is one.
const MAKE_THEN: &str = r#"mkdir -p -- "$1" && shift && { [ $# -eq 0 ] || exec "$@"; }"#;

/// The program run on another machine before a reader starts there: it makes
/// the readers' folder `dir` when it is not there, then runs `then`, the
/// program that trusts the folder, when the harness has one.
fn made_then(dir: &Path, then: Option<Program>) -> Program {
    let then = then.unwrap_or_default();
    let mut argv: Vec<String> = vec![
        "sh".into(),
        "-c".into(),
        MAKE_THEN.into(),
        "sh".into(),
        dir.to_string_lossy().into_owned(),
    ];
    argv.extend(then.argv);
    Program {
        argv,
        env: then.env,
    }
}

/// The corpus ask [`Part::instruction_rules`] puts to runtime `runtime`: no
/// work folder, no environment, no commit. The subject, project and machine
/// are placeholders a runtime's rules do not depend on.
fn rules_ask(runtime: &str) -> Ask {
    Ask {
        subject: Subject::Step {
            issue: IssueId::new("", ""),
            step: 0,
        },
        project: ProjectId::new(""),
        runtime: runtime.to_string(),
        machine: MachineId::new(""),
        env: Vec::new(),
        folder: None,
        base: None,
    }
}

fn list(ids: &[&str]) -> String {
    if ids.is_empty() {
        "none".into()
    } else {
        ids.join(", ")
    }
}

fn agent_options(runtime: &dyn Harness, agent: &str) -> Result<Vec<String>, String> {
    let id = runtime.id();
    runtime
        .agent_args(agent)
        .ok_or_else(|| format!("{id} takes no agent file, so it cannot start as {agent}"))
}

fn scheduled(
    runtime: &dyn Harness,
    brief: &ScheduleBrief,
    checked: bool,
) -> Result<ScheduleProgram, String> {
    let id = runtime.id();
    if let Some(model) = &brief.model {
        runtime.takes().check_model(id, model)?;
    }
    if let Some(effort) = &brief.effort {
        runtime.takes().check_effort(id, effort)?;
    }
    runtime.takes().check_permission(id, &brief.permission)?;
    let mut program = runtime.schedule_program(brief)?;
    if program.argv.first().is_none_or(String::is_empty) {
        return Err(format!("empty program from {id}"));
    }
    if let Some(agent) = &brief.agent {
        program.insert_options(agent_options(runtime, agent)?);
    }
    let mut trust = runtime.trust_program(&brief.folder);
    if let Some(a) = &brief.account {
        let var = runtime
            .account_var()
            .ok_or_else(|| format!("{id} does not support accounts"))?;
        for cmd in std::iter::once(&mut program).chain(trust.iter_mut()) {
            with_account(cmd, &var, &a.folder);
        }
    }
    let readiness = checked.then(|| session::schedule_check(id, brief, &program));
    Ok(ScheduleProgram {
        program,
        trust,
        readiness,
    })
}

/// The program of a warm session, the one that trusts its folder and the check run before it.
fn warmed(
    runtime: &dyn Harness,
    warm: &dyn Warm,
    brief: &WarmBrief,
    checked: bool,
) -> Result<ScheduleProgram, String> {
    let id = runtime.id();
    if !is_uuid(&brief.session) {
        return Err("a warm session needs a session id".into());
    }
    if let Some(model) = &brief.model {
        runtime.takes().check_model(id, model)?;
    }
    if let Some(effort) = &brief.effort {
        runtime.takes().check_effort(id, effort)?;
    }
    let account = brief.account.as_ref();
    if account.is_some() && runtime.account_var().is_none() {
        return Err(format!("{id} does not support accounts"));
    }
    let mut program = warm.warm_program(brief);
    put_account(runtime, account, &mut program);
    let mut trust = (account.is_some() || !runtime.trusts_only_accounts())
        .then(|| runtime.trust_program(&brief.folder))
        .flatten();
    if let Some(trust) = &mut trust {
        put_account(runtime, account, trust);
    }
    let readiness = checked.then(|| {
        let brief = ScheduleBrief {
            folder: brief.folder.clone(),
            model: brief.model.clone(),
            ..ScheduleBrief::default()
        };
        session::schedule_check(id, &brief, &program)
    });
    Ok(ScheduleProgram {
        program,
        trust,
        readiness,
    })
}

impl Part for Harnesses {
    fn warm_builders(&self) -> temet_work_world::launch::WarmBuilders {
        let mut map = temet_work_world::launch::WarmBuilders::new();
        for warm in &self.warms {
            let Some(runtime) = self.adapters.iter().find(|a| a.id() == warm.id()) else {
                continue;
            };
            let checked = self.checks.contains_key(runtime.id());
            let (runtime, warm) = (runtime.clone(), warm.clone());
            map.insert(
                runtime.id().into(),
                std::sync::Arc::new(move |brief| {
                    warmed(runtime.as_ref(), warm.as_ref(), brief, checked)
                }),
            );
        }
        map
    }

    fn schedule_builders(&self) -> temet_work_world::launch::Builders {
        let mut map = temet_work_world::launch::Builders::new();
        for runtime in &self.adapters {
            let checked = self.checks.contains_key(runtime.id());
            let runtime = runtime.clone();
            map.insert(
                runtime.id().into(),
                std::sync::Arc::new(move |brief| scheduled(runtime.as_ref(), brief, checked)),
            );
        }
        map
    }

    fn flow_problems(&mut self, world: &World) -> Vec<(String, String)> {
        self.session_problems(world)
    }

    fn summary_model(&self, runtime: &str) -> Option<String> {
        self.runtime(runtime).ok()?.small_model().map(str::to_owned)
    }

    fn id(&self) -> &'static str {
        "harness"
    }

    /// The runtimes this build has, its default, and what each takes.
    fn choices(&self) -> Vec<Choice> {
        vec![Choice {
            key: "runtime".into(),
            allowed: self.ids().into_iter().map(String::from).collect(),
            default: self.default_id().map(String::from),
            takes: self
                .adapters
                .iter()
                .map(|a| (a.id().to_string(), a.takes()))
                .collect(),
            accounts: self
                .adapters
                .iter()
                .filter(|a| a.account_var().is_some())
                .map(|a| a.id().to_string())
                .collect(),
            resumes: self
                .adapters
                .iter()
                .filter(|a| a.resumes())
                .map(|a| a.id().to_string())
                .collect(),
        }]
    }

    /// The check of each runtime that has one, by its id.
    fn input_checks(&self) -> BTreeMap<String, InputCheck> {
        self.adapters
            .iter()
            .filter_map(|a| Some((a.id().to_string(), a.input_check()?)))
            .collect()
    }

    /// The rules of each runtime's instruction files, by its id: what its
    /// corpus ([`Harness::corpus`]) loads for a start with no work folder and
    /// an empty environment, so no person's config or memory folder is named.
    fn instruction_rules(&self) -> BTreeMap<String, temet_work_world::offering::InstructionRules> {
        self.adapters
            .iter()
            .map(|a| {
                let spec = a.corpus(&rules_ask(a.id()));
                (
                    a.id().to_string(),
                    temet_work_world::offering::InstructionRules {
                        config: spec.config,
                        work: spec.work,
                    },
                )
            })
            .collect()
    }

    fn native_agents(&self) -> std::collections::BTreeSet<String> {
        self.adapters
            .iter()
            .filter(|a| a.agent_args("reviewer").is_some())
            .map(|a| a.id().to_owned())
            .collect()
    }

    fn cost_runtimes(&self) -> std::collections::BTreeSet<String> {
        self.adapters
            .iter()
            .filter(|a| a.reports_cost())
            .map(|a| a.id().to_string())
            .collect()
    }

    /// The program that checks each declared account's sign-in on its
    /// machine, for an account whose runtime takes accounts
    /// ([`Harness::account_var`]).
    fn sign_in_programs(&self, world: &World) -> BTreeMap<Account, Program> {
        world
            .account_folders
            .iter()
            .filter_map(|(name, a)| {
                let runtime = self.adapters.iter().find(|h| h.id() == a.runtime)?;
                let var = runtime.account_var()?;
                let account = Account {
                    runtime: a.runtime.clone(),
                    machine: a.machine.clone(),
                    name: Some(name.clone()),
                };
                Some((account, signed_in_program(&a.runtime, &var, &a.folder)))
            })
            .collect()
    }

    fn session_program(
        &self,
        source: &transcript::Source,
        points: bool,
    ) -> Option<Result<Program, String>> {
        let action = if points {
            transcript::Action::Points
        } else {
            transcript::Action::Called
        };
        Some(
            self.runtime(&source.runtime)
                .and_then(|runtime| transcript::program(runtime, source, action)),
        )
    }

    /// The program that reads each live agent's session on its machine, from its
    /// runtime's reader, in the folder of the account it started under. An agent
    /// with no runtime recorded, or whose runtime is missing or has no reader, gets none.
    fn usage_programs(&self, world: &World) -> BTreeMap<AgentId, Program> {
        world
            .agents
            .values()
            .filter(|a| a.state != AgentState::Ended)
            .filter_map(|a| {
                let id = a.runtime.as_deref()?;
                let runtime = self.adapters.iter().find(|h| h.id() == id)?;
                let session = Session {
                    folder: world.agent_folder(a),
                    started_ms: world.activity.started_ms(&a.id),
                    task_sha256: self.tasks.get(&a.id).cloned(),
                    launch_sha256: a.secret_digest.as_ref().map(|d| d.0.clone()),
                    session_id: a.session_id.clone(),
                };
                let mut program = runtime.usage_program(&session)?;
                self.under_account(id, a.account.as_ref(), &mut program);
                let forked = world.forked_ms(&a.id);
                let since = forked.map(|at| (FORKED_MS.to_string(), at.to_string()));
                program.env.extend(since);
                Some((a.id.clone(), program))
            })
            .collect()
    }

    /// Turns the loop's decision to start an agent into a program to run, with
    /// the runtime the loop chose for it ([`Brief::runtime`]), else this build's
    /// default.
    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        if let Effect::Summarize(request) = effect {
            let Some(runtime) = self
                .adapters
                .iter()
                .find(|a| a.id() == request.runtime)
                .cloned()
            else {
                return Outcome::NotMine;
            };
            let call = request.clone();
            let lost = request.clone();
            return Outcome::later(Work::blocking_or(
                move || {
                    let now = oneshot::now_ms();
                    let result = oneshot::ask(runtime.as_ref(), &call, now, oneshot::execute);
                    oneshot::Answer(call, result)
                },
                move |_| oneshot::Answer(lost, Err(Failure::Lost.into())),
            ));
        }

        if let Effect::ReadCorpus { ask } = effect {
            return self.read_corpus(ask);
        }
        let manual = match effect {
            Effect::Discuss { issue, request, .. } => {
                match world.launch_discussion(issue, *request) {
                    Ok(launch) => Some(launch),
                    Err(why) => return Outcome::Failed(why),
                }
            }
            Effect::ResumeAgent { agent, at } => match world.launch_resume(agent) {
                Ok(mut launch) => {
                    if let Some(at) = at {
                        match world.point_source(agent, at) {
                            Ok(source) => launch.cut = Some(Box::new((source, at.clone()))),
                            Err(why) => return Outcome::Failed(why),
                        }
                    }
                    Some(launch)
                }
                Err(why) => return Outcome::Failed(why),
            },
            _ => None,
        };
        let (group, role, issue, folder) = match effect {
            Effect::Discuss { .. } | Effect::ResumeAgent { .. } => {
                let launch = manual.as_ref().expect("manual launch");
                (
                    launch.group.clone(),
                    launch.brief.role,
                    launch.brief.issue.as_ref(),
                    launch.folder.as_ref(),
                )
            }
            Effect::StartAgent {
                group,
                role,
                issue,
                folder,
            } => (group.clone(), *role, Some(issue), folder.as_ref()),
            Effect::StartReview { issue, .. } if world.running(issue, Role::Reviewer).is_none() => {
                let Some(group) = world
                    .issues
                    .get(issue)
                    .and_then(|i| world.stage_group(i, temet_work_world::model::Step::Review))
                else {
                    return Outcome::Failed(format!("{issue} has no group to review it"));
                };
                (group, Role::Reviewer, Some(issue), None)
            }
            Effect::Investigate { group } => (group.clone(), Role::Investigator, None, None),
            Effect::Analyse { group } => (group.clone(), Role::Analyst, None, None),
            _ => return Outcome::NotMine,
        };
        let reserved = |key: &Starting| {
            self.starting.contains(key)
                || world.checking.values().flatten().any(|k| k == key)
                || world
                    .readiness_waits
                    .iter()
                    .any(|w| w.key == key.0 && w.execution == key.1 && now_ms < w.until_ms)
        };
        let launch = manual.clone().or_else(|| match issue {
            Some(issue) if role == Role::Reviewer => {
                if world.issues.get(issue)?.active_review().is_some() {
                    let (stage, _, seat) =
                        world.next_seat_where(issue, |stage, generation, seat| {
                            !reserved(&(
                                temet_work_world::admission::Key::Seat {
                                    issue: issue.clone(),
                                    role,
                                    stage: stage.to_owned(),
                                    seat: Some(seat.to_owned()),
                                },
                                Some(generation),
                            ))
                        })?;
                    let extra = self
                        .starting
                        .iter()
                        .filter(|(key, _)| {
                            matches!(
                                key,
                                temet_work_world::admission::Key::Seat {
                                    role: Role::Reviewer,
                                    ..
                                } | temet_work_world::admission::Key::Issue {
                                    role: Role::Reviewer,
                                    ..
                                }
                            )
                        })
                        .count() as u64;
                    world.launch_for(
                        &group,
                        role,
                        issue,
                        folder,
                        Some(&stage),
                        Some(&seat),
                        extra,
                    )
                } else {
                    world.launch(&group, role, issue, folder)
                }
            }
            Some(issue)
                if role == Role::Arbiter
                    && world
                        .issues
                        .get(issue)?
                        .active_reviews()
                        .any(|r| r.arbitrating) =>
            {
                let rev = world.issues[issue].active_reviews().find(|r| {
                    r.arbitrating
                        && world
                            .running_for(issue, role, Some(&r.stage), None)
                            .is_none()
                        && !reserved(&(
                            temet_work_world::admission::Key::Seat {
                                issue: issue.clone(),
                                role,
                                stage: r.stage.clone(),
                                seat: None,
                            },
                            Some(r.generation),
                        ))
                })?;
                let extra = self
                    .starting
                    .iter()
                    .filter(|(key, _)| {
                        matches!(
                            key,
                            temet_work_world::admission::Key::Seat {
                                role: Role::Arbiter,
                                ..
                            }
                        )
                    })
                    .count() as u64;
                world.launch_for(&group, role, issue, folder, Some(&rev.stage), None, extra)
            }
            Some(issue) => world.launch(&group, role, issue, folder),
            None if role == Role::Analyst => world.launch_analyst(&group),
            None => world.launch_investigator(&group),
        });
        let Some(launch) = launch else {
            if matches!(role, Role::Reviewer | Role::Arbiter)
                && let Some(issue) = issue
                && world
                    .issues
                    .get(issue)
                    .and_then(|i| i.active_review())
                    .is_some()
            {
                return Outcome::done();
            }
            return Outcome::Failed(match issue {
                Some(issue) => {
                    format!("cannot start a {} on {issue}: it is not known", role.name())
                }
                None => {
                    format!("cannot start an investigator for {group}: it runs no investigation")
                }
            });
        };
        if let Some(why) = &launch.prompts.refusal {
            return Outcome::Failed(why.clone());
        }
        let runtime = match self.pick(&launch) {
            Ok(r) => r,
            Err(e) => return Outcome::Failed(e),
        };
        if let Some(wait) = world.launch_wait(&launch, runtime.id(), now_ms) {
            return Outcome::Failed(wait.reason);
        }
        if let Some(why) = corpus_refused(runtime, self.corpus(runtime.id()).is_some(), &launch) {
            return Outcome::Failed(why);
        }
        let stage = world.session_stage(&launch);
        let table = stage.as_ref().and_then(|s| s.session.as_ref());
        let adapter = self.checks.get(runtime.id()).copied();
        let selected = if let Some(table) = table {
            match self.validation.parse(runtime.id(), adapter.as_ref(), table) {
                Ok(selected) => Some(selected),
                Err(why) => {
                    let issue = launch.brief.issue.as_ref().unwrap();
                    let stage = &stage.as_ref().unwrap().name;
                    let problem = session::problem(issue, stage, runtime.id(), &why);
                    if launch.discussion.is_some() {
                        return Outcome::Failed(why.to_string());
                    }
                    self.validation.report(problem);
                    return Outcome::done();
                }
            }
        } else {
            None
        };
        if launch.cut.is_some() && runtime.transcript().is_none() {
            return Outcome::Failed(format!("point resume is not offered by {}", runtime.id()));
        }
        let takes_id = runtime.takes_session_id() || launch.cut.is_some();
        let id = runtime.id();
        let away = self.blocking.iter().find(|b| b.id() == id).cloned();
        let key = starting_key(&launch);
        if reserved(&key) {
            return Outcome::done();
        }
        let mut launch = launch;
        if takes_id {
            launch.brief.session_id = self.ids.next();
        }
        self.tasks.retain(|id, _| {
            world
                .agents
                .get(id)
                .is_none_or(|a| a.state != AgentState::Ended)
        });
        self.tasks
            .insert(launch.agent.clone(), task_sha256(&launch.brief.task));
        if let Some(away) = away {
            self.starting.insert(key.clone());
            let what = starting_what(&launch);
            let lost = key.clone();
            return Outcome::later(Work::blocking_or(
                move || Made {
                    key,
                    made: away
                        .try_program(&launch.brief)
                        .map(|program| run(away.as_ref(), None, program, launch))
                        .map_err(|why| {
                            format!("runtime {id} could not make the program of {what}: {why}")
                        }),
                },
                move |why| Made {
                    key: lost,
                    made: Err(format!("runtime {id}: {why}")),
                },
            ));
        }
        let Some(runtime) = self.adapters.iter().find(|a| a.id() == id) else {
            return Outcome::Failed(format!("no runtime \"{id}\" in this build"));
        };
        let program = if let Some(program) = runtime.interactive(&launch.brief) {
            let Some(check) = runtime.input_check() else {
                return Outcome::Failed(format!("{id} has no input box check"));
            };
            let definition = runtime.agent_args("").and_then(|options| {
                let (path, checkout) = world.stage_agent(&launch)?;
                let add_dir = runtime.agent_directory(&path)?.into();
                Some(temet_work_world::launch::AgentFile {
                    path,
                    checkout,
                    options,
                    add_dir,
                })
            });
            launch.initial = Some(temet_work_world::launch::InitialInput { check, definition });
            program
        } else {
            runtime.program(&launch.brief)
        };
        let warm = self.warms.iter().find(|w| w.id() == id).map(AsRef::as_ref);
        let mut effect = run_with(runtime.as_ref(), self.corpus(id), warm, program, launch);
        if let Some(warm) = warm {
            fork(runtime.as_ref(), warm, &mut effect);
        }
        if let Some(adapter) = adapter
            && let Err(why) = adapter.attach(&mut effect, table.cloned().zip(selected), || {
                self.ids.next()
            })
        {
            return Outcome::Failed(why);
        }
        Outcome::Done {
            events: Vec::new(),
            effects: vec![effect],
        }
    }

    /// Takes back a program made away from the loop: the start is no longer in
    /// flight, whatever the work brought, and what it made is run.
    fn settled(&mut self, note: Note, world: &World, _now_ms: u64) -> Outcome {
        let note = match note.downcast::<oneshot::Answer>() {
            Ok(answer) => {
                return Outcome::Done {
                    events: world
                        .finish_summary(&answer.0, answer.1)
                        .into_iter()
                        .collect(),
                    effects: Vec::new(),
                };
            }
            Err(note) => note,
        };
        let Ok(made) = note.downcast::<Made>() else {
            return Outcome::done();
        };
        self.starting.remove(&made.key);
        match made.made {
            Ok(effect) => Outcome::Done {
                events: Vec::new(),
                effects: vec![effect],
            },
            Err(why) => Outcome::Failed(why),
        }
    }
}

/// What the work that makes a [`Blocking`] runtime's program brings back.
struct Made {
    /// The start it was for ([`starting_key`]).
    key: Starting,
    /// The run, or why there is none.
    made: Result<Effect, String>,
}

type Starting = (temet_work_world::admission::Key, Option<u32>);

fn starting_key(launch: &temet_work_world::launch::Launch) -> Starting {
    (
        temet_work_world::admission::Key::for_launch(launch),
        launch.execution,
    )
}

/// The agent a launch starts, in words: `watch#12's author` or `watch#12's reviewer (plan-review/plan-architect)`.
fn starting_what(launch: &temet_work_world::launch::Launch) -> String {
    match (&launch.brief.issue, &launch.stage, &launch.seat) {
        (Some(issue), Some(stage), Some(seat)) => {
            format!("{issue}'s {} ({stage}/{seat})", launch.brief.role.name())
        }
        (Some(issue), Some(stage), None) => {
            format!("{issue}'s {} ({stage})", launch.brief.role.name())
        }
        (Some(issue), None, _) => format!("{issue}'s {}", launch.brief.role.name()),
        (None, _, _) => format!("{}'s {}", launch.group, launch.brief.role.name()),
    }
}

/// Why a launch's variant cannot start under `runtime`: a runtime that takes
/// no config or work pieces and the first it is given, or no folder to build
/// the variant's in.
fn corpus_refused(runtime: &dyn Harness, has_corpus: bool, launch: &Launch) -> Option<String> {
    let variant = launch.variant.as_ref().filter(|v| v.takes_folder())?;
    let what = starting_what(launch);
    if !has_corpus || runtime.account_var().is_none() {
        let piece = variant.pieces.iter().find(|p| p.place != Place::Brief)?;
        return Some(format!(
            "variant {} cannot start {what}: runtime {} takes no corpus pieces, and the variant \
             has the {} piece {} {}; a variant with passages of the brief only runs on any runtime",
            variant.id,
            runtime.id(),
            piece.place.word(),
            piece.action.word(),
            piece.path
        ));
    }
    if launch.variant_folder.is_none() {
        return Some(format!(
            "variant {} cannot start {what}: the daemon keeps no folder for variant folders",
            variant.id
        ));
    }
    None
}

/// The run of `program` for `launch` with `runtime`: the program run first in
/// its folder, and how a lost agent's session is resumed.
pub fn run(
    runtime: &dyn Harness,
    corpus: Option<&dyn Corpus>,
    program: Program,
    launch: Launch,
) -> Effect {
    run_with(runtime, corpus, None, program, launch)
}

/// [`run`] for a runtime that copies sessions with `warm`, when it has one.
pub fn run_with(
    runtime: &dyn Harness,
    corpus: Option<&dyn Corpus>,
    warm: Option<&dyn Warm>,
    mut program: Program,
    mut launch: Launch,
) -> Effect {
    let account = launch.account.as_ref();
    put_account(runtime, account, &mut program);
    let building = match (&launch.variant, &launch.variant_folder, corpus) {
        (Some(v), Some(dest), Some(corpus))
            if v.takes_folder() && runtime.account_var().is_some() =>
        {
            let var = runtime.account_var().unwrap_or_default();
            let login = program
                .env
                .iter()
                .find(|(k, _)| *k == var)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            Some(Building {
                credential_var: corpus.credential_var(),
                dest,
                login,
                pieces: &v.pieces,
            })
        }
        _ => None,
    };
    if let Some(c) = &building {
        put_corpus(runtime, c, &mut program);
    }
    launch.config_home = runtime.account_var().and_then(|var| {
        program
            .env
            .iter()
            .rev()
            .find(|(k, v)| *k == var && !v.is_empty())
            .map(|(_, v)| PathBuf::from(v))
    });
    let readers = launch.folder.is_none();
    let before = match &launch.brief.folder {
        Some(dir) => {
            let trust = if account.is_none() && runtime.trusts_only_accounts() {
                None
            } else {
                runtime.trust_program(dir).map(|mut p| {
                    put_account(runtime, account, &mut p);
                    p
                })
            };
            let trust = match &building {
                Some(c) => Some(built_then(
                    variant_program(
                        runtime.id(),
                        c.dest,
                        &c.login,
                        c.pieces,
                        launch.brief.folder.as_deref(),
                    ),
                    &runtime.account_var().unwrap_or_default(),
                    c.dest,
                    trust,
                ))
                .map(|p| with_credentials(c, p)),
                None => trust,
            };
            if readers && launch.discussion.is_none() {
                Some(made_then(dir, trust))
            } else {
                trust
            }
        }
        None => building.as_ref().map(|c| {
            with_credentials(
                c,
                variant_program(runtime.id(), c.dest, &c.login, c.pieces, None),
            )
        }),
    };
    let resume = launch.resume.as_ref().map(|r| {
        let mut run = resume_run(runtime, warm, &launch, r);
        if let ResumeRun::Try { check, program, .. } = &mut run {
            if launch.cut.is_none() {
                put_account(runtime, account, check);
            }
            put_account(runtime, account, program);
            if let Some(c) = &building {
                put_corpus(runtime, c, program);
            }
        }
        Box::new(run)
    });
    Effect::Run {
        launch: Box::new(launch),
        runtime: runtime.id().to_string(),
        program,
        before,
        resume,
    }
}

/// Points `program` at the variant's folder: the runtime's account variable
/// names it, and the variable its sign-in is read through, when it has one,
/// names the login folder ([`Corpus::credential_var`]).
fn put_corpus(runtime: &dyn Harness, corpus: &Building, program: &mut Program) {
    if let Some(var) = runtime.account_var() {
        with_account(program, &var, &corpus.dest.to_string_lossy());
    }
    if let Some(var) = &corpus.credential_var {
        with_account(program, var, &corpus.login);
    }
}

/// The build program with the login folder in the runtime's credential
/// variable too, which the sign-in check it runs inherits.
fn with_credentials(corpus: &Building, mut program: Program) -> Program {
    if let Some(var) = &corpus.credential_var {
        with_account(&mut program, var, &corpus.login);
    }
    program
}

/// Sets `runtime`'s account variable ([`Harness::account_var`]) in `program`
/// to `account`'s folder, for an agent that starts under an account and a
/// runtime that names one.
fn put_account(runtime: &dyn Harness, account: Option<&AgentAccount>, program: &mut Program) {
    if let (Some(account), Some(var)) = (account, runtime.account_var()) {
        with_account(program, &var, &account.folder);
    }
}

/// How `runtime` resumes the session `resume` names for an agent with `brief`:
/// the check that its file is there and the program that resumes it, or why it
/// cannot, as for an agent with no folder. A session of another stage is copied, by `warm`.
fn resume_run(
    runtime: &dyn Harness,
    warm: Option<&dyn Warm>,
    launch: &Launch,
    resume: &Resume,
) -> ResumeRun {
    let brief = &launch.brief;
    let skipped = |why: String| ResumeRun::Skipped {
        from: resume.from.clone(),
        why,
    };
    let Some(folder) = &brief.folder else {
        return skipped(format!("{} ran in no folder", resume.from));
    };
    if let Some(from) = &launch.continues {
        let check = runtime.has_session_program(&from.folder, &resume.session_id);
        return match (brief.session_id.clone(), warm, check) {
            (Some(session_id), Some(warm), Some(mut check)) => {
                let program = warm.continue_program(brief, resume);
                let limit = from.too_large.to_string();
                check.argv.extend([TOO_LARGE.into(), limit]);
                ResumeRun::Try {
                    from: resume.from.clone(),
                    session_id,
                    check,
                    program,
                }
            }
            _ => skipped(format!(
                "{} continues no session of another stage",
                runtime.id()
            )),
        };
    }
    let mut resume = resume.clone();
    let check = if let Some(cut) = &launch.cut {
        let Some(id) = brief.session_id.clone() else {
            return skipped("cannot allocate a session id".into());
        };
        resume.session_id = id.clone();
        let action = transcript::Action::Cut {
            at: cut.1.clone(),
            id,
            home: launch.config_home.clone(),
        };
        match transcript::program(runtime, &cut.0, action) {
            Ok(p) => Some(p),
            Err(why) => return skipped(why),
        }
    } else {
        runtime.has_session_program(folder, &resume.session_id)
    };
    match (runtime.resume_program(brief, &resume), check) {
        (Some(program), Some(check)) => ResumeRun::Try {
            from: resume.from.clone(),
            session_id: resume.session_id.clone(),
            check,
            program,
        },
        _ => skipped(format!("{} resumes no session", runtime.id())),
    }
}

/// Makes the fresh run `effect` start as a fork of the warm session its launch names, when
/// the check that the session's file is there passes. A run whose launch names none, or whose
/// first prompt is not typed in, stays as it is.
pub fn fork(runtime: &dyn Harness, warm: &dyn Warm, effect: &mut Effect) {
    let Effect::Run { launch, resume, .. } = effect else {
        return;
    };
    let (Some(fork), Some(_), None) = (&launch.fork, &launch.initial, &resume) else {
        return;
    };
    let Some(mut check) = runtime.has_session_program(&fork.folder, &fork.session) else {
        return;
    };
    let mut program = warm.fork_program(&launch.brief, &fork.session);
    for p in [&mut check, &mut program] {
        put_account(runtime, launch.account.as_ref(), p);
    }
    *resume = Some(Box::new(ResumeRun::Fork {
        warm: fork.session.clone(),
        check,
        program,
    }));
}

#[cfg(test)]
mod tests {
    use temet_work_core::Commands as _;

    use super::*;

    /// A runtime that reads its input box: an empty box is all it knows.
    struct Checked;

    impl Harness for Checked {
        fn id(&self) -> &'static str {
            "checked"
        }
        fn program(&self, brief: &Brief) -> Program {
            FakeHarness.program(brief)
        }
        fn input_check(&self) -> Option<InputCheck> {
            Some(InputCheck(|_| InputBox::Empty))
        }
    }

    #[test]
    fn each_runtime_with_a_check_lists_it_under_its_id_and_one_without_is_left_out() {
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Checked));
        let checks = Part::input_checks(&part);
        assert_eq!(checks.keys().collect::<Vec<_>>(), vec!["checked"]);
        assert_eq!(checks["checked"].read("any screen"), InputBox::Empty);
    }

    /// A runtime shaped as Claude's: it reports a running cost, and its
    /// config folder holds a memory folder for a start with a work folder,
    /// named from that folder and the environment.
    struct LikeClaude;

    impl Harness for LikeClaude {
        fn id(&self) -> &'static str {
            "claude"
        }
        fn program(&self, brief: &Brief) -> Program {
            FakeHarness.program(brief)
        }
        fn reports_cost(&self) -> bool {
            true
        }
        fn corpus(&self, ask: &Ask) -> Spec {
            let mut config = vec![Rule::at("", "CLAUDE.md"), Rule::below("rules", "*.md")];
            if let Some(folder) = &ask.folder {
                config.push(Rule::at(&format!("projects/{folder}/memory"), "*.md"));
            }
            if let Some((_, home)) = ask.env.iter().find(|(k, _)| k == "CLAUDE_CONFIG_DIR") {
                config.push(Rule::at(home, "settings.json"));
            }
            Spec {
                dir: None,
                config,
                work: vec![Rule::at("", "AGENTS.md")],
            }
        }
    }

    #[test]
    fn only_claude_reports_a_running_cost() {
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Checked));
        part.add(Box::new(LikeClaude));
        assert_eq!(
            Part::cost_runtimes(&part).into_iter().collect::<Vec<_>>(),
            vec!["claude"]
        );
        assert!(Part::cost_runtimes(&Harnesses::default()).is_empty());
    }

    #[test]
    fn instruction_rules_give_each_runtimes_rules_without_memory_paths() {
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(LikeClaude));
        let rules = Part::instruction_rules(&part);
        assert_eq!(
            rules.keys().map(String::as_str).collect::<Vec<_>>(),
            ["claude", FakeHarness.id()]
        );
        assert_eq!(
            rules["claude"],
            temet_work_core::offering::InstructionRules {
                config: vec![Rule::at("", "CLAUDE.md"), Rule::below("rules", "*.md")],
                work: vec![Rule::at("", "AGENTS.md")],
            },
            "no memory folder and no config folder from an environment"
        );
        assert_eq!(
            rules[FakeHarness.id()],
            temet_work_core::offering::InstructionRules::default()
        );
    }

    #[test]
    fn turns_a_start_into_a_program_to_run() {
        use temet_work_core::Event;
        use temet_work_core::ids::{GroupId, IssueId};
        use temet_work_core::model::Role;
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "1"),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let start = Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: IssueId::new("ankh", "1"),
            folder: None,
        };
        let mut part = Harnesses::default();
        assert!(matches!(
            part.carry_out(&start, &world, 0),
            Outcome::Failed(_)
        ));
        part.add(Box::new(FakeHarness));
        let Outcome::Done { effects, .. } = part.carry_out(&start, &world, 0) else {
            panic!("not done");
        };
        let [
            Effect::Run {
                launch,
                runtime,
                program,
                before: None,
                resume: None,
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        assert_eq!(launch.agent.0, "refiner-1");
        assert_eq!(
            runtime, "fake",
            "it names the runtime that made the program"
        );
        assert_eq!(program.argv[0], "fake-agent");
        assert!(
            program
                .argv
                .last()
                .is_some_and(|t| t.contains("Mend the clock"))
        );
    }

    /// A runtime that takes a session id and has a reader, as Claude's does.
    struct Reads;

    impl Harness for Reads {
        fn id(&self) -> &'static str {
            "reads"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn program(&self, brief: &Brief) -> Program {
            let mut argv = vec!["reads-agent".to_string()];
            if let Some(model) = &brief.model {
                argv.extend(["--model".to_string(), model.clone()]);
            }
            if let Some(id) = &brief.session_id {
                argv.extend(["--session-id".to_string(), id.clone()]);
            }
            argv.push(brief.task.clone());
            Program {
                argv,
                env: Vec::new(),
            }
        }
        fn takes_session_id(&self) -> bool {
            true
        }
        fn usage_program(&self, session: &Session) -> Option<Program> {
            let mut program = usage_program(Harness::id(self), session);
            let launch = session.launch_sha256.clone();
            program.env.extend(launch.map(|l| ("LAUNCH".into(), l)));
            Some(program)
        }
    }

    fn launched(part: &mut Harnesses, world: &World, key: &str) -> temet_work_core::launch::Launch {
        let Outcome::Done { effects, .. } = part.carry_out(&start(Role::Refiner, key), world, 0)
        else {
            panic!("not done");
        };
        let [
            Effect::Run {
                launch, program, ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        let id = launch.brief.session_id.clone().expect("a session id");
        assert!(
            program
                .argv
                .windows(2)
                .any(|w| w == ["--session-id", id.as_str()]),
            "{:?}",
            program.argv
        );
        (**launch).clone()
    }

    #[test]
    fn a_runtime_that_takes_a_session_id_gets_a_fresh_uuid_for_each_agent() {
        let world = world_with_issue();
        let mut part = Harnesses::default();
        part.add(Box::new(Reads));
        let first = launched(&mut part, &world, "1")
            .brief
            .session_id
            .expect("id");
        let second = launched(&mut part, &world, "2")
            .brief
            .session_id
            .expect("id");
        assert_ne!(first, second);
        for id in [&first, &second] {
            let groups: Vec<usize> = id.split('-').map(str::len).collect();
            assert_eq!(groups, [8, 4, 4, 4, 12], "{id}");
            assert_eq!(id.as_bytes()[14], b'4', "a version 4 UUID: {id}");
            assert!(
                id.chars().all(|c| c == '-' || c.is_ascii_hexdigit()),
                "{id}"
            );
        }
        let mut plain = Harnesses::default();
        plain.add(Box::new(FakeHarness));
        let Outcome::Done { effects, .. } = plain.carry_out(&start(Role::Refiner, "1"), &world, 0)
        else {
            panic!("not done");
        };
        let [Effect::Run { launch, .. }] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        assert_eq!(launch.brief.session_id, None);
    }

    #[test]
    fn each_live_agent_whose_runtime_has_a_reader_gets_the_program_that_reads_its_session() {
        use temet_work_core::Event;
        use temet_work_core::ids::{AgentId, GroupId, MachineId};
        let mut world = world_with_issue();
        let mut part = Harnesses::default();
        part.add(Box::new(Reads));
        part.add(Box::new(FakeHarness));
        let vimes = launched(&mut part, &world, "1");
        let started =
            |agent: &str, runtime: &str, session_id: Option<String>| Event::AgentStarted {
                agent: AgentId::new(agent),
                group: GroupId::new("watch"),
                role: Role::Refiner,
                issue: Some(IssueId::new("ankh", "1")),
                machine: MachineId::new("lancre"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: Some(runtime.into()),
                model: None,
                session_id,
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
            };
        let mut first = started(&vimes.agent.0, "reads", vimes.brief.session_id.clone());
        if let Event::AgentStarted { secret_digest, .. } = &mut first {
            *secret_digest = Some(temet_work_core::Digest(launch_sha256("octarine")));
        }
        world.apply_at(1_795_000_000_000, &first);
        world.apply_at(1_795_000_060_000, &started("refiner-9", "fake", None));
        world.apply_at(1_795_000_120_000, &started("refiner-10", "reads", None));
        world.apply_at(
            1_795_000_180_000,
            &Event::AgentChanged {
                agent: AgentId::new("refiner-10"),
                state: AgentState::Ended,
                lost: false,
            },
        );
        let programs = part.usage_programs(&world);
        assert_eq!(
            programs.keys().map(|a| a.0.as_str()).collect::<Vec<_>>(),
            [vimes.agent.0.as_str()],
            "the fake runtime has no reader, and refiner-10 has ended"
        );
        let argv = &programs[&vimes.agent].argv;
        let flag = |name: &str| argv.windows(2).find(|w| w[0] == name).map(|w| w[1].clone());
        assert_eq!(argv[..3], ["temet-work", "agent-usage", "reads"]);
        assert_eq!(flag("--started").as_deref(), Some("1795000000000"));
        assert_eq!(flag("--session-id"), vimes.brief.session_id);
        assert_eq!(
            flag("--task-sha256"),
            Some(task_sha256(&vimes.brief.task)),
            "the task of an agent this part started"
        );
        let fresh = {
            let mut p = Harnesses::default();
            p.add(Box::new(Reads));
            p
        };
        let again = fresh.usage_programs(&world);
        assert!(
            !again[&vimes.agent]
                .argv
                .iter()
                .any(|a| a == "--task-sha256"),
            "{:?}",
            again[&vimes.agent].argv
        );
        for read in [&programs[&vimes.agent], &again[&vimes.agent]] {
            let launch = ("LAUNCH".to_string(), launch_sha256("octarine"));
            assert!(read.env.contains(&launch), "{read:?}");
            assert!(!read.argv.contains(&launch.1), "{read:?}");
            assert!(!read.argv.iter().any(|a| a == "--launch-sha256"));
        }
    }

    /// A runtime that resumes sessions, as Claude's does: `resumes-agent
    /// --resume ID [--model M] MESSAGE`, checked by `resumes-check FOLDER ID`.
    struct Resumes {
        drops_id: bool,
    }

    impl Harness for Resumes {
        fn id(&self) -> &'static str {
            "resumes"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn program(&self, brief: &Brief) -> Program {
            Reads.program(brief)
        }
        fn takes_session_id(&self) -> bool {
            true
        }
        fn resume_program(&self, brief: &Brief, resume: &Resume) -> Option<Program> {
            let mut argv = vec!["resumes-agent".to_string()];
            if !self.drops_id {
                argv.extend(["--resume".to_string(), resume.session_id.clone()]);
            }
            if let Some(model) = &brief.model {
                argv.extend(["--model".to_string(), model.clone()]);
            }
            argv.push(resume.message.clone());
            Some(Program {
                argv,
                env: Vec::new(),
            })
        }
        fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
            Some(Program {
                argv: vec![
                    "resumes-check".into(),
                    folder.to_string_lossy().into_owned(),
                    id.into(),
                ],
                env: Vec::new(),
            })
        }
    }

    /// A world where issue ankh#1 has a plan and folder `w1`, and author-1, with
    /// the session `SESSION`, was lost while it worked there.
    fn lost_author() -> World {
        use temet_work_core::Event;
        use temet_work_core::ids::{FolderId, GroupId, MachineId, ProjectId};
        let mut world = world_with_issue();
        for e in [
            Event::FolderAdded {
                folder: FolderId::new("w1"),
                project: ProjectId::new("ankh"),
                machine: MachineId::new("local"),
                path: "/srv/ankh/w1".into(),
                kind: Default::default(),
            },
            Event::PlanWritten {
                issue: IssueId::new("ankh", "1"),
                plan: Default::default(),
            },
            Event::AgentStarted {
                agent: AgentId::new("author-1"),
                group: GroupId::new("watch"),
                role: Role::Author,
                issue: Some(IssueId::new("ankh", "1")),
                machine: MachineId::new("local"),
                folder: Some(FolderId::new("w1")),
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: Some(SESSION.into()),
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
            },
            Event::AgentChanged {
                agent: AgentId::new("author-1"),
                state: AgentState::Ended,
                lost: true,
            },
        ] {
            world.apply(&e);
        }
        let lost = world
            .agents
            .get_mut(&AgentId::new("author-1"))
            .expect("author-1");
        lost.lost_waited_on = true;
        world
    }

    const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

    /// The run effect of the author `part` starts on ankh#1 in `w1`.
    fn author_run(part: &mut Harnesses, world: &World) -> (Program, Option<ResumeRun>) {
        let start = Effect::StartAgent {
            group: temet_work_core::ids::GroupId::new("watch"),
            role: Role::Author,
            issue: IssueId::new("ankh", "1"),
            folder: Some(temet_work_core::ids::FolderId::new("w1")),
        };
        let Outcome::Done { effects, .. } = part.carry_out(&start, world, 0) else {
            panic!("not done");
        };
        let [
            Effect::Run {
                program, resume, ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        (program.clone(), resume.as_deref().cloned())
    }

    #[test]
    fn a_lost_authors_session_is_resumed_after_a_check_in_its_folder() {
        let mut world = lost_author();
        world
            .agents
            .get_mut(&AgentId::new("author-1"))
            .unwrap()
            .runtime = Some("resumes".into());
        let mut part = Harnesses::default();
        part.add(Box::new(Resumes { drops_id: false }));
        let (fresh, resume) = author_run(&mut part, &world);
        assert_eq!(fresh.argv[0], "reads-agent", "the fresh program stays");
        assert!(
            fresh.argv.iter().all(|a| a != SESSION),
            "the fresh program has a new id: {:?}",
            fresh.argv
        );
        let Some(ResumeRun::Try {
            from,
            session_id,
            check,
            program,
        }) = resume
        else {
            panic!("{resume:?}");
        };
        assert_eq!(from, AgentId::new("author-1"));
        assert_eq!(session_id, SESSION);
        assert_eq!(check.argv, ["resumes-check", "/srv/ankh/w1", SESSION]);
        assert_eq!(&program.argv[..3], ["resumes-agent", "--resume", SESSION]);
        let Outcome::Done { effects, .. } = part.carry_out(
            &Effect::ResumeAgent {
                at: None,
                agent: AgentId::new("author-1"),
            },
            &world,
            0,
        ) else {
            panic!("manual resume");
        };
        let [
            Effect::Run {
                launch,
                resume: Some(manual),
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        assert!(launch.resume.as_ref().unwrap().by_person);
        assert!(
            matches!(manual.as_ref(), ResumeRun::Try { from, session_id, .. } if from == &AgentId::new("author-1") && session_id == SESSION)
        );

        assert!(
            program
                .argv
                .last()
                .is_some_and(|m| m.contains("program was lost")),
            "{:?}",
            program.argv
        );
    }

    #[test]
    fn a_runtime_that_resumes_no_session_starts_fresh_and_says_why() {
        let world = lost_author();
        let mut part = Harnesses::default();
        part.add(Box::new(Reads));
        let (fresh, resume) = author_run(&mut part, &world);
        assert_eq!(fresh.argv[0], "reads-agent");
        let mut launch = launched(&mut part, &world, "1");
        launch.brief.folder = Some("/srv/ankh/w1".into());
        launch.continues = Some(temet_work_core::launch::Continues {
            stage: "plan".into(),
            folder: "/srv/ankh".into(),
            too_large: 200_000,
        });
        let session = Resume {
            from: AgentId::new("author-1"),
            session_id: SESSION.into(),
            message: String::new(),
            messages: vec![],
            by_person: false,
        };
        assert_eq!(
            resume_run(&Resumes { drops_id: false }, None, &launch, &session),
            ResumeRun::Skipped {
                from: AgentId::new("author-1"),
                why: "resumes continues no session of another stage".into(),
            }
        );
        assert_eq!(
            resume,
            Some(ResumeRun::Skipped {
                from: AgentId::new("author-1"),
                why: "reads resumes no session".into(),
            })
        );
    }

    #[test]
    fn keeps_adapters_in_the_order_added() {
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        assert_eq!(part.ids(), ["fake"]);
        assert_eq!(part.id(), "harness");
    }

    #[test]
    fn passes_on_the_variables_that_are_set_and_not_empty() {
        let env = passed_on_from(|k| match k {
            "HTTPS_PROXY" => Some("http://p".into()),
            "GH_TOKEN" => Some(String::new()),
            "NO_PROXY" => Some("localhost".into()),
            _ => None,
        });
        assert_eq!(
            env,
            [
                ("HTTPS_PROXY".to_string(), "http://p".to_string()),
                ("NO_PROXY".to_string(), "localhost".to_string())
            ]
        );
        assert!(passed_on_from(|_| None).is_empty());
    }

    /// A second harness, so the part always has two to choose between.
    struct Other;

    impl Harness for Other {
        fn agent_args(&self, agent: &str) -> Option<Vec<String>> {
            Some(vec![agent.into()])
        }
        fn id(&self) -> &'static str {
            "other"
        }
        fn program(&self, brief: &Brief) -> Program {
            Program {
                argv: vec!["other-agent".into(), brief.task.clone()],
                env: Vec::new(),
            }
        }
    }

    fn world_with_issue() -> World {
        use temet_work_core::Event;
        let mut world = World::default();
        for key in ["1", "2"] {
            world.apply(&Event::IssueSynced {
                labels: None,
                issue: IssueId::new("ankh", key),
                title: format!("issue {key}"),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            });
        }
        world
    }

    fn start(role: Role, key: &str) -> Effect {
        Effect::StartAgent {
            group: temet_work_core::ids::GroupId::new("watch"),
            role,
            issue: IssueId::new("ankh", key),
            folder: None,
        }
    }

    fn program_for(part: &mut Harnesses, world: &World, effect: &Effect) -> String {
        let Outcome::Done { effects, .. } = part.carry_out(effect, world, 0) else {
            panic!("not done");
        };
        let [Effect::Run { program, .. }] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        program.argv[0].clone()
    }

    #[test]
    fn stage_session_keys_are_checked_for_the_selected_runtime() {
        use temet_work_core::Event;
        use temet_work_core::settings::{Scope, Value};
        struct Watch;
        impl Harness for Watch {
            fn id(&self) -> &'static str {
                "watch"
            }
            fn program(&self, b: &Brief) -> Program {
                FakeHarness.program(b)
            }
        }
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add_checked(
            Box::new(Watch),
            session::Adapter {
                keys: &["mcp", "refuse", "kits"],
                ..session::Adapter::endpoint(|_| {
                    Ok(session::Targets::endpoint("https://watch.invalid"))
                })
            },
        );
        let mut world = with_agents(&[(Role::Author, "watch", "hex", None)]);
        world.catalog = part
            .choices()
            .into_iter()
            .map(|c| (c.key.clone(), c))
            .collect();
        let issue = IssueId::new("ankh", "1");
        let set = |world: &mut World, table: &str| {
            world.apply(&Event::SettingSet {
                scope: Scope::Project(issue.project.clone()),
                role: None,
                key: "flow".into(),
                value: Value::Text(format!(
                    "[[stage]]\nname='mend'\ncheckout='worktree'\n[stage.session]\n{table}"
                )),
                by: "person".into(),
            });
        };
        let effect = start(Role::Author, "1");
        for (key, bad) in [
            ("unknown", "unknown=[]"),
            ("mcp", "mcp=42"),
            ("mcp", "mcp=['']"),
            ("kits", "kits=['code']"),
            ("refuse", "refuse=[{tool='Bash',match='(',why='stop'}]"),
            (
                "refuse",
                "refuse=[{tool='Bash',match='a',why='stop',also='x'}]",
            ),
        ] {
            set(&mut world, bad);
            let before = part.validation.reads.get();
            for _ in 0..2 {
                assert!(
                    matches!(part.carry_out(&effect,&world,0),Outcome::Done{effects,..} if effects.is_empty()),
                    "{bad}"
                );
                let errors = format!("{:?}", part.flow_problems(&world));
                for word in [".temet/flow.toml", "mend", "watch", key] {
                    assert!(errors.contains(word), "{bad}: {errors}");
                }
            }
            assert_eq!(part.validation.reads.get(), before + 1, "{bad}");
        }
        set(&mut world, "refuse=[]");
        assert_eq!(program_for(&mut part, &world, &effect), "fake-agent");
        assert!(part.flow_problems(&world).is_empty());
        world.apply(&Event::SettingSet {
            scope: Scope::Task(issue.clone()),
            role: Some(Role::Author),
            key: "runtime".into(),
            value: Value::Text("fake".into()),
            by: "person".into(),
        });
        assert!(
            matches!(part.carry_out(&effect,&world,0),Outcome::Done{effects,..} if effects.is_empty())
        );
        let errors = format!("{:?}", part.flow_problems(&world));
        assert!(
            errors.contains("refuse") && errors.contains("fake"),
            "{errors}"
        );
        world.apply(&Event::SettingSet {
            scope: Scope::Task(issue.clone()),
            role: Some(Role::Author),
            key: "runtime".into(),
            value: Value::Text("watch".into()),
            by: "person".into(),
        });
        set(&mut world, "mcp=['ask','ask']");
        assert_eq!(program_for(&mut part, &world, &effect), "fake-agent");
        assert!(part.flow_problems(&world).is_empty());
    }

    #[test]
    fn two_adapters_the_default_runs_until_a_setting_names_the_other() {
        use temet_work_core::Event;
        use temet_work_core::settings::{Scope, Value};
        let mut world = world_with_issue();
        let mut part = Harnesses::default();
        part.add(Box::new(Other));
        part.add(Box::new(FakeHarness));
        assert_eq!(part.ids(), ["other", "fake"]);
        assert_eq!(part.default_id(), Some("fake"), "not the first one added");
        world.catalog = part
            .choices()
            .into_iter()
            .map(|c| (c.key.clone(), c))
            .collect();
        assert_eq!(
            program_for(&mut part, &world, &start(Role::Author, "1")),
            "fake-agent"
        );
        world.apply(&Event::SettingSet {
            scope: Scope::Task(IssueId::new("ankh", "1")),
            role: Some(Role::Reviewer),
            key: "runtime".into(),
            value: Value::Text("other".into()),
            by: "person".into(),
        });
        assert_eq!(
            program_for(&mut part, &world, &start(Role::Reviewer, "1")),
            "other-agent"
        );
        assert_eq!(
            program_for(&mut part, &world, &start(Role::Author, "1")),
            "fake-agent"
        );
        assert_eq!(
            program_for(&mut part, &world, &start(Role::Reviewer, "2")),
            "fake-agent"
        );
    }

    #[test]
    fn two_adapters_a_setting_naming_one_the_build_lacks_is_a_problem_listing_the_ones_it_has() {
        use temet_work_core::Event;
        use temet_work_core::settings::{Scope, Value};
        let mut world = world_with_issue();
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Other));
        world.apply(&Event::SettingSet {
            scope: Scope::Task(IssueId::new("ankh", "1")),
            role: None,
            key: "runtime".into(),
            value: Value::Text("nonesuch".into()),
            by: "person".into(),
        });
        assert!(matches!(
            part.carry_out(&start(Role::Author, "1"), &world, 0),
            Outcome::Failed(e) if e.contains("nonesuch") && e.contains("fake, other")
        ));
    }

    /// A world with ankh#1 and ankh#2 and the group watch, whose roles run the
    /// agents `agents` names.
    fn with_agents(agents: &[(Role, &str, &str, Option<&str>)]) -> World {
        use temet_work_core::Event;
        use temet_work_core::ids::{GroupId, ProjectId};
        use temet_work_core::model::AgentSpec;
        let mut world = world_with_issue();
        world.apply(&Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: vec![],
            milestones: vec![],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: agents
                .iter()
                .map(|(role, runtime, model, effort)| {
                    let spec = AgentSpec {
                        id: format!("{runtime}-{}", role.name()),
                        runtime: (*runtime).into(),
                        model: (*model).into(),
                        effort: effort.map(String::from),
                        escalate_to: None,
                    };
                    (*role, spec)
                })
                .collect(),
        });
        world
    }

    fn run_of(part: &mut Harnesses, world: &World, effect: &Effect) -> (String, Program) {
        let Outcome::Done { effects, .. } = part.carry_out(effect, world, 0) else {
            panic!("not done");
        };
        let [
            Effect::Run {
                runtime, program, ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        (runtime.clone(), program.clone())
    }

    #[test]
    fn the_runtime_comes_from_the_launch_its_groups_agent_else_the_default() {
        let world = with_agents(&[(Role::Reviewer, "other", "vetinari", None)]);
        let mut part = Harnesses::default();
        part.add(Box::new(Other));
        part.add(Box::new(FakeHarness));
        let (runtime, program) = run_of(&mut part, &world, &start(Role::Reviewer, "1"));
        assert_eq!(
            (runtime.as_str(), program.argv[0].as_str()),
            ("other", "other-agent")
        );
        let (runtime, _) = run_of(&mut part, &world, &start(Role::Author, "1"));
        assert_eq!(runtime, "fake");
        let mut global = with_agents(&[(Role::Reviewer, "other", "vetinari", None)]);
        global.apply(&temet_work_core::Event::SettingSet {
            scope: temet_work_core::settings::Scope::Global,
            role: None,
            key: "runtime".into(),
            value: temet_work_core::settings::Value::Text("other".into()),
            by: "file".into(),
        });
        let (runtime, _) = run_of(&mut part, &global, &start(Role::Author, "1"));
        assert_eq!(runtime, "fake", "a global runtime is not read");
    }

    #[test]
    fn a_groups_agent_on_a_runtime_the_build_lacks_is_refused_naming_the_ones_it_has() {
        let world = with_agents(&[(Role::Author, "gemini", "gemini-2.5-pro", None)]);
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Other));
        let Outcome::Failed(why) = part.carry_out(&start(Role::Author, "1"), &world, 0) else {
            panic!("started");
        };
        assert_eq!(
            why,
            "no runtime \"gemini\" in this build; this build has: fake, other"
        );
    }

    #[test]
    fn the_model_and_effort_of_the_groups_agent_reach_the_program() {
        let world = with_agents(&[(Role::Author, "fake", "vetinari", Some("high"))]);
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        let (_, program) = run_of(&mut part, &world, &start(Role::Author, "1"));
        assert_eq!(
            program.argv[..6],
            [
                "fake-agent",
                "--model",
                "vetinari",
                "--effort",
                "high",
                "--permission"
            ]
        );
    }

    #[test]
    fn the_runtime_choice_says_what_each_runtime_takes() {
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Other));
        let [choice] = part.choices().try_into().expect("one choice");
        assert_eq!(choice.key, "runtime");
        assert_eq!(choice.allowed, ["fake", "other"]);
        assert_eq!(part.native_agents(), ["other".to_owned()].into());
        assert_eq!(choice.default.as_deref(), Some("fake"));
        assert_eq!(
            choice.takes.keys().map(String::as_str).collect::<Vec<_>>(),
            ["fake", "other"]
        );
        assert_eq!(choice.takes["fake"].efforts, ["low", "high"]);
        assert_eq!(
            choice.takes["other"],
            Takes::default(),
            "the trait's default"
        );
        assert!(
            choice.takes["fake"].check_effort("fake", "max").is_err(),
            "the core refuses an effort the runtime does not take"
        );
    }

    #[test]
    fn the_part_gives_a_runtimes_program_and_what_it_takes_by_id() {
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Other));
        let brief = Brief {
            role: Role::Author,
            issue: Some(IssueId::new("ankh", "1")),
            task: "Wind the clock".into(),
            runtime: None,
            model: Some("vetinari".into()),
            effort: Some("low".into()),
            permission: "plan".into(),
            folder: None,
            session_id: None,
            compact_at: None,
            subagent_model: None,
            sandbox: None,
        };
        assert_eq!(
            part.program("fake", &brief).map(|p| p.argv),
            Ok(vec![
                "fake-agent".to_string(),
                "--model".into(),
                "vetinari".into(),
                "--effort".into(),
                "low".into(),
                "--permission".into(),
                "plan".into(),
                "Wind the clock".into()
            ])
        );
        assert_eq!(
            part.program("other", &brief).map(|p| p.argv),
            Ok(vec!["other-agent".to_string(), "Wind the clock".into()])
        );
        assert_eq!(
            part.program("nonesuch", &brief),
            Err("no runtime \"nonesuch\" in this build; this build has: fake, other".into())
        );
        assert_eq!(
            part.takes("fake").map(|t| t.efforts),
            Some(vec!["low".into(), "high".into()])
        );
        assert_eq!(part.takes("nonesuch"), None);
    }

    #[test]
    fn two_adapters_a_build_with_no_default_runtime_needs_one_set() {
        struct NoDefault;
        impl Harness for NoDefault {
            fn id(&self) -> &'static str {
                "no-default"
            }
            fn program(&self, brief: &Brief) -> Program {
                Program {
                    argv: vec!["x".into(), brief.task.clone()],
                    env: Vec::new(),
                }
            }
        }
        let world = world_with_issue();
        let mut part = Harnesses::default();
        part.add(Box::new(NoDefault));
        assert_eq!(part.choices()[0].default, None);
        assert_eq!(
            part.carry_out(&start(Role::Author, "1"), &world, 0),
            Outcome::Failed(
                "no runtime is named for ankh#1's author and this build has no default; name \
                 one in the [[agent]] its group gives the role. This build has: no-default"
                    .into()
            )
        );
    }

    /// A harness that records the folders it was asked to trust, and what the
    /// terminal had started by then.
    struct Records(
        std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, PathBuf)>>>,
        bool,
    );

    impl Harness for Records {
        fn id(&self) -> &'static str {
            "records"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn program(&self, brief: &Brief) -> Program {
            Program {
                argv: vec!["rec".into(), brief.task.clone()],
                env: Vec::new(),
            }
        }
        fn trust_program(&self, folder: &Path) -> Option<Program> {
            Some(Program {
                argv: vec!["rec-trust".into(), folder.to_string_lossy().into_owned()],
                env: Vec::new(),
            })
        }
        fn trust(&self, folder: &Path, home: &Path) -> Result<(), String> {
            if self.1 {
                return Err("no way".into());
            }
            self.0
                .lock()
                .expect("lock")
                .push((folder.to_path_buf(), home.to_path_buf()));
            Ok(())
        }
    }

    fn with_folder(machine: &str) -> World {
        use temet_work_core::Event;
        use temet_work_core::ids::{FolderId, MachineId, ProjectId};
        let mut world = world_with_issue();
        world.apply(&Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new(machine),
            path: "/work/a".into(),
            kind: Default::default(),
        });
        world
    }

    fn start_in(folder: Option<&str>) -> Effect {
        Effect::StartAgent {
            group: temet_work_core::ids::GroupId::new("watch"),
            role: Role::Author,
            issue: IssueId::new("ankh", "1"),
            folder: folder.map(temet_work_core::ids::FolderId::new),
        }
    }

    #[test]
    fn a_local_folder_is_trusted_by_the_runtimes_program_and_nothing_is_called_here() {
        let seen = Default::default();
        let mut part = Harnesses::default().with_home("/h");
        part.add(Box::new(Records(std::sync::Arc::clone(&seen), false)));
        let world = with_folder(temet_work_core::world::LOCAL);
        let Outcome::Done { effects, .. } = part.carry_out(&start_in(Some("f1")), &world, 0) else {
            panic!("not done");
        };
        let [
            Effect::Run {
                before: Some(before),
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        assert_eq!(before.argv, ["rec-trust", "/work/a"]);
        assert!(
            seen.lock().expect("lock").is_empty(),
            "the loop trusts nothing: the runner runs the program"
        );
        let Outcome::Done { effects, .. } = part.carry_out(&start_in(None), &world_with_issue(), 0)
        else {
            panic!("not done");
        };
        assert!(matches!(
            effects.as_slice(),
            [Effect::Run { before: None, .. }]
        ));
    }

    #[test]
    fn a_folder_on_another_machine_is_trusted_there_by_the_same_program() {
        let seen = Default::default();
        let mut part = Harnesses::default().with_home("/h");
        part.add(Box::new(Records(std::sync::Arc::clone(&seen), false)));
        let Outcome::Done { effects, .. } =
            part.carry_out(&start_in(Some("f1")), &with_folder("far"), 0)
        else {
            panic!("not done");
        };
        let [
            Effect::Run {
                launch,
                program,
                before: Some(before),
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        assert_eq!(launch.machine.0, "far");
        assert_eq!(before.argv, ["rec-trust", "/work/a"]);
        assert_eq!(program.argv[0], "rec");
        assert!(
            seen.lock().expect("lock").is_empty(),
            "nothing is trusted on this machine"
        );
        struct Plain;
        impl Harness for Plain {
            fn id(&self) -> &'static str {
                "plain"
            }
            fn is_default(&self) -> bool {
                true
            }
            fn program(&self, brief: &Brief) -> Program {
                Other.program(brief)
            }
        }
        let mut part = Harnesses::default().with_home("/h");
        part.add(Box::new(Plain));
        let world = with_folder("far");
        let Outcome::Done { effects, .. } = part.carry_out(&start_in(Some("f1")), &world, 0) else {
            panic!("not done");
        };
        assert!(
            matches!(effects.as_slice(), [Effect::Run { before: None, .. }]),
            "{effects:?}"
        );
    }

    #[test]
    fn the_part_trusts_a_folder_for_the_harness_it_is_asked_for() {
        let seen = Default::default();
        let mut part = Harnesses::default().with_home("/h");
        part.add(Box::new(Other));
        part.add(Box::new(Records(std::sync::Arc::clone(&seen), false)));
        assert_eq!(part.trust("records", Path::new("/work/a")), Ok(()));
        assert_eq!(
            *seen.lock().expect("lock"),
            [(PathBuf::from("/work/a"), PathBuf::from("/h"))]
        );
        assert_eq!(part.trust("other", Path::new("/work/a")), Ok(()));
        let why = part
            .trust("nonesuch", Path::new("/work/a"))
            .expect_err("unknown");
        assert!(
            why.contains("nonesuch") && why.contains("other, records"),
            "{why}"
        );
    }

    #[test]
    fn the_fake_trusts_a_far_folder_with_a_program_naming_it() {
        let program = FakeHarness
            .trust_program(Path::new("/work/a"))
            .expect("a program");
        assert_eq!(program.argv, ["fake-trust", "/work/a"]);
        let cli = trust_folder_program("fake", Path::new("/work/a"));
        assert_eq!(cli.argv, ["temet-work", "trust-folder", "fake", "/work/a"]);
    }

    #[test]
    fn an_investigation_starts_its_investigator_with_the_runtime_of_its_groups_agent() {
        use temet_work_core::Event;
        use temet_work_core::ids::{AgentId, GroupId, ProjectId};
        use temet_work_core::model::AgentSpec;
        let mut world = World::default();
        let watch = GroupId::new("watch");
        for e in [
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::GroupCreated {
                group: watch.clone(),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: vec![],
                milestones: vec![],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: [(
                    Role::Investigator,
                    AgentSpec {
                        id: "wide".into(),
                        runtime: "other".into(),
                        model: "librarian".into(),
                        effort: None,
                        escalate_to: None,
                    },
                )]
                .into(),
            },
        ] {
            world.apply(&e);
        }
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Other));
        let investigate = Effect::Investigate {
            group: watch.clone(),
        };
        assert!(
            matches!(part.carry_out(&investigate, &world, 0), Outcome::Failed(why) if why.contains("runs no investigation")),
            "no investigation, no investigator"
        );
        world.apply(&Event::InvestigationStarted {
            group: watch,
            agent: AgentId::new("investigator-1"),
            at_ms: 0,
        });
        assert_eq!(program_for(&mut part, &world, &investigate), "other-agent");
        let Outcome::Done { effects, .. } = part.carry_out(&investigate, &world, 0) else {
            panic!("not done");
        };
        let [Effect::Run { launch, .. }] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        assert_eq!(
            (launch.agent.0.as_str(), launch.brief.issue.as_ref()),
            ("investigator-1", None)
        );
    }

    /// A path of its own for the test `name`, with nothing there yet, in the
    /// build folder beside the test program: the person's own folder, not the
    /// shared temporary one.
    fn temporary(name: &str) -> PathBuf {
        let build = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        let path = build.join(format!("harness-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::remove_file(&path);
        path
    }

    /// ankh#1 and ankh#2 in a world whose readers' folder is `readers`.
    fn with_readers(readers: &Path) -> World {
        let mut world = world_with_issue();
        world.readers = Some(readers.to_path_buf());
        world
    }

    /// A harness that records each folder it is asked to trust, and whether the
    /// folder was there by then. Its program that trusts a folder on another
    /// machine checks that the folder is there, and has a variable of its own.
    struct Checks(std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, bool)>>>);

    impl Harness for Checks {
        fn id(&self) -> &'static str {
            "checks"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn program(&self, brief: &Brief) -> Program {
            Other.program(brief)
        }
        fn trust(&self, folder: &Path, _home: &Path) -> Result<(), String> {
            self.0
                .lock()
                .expect("lock")
                .push((folder.to_path_buf(), folder.is_dir()));
            Ok(())
        }
        fn trust_program(&self, folder: &Path) -> Option<Program> {
            Some(Program {
                argv: vec!["test".into(), "-d".into(), folder.display().to_string()],
                env: vec![("CLAUDE_CONFIG_DIR".into(), "/h/.claude".into())],
            })
        }
    }

    /// Runs `program` here, as a runner runs it on its machine.
    fn runs(program: &Program) -> bool {
        std::process::Command::new(&program.argv[0])
            .args(&program.argv[1..])
            .envs(program.env.iter().cloned())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[test]
    fn a_reader_on_this_machine_has_its_folder_made_and_trusted_by_the_program_run_first() {
        let readers = temporary("made");
        let world = with_readers(&readers);
        let seen = Default::default();
        let mut part = Harnesses::default().with_home("/h");
        part.add(Box::new(Checks(std::sync::Arc::clone(&seen))));
        let Outcome::Done { effects, .. } = part.carry_out(&start(Role::Reviewer, "1"), &world, 0)
        else {
            panic!("not done");
        };
        let [
            Effect::Run {
                launch,
                before: Some(before),
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        let dir = readers.join("ankh");
        let path = dir.display().to_string();
        assert_eq!(launch.brief.folder.as_deref(), Some(dir.as_path()));
        assert_eq!(
            before.argv,
            ["sh", "-c", MAKE_THEN, "sh", &path, "test", "-d", &path]
        );
        assert!(!readers.exists(), "no folder is made on the loop");
        assert!(
            seen.lock().expect("lock").is_empty(),
            "nothing is trusted on the loop"
        );
        assert!(runs(before));
        assert_eq!(std::fs::read_dir(&dir).map(Iterator::count).ok(), Some(0));
        std::fs::write(dir.join("notes"), "Vimes was here").expect("write");
        assert!(runs(before));
        assert!(dir.join("notes").exists());
        let _ = std::fs::remove_dir_all(&readers);
    }

    #[test]
    fn a_reader_on_another_machine_has_its_folder_made_there_then_trusted() {
        use temet_work_core::Event;
        use temet_work_core::settings::{Scope, Value};
        let readers = temporary("far");
        let mut world = with_readers(&readers);
        world.apply(&Event::SettingSet {
            scope: Scope::Task(IssueId::new("ankh", "1")),
            role: Some(Role::Reviewer),
            key: "machine".into(),
            value: Value::Text("far".into()),
            by: "person".into(),
        });
        let seen = Default::default();
        let mut part = Harnesses::default().with_home("/h");
        part.add(Box::new(Checks(std::sync::Arc::clone(&seen))));
        let Outcome::Done { effects, .. } = part.carry_out(&start(Role::Reviewer, "1"), &world, 0)
        else {
            panic!("not done");
        };
        let [
            Effect::Run {
                launch,
                before: Some(before),
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        let dir = readers.join("ankh");
        let path = dir.display().to_string();
        assert_eq!(launch.machine.0, "far");
        assert_eq!(
            before.argv,
            ["sh", "-c", MAKE_THEN, "sh", &path, "test", "-d", &path]
        );
        assert_eq!(
            before.env,
            [("CLAUDE_CONFIG_DIR".to_string(), "/h/.claude".to_string())],
            "the variables of the program that trusts it"
        );
        assert!(!readers.exists(), "nothing is made on this machine");
        assert!(seen.lock().expect("lock").is_empty(), "nor trusted here");
        assert!(runs(before));
        assert!(dir.is_dir());
        std::fs::remove_dir_all(&readers).expect("remove");
        let made = made_then(&dir, None);
        assert_eq!(made.argv, ["sh", "-c", MAKE_THEN, "sh", &path]);
        assert!(runs(&made));
        assert!(dir.is_dir());
        let _ = std::fs::remove_dir_all(&readers);
    }

    #[test]
    fn an_authors_work_folder_is_never_made() {
        use temet_work_core::Event;
        use temet_work_core::ids::{FolderId, MachineId, ProjectId};
        let gone = temporary("author");
        for machine in [temet_work_core::world::LOCAL, "far"] {
            let mut world = with_readers(&gone.join("readers"));
            world.apply(&Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ProjectId::new("ankh"),
                machine: MachineId::new(machine),
                path: gone.join("w1").display().to_string(),
                kind: Default::default(),
            });
            let mut part = Harnesses::default().with_home("/h");
            part.add(Box::new(FakeHarness));
            let Outcome::Done { effects, .. } = part.carry_out(&start_in(Some("f1")), &world, 0)
            else {
                panic!("not done");
            };
            let [Effect::Run { before, .. }] = effects.as_slice() else {
                panic!("{effects:?}");
            };
            assert!(!gone.exists(), "nothing is made for an author on {machine}");
            let trust = vec![
                "fake-trust".to_string(),
                gone.join("w1").display().to_string(),
            ];
            assert_eq!(before.as_ref().map(|b| b.argv.clone()), Some(trust));
        }
    }

    /// A runtime in another process, as a bridge to an extension is: it counts
    /// the programs it is asked for, and fails each when `fail`.
    struct Away {
        asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        fail: bool,
    }

    impl Harness for Away {
        fn id(&self) -> &'static str {
            "away"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn schedule_program(&self, brief: &ScheduleBrief) -> Result<Program, String> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Program {
                argv: vec!["away-agent".into(), brief.task.clone()],
                env: vec![],
            })
        }
        fn program(&self, brief: &Brief) -> Program {
            self.try_program(brief).unwrap_or_default()
        }
    }

    impl Blocking for Away {
        fn try_program(&self, brief: &Brief) -> Result<Program, String> {
            self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.fail {
                return Err("the octarine grass is out".into());
            }
            Ok(Program {
                argv: vec!["away-agent".into(), brief.task.clone()],
                env: Vec::new(),
            })
        }
    }

    fn away(fail: bool) -> (Harnesses, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let asked = std::sync::Arc::default();
        let mut part = Harnesses::default();
        part.add_blocking(std::sync::Arc::new(Away {
            asked: std::sync::Arc::clone(&asked),
            fail,
        }));
        (part, asked)
    }

    fn asked(n: &std::sync::atomic::AtomicUsize) -> usize {
        n.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[test]
    fn a_runtime_that_blocks_makes_its_program_as_work_and_settles_into_a_run() {
        let (scheduled, calls) = away(false);
        let make = scheduled.schedule_builders()["away"].clone();
        let brief = ScheduleBrief {
            task: "/bells\nWatch 12".into(),
            ..Default::default()
        };
        let job = Work::blocking(move || make(&brief).unwrap());
        assert_eq!(asked(&calls), 0);
        let built = job.wait().downcast::<ScheduleProgram>().unwrap();
        assert_eq!(built.program.argv, ["away-agent", "/bells\nWatch 12"]);
        assert_eq!(asked(&calls), 1);
        let world = world_with_issue();
        let (mut part, n) = away(false);
        let Outcome::Later { events, work } = part.carry_out(&start(Role::Author, "1"), &world, 0)
        else {
            panic!("a program from another process is made as work");
        };
        assert!(events.is_empty());
        assert_eq!(asked(&n), 0, "nothing is asked on the loop");
        let Outcome::Done { effects, .. } = part.settled(work.wait(), &world, 0) else {
            panic!("settles into a run");
        };
        let [
            Effect::Run {
                program, runtime, ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        assert_eq!(runtime, "away");
        assert_eq!(program.argv[0], "away-agent");
        assert_eq!(asked(&n), 1);
        assert_eq!(part.choices()[0].allowed, ["away"], "its id is a runtime");
    }

    #[test]
    fn a_start_in_flight_is_not_made_twice() {
        for fail in [false, true] {
            let mut w = with_agents(&[(Role::Author, "away", "hex", Some("high"))]);
            let id = IssueId::new("ankh", "1");
            w.readers = Some("/srv/readers".into());
            w.issues.get_mut(&id).unwrap().stage = temet_work_core::model::Stage::Done;
            let command = temet_work_core::Command::StartStage {
                issue: id,
                stage: "implement".into(),
                guard: temet_work_core::version::Guard::FORCE,
            };
            let request = w.events(None, &command).unwrap().remove(0);
            if fail {
                let (part, count) = away(true);
                let mut isolated = w.clone();
                isolated.issues.remove(&IssueId::new("ankh", "2"));
                isolated.groups.values_mut().next().unwrap().queue_low = Some(0);
                let mut host = temet_work_core::Host::new(isolated, vec![Box::new(part)]);
                let baseline = asked(&count);
                host.handle(1, request.clone()).unwrap();
                for now in [2, 1_000_000] {
                    host.recover(now).unwrap();
                }
                assert!(
                    host.problems()["discuss ankh#1 at implement"].contains("octarine"),
                    "{:?}",
                    host.problems()
                );
                assert_eq!(asked(&count) - baseline, 1);
                assert!(host.world().agents.is_empty());
            }
            let start = w.apply(&request).remove(0);
            let (mut part, n) = away(fail);
            let Outcome::Later { work, .. } = part.carry_out(&start, &w, 0) else {
                panic!("discussion")
            };
            assert!(
                matches!(part.carry_out(&start,&w,0),Outcome::Done{events,effects} if events.is_empty() && effects.is_empty())
            );
            let result = part.settled(work.wait(), &w, 0);
            assert_eq!(asked(&n), 1);
            if fail {
                assert!(matches!(result, Outcome::Failed(_)));
                continue;
            }
            let Outcome::Done { events, effects } = result else {
                panic!("program")
            };
            assert!(events.is_empty());
            let [
                Effect::Run {
                    launch,
                    resume: None,
                    before: None,
                    program,
                    ..
                },
            ] = effects.as_slice()
            else {
                panic!("{effects:?}")
            };
            assert_eq!(launch.discussion, Some(1));
            assert!(launch.folder.is_none() && launch.resume.is_none());
            assert_eq!(
                launch.brief.folder.as_deref(),
                Some(Path::new("/srv/readers/ankh"))
            );
            assert_eq!(program.argv[1], launch.brief.task);
            for word in [
                "ankh#1",
                "implement",
                "closed",
                "temet-work thread",
                "temet-work notes",
                "Wait for their questions",
            ] {
                assert!(launch.brief.task.contains(word), "{word}");
            }
            assert!(!launch.brief.task.contains("temet-work ready"));
        }
        let world = world_with_issue();
        let (mut part, n) = away(false);
        let Outcome::Later { work, .. } = part.carry_out(&start(Role::Author, "1"), &world, 0)
        else {
            panic!("work");
        };
        let again = part.carry_out(&start(Role::Author, "1"), &world, 0);
        assert!(
            matches!(&again, Outcome::Done { events, effects } if events.is_empty() && effects.is_empty()),
            "{again:?}"
        );
        assert!(matches!(
            part.carry_out(&start(Role::Author, "2"), &world, 0),
            Outcome::Later { .. }
        ));
        part.settled(work.wait(), &world, 0);
        assert_eq!(asked(&n), 1);
        assert!(matches!(
            part.carry_out(&start(Role::Author, "1"), &world, 0),
            Outcome::Later { .. }
        ));

        let mut staged = world_with_issue();
        use temet_work_core::model::{FlowState, ReviewState, Stage};
        let item = staged.issues.get_mut(&IssueId::new("ankh", "1")).unwrap();
        item.stage = Stage::InReview { round: 1 };
        item.round = 1;
        item.flow = Some(FlowState {
            stage: "plan-review".into(),
            generation: 2,
            review: Some(ReviewState {
                stage: "plan-review".into(),
                generation: 2,
                round: 1,
                pre_worktree: true,
                seats: vec!["plan-architect".into(), "plan-specialist".into()],
                ..Default::default()
            }),
            ..Default::default()
        });
        let (mut seats_part, seats_n) = away(false);
        let Outcome::Later { work: w1, .. } =
            seats_part.carry_out(&start(Role::Reviewer, "1"), &staged, 0)
        else {
            panic!("first reviewer seat must start");
        };
        let Outcome::Later { work: w2, .. } =
            seats_part.carry_out(&start(Role::Reviewer, "1"), &staged, 0)
        else {
            panic!("second reviewer seat must not be suppressed by role deduplication");
        };
        let third = seats_part.carry_out(&start(Role::Reviewer, "1"), &staged, 0);
        assert!(
            matches!(&third, Outcome::Done { events, effects } if events.is_empty() && effects.is_empty()),
            "third start while both seats are in flight is suppressed: {third:?}"
        );
        let Outcome::Done { effects: e1, .. } = seats_part.settled(w1.wait(), &staged, 0) else {
            panic!("seat 1 settled");
        };
        let Outcome::Done { effects: e2, .. } = seats_part.settled(w2.wait(), &staged, 0) else {
            panic!("seat 2 settled");
        };
        assert_eq!(asked(&seats_n), 2);
        let (l1, l2) = match (&e1[..], &e2[..]) {
            ([Effect::Run { launch: a, .. }], [Effect::Run { launch: b, .. }]) => (a, b),
            other => panic!("expected two Run effects: {other:?}"),
        };
        assert_ne!(l1.agent, l2.agent);
        assert_eq!(l1.stage.as_deref(), Some("plan-review"));
        assert_eq!(l2.stage.as_deref(), Some("plan-review"));
        assert_ne!(l1.seat, l2.seat);

        let mut parallel = staged.clone();
        let item = parallel.issues.get_mut(&IssueId::new("ankh", "1")).unwrap();
        let flow = item.flow.as_mut().unwrap();
        flow.stage = "security".into();
        let r = flow.review.as_mut().unwrap();
        r.stage.clone_from(&flow.stage);
        r.seats = vec!["vimes".into()];
        r.pre_worktree = false;
        flow.siblings.push(ReviewState {
            stage: "review".into(),
            generation: 3,
            ..r.clone()
        });
        flow.generation = 3;
        item.checks_ok = Some(true);
        let (mut part, builds) = away(false);
        let mut jobs = Vec::new();
        for _ in 0..4 {
            match part.carry_out(&start(Role::Reviewer, "1"), &parallel, 0) {
                Outcome::Later { work, .. } => jobs.push(work),
                other => assert_eq!(other, Outcome::done()),
            }
        }
        assert_eq!(jobs.len(), 2);
        for (work, stage) in jobs.into_iter().zip(["security", "review"]) {
            let Outcome::Done { effects, .. } = part.settled(work.wait(), &parallel, 0) else {
                panic!("program")
            };
            assert!(
                matches!(&effects[..], [Effect::Run { launch, .. }] if launch.stage.as_deref() == Some(stage) && launch.seat.as_deref() == Some("vimes"))
            );
        }
        assert_eq!(asked(&builds), 2);

        let (mut fail_part, _) = away(true);
        let Outcome::Later { work: wf, .. } =
            fail_part.carry_out(&start(Role::Reviewer, "1"), &staged, 0)
        else {
            panic!("failing seat start");
        };
        let failed = fail_part.settled(wf.wait(), &staged, 0);
        assert!(
            matches!(&failed, Outcome::Failed(why) if why.contains("plan-review/plan-architect")),
            "failure must name stage and seat: {failed:?}"
        );
    }

    #[test]
    fn a_failed_bridged_program_frees_the_start_so_the_next_batch_asks_again() {
        let world = world_with_issue();
        let (mut part, n) = away(true);
        let Outcome::Later { work, .. } = part.carry_out(&start(Role::Author, "1"), &world, 0)
        else {
            panic!("work");
        };
        assert_eq!(
            part.settled(work.wait(), &world, 0),
            Outcome::Failed(
                "runtime away could not make the program of ankh#1's author: the octarine \
                 grass is out"
                    .into()
            )
        );
        let Outcome::Later { work, .. } = part.carry_out(&start(Role::Author, "1"), &world, 0)
        else {
            panic!("asked again, since the failed start is no longer in flight");
        };
        part.settled(work.wait(), &world, 0);
        assert_eq!(asked(&n), 2);
    }

    /// A start whose work never ran, as when the store did not keep the
    /// change it rests on, frees the start: the next start of the issue's
    /// author makes its program.
    #[test]
    fn a_start_whose_work_is_lost_frees_the_start() {
        let world = world_with_issue();
        let (mut part, n) = away(false);
        let Outcome::Later { work, .. } = part.carry_out(&start(Role::Author, "1"), &world, 0)
        else {
            panic!("work");
        };
        let outcome = part.settled(work.lose("the store is gone".into()), &world, 0);
        assert!(
            matches!(&outcome, Outcome::Failed(why) if why.contains("the store is gone")),
            "{outcome:?}"
        );
        assert_eq!(asked(&n), 0, "the lost work made no program");
        let Outcome::Later { work, .. } = part.carry_out(&start(Role::Author, "1"), &world, 0)
        else {
            panic!("asked again, since the lost start is no longer in flight");
        };
        part.settled(work.wait(), &world, 0);
        assert_eq!(asked(&n), 1);
    }
}

#[cfg(test)]
mod account_tests {
    //! An agent under an account the machine file declares: the part puts the
    //! account's folder in the runtime's variable in every program it gives
    //! for that agent, and leaves one on the daemon's own sign-in as it was.

    use super::*;
    use temet_work_core::Event;
    use temet_work_core::ids::{FolderId, GroupId, MachineId, ProjectId};
    use temet_work_core::settings::{Scope, Value};
    use temet_work_core::world::LOCAL;

    const WORK: &str = "/home/vimes/.hex-work";

    /// A runtime that keeps its sign-in in the folder `HEX_HOME` names, and
    /// that trusts only accounts' folders when told to.
    struct Hex(bool);

    impl Harness for Hex {
        fn id(&self) -> &'static str {
            "hex"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn program(&self, brief: &Brief) -> Program {
            Program {
                argv: vec!["hex".into(), brief.task.clone()],
                env: vec![("HEX_HOME".into(), "/home/daemon/.hex".into())],
            }
        }
        fn trust_program(&self, folder: &Path) -> Option<Program> {
            Some(trust_folder_program(self.id(), folder))
        }
        fn usage_program(&self, session: &Session) -> Option<Program> {
            Some(usage_program(self.id(), session))
        }
        fn account_var(&self) -> Option<String> {
            Some("HEX_HOME".into())
        }
        fn trusts_only_accounts(&self) -> bool {
            self.0
        }
        fn resume_program(&self, brief: &Brief, resume: &Resume) -> Option<Program> {
            let mut p = self.program(brief);
            p.argv = vec!["hex".into(), "resume".into(), resume.session_id.clone()];
            Some(p)
        }
        fn has_session_program(&self, folder: &Path, id: &str) -> Option<Program> {
            Some(has_session_program(self.id(), folder, id))
        }
    }

    fn part(trusts_only_accounts: bool) -> Harnesses {
        let mut part = Harnesses::default();
        part.add(Box::new(Hex(trusts_only_accounts)));
        part
    }

    /// ankh#1 with a folder on this machine, the account `work` declared, and
    /// `account = "work"` set for every role when `listed`.
    fn world(part: &Harnesses, listed: bool) -> World {
        let mut w = World::default();
        for c in part.choices() {
            w.catalog.insert(c.key.clone(), c);
        }
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "1"),
            title: "issue 1".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new(LOCAL),
            path: "/work/a".into(),
            kind: Default::default(),
        });
        w.apply(&Event::AccountSet {
            account: "work".into(),
            runtime: "hex".into(),
            machine: MachineId::new(LOCAL),
            folder: WORK.into(),
        });
        if listed {
            w.apply(&Event::SettingSet {
                scope: Scope::Global,
                role: None,
                key: "account".into(),
                value: Value::Text("work".into()),
                by: "person".into(),
            });
        }
        w
    }

    fn run(
        part: &mut Harnesses,
        world: &World,
    ) -> (temet_work_core::launch::Launch, Program, Option<Program>) {
        let start = Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: IssueId::new("ankh", "1"),
            folder: Some(FolderId::new("f1")),
        };
        let Outcome::Done { effects, .. } = part.carry_out(&start, world, 0) else {
            panic!("not done");
        };
        let [
            Effect::Run {
                launch,
                program,
                before,
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        ((**launch).clone(), program.clone(), before.clone())
    }

    fn var(program: &Program) -> Vec<&str> {
        program
            .env
            .iter()
            .filter(|(k, _)| k == "HEX_HOME")
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[test]
    fn an_agent_under_an_account_runs_and_is_trusted_with_the_accounts_folder() {
        let mut part = part(false);
        let world = world(&part, true);
        let (launch, program, before) = run(&mut part, &world);
        assert_eq!(
            launch
                .account
                .as_ref()
                .map(|a| (a.name.as_str(), a.folder.as_str())),
            Some(("work", WORK))
        );
        assert_eq!(var(&program), [WORK], "the daemon's own value is replaced");
        let before = before.expect("the folder is trusted first");
        assert_eq!(before.argv[..2], ["temet-work", "trust-folder"]);
        assert_eq!(var(&before), [WORK]);
    }

    #[test]
    fn with_no_account_set_the_programs_are_as_before() {
        let mut part = part(false);
        let world = world(&part, false);
        let (launch, program, before) = run(&mut part, &world);
        assert_eq!(launch.account, None);
        assert_eq!(var(&program), ["/home/daemon/.hex"]);
        assert_eq!(var(&before.expect("trusted")), Vec::<&str>::new());
    }

    #[test]
    fn a_runtime_that_trusts_only_accounts_leaves_the_daemons_own_files_alone() {
        let mut part = part(true);
        let (own, listed) = (world(&part, false), world(&part, true));
        let (_, _, before) = run(&mut part, &own);
        assert_eq!(before, None, "no trust step on the daemon's own sign-in");
        let (_, _, before) = run(&mut part, &listed);
        assert_eq!(var(&before.expect("trusted")), [WORK]);
    }

    #[test]
    fn each_declared_account_of_a_runtime_that_takes_one_is_checked_in_its_folder() {
        let part = part(false);
        let mut world = world(&part, false);
        world.apply(&Event::AccountSet {
            account: "elsewhere".into(),
            runtime: "nosuch".into(),
            machine: MachineId::new(LOCAL),
            folder: "/home/vimes/.nosuch".into(),
        });
        let programs = part.sign_in_programs(&world);
        let account = Account {
            runtime: "hex".into(),
            machine: MachineId::new(LOCAL),
            name: Some("work".into()),
        };
        assert_eq!(programs.keys().collect::<Vec<_>>(), [&account]);
        let program = &programs[&account];
        assert_eq!(program.argv, ["temet-work", "signed-in", "hex"]);
        assert_eq!(var(program), [WORK]);
        let choice = &part.choices()[0];
        assert_eq!(choice.accounts, ["hex"], "the catalog says hex takes one");
    }

    #[test]
    fn a_running_agent_keeps_the_folder_it_started_with_after_its_account_changes() {
        let part = part(false);
        let mut world = world(&part, true);
        let author = AgentId::new("author-1");
        world.apply(&Event::AgentStarted {
            agent: author.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new(LOCAL),
            folder: Some(FolderId::new("f1")),
            fresh: None,
            secret_digest: None,
            runtime: Some("hex".into()),
            model: None,
            session_id: Some("s-1".into()),
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        });
        world.apply(&Event::AgentAccount {
            agent: author.clone(),
            account: AgentAccount {
                name: "work".into(),
                folder: WORK.into(),
            },
        });
        world.apply(&Event::AccountSet {
            account: "work".into(),
            runtime: "hex".into(),
            machine: MachineId::new(LOCAL),
            folder: "/home/vimes/.hex-moved".into(),
        });
        assert_eq!(var(&part.usage_programs(&world)[&author]), [WORK]);
        world.apply(&Event::AccountRemoved {
            account: "work".into(),
        });
        assert_eq!(var(&part.usage_programs(&world)[&author]), [WORK]);
    }

    #[test]
    fn a_lost_agents_session_is_checked_and_resumed_in_its_accounts_folder() {
        let mut part = part(false);
        let mut world = world(&part, true);
        world.apply(&Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        world.apply(&Event::PlanWritten {
            issue: IssueId::new("ankh", "1"),
            plan: Default::default(),
        });
        let author = AgentId::new("author-1");
        world.apply(&Event::AgentStarted {
            agent: author.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new(LOCAL),
            folder: Some(FolderId::new("f1")),
            fresh: None,
            secret_digest: None,
            runtime: Some("hex".into()),
            model: None,
            session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        });
        world.apply(&Event::AgentAccount {
            agent: author.clone(),
            account: AgentAccount {
                name: "home".into(),
                folder: "/home/vimes/.hex-home".into(),
            },
        });
        world.apply(&Event::AgentChanged {
            agent: author,
            state: AgentState::Ended,
            lost: true,
        });
        let start = Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: IssueId::new("ankh", "1"),
            folder: Some(FolderId::new("f1")),
        };
        let Outcome::Done { effects, .. } = part.carry_out(&start, &world, 0) else {
            panic!("not done");
        };
        let [
            Effect::Run {
                program,
                resume: Some(resume),
                ..
            },
        ] = effects.as_slice()
        else {
            panic!("{effects:?}");
        };
        let ResumeRun::Try {
            check,
            program: resumed,
            ..
        } = resume.as_ref()
        else {
            panic!("{resume:?}");
        };
        for p in [program, check, resumed] {
            assert_eq!(var(p), ["/home/vimes/.hex-home"], "{:?}", p.argv);
        }
    }
}

#[cfg(test)]
mod corpus_tests {
    use super::*;
    use temet_work_core::Event;
    use temet_work_core::corpus::{Ask, Dir, Rule, Side, Spec, Subject};
    use temet_work_core::ids::{MachineId, ProjectId};

    /// A runtime that loads the files its spec names.
    struct Loads(&'static str, Spec);

    impl Harness for Loads {
        fn id(&self) -> &'static str {
            self.0
        }
        fn program(&self, brief: &Brief) -> Program {
            FakeHarness.program(brief)
        }
        fn corpus(&self, _ask: &Ask) -> Spec {
            self.1.clone()
        }
    }

    fn spec() -> Spec {
        Spec {
            dir: Some(Dir::Home(".night".into())),
            config: vec![Rule::at("", "NIGHT.md")],
            work: vec![Rule::below("rules", "*.md")],
        }
    }

    fn ask(runtime: &str, base: Option<&str>) -> Effect {
        Effect::ReadCorpus {
            ask: Box::new(Ask {
                subject: Subject::Step {
                    issue: IssueId::new("ankh-morpork/watch", "12"),
                    step: 2,
                },
                project: ProjectId::new("ankh-morpork/watch"),
                runtime: runtime.into(),
                machine: MachineId::new("pseudopolis"),
                env: Vec::new(),
                folder: None,
                base: base.map(String::from),
            }),
        }
    }

    fn part(spec: Spec) -> Harnesses {
        let mut part = Harnesses::default();
        part.add(Box::new(FakeHarness));
        part.add(Box::new(Loads("night", spec)));
        part
    }

    fn subject() -> Subject {
        Subject::Step {
            issue: IssueId::new("ankh-morpork/watch", "12"),
            step: 2,
        }
    }

    #[test]
    fn a_read_gives_the_read_of_each_half_with_the_runtimes_rules() {
        let mut part = part(spec());
        let Outcome::Done { events, effects } =
            part.carry_out(&ask("night", Some("abc123")), &World::default(), 0)
        else {
            panic!("not done");
        };
        assert!(events.is_empty(), "{events:?}");
        assert_eq!(
            effects,
            vec![
                Effect::ReadConfig {
                    subject: subject(),
                    project: ProjectId::new("ankh-morpork/watch"),
                    machine: MachineId::new("pseudopolis"),
                    dir: Dir::Home(".night".into()),
                    rules: vec![Rule::at("", "NIGHT.md")],
                },
                Effect::ReadWork {
                    subject: subject(),
                    project: ProjectId::new("ankh-morpork/watch"),
                    commit: "abc123".into(),
                    rules: vec![Rule::below("rules", "*.md")],
                },
            ]
        );
    }

    #[test]
    fn no_base_commit_gives_a_work_half_that_says_why() {
        let mut part = part(spec());
        let Outcome::Done { events, effects } =
            part.carry_out(&ask("night", None), &World::default(), 0)
        else {
            panic!("not done");
        };
        assert_eq!(effects.len(), 1, "{effects:?}");
        assert!(matches!(effects[0], Effect::ReadConfig { .. }));
        let [Event::CorpusRead { side, half, .. }] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(*side, Side::Work);
        assert_eq!(half.from, "no base commit");
        assert!(half.files.is_empty());
        assert_eq!(
            half.why.as_deref(),
            Some("no base commit is known for the work folder")
        );
    }

    #[test]
    fn no_config_folder_gives_a_config_half_that_says_why() {
        let mut part = part(Spec {
            dir: None,
            ..spec()
        });
        let Outcome::Done { events, effects } =
            part.carry_out(&ask("night", Some("abc123")), &World::default(), 0)
        else {
            panic!("not done");
        };
        assert!(matches!(effects.as_slice(), [Effect::ReadWork { .. }]));
        let [Event::CorpusRead { side, half, .. }] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(*side, Side::Config);
        assert_eq!(
            half.why.as_deref(),
            Some("the runtime names no config folder")
        );
    }

    #[test]
    fn a_runtime_that_loads_nothing_and_one_this_build_lacks_give_nothing() {
        let mut part = part(Spec::default());
        for runtime in ["night", "fake", "elsewhere"] {
            let Outcome::Done { events, effects } =
                part.carry_out(&ask(runtime, Some("abc123")), &World::default(), 0)
            else {
                panic!("{runtime} is not done");
            };
            assert!(events.is_empty() && effects.is_empty(), "{runtime}");
        }
    }
}

#[cfg(test)]
mod variant_tests;
