//! Harnesses: the programs that do the work. A harness turns a brief into
//! the program a runner starts.
//!
//! This crate holds the [`Harness`] contract, its [`wire`] types and the
//! schema made from them, and a [`FakeHarness`]. The checks every harness
//! runs are in the `temet-work-conformance` crate. Services depend on this
//! crate only.
//!
//! A harness may also read its own files about a session ([`Harness::usage`]):
//! how full the agent's context is and what it has used. The part gives the
//! program that does that on each live agent's machine
//! ([`Part::usage_programs`]); the runner part runs it.
//!
//! Each harness says what it takes ([`Harness::takes`]): the models, efforts
//! and permissions an agent of it may name. The part reports them with the
//! `runtime` choice, so the core refuses a model or an effort the runtime an
//! agent runs does not take.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use temet_work_core::model::AgentState;
use temet_work_core::settings::Choice;
use temet_work_core::{Note, Outcome, Part, Work, World};

pub mod corpus;
pub mod wire;

/// What a service that builds a variant's config folder, and its tests, name
/// without a dependency on the core: the variant and its pieces, the launch a
/// start carries and the effect it comes to.
pub use temet_work_core::Effect;
pub use temet_work_core::launch::Launch;
pub use temet_work_core::variants::{Do, Piece, Place, Variant};

/// The core types this contract uses, re-exported so services need no other crate.
pub use temet_work_core::corpus::{Ask, Dir, Rule, Spec, Subject};
pub use temet_work_core::ids::{AgentId, IssueId, MachineId, ProjectId};
pub use temet_work_core::launch::{
    BIN_VAR, Brief, InputBox, InputCheck, Program, Resume, ResumeRun, Sandbox,
};

pub mod input;
pub use temet_work_core::launch::SignIn;
pub use temet_work_core::model::{Account, AgentAccount, Reading, Role};
pub use temet_work_core::settings::Takes;
pub use temet_work_core::usage::RawReading;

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
    /// start, as after a restart, since no task is logged.
    pub task_sha256: Option<String>,
    /// The id its runtime was told to give its session, for a runtime that
    /// takes one.
    pub session_id: Option<String>,
}

