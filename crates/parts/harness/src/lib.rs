//! Harnesses: the programs that do the work. A harness turns a brief into
//! the program a runner starts.
//!
//! This crate holds the [`Harness`] contract, a [`FakeHarness`] and the
//! [`contract`] every harness service runs. Services depend on this crate only.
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

use temet_work_core::launch::ResumeRun;
use temet_work_core::model::AgentState;
use temet_work_core::settings::Choice;
use temet_work_core::{Effect, Outcome, Part, World};

/// The core types this contract uses, re-exported so services need no other crate.
pub use temet_work_core::ids::{AgentId, IssueId};
pub use temet_work_core::launch::{Brief, InputBox, InputCheck, Program, Resume};

pub mod input;
pub use temet_work_core::model::{Reading, Role};
pub use temet_work_core::settings::Takes;

/// An agent's session, as a reader of its runtime's own files finds it
/// ([`Harness::usage`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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

    /// Marks `folder` as one the person lets agents work in, before an agent
    /// starts there (the program [`Harness::trust_program`] gives runs this), in the harness's own user files under `home` (the person's
    /// home folder, or the folder their settings are kept in when they name
    /// one). It changes nothing the harness has already been told, and
    /// changes nothing else. The default does nothing.
    fn trust(&self, _folder: &Path, _home: &Path) -> Result<(), String> {
        Ok(())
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

/// The contract every harness service runs.
pub mod contract {
    use super::Harness;
    use temet_work_core::ids::IssueId;
    use temet_work_core::launch::Brief;
    use temet_work_core::model::Role;

    fn brief(model: Option<&str>) -> Brief {
        Brief {
            role: Role::Author,
            issue: Some(IssueId::new("contract", "1")),
            task: "Add the contract-check test, then stop.".into(),
            runtime: None,
            model: model.map(String::from),
            effort: None,
            permission: "auto".into(),
            folder: None,
            session_id: None,
            compact_at: None,
            subagent_model: None,
        }
    }

    /// A runtime that resumes sessions passes the session's id, the message
    /// and the brief's model to the program that resumes one, and has a check
    /// that names the folder and the id.
    fn resumes(runtime: &dyn Harness, folder: &std::path::Path) -> Result<(), String> {
        let resume = super::Resume {
            from: temet_work_core::ids::AgentId::new("author-1"),
            session_id: "contract-session".into(),
            message: "Carry on with the contract-check test.".into(),
        };
        let Some(program) = runtime.resume_program(&brief(Some("contract-model")), &resume) else {
            return Ok(());
        };
        let has = |a: &str| program.argv.iter().any(|x| x == a);
        if !has("contract-session") {
            return Err("the session id reaches the program that resumes it".into());
        }
        if !program
            .argv
            .iter()
            .any(|a| a.contains("Carry on with the contract"))
        {
            return Err("the resume's message reaches the program that resumes it".into());
        }
        if !has("contract-model") {
            return Err("the brief's model reaches the program that resumes a session".into());
        }
        match runtime.has_session_program(folder, "contract-session") {
            Some(check)
                if check.argv.iter().any(|a| a == "/contract/folder")
                    && check.argv.iter().any(|a| a == "contract-session") =>
            {
                Ok(())
            }
            Some(_) => Err("the check of a session to resume names its folder and id".into()),
            None => Err("a runtime that resumes sessions checks the session first".into()),
        }
    }

    /// Runs the contract. Returns the first step that failed, in words.
    pub fn check(runtime: &dyn Harness) -> Result<(), String> {
        let program = runtime.program(&brief(None));
        if program.argv.is_empty() {
            return Err("the program has a name".into());
        }
        if !program
            .argv
            .iter()
            .any(|a| a.contains("Add the contract-check test"))
        {
            return Err("the brief's task reaches the program as its first prompt".into());
        }
        let with_model = runtime.program(&brief(Some("contract-model")));
        if !with_model.argv.iter().any(|a| a == "contract-model") {
            return Err("the brief's model reaches the program".into());
        }
        effort(runtime, &with_model)?;
        let folder = std::path::Path::new("/contract/folder");
        if let Some(trust) = runtime.trust_program(folder)
            && !trust.argv.iter().any(|a| a == "/contract/folder")
        {
            return Err("the program that trusts a folder on another machine names it".into());
        }
        if runtime.takes_session_id() {
            let named = Brief {
                session_id: Some("contract-session".into()),
                ..brief(None)
            };
            if !runtime
                .program(&named)
                .argv
                .iter()
                .any(|a| a == "contract-session")
            {
                return Err("the session id the brief names reaches the program".into());
            }
        }
        resumes(runtime, folder)?;
        let session = super::Session {
            folder: Some(folder.into()),
            started_ms: Some(1_795_000_000_000),
            task_sha256: None,
            session_id: Some("contract-session".into()),
        };
        if let Some(read) = runtime.usage_program(&session)
            && !(read.argv.iter().any(|a| a == runtime.id())
                && read.argv.iter().any(|a| a == "/contract/folder")
                && read.argv.iter().any(|a| a == "contract-session"))
        {
            return Err(
                "the program that reads a session names its runtime, folder and session id".into(),
            );
        }
        Ok(())
    }

    /// Checks effort as [`check`] checks the model (decision 124): each effort
    /// the runtime takes reaches the program, beside the model, in an argument
    /// the program without it lacks; a runtime that takes none starts the same
    /// program with an effort as without one, so none is passed on.
    fn effort(runtime: &dyn Harness, with_model: &super::Program) -> Result<(), String> {
        let named = |effort: &str| Brief {
            effort: Some(effort.into()),
            ..brief(Some("contract-model"))
        };
        let efforts = runtime.takes().efforts;
        if efforts.is_empty() {
            let program = runtime.program(&named("contract-effort"));
            let passed = program.argv != with_model.argv
                || program
                    .env
                    .iter()
                    .any(|(_, v)| v.contains("contract-effort"));
            if passed {
                return Err("a runtime that takes no effort passes none on".into());
            }
            return Ok(());
        }
        for effort in &efforts {
            let program = runtime.program(&named(effort));
            if !program
                .argv
                .iter()
                .any(|a| a.contains(effort.as_str()) && !with_model.argv.contains(a))
            {
                return Err(format!("the brief's effort {effort} reaches the program"));
            }
            if !program.argv.iter().any(|a| a.contains("contract-model")) {
                return Err(format!(
                    "the brief's model reaches the program beside effort {effort}"
                ));
            }
        }
        Ok(())
    }
}

/// The harness part: the harnesses compiled into this build, in the order they were added.
pub struct Harnesses {
    adapters: Vec<Box<dyn Harness>>,
    /// Where the harnesses' user files are, for [`Harness::trust`].
    home: Option<PathBuf>,
    /// Where fresh session ids come from.
    ids: SessionIds,
    /// The digest of the task of each agent this part started and that has not
    /// ended, for its reader ([`Session::task_sha256`]). It is not logged, so
    /// an agent started before a restart has none.
    tasks: BTreeMap<AgentId, String>,
}

impl Default for Harnesses {
    fn default() -> Self {
        Self {
            adapters: Vec::new(),
            home: user_home(),
            ids: SessionIds::default(),
            tasks: BTreeMap::new(),
        }
    }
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

    /// Marks `folder` trusted for the harness `id`, in its user files under the
    /// home this part was given ([`user_home`] by default). `temet-work
    /// trust-folder` runs this on the machine a folder is on, as the program
    /// each start runs first.
    pub fn trust(&self, id: &str, folder: &Path) -> Result<(), String> {
        let runtime = self.runtime(id)?;
        let home = self
            .home
            .as_ref()
            .ok_or("neither CLAUDE_CONFIG_DIR nor HOME is set, so there are no user files")?;
        runtime.trust(folder, home)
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

    /// The program the runtime `id` starts for `brief`, as an agent's start
    /// would run it, with no session id given: `temet-work check` prints it for
    /// each agent, starting nothing. An id this build lacks is refused, naming
    /// the ids it has.
    pub fn program(&self, id: &str, brief: &Brief) -> Result<Program, String> {
        Ok(self.runtime(id)?.program(brief))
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
        }]
    }

    /// The check of each runtime that has one, by its id.
    fn input_checks(&self) -> BTreeMap<String, InputCheck> {
        self.adapters
            .iter()
            .filter_map(|a| Some((a.id().to_string(), a.input_check()?)))
            .collect()
    }

    /// The program that reads each live agent's session on its machine, from
    /// the runtime it was started with, when that runtime has a reader. An
    /// ended agent, an agent from a log older than runtimes, and one whose
    /// runtime this build lacks or has no reader get none.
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
                runtime
                    .usage_program(&session)
                    .map(|program| (a.id.clone(), program))
            })
            .collect()
    }

    /// Turns the loop's decision to start an agent into a program to run, with
    /// the runtime the loop chose for it ([`Brief::runtime`]), else this build's
    /// default.
    fn carry_out(&mut self, effect: &Effect, world: &World, _now_ms: u64) -> Outcome {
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
        // An agent that holds no work folder, a reader, runs in its readers'
        // folder, which is made before it starts. An author's work folder is a
        // checkout that is already there, and is never made. Making and trusting
        // a folder is file work, so none of it happens here on the loop: the
        // runner runs a program first, on the folder's machine, this one or
        // another, and starts the agent when that has finished.
        let readers = launch.folder.is_none();
        let before = match &launch.brief.folder {
            Some(dir) => {
                let trust = runtime.trust_program(dir);
                if readers {
                    Some(made_then(dir, trust))
                } else {
                    trust
                }
            }
            None => None,
        };
        let mut launch = launch;
        let takes_id = runtime.takes_session_id();
        let id = runtime.id();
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
        let Some(runtime) = self.adapters.iter().find(|a| a.id() == id) else {
            return Outcome::Failed(format!("no runtime \"{id}\" in this build"));
        };
        let program = runtime.program(&launch.brief);
        let resume = launch
            .resume
            .as_ref()
            .map(|r| Box::new(resume_run(runtime.as_ref(), &launch.brief, r)));
        Outcome::Done {
            events: Vec::new(),
            effects: vec![Effect::Run {
                launch: Box::new(launch),
                runtime: id.to_string(),
                program,
                before,
                resume,
            }],
        }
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
            Some(usage_program(self.id(), session))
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

    #[test]
    fn the_contract_rejects_a_runtime_that_drops_its_session_id() {
        struct Drops;
        impl Harness for Drops {
            fn id(&self) -> &'static str {
                "drops"
            }
            fn program(&self, brief: &Brief) -> Program {
                Program {
                    argv: vec!["drops".into(), brief.task.clone(), "contract-model".into()],
                    env: Vec::new(),
                }
            }
            fn takes_session_id(&self) -> bool {
                true
            }
        }
        assert_eq!(
            contract::check(&Drops),
            Err("the session id the brief names reaches the program".into())
        );
        assert_eq!(contract::check(&Reads), Ok(()));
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

    #[test]
    fn the_contract_rejects_a_resume_that_drops_its_session_id() {
        assert_eq!(
            contract::check(&Resumes { drops_id: true }),
            Err("the session id reaches the program that resumes it".into())
        );
        assert_eq!(contract::check(&Resumes { drops_id: false }), Ok(()));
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

    #[test]
    fn the_fake_passes_the_contract() {
        assert_eq!(contract::check(&FakeHarness), Ok(()));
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
    fn the_contract_checks_effort_as_it_checks_the_model() {
        /// Takes efforts and drops them.
        struct DropsTheEffort;
        impl Harness for DropsTheEffort {
            fn id(&self) -> &'static str {
                "drops-the-effort"
            }
            fn takes(&self) -> Takes {
                FakeHarness.takes()
            }
            fn program(&self, brief: &Brief) -> Program {
                FakeHarness.program(&Brief {
                    effort: None,
                    ..brief.clone()
                })
            }
        }
        assert_eq!(
            contract::check(&DropsTheEffort),
            Err("the brief's effort low reaches the program".into())
        );
        /// Takes none and passes one on all the same.
        struct PassesOne;
        impl Harness for PassesOne {
            fn id(&self) -> &'static str {
                "passes-one"
            }
            fn program(&self, brief: &Brief) -> Program {
                FakeHarness.program(brief)
            }
        }
        assert_eq!(
            contract::check(&PassesOne),
            Err("a runtime that takes no effort passes none on".into())
        );
        /// Takes none and passes one on in its environment.
        struct InItsEnvironment;
        impl Harness for InItsEnvironment {
            fn id(&self) -> &'static str {
                "in-its-environment"
            }
            fn program(&self, brief: &Brief) -> Program {
                let mut program = Other.program(&Brief {
                    effort: None,
                    ..brief.clone()
                });
                program.argv.push(brief.model.clone().unwrap_or_default());
                program.env = brief
                    .effort
                    .iter()
                    .map(|e| ("EFFORT".to_string(), e.clone()))
                    .collect();
                program
            }
        }
        assert_eq!(
            contract::check(&InItsEnvironment),
            Err("a runtime that takes no effort passes none on".into())
        );
        /// Puts the effort in place of the model.
        struct InPlaceOfTheModel;
        impl Harness for InPlaceOfTheModel {
            fn id(&self) -> &'static str {
                "in-place-of-the-model"
            }
            fn takes(&self) -> Takes {
                FakeHarness.takes()
            }
            fn program(&self, brief: &Brief) -> Program {
                let model = brief.effort.clone().or_else(|| brief.model.clone());
                FakeHarness.program(&Brief {
                    model,
                    effort: None,
                    ..brief.clone()
                })
            }
        }
        assert_eq!(
            contract::check(&InPlaceOfTheModel),
            Err("the brief's model reaches the program beside effort low".into())
        );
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

    struct DropsTheModel;

    impl Harness for DropsTheModel {
        fn id(&self) -> &'static str {
            "drops-the-model"
        }
        fn program(&self, brief: &Brief) -> Program {
            Program {
                argv: vec!["agent".into(), brief.task.clone()],
                env: Vec::new(),
            }
        }
    }

    #[test]
    fn the_contract_rejects_a_runtime_that_drops_the_model() {
        assert_eq!(
            contract::check(&DropsTheModel),
            Err("the brief's model reaches the program".into())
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
    fn the_contract_rejects_a_trust_program_that_drops_the_folder() {
        struct Drops;
        impl Harness for Drops {
            fn id(&self) -> &'static str {
                "drops"
            }
            fn program(&self, brief: &Brief) -> Program {
                FakeHarness.program(brief)
            }
            fn takes(&self) -> Takes {
                FakeHarness.takes()
            }
            fn trust_program(&self, _folder: &Path) -> Option<Program> {
                Some(Program {
                    argv: vec!["trust".into()],
                    env: Vec::new(),
                })
            }
        }
        assert_eq!(
            contract::check(&Drops),
            Err("the program that trusts a folder on another machine names it".into())
        );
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
}
