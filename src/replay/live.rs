//! `temet-work replay` from a shell: the live daemon as the source, sessions in labelled
//! terminals, and a `temet-workd` of the replay's own on a database of its own.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use temet_work_core::cases::{Case, CaseWhole};
use temet_work_core::ids::{IssueId, MachineId, ProjectId};
use temet_work_core::model::IssueStep;
use temet_work_core::replay::{AskedBy, ControlSpec, ReplayStage, Variant};
use temet_work_core::{Command, Reply, Request};

use super::{Launch, Opts, ReplayDaemon, Session, Sessions, Source, Spawner, State, machine_file};

/// Sends `command` as a person's, with `token`, to the daemon at `socket`.
fn send_to(socket: &Path, token: Option<&str>, command: Command) -> Result<Reply, String> {
    let transport = crate::socket::transport_for(None, socket.to_path_buf())?;
    crate::socket::send_request(
        transport.as_ref(),
        &Request {
            by: None,
            secret: None,
            person: token.map(String::from),
            relayed: false,
            command,
        },
    )
}

/// The live daemon, read with the person token.
pub struct LiveSource {
    /// The live daemon's socket.
    pub socket: PathBuf,
    /// The person token; none when this shell has none.
    pub token: Option<String>,
}

impl LiveSource {
    fn ask(&self, command: Command) -> Result<Reply, String> {
        match send_to(&self.socket, self.token.as_deref(), command)? {
            Reply::Refused { why } => Err(why),
            reply => Ok(reply),
        }
    }
}

impl Source for LiveSource {
    fn cases(&mut self, project: &ProjectId, holdout: bool) -> Result<Vec<Case>, String> {
        match self.ask(Command::Cases {
            project: project.clone(),
            holdout,
            case: None,
            json: true,
        })? {
            Reply::Done { text } => {
                serde_json::from_str(&text).map_err(|e| format!("the cases did not read: {e}"))
            }
            other => Err(format!("the cases came back as {other:?}")),
        }
    }

    fn case(&mut self, project: &ProjectId, key: &str, holdout: bool) -> Result<CaseWhole, String> {
        match self.ask(Command::Cases {
            project: project.clone(),
            holdout,
            case: Some(key.into()),
            json: true,
        })? {
            Reply::Done { text } => {
                serde_json::from_str(&text).map_err(|e| format!("case {key} did not read: {e}"))
            }
            other => Err(format!("case {key} came back as {other:?}")),
        }
    }

    fn steps(&mut self, project: &ProjectId) -> Result<Vec<IssueStep>, String> {
        match self.ask(Command::Steps {
            issue: None,
            project: Some(project.clone()),
            open: false,
        })? {
            Reply::Steps { steps } => Ok(steps),
            other => Err(format!("the steps came back as {other:?}")),
        }
    }

    fn text(&mut self, project: &ProjectId, key: &str) -> Result<Option<String>, String> {
        match self.ask(Command::Text {
            project: project.clone(),
            key: key.into(),
        })? {
            Reply::Text { text, .. } => Ok(text),
            other => Err(format!("text {key} came back as {other:?}")),
        }
    }
}

/// Sessions started by their harness in a runner's labelled terminals.
pub struct LiveSessions {
    /// The runner.
    pub runner: Arc<dyn runner::Runner>,
    /// The runtimes.
    pub harnesses: harness::Harnesses,
    /// The file each started terminal's id is added to, for a later sweep.
    pub terminals: PathBuf,
    /// This replay's pid, as a label.
    pub replay: u32,
    /// Starts the cost reads.
    pub spawner: Arc<dyn Spawner>,
}

struct LiveSession {
    runner: Arc<dyn runner::Runner>,
    terminal: runner::TerminalId,
    status: runner::Status,
    cost: Option<Program>,
    read_at: Option<Instant>,
    last_cost: Option<u64>,
    last_requests: (u64, u64),
    spawner: Arc<dyn Spawner>,
}

type Program = temet_work_core::launch::Program;