/// The SHA-256 of `task` with the white space at its ends left out, as 64
/// lower-case hex digits: how [`Session::task_sha256`] names a task.
pub fn task_sha256(task: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(task.trim().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// One harness, added by a service.
pub trait Harness: Send {
    /// A short, stable id: the name of the service that adds it (`claude`).
    fn id(&self) -> &'static str;

    /// Whether this is the harness used when neither the issue nor its group's
    /// agent names one. The build's first default one wins.
    fn is_default(&self) -> bool {
        false
    }

    /// The program that starts an agent with this brief: its task as the first
    /// prompt, the model when the brief names one, and the effort when the
    /// brief names one and this runtime takes efforts ([`Harness::takes`]).
    /// The size its context compacts at and the model of its subagents are
    /// passed on when the brief names them and the runtime takes them; a
    /// runtime that does not leaves them out.
    fn program(&self, brief: &Brief) -> Program;

    /// What an agent of this runtime may name: its models, as patterns where
    /// `*` stands for any run of characters, the efforts it takes (none: it
    /// takes no effort, and a brief's effort is not passed on) and the
    /// `permission` values it maps. The default takes any model and any
    /// permission, and no effort.
    fn takes(&self) -> Takes {
        Takes::default()
    }

    /// The programs this runtime's own sandbox needs on a machine whose
    /// system is `os` (as Rust names it: `linux`, `macos`), for an agent whose
    /// brief names a sandbox ([`Brief::sandbox`]). `temet-work check` looks for
    /// them before anything starts. The default needs none: a runtime with no
    /// sandbox of its own ignores the brief's.
    fn sandbox_programs(&self, _os: &str) -> Vec<String> {
        Vec::new()
    }

    /// Marks `folder` as one the person lets agents work in, before an agent
    /// starts there (the program [`Harness::trust_program`] gives runs this), in the harness's own user files under `home` (the person's
    /// home folder, or the folder their settings are kept in when they name
    /// one). It changes nothing the harness has already been told, and
    /// changes nothing else. The default does nothing.
    fn trust(&self, _folder: &Path, _home: &Path) -> Result<(), String> {
        Ok(())
    }

    /// What this runtime loads, for the manifest of the corpus a step or an
    /// agent runs under (temet-work#385): its config folder as the start
    /// program names it, and the rules for the instruction files in the
    /// config and work folders. The default loads nothing the daemon knows
    /// of, so no manifest is read.
    fn corpus(&self, _ask: &temet_work_core::corpus::Ask) -> temet_work_core::corpus::Spec {
        temet_work_core::corpus::Spec::default()
    }

    /// The program that does what [`Harness::trust`] does, run on the machine
    /// `folder` is on, this one or another, before the agent starts: the loop
    /// does no file work, so the runner runs it as work. `None`, the default,
    /// when the harness needs no folder trusted.
    fn trust_program(&self, _folder: &Path) -> Option<Program> {
        None
    }

    /// Whether this runtime takes the id its session is to have, as Claude
    /// Code's `--session-id` does: the part then gives each agent a fresh one
    /// in its brief ([`Brief::session_id`]), which the program passes on and the
    /// agent's start logs. The default takes none.
    fn takes_session_id(&self) -> bool {
        false
    }

    /// The latest reading of `session` from this runtime's own files on this
    /// machine: how full its context is and what it has used, or `None` when
    /// they say nothing about it. `temet-work agent-usage` runs this on the
    /// agent's machine ([`Harness::usage_program`]). The default has no reader.
    fn usage(&self, _session: &Session) -> Option<Reading> {
        None
    }

    /// The program that runs [`Harness::usage`] on the agent's machine, this
    /// one or another: the loop does no file work, so the runner runs it as
    /// work. `None`, the default, for a runtime with no reader.
    fn usage_program(&self, _session: &Session) -> Option<Program> {
        None
    }

    /// The id `session` has in this runtime's own files on this machine, for a
    /// runtime that cannot be given one at the start, so its next start may
    /// resume it; `None`, the default, when it is not found or the runtime has
    /// no way to find it. `temet-work agent-usage` prints it with the reading.
    fn found_session_id(&self, _session: &Session) -> Option<String> {
        None
    }

    /// The program that carries on the session `resume` names, in place of the
    /// agent whose program was lost, with `brief`'s permission, model and
    /// effort, and `resume`'s message as its prompt. `None`, the default, for a
    /// runtime that resumes no session by its id.
    fn resume_program(&self, _brief: &Brief, _resume: &Resume) -> Option<Program> {
        None
    }

    /// Whether the session `id` can be resumed in `folder` on this machine:
    /// the id has the form this runtime gives its sessions, and the session's
    /// own file is where a resume in `folder` will look, in the user files
    /// the agent reads, so a resume never takes another folder's session.
    /// `temet-work has-session` runs this on the agent's machine
    /// ([`Harness::has_session_program`]). The default resumes none.
    fn has_session(&self, _folder: &Path, _id: &str) -> Result<(), String> {
        Err(format!("{} resumes no session", self.id()))
    }

    /// The program that runs [`Harness::has_session`] on the agent's machine,
    /// before a resume starts there. `None`, the default, for a runtime that
    /// resumes no session.
    fn has_session_program(&self, _folder: &Path, _id: &str) -> Option<Program> {
        None
    }

    /// Whether this runtime carries on a session by its id: it gives the check
    /// a resume runs first ([`Harness::has_session_program`]), which builds a
    /// program and runs nothing. The core refuses a message to an ended agent
    /// of a runtime that does not ([`temet_work_core::World::call_of`]).
    fn resumes(&self) -> bool {
        self.has_session_program(Path::new("."), "").is_some()
    }

    /// The environment variable that names the folder this runtime keeps its
    /// sign-in and user files in, such as `CLAUDE_CONFIG_DIR`, for a runtime
    /// whose agents can start under an account the machine file declares
    /// ([`temet_work_core::launch::Launch::account`]): the part sets it to the account's folder in every
    /// program it gives for such an agent, in place of the daemon's own value.
    /// `None`, the default, for a runtime that takes no account.
    fn account_var(&self) -> Option<String> {
        None
    }

    /// Where this runtime's user files are on this machine, as the process
    /// that asks finds it: the folder [`Harness::trust`] is given. The default
    /// is [`user_home`].
    fn home(&self) -> Option<PathBuf> {
        user_home()
    }

    /// Whether this runtime trusts a folder only for an agent under an
    /// account: the person's own user files are never written for an agent
    /// on the daemon's own sign-in. False, the default: every agent's folder
    /// is trusted when [`Harness::trust_program`] gives a program.
    fn trusts_only_accounts(&self) -> bool {
        false
    }

    /// Whether the account whose folder this runtime's variable names on this
    /// machine ([`Harness::account_var`]) is signed in, as the runtime says,
    /// or `Err` with why the runtime could not be asked. `temet-work
    /// signed-in` runs this on the account's machine. The default says yes.
    fn signed_in(&self) -> Result<SignIn, String> {
        Ok(SignIn::yes())
    }

    /// This runtime's check of what an agent's input box shows, from the
    /// text of its terminal's screen: empty, a draft not yet sent, a dialog in
    /// its place, or a screen it does not recognise. The part that runs
    /// terminals calls it before and after it types into an agent of this
    /// runtime. `None`, the default, for a runtime with no check: its agents
    /// are typed into without one.
    fn input_check(&self) -> Option<InputCheck> {
        None
    }
}

/// What builds a corpus variant's config folder for a runtime
/// ([`temet_work_core::variants`]), beside its [`Harness`] and registered
/// separately ([`Harnesses::add_corpus`]): it runs only on the session's
/// machine, inside `temet-work corpus-folder` and in the part's own programs, so
/// no request of the harness contract names it. A runtime with none takes no
/// config or work piece: a start whose variant has one fails, naming the piece.
pub trait Corpus: Send {
    /// The runtime it builds for, as its [`Harness::id`].
    fn id(&self) -> &'static str;

    /// Where each thing of this runtime's config folder goes in a variant's,
    /// from where the login folder is.
    fn corpus_layout(&self, base: &corpus::Base) -> Result<corpus::Layout, String>;

    /// The edits `pieces` come to in a variant folder laid out as `layout`,
    /// for a session whose work folder is `work_folder`: the config pieces
    /// ([`corpus::config_edits`]), and for each work piece what makes this
    /// runtime read the replacement or leave the original out, without a file
    /// of the work folder changing. A piece this runtime cannot carry is
    /// refused, with why.
    fn variant_edits(
        &self,
        layout: &corpus::Layout,
        work_folder: Option<&Path>,
        pieces: &[Piece],
    ) -> Result<Vec<corpus::Edit>, String>;

    /// The environment variable that names the folder this runtime reads its
    /// sign-in from, when it is not the folder [`Harness::account_var`] names:
    /// a runtime whose sign-in cannot be linked into a variant's folder reads
    /// it from the login folder, which the part names in this variable in
    /// every program it gives for a session that runs a variant. `None`, the
    /// default, when the sign-in is linked.
    fn credential_var(&self) -> Option<String> {
        None
    }
}

/// A runtime's reader of the usage windows of the account signed in on a
/// machine, beside its [`Harness`]. It runs only inside `temet-work` on the
/// account's machine, through the command line's hidden commands, so no
/// request of the harness contract names it; the daemon runs
/// [`limits_program`] for each runtime that has one ([`Harnesses::add_reader`]).
pub trait AccountReader: Send {
    /// The runtime it reads, as its [`Harness::id`].
    fn id(&self) -> &'static str;

    /// The usage windows the runtime last reported for the account signed in
    /// on this machine, from its own files or its own server, with `state`,
    /// the folder temet-work keeps its files in on this machine, and `now_ms`,
    /// the time of the read. `temet-work account-limits` runs this.
    fn limits(&self, state: &Path, now_ms: u64) -> Result<Vec<RawReading>, String>;

    /// What its status line command does when the runtime runs it with
    /// `input` on standard input: keeps the usage windows `input` gives in
    /// `state`, and runs the person's own status line command, whose output and
    /// exit code it gives back. `temet-work statusline` runs this. `None`, the
    /// default, for a runtime that runs no status line of temet-work's.
    fn status_line(&self, _input: &[u8], _state: &Path, _now_ms: u64) -> Option<StatusLine> {
        None
    }
}

/// What a person's own status line command gave ([`AccountReader::status_line`]): its
/// standard output and its exit code, passed on as they are.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusLine {
    /// What it wrote to standard output.
    pub output: Vec<u8>,
    /// Its exit code.
    pub code: i32,
}

/// The command line's hidden command that prints an account's usage windows
/// for a harness, `temet-work account-limits RUNTIME`, one JSON line each, with
/// `CLAUDE_CONFIG_DIR` from the daemon's environment when it is set, as each
/// agent gets it, so the reader looks where the agents write.
pub fn limits_program(runtime: &str) -> Program {
    Program {
        argv: vec!["temet-work".into(), "account-limits".into(), runtime.into()],
        env: passed_on_env()
            .into_iter()
            .filter(|(k, _)| k == "CLAUDE_CONFIG_DIR")
            .collect(),
    }
}

/// The first 16 hex digits of the SHA-256 of `text`: how a login is recorded
/// with a usage reading ([`RawReading::identity`]), never the login itself.
pub fn short_digest(text: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A harness whose answers come from another process, such as a runtime from
/// outside the repository that a bridge speaks to: asking it waits on that
/// process, so the part asks for its programs away from the daemon's loop
/// ([`Harnesses::add_blocking`]), and only [`Harness::id`], [`Harness::takes`]
/// and [`Harness::takes_session_id`] are read on the loop.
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
    fn corpus(&self, ask: &temet_work_core::corpus::Ask) -> temet_work_core::corpus::Spec {
        self.0.corpus(ask)
    }
    fn usage(&self, session: &Session) -> Option<Reading> {
        self.0.usage(session)
    }
    fn usage_program(&self, session: &Session) -> Option<Program> {
        self.0.usage_program(session)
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

/// The command line's hidden command that says whether a session can be
/// resumed in a folder, `temet-work has-session RUNTIME FOLDER ID`, with
/// `CLAUDE_CONFIG_DIR` from the daemon's environment when it is set, as each
/// agent gets it, so it looks where the agent writes. It exits 0 when it can,
/// and 1 with the reason otherwise. A harness that resumes sessions returns
/// this from [`Harness::has_session_program`].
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

/// The command line's hidden command that prints the latest reading of an
/// agent's session for a harness, `temet-work agent-usage RUNTIME` with the
/// session's folder, start, task digest and id as they are known, and
/// `CLAUDE_CONFIG_DIR` from the daemon's environment when it is set, as each
/// agent gets it, so the reader looks where the agent writes. A harness whose
/// [`Harness::usage`] reads something returns this from
/// [`Harness::usage_program`].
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

/// The command line's hidden command that marks a folder trusted for a harness,
/// `temet-work trust-folder RUNTIME PATH`, with `CLAUDE_CONFIG_DIR` from the
/// daemon's environment when it is set, as each agent gets it, so the folder is
/// trusted in the user files the agent reads. A harness whose
/// [`Harness::trust`] does something returns this from [`Harness::trust_program`].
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

/// The command line's hidden command that builds a variant's config folder,
/// `temet-work corpus-folder RUNTIME DEST`. It reads the variant's `pieces`
/// from [`VARIANT_VAR`], the `login` folder from [`CORPUS_BASE_VAR`] and the
/// `work` folder from [`CORPUS_WORK_VAR`].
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
/// set to the folder just built: the build itself never carries it, since it
/// reads the login folder from [`CORPUS_BASE_VAR`] only.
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

/// The command line's hidden command that checks an account's sign-in for a
/// harness, `temet-work signed-in RUNTIME`, with `var`, the runtime's
/// [`Harness::account_var`], set to the account's `folder`. It prints one
/// [`temet_work_core::launch::SignIn`] as JSON.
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
/// environment: a terminal gets its terminal service's environment, not the
/// daemon's. They are the proxy variables a capturing proxy needs and the code
/// host's sign-in, without which `gh` cannot read an issue or open a pull
/// request. `CLAUDE_CONFIG_DIR` goes too, so a session reads the same user files
/// the daemon marked its folder trusted in. Services use this one list, so a variable is added for every harness
/// at once.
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
    adapters: Vec<Box<dyn Harness>>,
    /// The readers of accounts' usage windows, by runtime.
    readers: Vec<Box<dyn AccountReader>>,
    /// The builders of variants' config folders, by runtime.
    corpora: Vec<Box<dyn Corpus>>,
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
    /// [`starting_key`]: a start offered again while its program is made
    /// starts nothing more, and the entry goes when the work comes back,
    /// whatever it brought.
    starting: std::collections::BTreeSet<String>,
}

/// Fresh session ids, as random version 4 UUIDs. 256 bits are read from the
/// system's random source once, when the part is made; each id is then made
/// from the SHA-256 of those bits and a count, so making one on the loop reads
/// no file.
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
        self.adapters.push(adapter);
    }

    /// Adds a runtime's reader of its accounts' usage windows. The root
    /// package calls this for each compiled-in service that has one.
    pub fn add_reader(&mut self, reader: Box<dyn AccountReader>) {
        self.readers.push(reader);
    }

    /// Adds a runtime's builder of variants' config folders. The root package
    /// calls this for each compiled-in service that has one.
    pub fn add_corpus(&mut self, corpus: Box<dyn Corpus>) {
        self.corpora.push(corpus);
    }

    /// The builder of the runtime `id`, when it has one.
    fn corpus(&self, id: &str) -> Option<&dyn Corpus> {
        self.corpora
            .iter()
            .find(|c| c.id() == id)
            .map(AsRef::as_ref)
    }

    /// The reader of the runtime `id`, or why there is none.
    fn reader(&self, id: &str) -> Result<&dyn AccountReader, String> {
        self.readers
            .iter()
            .find(|r| r.id() == id)
            .map(AsRef::as_ref)
            .ok_or_else(|| format!("{id} has no reader of an account's usage windows"))
    }

    /// Adds a harness whose answers come from another process: the part makes
    /// its agents' programs as work, away from the loop ([`Blocking`]). The
    /// root package calls this once per runtime extension.
    pub fn add_blocking(&mut self, adapter: std::sync::Arc<dyn Blocking>) {
        self.adapters
            .push(Box::new(Shared(std::sync::Arc::clone(&adapter))));
        self.blocking.push(adapter);
    }

    /// Marks `folder` trusted for the harness `id`, in its user files under the
    /// home this part was given, else the runtime's own ([`Harness::home`]).
    /// `temet-work trust-folder` runs this on the machine a folder is on, as
    /// the program each start runs first.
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
    /// session whose work folder is `work_folder`. `temet-work corpus-folder`
    /// runs this on the session's machine, as the first program of its start.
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

    /// The usage windows the harness `id` last reported for the account signed
    /// in on this machine ([`AccountReader::limits`]). `temet-work
    /// account-limits` runs this on the account's machine.
    pub fn limits(&self, id: &str, state: &Path, now_ms: u64) -> Result<Vec<RawReading>, String> {
        self.reader(id)?.limits(state, now_ms)
    }

    /// What the harness `id`'s status line command gives for `input`
    /// ([`AccountReader::status_line`]): an error for a runtime that runs
    /// none. `temet-work statusline` runs this.
    pub fn status_line(
        &self,
        id: &str,
        input: &[u8],
        state: &Path,
        now_ms: u64,
    ) -> Result<StatusLine, String> {
        self.reader(id)?
            .status_line(input, state, now_ms)
            .ok_or_else(|| format!("{id} runs no status line of temet-work's"))
    }

    /// The program the runtime `id` starts for `brief`, as an agent's start
    /// would run it, with no session id given: `temet-work check` prints it for
    /// each agent, starting nothing. An id this build lacks is refused, naming
    /// the ids it has.
    pub fn program(&self, id: &str, brief: &Brief) -> Result<Program, String> {
        Ok(self.runtime(id)?.program(brief))
    }

    /// The programs the runtime `id`'s sandbox needs on a machine whose system
    /// is `os` ([`Harness::sandbox_programs`]); none when this build lacks it.
    pub fn sandbox_programs(&self, id: &str, os: &str) -> Vec<String> {
        self.runtime(id)
            .map(|r| r.sandbox_programs(os))
            .unwrap_or_default()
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
    /// started under, in that runtime's variable in `program`
    /// ([`Harness::account_var`]). An agent on the daemon's own sign-in, and a
    /// runtime that takes no account, leave the program as it is.
    fn under_account(&self, id: &str, account: Option<&AgentAccount>, program: &mut Program) {
        if let Ok(runtime) = self.runtime(id) {
            put_account(runtime, account, program);
        }
    }

    /// Answers a corpus read: the runtime's own rules ([`Harness::corpus`])
    /// turned into the read of each half, or into a half that says why it was
    /// not read. A runtime this build lacks, and one that loads nothing the
    /// daemon knows of, give nothing. It starts no agent and does no I/O.
    fn read_corpus(&self, ask: &temet_work_core::corpus::Ask) -> Outcome {
        use temet_work_core::Event;
        use temet_work_core::corpus::{Half, Side};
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

    /// The harness `launch` runs: the runtime its brief names (the loop chose
    /// it: the issue's own, else its group's agent for the role), else this
    /// build's default. A runtime this build lacks is refused, naming the ones
    /// it has.
    fn pick(&self, launch: &temet_work_core::launch::Launch) -> Result<&dyn Harness, String> {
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
/// the readers' folder `dir`, then runs `then`, the program that trusts the
/// folder, when the harness has one, with that program's environment. A folder
/// already there is left as it is, since the readers of one project share it.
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

fn list(ids: &[&str]) -> String {
    if ids.is_empty() {
        "none".into()
    } else {
        ids.join(", ")
    }
}

impl Part for Harnesses {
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

    /// The program that reads each account's usage windows on its machine: for
    /// each runtime and machine with a live agent, when the runtime has a
    /// reader. An agent from a log older than runtimes, and one whose runtime
    /// this build lacks, give none.
    fn account_programs(&self, world: &World) -> BTreeMap<Account, Program> {
        world
            .agents
            .values()
            .filter(|a| a.state != AgentState::Ended)
            .filter_map(|a| {
                let id = a.runtime.as_deref()?;
                self.readers.iter().find(|r| r.id() == id)?;
                let account = world.account_of(a)?;
                let mut program = limits_program(id);
                self.under_account(id, a.account.as_ref(), &mut program);
                Some((account, program))
            })
            .collect()
    }

    /// The program that checks each declared account's sign-in on its
    /// machine, for an account whose runtime takes accounts
    /// ([`Harness::account_var`]): `temet-work signed-in RUNTIME` with the
    /// account's folder in the runtime's variable.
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

    /// The program that reads each live agent's session on its machine, from
    /// the runtime it was started with, when that runtime has a reader, in the
    /// folder of the account it started under. An ended agent, an agent from a
    /// log older than runtimes, and one whose runtime this build lacks or has
    /// no reader get none.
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
                    session_id: a.session_id.clone(),
                };
                let mut program = runtime.usage_program(&session)?;
                self.under_account(id, a.account.as_ref(), &mut program);
                Some((a.id.clone(), program))
            })
            .collect()
    }

    /// Turns the loop's decision to start an agent into a program to run, with
    /// the runtime the loop chose for it ([`Brief::runtime`]), else this build's
    /// default.
    fn carry_out(&mut self, effect: &Effect, world: &World, _now_ms: u64) -> Outcome {
        if let Effect::ReadCorpus { ask } = effect {
            return self.read_corpus(ask);
        }
        let (group, role, issue, folder) = match effect {
            Effect::StartAgent {
                group,
                role,
                issue,
                folder,
            } => (group.clone(), *role, Some(issue), folder.as_ref()),
            // A review with no reviewer running starts one; a running one is
            // told of the next round elsewhere.
            Effect::StartReview { issue, .. } if world.running(issue, Role::Reviewer).is_none() => {
                // The group that reviews the issue's project and milestone, which
                // need not be the group that holds it (decision 127).
                let Some(group) = world
                    .issues
                    .get(issue)
                    .and_then(|i| world.stage_group(i, temet_work_core::model::Step::Review))
                else {
                    return Outcome::Failed(format!("{issue} has no group to review it"));
                };
                (group, Role::Reviewer, Some(issue), None)
            }
            Effect::Investigate { group } => (group.clone(), Role::Investigator, None, None),
            _ => return Outcome::NotMine,
        };
        let launch = match issue {
            Some(issue) => world.launch(&group, role, issue, folder),
            None => world.launch_investigator(&group),
        };
        let Some(launch) = launch else {
            return Outcome::Failed(match issue {
                Some(issue) => {
                    format!("cannot start a {} on {issue}: it is not known", role.name())
                }
                None => {
                    format!("cannot start an investigator for {group}: it runs no investigation")
                }
            });
        };
        let runtime = match self.pick(&launch) {
            Ok(r) => r,
            Err(e) => return Outcome::Failed(e),
        };
        if let Some(why) = corpus_refused(runtime, self.corpus(runtime.id()).is_some(), &launch) {
            return Outcome::Failed(why);
        }
        let takes_id = runtime.takes_session_id();
        let id = runtime.id();
        // A runtime from another process makes the program away from the loop;
        // a start offered again while it does starts nothing more.
        let away = self.blocking.iter().find(|b| b.id() == id).cloned();
        let key = starting_key(&launch);
        if away.is_some() && self.starting.contains(&key) {
            return Outcome::done();
        }
        let mut launch = launch;
        if takes_id {
            launch.brief.session_id = self.ids.next();
        }
        // The reader of a runtime that cannot be given a session id finds the
        // session by its first prompt, so the task's digest is kept while the
        // agent runs.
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
        let program = runtime.program(&launch.brief);
        Outcome::Done {
            events: Vec::new(),
            effects: vec![run(runtime.as_ref(), self.corpus(id), program, launch)],
        }
    }

    /// Takes back a program made away from the loop: the start is no longer in
    /// flight, whatever the work brought, and what it made is run.
    fn settled(&mut self, note: Note, _world: &World, _now_ms: u64) -> Outcome {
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
    key: String,
    /// The run, or why there is none.
    made: Result<Effect, String>,
}

/// The start a launch is: its issue's role, or its group's investigator.
fn starting_key(launch: &temet_work_core::launch::Launch) -> String {
    match &launch.brief.issue {
        Some(issue) => format!("{issue} {}", launch.brief.role.name()),
        None => format!("{} {}", launch.group, launch.brief.role.name()),
    }
}

/// The agent a launch starts, in words: `watch#12's author`.
fn starting_what(launch: &temet_work_core::launch::Launch) -> String {
    match &launch.brief.issue {
        Some(issue) => format!("{issue}'s {}", launch.brief.role.name()),
        None => format!("{}'s {}", launch.group, launch.brief.role.name()),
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
    mut program: Program,
    launch: Launch,
) -> Effect {
    let account = launch.account.as_ref();
    put_account(runtime, account, &mut program);
    // A session that runs a variant with config or work pieces starts with a
    // config folder of its own, which the first program builds. It takes the
    // place of the login folder in the start, resume and trust programs; the
    // login folder, which holds the sign-in, the transcripts and the readings,
    // stays where every other reader looks.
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
    // An agent that holds no work folder, a reader, runs in its readers'
    // folder, which is made before it starts. An author's work folder is a
    // checkout that is already there, and is never made. Making and trusting
    // a folder is file work, so none of it happens on the loop: the runner
    // runs a program first, on the folder's machine, this one or another, and
    // starts the agent when that has finished.
    let readers = launch.folder.is_none();
    let before = match &launch.brief.folder {
        Some(dir) => {
            // A folder is trusted in the user files the agent reads: its
            // account's, else the daemon's own, which a runtime that trusts
            // only accounts' folders leaves alone.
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
            if readers {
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
        let mut run = resume_run(runtime, &launch.brief, r);
        if let ResumeRun::Try { check, program, .. } = &mut run {
            put_account(runtime, account, check);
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
/// cannot. A reader's folder and an author's work folder are both known; an
/// agent with no folder at all has no session file to look for.
fn resume_run(runtime: &dyn Harness, brief: &Brief, resume: &Resume) -> ResumeRun {
    let skipped = |why: String| ResumeRun::Skipped {
        from: resume.from.clone(),
        why,
    };
    let Some(folder) = &brief.folder else {
        return skipped(format!("{} ran in no folder", resume.from));
    };
    match (
        runtime.resume_program(brief, resume),
        runtime.has_session_program(folder, &resume.session_id),
    ) {
        (Some(program), Some(check)) => ResumeRun::Try {
            from: resume.from.clone(),
            session_id: resume.session_id.clone(),
            check,
            program,
        },
        _ => skipped(format!("{} resumes no session", runtime.id())),
    }
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn turns_a_start_into_a_program_to_run() {
        use temet_work_core::Event;
        use temet_work_core::ids::{GroupId, IssueId};
        use temet_work_core::model::Role;
        let mut world = World::default();
        world.apply(&Event::IssueSynced {
            issue: IssueId::new("ankh", "1"),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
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
            Some(usage_program(Harness::id(self), session))
        }
    }

    impl AccountReader for Reads {
        fn id(&self) -> &'static str {
            "reads"
        }
        fn limits(&self, _state: &Path, _now_ms: u64) -> Result<Vec<RawReading>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn each_account_with_a_live_agent_of_a_runtime_with_a_reader_gets_its_reader() {
        use temet_work_core::Event;
        use temet_work_core::ids::{AgentId, GroupId, MachineId};
        let mut world = world_with_issue();
        let mut part = Harnesses::default();
        part.add(Box::new(Reads));
        part.add_reader(Box::new(Reads));
        part.add(Box::new(FakeHarness));
        let started = |agent: &str, runtime: &str, machine: &str| Event::AgentStarted {
            agent: AgentId::new(agent),
            group: GroupId::new("watch"),
            role: Role::Refiner,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new(machine),
            folder: None,
            secret_digest: None,
            runtime: Some(runtime.into()),
            model: None,
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        };
        world.apply(&started("refiner-1", "reads", "lancre"));
        world.apply(&started("refiner-2", "reads", "lancre"));
        world.apply(&started("refiner-3", "reads", "local"));
        world.apply(&started("refiner-4", "fake", "local"));
        world.apply(&started("refiner-5", "reads", "uberwald"));
        world.apply(&Event::AgentChanged {
            agent: AgentId::new("refiner-5"),
            state: AgentState::Ended,
            lost: false,
        });
        let programs = part.account_programs(&world);
        let accounts: Vec<String> = programs.keys().map(ToString::to_string).collect();
        assert_eq!(
            accounts,
            ["reads on lancre", "reads on local"],
            "one per account; the fake runtime has no reader, and uberwald's agent has ended"
        );
        assert_eq!(
            programs.values().next().map(|p| p.argv.clone()),
            Some(vec![
                "temet-work".to_string(),
                "account-limits".into(),
                "reads".into()
            ])
        );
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
        // A runtime that takes none is given none.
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
                secret_digest: None,
                runtime: Some(runtime.into()),
                model: None,
                session_id,
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
            };
        world.apply_at(
            1_795_000_000_000,
            &started(&vimes.agent.0, "reads", vimes.brief.session_id.clone()),
        );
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
        // After a restart the part holds no task, and the reader goes without.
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
        // Its issue waited on it when it was lost; how the loop gets there is
        // the core's to test.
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
        let world = lost_author();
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
                issue: IssueId::new("ankh", key),
                title: format!("issue {key}"),
                milestone: None,
                depends_on: vec![],
                order: 1,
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
        // Reviewers of ankh#1 run the other one; its authors and ankh#2 do not.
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
        // The group's agent names other for reviewers.
        let (runtime, program) = run_of(&mut part, &world, &start(Role::Reviewer, "1"));
        assert_eq!(
            (runtime.as_str(), program.argv[0].as_str()),
            ("other", "other-agent")
        );
        // Its authors have no agent, so they run the build's default.
        let (runtime, _) = run_of(&mut part, &world, &start(Role::Author, "1"));
        assert_eq!(runtime, "fake");
        // A runtime setting no longer read is left alone: only the launch names it.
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
        // No folder: nothing to trust.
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
        // A runtime with no folder to trust runs nothing before its agent.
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
        // Deciding makes and trusts nothing: no folder, no call to the harness.
        assert!(!readers.exists(), "no folder is made on the loop");
        assert!(
            seen.lock().expect("lock").is_empty(),
            "nothing is trusted on the loop"
        );
        // Run as the runner runs it: the folder is made, empty, and then trusted.
        assert!(runs(before));
        assert_eq!(std::fs::read_dir(&dir).map(Iterator::count).ok(), Some(0));
        // The project's next reader shares it: running it again does not empty it.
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
        // Run as the runner runs it there: it makes the folder, then trusts it.
        assert!(runs(before));
        assert!(dir.is_dir());
        // With no program to trust it, the folder is made all the same.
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
            // It is only trusted, on its machine, by the program run first.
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
        // Another issue's start is its own.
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
    //! for that agent, and leaves an agent on the daemon's own sign-in as it
    //! was.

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
            issue: IssueId::new("ankh", "1"),
            title: "issue 1".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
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