impl Sessions for LiveSessions {
    fn start(&mut self, launch: &Launch) -> Result<Box<dyn Session>, String> {
        let runtime = launch.setup.runtime.as_str();
        if !self.harnesses.reports_cost(runtime) {
            return Err(format!(
                "{runtime} gives no running cost, so a replay cannot keep it within its budget"
            ));
        }
        let run = launch
            .folder
            .parent()
            .ok_or("the work folder has no run folder")?;
        let config = run.join("config");
        let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
        let account = self.harnesses.account_var_of(runtime);
        let base = harness::corpus::Base {
            folder: account
                .as_ref()
                .and_then(std::env::var_os)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            home: PathBuf::from(home),
        };
        let mut pieces = launch.pieces.clone();
        if let Some(recorded) = &launch.recorded {
            let env: Vec<(String, String)> = account
                .iter()
                .zip(base.folder.iter())
                .map(|(var, f)| (var.clone(), f.to_string_lossy().into_owned()))
                .collect();
            let spec = self.harnesses.corpus_spec(
                runtime,
                &harness::Ask {
                    subject: harness::Subject::Step {
                        issue: IssueId::new(super::PROJECT, &launch.case),
                        step: 0,
                    },
                    project: ProjectId::new(super::PROJECT),
                    runtime: runtime.into(),
                    machine: MachineId::new("local"),
                    env,
                    folder: None,
                    base: None,
                },
            )?;
            let login = match spec.dir {
                Some(harness::Dir::Path(p)) => Some(PathBuf::from(p)),
                Some(harness::Dir::Home(h)) => Some(base.home.join(h)),
                None => None,
            };
            if let Some(login) = login {
                let mut keep = recorded.clone();
                keep.extend(
                    launch
                        .pieces
                        .iter()
                        .filter(|p| p.place == temet_work_core::variants::Place::Config)
                        .map(|p| p.path.clone()),
                );
                pieces.extend(unrecorded(&login, &spec.config, &keep));
            }
        }
        self.harnesses
            .build_variant(runtime, &config, &base, &pieces, Some(&launch.folder))?;
        crate::harnesses()
            .with_home(&config)
            .trust(runtime, &launch.folder)?;
        let session_id = crate::cli::fresh_id()?;
        let brief = temet_work_core::launch::Brief {
            role: launch.stage.role(),
            issue: None,
            task: launch.task.clone(),
            runtime: Some(runtime.into()),
            model: Some(launch.setup.model.clone()),
            effort: launch.setup.effort.clone(),
            permission: match temet_work_core::settings::builtin("permission") {
                Some(temet_work_core::settings::Value::Text(p)) => p,
                _ => "auto".into(),
            },
            folder: Some(launch.folder.clone()),
            session_id: Some(session_id.clone()),
            compact_at: None,
            subagent_model: None,
        };
        let mut program = match &launch.setup.agent {
            Some(agent) => self.harnesses.program_as(runtime, &brief, agent)?,
            None => self.harnesses.program(runtime, &brief)?,
        };
        program.env.extend(launch.env.iter().cloned());
        if let Some(var) = &account {
            program
                .env
                .push((var.clone(), config.to_string_lossy().into_owned()));
        }
        if let Ok(me) = std::env::current_exe() {
            program
                .env
                .push(("TEMET_WORK_BIN".into(), me.to_string_lossy().into_owned()));
        }
        let labels = BTreeMap::from([
            ("owner".to_string(), "temet-work".to_string()),
            ("program".to_string(), runtime.to_string()),
            ("replay".to_string(), self.replay.to_string()),
            ("case".to_string(), launch.case.clone()),
            ("arm".to_string(), launch.arm.word().to_string()),
        ]);
        let _ = self.runner.follow();
        let terminal = self
            .runner
            .start(&runner::Start {
                program,
                cwd: launch.folder.clone(),
                labels,
                machine: None,
            })
            .map_err(|e| e.to_string())?;
        append_line(&self.terminals, &terminal.0);
        let mut cost = harness::usage_program(
            runtime,
            &harness::Session {
                folder: Some(launch.folder.clone()),
                started_ms: Some(crate::daemon::now_ms()),
                task_sha256: Some(harness::task_sha256(&launch.task)),
                session_id: Some(session_id),
            },
        );
        if let Some(var) = &account {
            cost.env
                .push((var.clone(), config.to_string_lossy().into_owned()));
        }
        Ok(Box::new(LiveSession {
            runner: self.runner.clone(),
            terminal,
            status: runner::Status::Working,
            cost: Some(cost),
            read_at: None,
            last_cost: None,
            last_requests: (0, 0),
            spawner: self.spawner.clone(),
        }))
    }
}

impl Session for LiveSession {
    fn state(&mut self) -> State {
        let feed = self.runner.feed();
        for u in feed.updates() {
            if u.terminal == self.terminal {
                self.status = u.status;
            }
        }
        match self.status {
            runner::Status::Between | runner::Status::Error { .. } => State::Idle,
            runner::Status::Gone | runner::Status::Lost => State::Ended,
            runner::Status::Working | runner::Status::Blocked { .. } | runner::Status::Unknown => {
                State::Working
            }
        }
    }

    fn cost_cents(&mut self) -> Option<u64> {
        if self
            .read_at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(10))
        {
            return self.last_cost;
        }
        self.read_at = Some(Instant::now());
        let program = self.cost.as_ref()?;
        let me = std::env::current_exe().ok()?;
        let mut cmd = std::process::Command::new(me);
        cmd.args(program.argv.iter().skip(1))
            .envs(program.env.iter().cloned())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let out = self.spawner.spawn(&mut cmd).ok()?.wait_with_output().ok()?;
        let reading: temet_work_core::model::Reading = serde_json::from_slice(&out.stdout).ok()?;
        if reading.cost_cents.is_some() {
            self.last_cost = reading.cost_cents;
        }
        if reading.requests > 0 {
            self.last_requests = (reading.requests, reading.full_requests);
        }
        self.last_cost
    }

    fn requests(&self) -> (u64, u64) {
        self.last_requests
    }

    fn stop(&mut self) -> Result<(), String> {
        self.runner.stop(&self.terminal).map_err(|e| e.to_string())
    }
}

/// A withhold of each instruction file `rules` take in the login folder `login` whose
/// path is not in `keep`: the session then loads only its original step's files.
pub fn unrecorded(
    login: &Path,
    rules: &[harness::Rule],
    keep: &[String],
) -> Vec<temet_work_core::variants::Piece> {
    use temet_work_core::variants::{Do, Piece, Place};
    let mut found = std::collections::BTreeSet::new();
    for rule in rules {
        let mut todo = vec![login.join(&rule.dir)];
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let Ok(rel) = path.strip_prefix(login) else {
                    continue;
                };
                let rel = rel.to_string_lossy().replace('\\', "/");
                let kind = entry.file_type();
                if kind.as_ref().is_ok_and(std::fs::FileType::is_dir) {
                    if rule.deep {
                        todo.push(path);
                    }
                } else if rule.matches(&rel) {
                    found.insert(rel);
                }
            }
        }
    }
    found
        .into_iter()
        .filter(|path| !keep.contains(path))
        .map(|path| Piece {
            place: Place::Config,
            path,
            action: Do::Withhold,
            text: None,
        })
        .collect()
}

fn append_line(file: &Path, line: &str) {
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Stops a terminal by its id.
pub type StopTerminal = Box<dyn Fn(&str) -> Result<(), String> + Send>;

/// The project the replay's daemon holds, as `issues.json` of the local service.
#[derive(serde::Serialize)]
struct LocalIssue<'a> {
    key: &'a str,
    title: &'a str,
    text: &'a str,
}

/// A `temet-workd` of the replay's own, on a database of its own, its scratch folder
/// under `replays/<pid>-<ms>`.
pub struct Spawned {
    /// The scratch folder.
    pub scratch: PathBuf,
    /// The database server's address.
    pub server: String,
    /// This machine's name, as the database names keep it.
    pub host: String,
    /// A template to copy the database from, for tests; none migrates it.
    pub template: Option<String>,
    /// Starts the daemon and git.
    pub spawner: Arc<dyn Spawner>,
    /// Stops a swept replay's terminal, by id.
    pub stop_terminal: StopTerminal,
    /// The daemon's own program.
    pub workd: PathBuf,
    /// How long its start waits for it to hold the case issues.
    pub wait: Duration,
    runtime: Option<tokio::runtime::Runtime>,
    hold: Option<postgres::replay::Hold>,
    database: Option<String>,
    child: Option<std::process::Child>,
    token: Option<String>,
    /// The cleanup steps that failed before the replay's own stop.
    pub swept: Vec<String>,
}

impl Spawned {
    /// A replay daemon whose scratch folder is under `state`, on the server `server`.
    pub fn new(
        state: &Path,
        server: String,
        host: String,
        spawner: Arc<dyn Spawner>,
        stop_terminal: StopTerminal,
        workd: PathBuf,
    ) -> Self {
        let scratch = state.join("replays").join(format!(
            "{}-{}",
            std::process::id(),
            crate::daemon::now_ms()
        ));
        Self {
            scratch,
            server,
            host,
            template: None,
            spawner,
            stop_terminal,
            workd,
            wait: Duration::from_secs(30),
            runtime: None,
            hold: None,
            database: None,
            child: None,
            token: None,
            swept: Vec::new(),
        }
    }

    /// The person token of its daemon, once started.
    pub fn token(&self) -> Option<String> {
        self.token.clone()
    }

    /// Its socket: in `$XDG_RUNTIME_DIR/temet-work`, named for the replay, where a
    /// socket's path stays short; in the scratch folder when that is unset.
    fn socket_path(&self) -> PathBuf {
        let name = format!(
            "replay-{}.sock",
            self.scratch
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        match std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir).join("temet-work").join(name),
            None => self.scratch.join(name),
        }
    }

    fn rt(&mut self) -> Result<&tokio::runtime::Runtime, String> {
        if self.runtime.is_none() {
            self.runtime = Some(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| format!("a runtime for the database: {e}"))?,
            );
        }
        Ok(self.runtime.as_ref().expect("made"))
    }

    fn server_options(&self) -> Result<postgres::store::PgConnectOptions, String> {
        postgres::store::options(&self.server).map_err(|e| e.to_string())
    }

    /// The address of database `name` on the server.
    fn url_of(&self, name: &str) -> Result<String, String> {
        let base = self.server.split('?').next().unwrap_or(&self.server);
        let (at, _) = base
            .rsplit_once('/')
            .filter(|(at, _)| at.contains("://"))
            .ok_or("the database server's address names no database")?;
        Ok(format!("{at}/{name}"))
    }

    /// Clears what dead replays left: each scratch folder whose replay is gone (its
    /// terminals, its daemon, its database), then each replay database of a dead replay
    /// of this host or older than [`postgres::replay::LEFT_BEHIND_MS`].
    pub fn sweep(&mut self) -> Vec<String> {
        let mut failed = Vec::new();
        let Some(replays) = self.scratch.parent().map(Path::to_path_buf) else {
            return failed;
        };
        let server = match self.server_options() {
            Ok(s) => s,
            Err(why) => return vec![why],
        };
        for entry in std::fs::read_dir(&replays).into_iter().flatten().flatten() {
            let dir = entry.path();
            let Some(pid) = dir
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.split_once('-'))
                .and_then(|(p, _)| p.parse::<i32>().ok())
            else {
                continue;
            };
            if running(pid) {
                continue;
            }
            for t in std::fs::read_to_string(dir.join("terminals"))
                .unwrap_or_default()
                .lines()
                .filter(|l| !l.is_empty())
            {
                if let Err(why) = (self.stop_terminal)(t) {
                    failed.push(format!("stopping terminal {t} of a dead replay: {why}"));
                }
            }
            if let Some(daemon) = std::fs::read_to_string(dir.join("daemon.pid"))
                .ok()
                .and_then(|p| p.trim().parse::<i32>().ok())
                .filter(|p| is_workd(*p))
            {
                kill_and_wait(daemon);
            }
            if let Ok(name) = std::fs::read_to_string(dir.join("database-name")) {
                let name = name.trim().to_string();
                let rt = self
                    .rt()
                    .map(|r| r.block_on(postgres::replay::drop(&server, &name)));
                if let Ok(Err(why)) | Err(why) = rt {
                    failed.push(why);
                }
            }
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                failed.push(format!("removing {}: {e}", dir.display()));
            }
        }
        let host = postgres::replay::host_part(&self.host);
        let now = crate::daemon::now_ms();
        let left = match self
            .rt()
            .and_then(|r| r.block_on(postgres::replay::left_behind(&server)))
        {
            Ok(l) => l,
            Err(why) => {
                failed.push(why);
                return failed;
            }
        };
        for l in left {
            let dead_here = l.host == host && !running(l.pid as i32);
            let old = now.saturating_sub(l.ms) > postgres::replay::LEFT_BEHIND_MS;
            if !(dead_here || old) {
                continue;
            }
            let dropped = self
                .rt()
                .and_then(|r| r.block_on(postgres::replay::drop(&server, &l.name)));
            if let Err(why) = dropped {
                failed.push(format!(
                    "a dead replay's database is in use, so it is left: {why}"
                ));
            }
        }
        failed
    }
}

/// Whether a process `pid` is running.
pub fn running(pid: i32) -> bool {
    rustix::process::Pid::from_raw(pid)
        .is_some_and(|p| rustix::process::test_kill_process(p).is_ok())
}

/// Whether `pid` is a `temet-workd`: its command line names it on Linux; elsewhere,
/// the pid alone.
fn is_workd(pid: i32) -> bool {
    if !running(pid) {
        return false;
    }
    if cfg!(target_os = "linux") {
        std::fs::read(format!("/proc/{pid}/cmdline"))
            .is_ok_and(|c| String::from_utf8_lossy(&c).contains("temet-workd"))
    } else {
        true
    }
}

/// SIGTERM to the replay's own `child`, up to 10 s for it to exit, then SIGKILL; it is
/// waited on, so it leaves no zombie.
fn stop_child(child: &mut std::process::Child) {
    use rustix::process::{Pid, Signal, kill_process};
    let Some(p) = Pid::from_raw(child.id() as i32) else {
        return;
    };
    let _ = kill_process(p, Signal::TERM);
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(10) {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = kill_process(p, Signal::KILL);
    let _ = child.wait();
}

/// SIGTERM to `pid`, a process of a dead replay, up to 10 s for it to go, then SIGKILL.
fn kill_and_wait(pid: i32) {
    use rustix::process::{Pid, Signal, kill_process};
    let Some(p) = Pid::from_raw(pid) else {
        return;
    };
    let _ = kill_process(p, Signal::TERM);
    let began = Instant::now();
    while running(pid) && began.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = kill_process(p, Signal::KILL);
}

impl ReplayDaemon for Spawned {
    fn start(&mut self, issues: &[(String, String, String)]) -> Result<(), String> {
        self.swept = self.sweep();
        let server = self.server_options()?;
        std::fs::create_dir_all(self.scratch.join("config"))
            .map_err(|e| format!("making {}: {e}", self.scratch.display()))?;
        let rt = self.rt()?;
        if !rt.block_on(postgres::replay::may_create(&server))? {
            return Err("the database server's user may not make a database".into());
        }
        let name = postgres::replay::name(&self.host, std::process::id(), crate::daemon::now_ms());
        let template = self.template.clone();
        let rt = self.rt()?;
        rt.block_on(postgres::replay::create(
            &server,
            &name,
            template.as_deref(),
        ))?;
        std::fs::write(self.scratch.join("database-name"), &name).map_err(|e| e.to_string())?;
        self.database = Some(name.clone());
        let rt = self.rt()?;
        self.hold = Some(rt.block_on(postgres::replay::hold(&server, &name))?);
        let local = self.scratch.join("local");
        let project = local.join(super::PROJECT);
        std::fs::create_dir_all(project.join("work")).map_err(|e| e.to_string())?;
        if let Some(dir) = self.socket_path().parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let listed: Vec<LocalIssue> = issues
            .iter()
            .map(|(key, title, text)| LocalIssue { key, title, text })
            .collect();
        std::fs::write(
            project.join("issues.json"),
            serde_json::to_string(&listed).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let repo = project.join("repo.git");
        let r = repo.to_string_lossy().into_owned();
        let git =
            |dir: &Path, args: &[&str]| super::work::git_in(self.spawner.as_ref(), dir, args, None);
        git(&project, &["init", "-q", "--bare", "-b", "main", &r])?;
        let tree = git(&repo, &["hash-object", "-t", "tree", "-w", "/dev/null"])?;
        let commit = git(
            &repo,
            &[
                "-c",
                "user.name=temet-work replay",
                "-c",
                "user.email=replay@example.invalid",
                "commit-tree",
                tree.trim(),
                "-m",
                "The replay's project",
            ],
        )?;
        git(&repo, &["update-ref", "refs/heads/main", commit.trim()])?;
        let config = self.scratch.join("config.toml");
        std::fs::write(
            &config,
            machine_file(super::PROJECT, &local, "env:TEMET_WORK_REPLAY_STORE"),
        )
        .map_err(|e| e.to_string())?;
        let xdg = self.scratch.join("config");
        let token_file = temet_work_core::launch::person_token_path(Some(xdg.as_os_str()), None);
        crate::token::make_person(&token_file, false)?;
        self.token = Some(crate::token::read_as(
            &token_file,
            crate::token::Kind::Person,
        )?);
        let url = self.url_of(&name)?;
        let env = [
            ("TEMET_WORK_SOCKET", self.socket_path().into_os_string()),
            ("XDG_CONFIG_HOME", xdg.into_os_string()),
            ("TEMET_WORK_LOCAL", local.into_os_string()),
            ("TEMET_WORK_SANDBOX", "1".into()),
            ("TEMET_WORK_REPLAY_STORE", url.into()),
        ];
        let log = self.scratch.join("log").join("events.jsonl");
        std::fs::create_dir_all(self.scratch.join("log")).map_err(|e| e.to_string())?;
        let seed = self.scratch.join("log").join("seed.jsonl");
        seed_log(&seed, issues)?;
        let seed_arg = seed.to_string_lossy().into_owned();
        let mut steps = vec![vec!["import", seed_arg.as_str()]];
        if template.is_none() {
            steps.insert(0, vec!["migrate"]);
        }
        for args in steps {
            let mut step = std::process::Command::new(&self.workd);
            step.args(&args)
                .arg("--config")
                .arg(&config)
                .arg("--log")
                .arg(&log)
                .envs(env.iter().cloned())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let out = self
                .spawner
                .spawn(&mut step)
                .and_then(std::process::Child::wait_with_output)
                .map_err(|e| format!("temet-workd {}: {e}", args[0]))?;
            if !out.status.success() {
                return Err(format!(
                    "temet-workd {}: {}",
                    args[0],
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
        }
        use std::os::unix::process::CommandExt as _;
        let mut daemon = std::process::Command::new(&self.workd);
        daemon
            .arg("--config")
            .arg(&config)
            .arg("--log")
            .arg(&log)
            .envs(env.iter().cloned())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(
                std::fs::File::create(self.scratch.join("log").join("stderr"))
                    .map_err(|e| e.to_string())?,
            )
            .process_group(0);
        let child = self
            .spawner
            .spawn(&mut daemon)
            .map_err(|e| format!("starting temet-workd: {e}"))?;
        std::fs::write(self.scratch.join("daemon.pid"), child.id().to_string())
            .map_err(|e| e.to_string())?;
        self.child = Some(child);
        let began = Instant::now();
        let wait = self.wait;
        for (key, _, _) in issues {
            let issue = IssueId::new(super::PROJECT, key);
            loop {
                let asked = send_to(
                    &self.socket_path(),
                    self.token.as_deref(),
                    Command::Issue {
                        issue: issue.clone(),
                    },
                );
                if matches!(asked, Ok(Reply::Done { .. })) {
                    break;
                }
                if began.elapsed() > wait {
                    let said = std::fs::read_to_string(self.scratch.join("log").join("stderr"))
                        .unwrap_or_default();
                    let tail: Vec<&str> = said.lines().rev().take(5).collect();
                    return Err(format!(
                        "the replay's daemon did not hold {issue} within {} s: {asked:?}; it said: {}",
                        wait.as_secs(),
                        tail.into_iter().rev().collect::<Vec<_>>().join(" | ")
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        Ok(())
    }

    fn send(&mut self, command: Command) -> Result<Reply, String> {
        send_to(&self.socket_path(), self.token.as_deref(), command)
    }

    fn socket(&self) -> Option<PathBuf> {
        Some(self.socket_path())
    }

    fn stop(&mut self) -> Vec<String> {
        let mut failed = std::mem::take(&mut self.swept);
        if let Some(mut child) = self.child.take() {
            stop_child(&mut child);
        }
        let _ = std::fs::remove_file(self.socket_path());
        if let Some(hold) = self.hold.take()
            && let Ok(rt) = self.rt()
        {
            rt.block_on(hold.close());
        }
        if let Some(name) = self.database.take() {
            let dropped = self.server_options().and_then(|server| {
                self.rt()
                    .and_then(|r| r.block_on(postgres::replay::drop(&server, &name)))
            });
            if let Err(why) = dropped {
                failed.push(why);
            }
        }
        if self.scratch.exists()
            && let Err(e) = std::fs::remove_dir_all(&self.scratch)
        {
            failed.push(format!("removing {}: {e}", self.scratch.display()));
        }
        failed
    }
}

/// Sets `stop` when Ctrl-C (SIGINT) or SIGTERM comes, on a thread of its own; it returns
/// once both are caught, or why they cannot be.
pub fn on_signals(stop: Arc<AtomicBool>) -> Result<(), String> {
    use tokio::signal::unix::{SignalKind, signal};
    let (ready, caught) = std::sync::mpsc::channel::<Result<(), String>>();
    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                let _ = ready.send(Err(format!("a runtime for signals: {e}")));
                return;
            }
        };
        rt.block_on(async {
            let (mut int, mut term) = match (
                signal(SignalKind::interrupt()),
                signal(SignalKind::terminate()),
            ) {
                (Ok(i), Ok(t)) => (i, t),
                (Err(e), _) | (_, Err(e)) => {
                    let _ = ready.send(Err(format!("catching Ctrl-C and SIGTERM: {e}")));
                    return;
                }
            };
            let _ = ready.send(Ok(()));
            tokio::select! {
                _ = int.recv() => {}
                _ = term.recv() => {}
            }
            stop.store(true, Ordering::SeqCst);
        });
    });
    caught
        .recv()
        .map_err(|_| "the signal thread ended".to_string())?
}

const USAGE: &str = "temet-work replay --cases PROJECT[:holdout] --stage plan|plan-review|review|implement --variant FILE [--control FILE] [--control-agent JSON] [--runs N] [--set V] --budget DOLLARS [--limit MINUTES] [--check CMD] [--check-limit MINUTES] [--database env:NAME|file:PATH] [--checkout PATH] [--runner herdr|tmux] [--asked-by person|gate:ID] [--json]";

/// Dollars as cents: `2.50` is 250.
pub fn cents(dollars: &str) -> Result<u64, String> {
    let bad = || format!("--budget takes dollars, as 2.50, not {dollars}");
    let (whole, part) = dollars.split_once('.').unwrap_or((dollars, "0"));
    if part.len() > 2 || whole.is_empty() {
        return Err(bad());
    }
    let whole: u64 = whole.parse().map_err(|_| bad())?;
    let part: u64 = format!("{part:0<2}").parse().map_err(|_| bad())?;
    Ok(whole * 100 + part)
}

/// `temet-work replay`, with the arguments after it.
pub fn main(args: &[String]) -> ExitCode {
    match main_inner(args) {
        Ok((text, ok)) => {
            println!("{text}");
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(why) => {
            eprintln!("{why}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn main_inner(args: &[String]) -> Result<(String, bool), String> {
    let mut flags: BTreeMap<&str, String> = BTreeMap::new();
    let mut json = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--json" {
            json = true;
            continue;
        }
        let known = [
            "--cases",
            "--stage",
            "--variant",
            "--control",
            "--control-agent",
            "--runs",
            "--set",
            "--budget",
            "--limit",
            "--check",
            "--check-limit",
            "--database",
            "--checkout",
            "--runner",
            "--asked-by",
        ];
        let Some(flag) = known.iter().find(|k| **k == a) else {
            return Err(format!("replay takes no {a}"));
        };
        let value = it.next().ok_or_else(|| format!("{a} needs a value"))?;
        flags.insert(flag, value.clone());
    }
    let need = |k: &str| flags.get(k).cloned().ok_or_else(|| format!("missing {k}"));
    let cases = need("--cases")?;
    let (project, holdout) = match cases.split_once(':') {
        Some((p, "holdout")) => (p.to_string(), true),
        Some((_, other)) => {
            return Err(format!(
                "--cases takes PROJECT or PROJECT:holdout, not :{other}"
            ));
        }
        None => (cases, false),
    };
    let project = ProjectId::new(&project);
    let stage = ReplayStage::parse(&need("--stage")?)?;
    let read = |path: &str| std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    let variant = Variant::parse(&read(&need("--variant")?)?, stage, &read)?;
    let variant_brief = match &variant {
        Variant::Brief(path) => Some(read(path)?),
        _ => None,
    };
    let mut control = match flags.get("--control") {
        Some(f) => ControlSpec::parse(&read(f)?, stage, &read)?,
        None => ControlSpec::default(),
    };
    if let Some(json) = flags.get("--control-agent") {
        control.agent =
            Some(serde_json::from_str(json).map_err(|e| format!("--control-agent: {e}"))?);
    }
    let number = |k: &str, default: u64| -> Result<u64, String> {
        flags.get(k).map_or(Ok(default), |v| {
            v.parse()
                .map_err(|_| format!("{k} takes a whole number, not {v}"))
        })
    };
    let runs = u32::try_from(number("--runs", 1)?).map_err(|_| "--runs is too large")?;
    if runs == 0 {
        return Err("--runs is at least 1".into());
    }
    let asked_by = AskedBy::parse(flags.get("--asked-by").map_or("person", String::as_str))?;
    let budget_cents = cents(&need("--budget")?)?;
    let machine_path = crate::config::machine_file();
    let machine_text = std::fs::read_to_string(&machine_path)
        .map_err(|e| format!("{}: {e}", machine_path.display()))?;
    let config = crate::config::Config::parse(&machine_text)?;
    let conf = config
        .projects
        .iter()
        .find(|p| p.id == project.to_string())
        .ok_or_else(|| format!("the machine file has no project {project}"))?;
    let checkout = PathBuf::from(
        flags
            .get("--checkout")
            .cloned()
            .unwrap_or(conf.path.clone()),
    );
    let setting_cents = replay_budget(&config, &project, &checkout);
    let database = flags
        .get("--database")
        .cloned()
        .or_else(|| config.store_database.clone())
        .ok_or("no --database, and the machine file's [store] names no database")?;
    let server = crate::database::address(&database)?;
    let state = crate::state_dir();
    let stop = Arc::new(AtomicBool::new(false));
    on_signals(stop.clone())?;
    let spawner: Arc<dyn Spawner> = Arc::new(super::Os);
    let minutes = |k: &str| -> Result<Option<Duration>, String> {
        flags
            .get(k)
            .map(|v| {
                v.parse::<u64>()
                    .map(|m| Duration::from_secs(m * 60))
                    .map_err(|_| format!("{k} takes minutes, not {v}"))
            })
            .transpose()
    };
    let opts = Opts {
        project: project.clone(),
        holdout,
        stage,
        variant,
        variant_brief,
        control,
        runs,
        set: flags
            .get("--set")
            .map(|v| v.parse())
            .transpose()
            .map_err(|_| "--set takes a version")?,
        budget_cents,
        setting_cents,
        asked_by,
        limit: minutes("--limit")?,
        check: flags.get("--check").cloned(),
        check_limit: minutes("--check-limit")?.unwrap_or(Duration::from_secs(30 * 60)),
        case_limit: temet_work_core::cases::CASE_WITHIN,
        state: state.clone(),
        checkout,
        machine: MachineId::new(crate::database::daemon_id(&config)),
        stop,
        tick: Duration::from_secs(2),
        spawner: spawner.clone(),
        workshop: Arc::new(super::work::Git),
    };
    let token = crate::token::person_for_client(&crate::token::Shell::here(false), || {
        crate::token::read_as(&crate::token::person_path(), crate::token::Kind::Person)
    })?;
    let mut source = LiveSource {
        socket: crate::socket::path(),
        token,
    };
    let runner: Arc<dyn runner::Runner> =
        crate::replay_runner(flags.get("--runner").map(String::as_str))?;
    let stopper = runner.clone();
    let workd = std::env::current_exe()
        .ok()
        .and_then(|me| me.parent().map(|d| d.join("temet-workd")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("temet-workd"));
    let mut daemon = Spawned::new(
        &state,
        server,
        crate::database::daemon_id(&config),
        spawner.clone(),
        Box::new(move |t| {
            stopper
                .stop(&runner::TerminalId(t.to_string()))
                .map_err(|e| e.to_string())
        }),
        workd,
    );
    let mut sessions = LiveSessions {
        runner,
        harnesses: crate::harnesses(),
        terminals: daemon.scratch.join("terminals"),
        replay: std::process::id(),
        spawner,
    };
    let report = super::run(&opts, &mut source, &mut sessions, &mut daemon);
    let ok = report.cleanup.is_empty();
    let text = if json {
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    } else {
        report.text()
    };
    Ok((text, ok))
}

/// `replay_budget` for `project`, from the machine file and the project's own file in
/// its checkout, as the daemon resolves it.
pub fn replay_budget(config: &crate::config::Config, project: &ProjectId, checkout: &Path) -> u64 {
    use temet_work_core::settings::{Scope, Value};
    let mut world = temet_work_core::World::default();
    for event in config.events(&world) {
        world.apply(&event);
    }
    let text = std::fs::read_to_string(checkout.join(".temet-work").join("config.toml")).ok();
    world.apply(&temet_work_core::Event::ProjectFileRead {
        project: project.clone(),
        commit: "checkout".into(),
        text,
        briefs: BTreeMap::new(),
    });
    match world
        .resolve(&Scope::Project(project.clone()), None, "replay_budget")
        .map(|r| r.value)
    {
        Some(Value::Number(n)) => n,
        _ => 0,
    }
}

/// Writes the log a replay's daemon imports before it starts: its project and each case
/// issue, open, so the daemon holds them at once instead of after its first claim turn.
fn seed_log(path: &Path, issues: &[(String, String, String)]) -> Result<(), String> {
    use temet_work_core::Event;
    let project = ProjectId::new(super::PROJECT);
    let (mut log, _) = jsonl::store::Log::open(path).map_err(|e| format!("{e:?}"))?;
    let now = crate::daemon::now_ms();
    let mut events = vec![Event::ProjectAdded {
        project: project.clone(),
        tracker: "local".into(),
        name: super::PROJECT.into(),
        code_host: Some("local".into()),
        repo: Some(super::PROJECT.into()),
    }];
    for (n, (key, title, _)) in issues.iter().enumerate() {
        events.push(Event::IssueSynced {
            issue: IssueId::new(super::PROJECT, key),
            title: title.clone(),
            milestone: None,
            depends_on: Vec::new(),
            order: n as u64 + 1,
            closed: false,
        });
    }
    for event in &events {
        log.append(now, event).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}
