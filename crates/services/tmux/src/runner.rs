//! tmux as a runner ([`::runner::Runner`]): each agent in a detached session of this
//! daemon's own tmux server ([`socket_for`]), polled every [`POLL_EVERY`]. An unreadable
//! screen is [`Status::Unknown`], an ended session [`Status::Gone`]; never Lost or Error.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ::runner::{
    Delivery, Feed, Program, Runner, RunnerError, Seen, Start, Status, TerminalId, Update, Wake,
};

use crate::screen::Classified;
use crate::server::{Server, ServerError, Session};
use crate::shell::{Local, Shell, ShellError};

/// How often the runner's thread reads its sessions.
pub const POLL_EVERY: Duration = Duration::from_secs(1);

/// How long a program run to its end may take when no limit is given.
pub const EXEC_LIMIT: Duration = Duration::from_secs(60);

/// The label every session this runner starts carries.
const OWNER: (&str, &str) = ("owner", "temet-work");

/// The label holding the first word of the program a session was started with.
const PROGRAM: &str = "program";

fn sandboxed() -> bool {
    std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty())
}

/// FNV-1a, 32 bits: the same on every build, unlike `std`'s hashers.
fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

/// The tmux socket of the daemon whose event log is at `log`: `temet-work-`
/// and eight hex digits of a hash of the path; `temet-work` with no log.
pub fn socket_for(log: Option<&std::path::Path>) -> String {
    match log {
        Some(path) => format!(
            "temet-work-{:08x}",
            fnv1a(path.as_os_str().as_encoded_bytes())
        ),
        None => "temet-work".to_string(),
    }
}

/// What the runner last read of one session.
#[derive(Clone, Debug)]
struct Known {
    status: Status,
    turns: u64,
}

/// What the poll shares with the runner and its feed. Nothing holds its lock
/// while it waits on tmux.
#[derive(Default)]
struct Shared {
    known: BTreeMap<String, Known>,
    scheduled: BTreeMap<String, BTreeMap<String, String>>,
    updates: Vec<Update>,
    listed: Option<Vec<Update>>,
    problem: Option<String>,
    failures: u32,
    retry_at: Option<Instant>,
    following: bool,
    polling: bool,
    /// Whether the next poll is the first, or the first after tmux could not
    /// be read: it lists every session in full and sweeps old scripts.
    read_before: bool,
    /// The sessions this runner has started that no poll has seen gone. A
    /// name goes in before its script is written, so a sweep never removes
    /// the script of a start that began after the poll listed the sessions.
    started: BTreeSet<String>,
    wake: Wake,
}

fn lock(m: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The runner. Clones share one server, feed and name counter.
#[derive(Clone)]
pub struct Tmux {
    id: &'static str,
    shell: Arc<dyn Shell>,
    /// Given a socket or a shell of its own: reached in the sandbox too.
    own: bool,
    socket: Option<String>,
    log: Option<PathBuf>,
    scripts: Option<PathBuf>,
    by_hand: bool,
    settle: Duration,
    next: Arc<AtomicU64>,
    shared: Arc<Mutex<Shared>>,
}

impl Default for Tmux {
    fn default() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| u64::try_from(d.as_millis()).unwrap_or(1));
        Self {
            id: "tmux",
            shell: Arc::new(Local),
            own: false,
            socket: None,
            log: None,
            scripts: None,
            by_hand: false,
            settle: crate::server::PASTE_SETTLE,
            next: Arc::new(AtomicU64::new(now)),
            shared: Arc::default(),
        }
    }
}

fn status_of(c: Classified) -> Status {
    match c {
        Classified::Prompt(kind) => Status::Blocked { kind },
        Classified::Turn => Status::Working,
        Classified::Idle => Status::Between,
        Classified::Unknown => Status::Unknown,
    }
}

fn mapped(terminal: &TerminalId, e: ServerError) -> RunnerError {
    match e {
        ServerError::NoSession | ServerError::NoServer => RunnerError::Unknown(terminal.clone()),
        ServerError::NoTmux => RunnerError::Unreached("tmux is not on PATH".into()),
        e => RunnerError::Other(e.to_string()),
    }
}

/// A session name's part made from a label: `-` for anything but A-Z, a-z,
/// 0-9, `-` and `_`, as tmux takes `.` and `:` for parts of a target.
fn name_part(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Reads every session once and records what changed ([`Tmux::poll_now`]).
fn poll(server: &Server, shared: &Mutex<Shared>) {
    poll_with_clock(server, shared, Instant::now);
}

fn starting(name: &str, labels: &BTreeMap<String, String>) -> Update {
    Update {
        terminal: TerminalId(name.to_owned()),
        labels: labels.clone(),
        status: Status::Unknown,
        turns: None,
        doing: None,
    }
}

fn poll_with_clock(server: &Server, shared: &Mutex<Shared>, clock: impl Fn() -> Instant) {
    if lock(shared).retry_at.is_some_and(|at| clock() < at) {
        return;
    }
    let confirmed = lock(shared).scheduled.clone();
    let sessions = match server.list() {
        Ok(sessions) => sessions,
        Err(e) => {
            let wake = {
                let mut s = lock(shared);
                s.failures = s.failures.saturating_add(1);
                let delay = POLL_EVERY
                    .saturating_mul(1u32 << s.failures.saturating_sub(1).min(31))
                    .min(Duration::from_secs(60));
                s.retry_at = Some(clock() + delay);
                s.problem = Some(format!(
                    "agents' states in tmux are not coming in: {e}; failed {} time(s), retry in {} s",
                    s.failures,
                    delay.as_secs()
                ));
                s.read_before = false;
                s.wake.clone()
            };
            wake.wake();
            return;
        }
    };
    let ours: Vec<Session> = sessions
        .into_iter()
        .filter(|s| s.labels.get(OWNER.0).map(String::as_str) == Some(OWNER.1))
        .collect();
    let mut read: Vec<(Session, Status)> = Vec::new();
    for session in ours {
        if session.dead {
            let _ = server.stop(&session.name);
            read.push((session, Status::Gone));
            continue;
        }
        match server.status(&session.name) {
            Ok(c) => read.push((session, status_of(c))),
            Err(ServerError::NoSession) => {}
            Err(_) => read.push((session, Status::Unknown)),
        }
    }
    let mut stores = Vec::new();
    let (wake, first, live) = {
        let mut s = lock(shared);
        s.problem = None;
        s.failures = 0;
        s.retry_at = None;
        let first = !s.read_before;
        s.read_before = true;
        let live: BTreeSet<String> = read
            .iter()
            .filter(|(_, st)| *st != Status::Gone)
            .map(|(session, _)| session.name.clone())
            .collect();
        let before = s.updates.len();
        let vanished: BTreeSet<String> = s
            .known
            .keys()
            .chain(confirmed.keys())
            .filter(|n| !read.iter().any(|(session, _)| &session.name == *n))
            .cloned()
            .collect();
        for name in vanished {
            let turns = s.known.remove(&name).map(|k| k.turns);
            let labels = s.scheduled.remove(&name).unwrap_or_default();
            s.started.remove(&name);
            s.updates.push(Update {
                terminal: TerminalId(name),
                labels,
                status: Status::Gone,
                doing: None,
                turns,
            });
        }
        let mut listed = Vec::new();
        for (session, status) in read {
            let prev = s.known.get(&session.name).cloned();
            let mut turns = prev
                .as_ref()
                .map_or(session.turns.unwrap_or(0), |k| k.turns);
            if prev.as_ref().is_some_and(|k| k.status == Status::Working)
                && status != Status::Working
            {
                turns += 1;
                stores.push((session.name.clone(), turns));
            }
            let changed = prev
                .as_ref()
                .is_none_or(|k| k.status != status || k.turns != turns);
            let update = Update {
                terminal: TerminalId(session.name.clone()),
                labels: session.labels,
                status: status.clone(),
                doing: None,
                turns: Some(turns),
            };
            if status == Status::Gone {
                s.known.remove(&session.name);
                s.scheduled.remove(&session.name);
                s.started.remove(&session.name);
            } else {
                s.known.insert(session.name, Known { status, turns });
                if first {
                    listed.push(update.clone());
                }
            }
            if changed {
                s.updates.push(update);
            }
        }
        if first {
            for (name, labels) in &s.scheduled {
                if !confirmed.contains_key(name) && !live.contains(name) {
                    listed.push(starting(name, labels));
                }
            }
            s.listed = Some(listed);
        }
        let wake = (first || s.updates.len() > before).then(|| s.wake.clone());
        (wake, first, live)
    };
    for (name, turns) in stores {
        let _ = server.set_turns(&name, turns);
    }
    if first {
        server.sweep(|name| live.contains(name) || lock(shared).started.contains(name));
    }
    if let Some(wake) = wake {
        wake.wake();
    }
}

impl Tmux {
    /// Gives this runner another id, as a second adapter over the same code
    /// with its own shell does.
    #[must_use]
    pub fn id(mut self, id: &'static str) -> Self {
        self.id = id;
        self
    }

    /// Runs every command through `shell` instead of on this machine.
    #[must_use]
    pub fn shell(mut self, shell: Arc<dyn Shell>) -> Self {
        self.shell = shell;
        self.own = true;
        self
    }

    /// Uses the tmux server on `socket` (`tmux -L SOCKET`) instead of the one
    /// named from the log, sandbox or not: how a test reaches a server of its
    /// own.
    #[must_use]
    pub fn socket(mut self, socket: &str) -> Self {
        self.socket = Some(socket.to_string());
        self.own = true;
        self
    }

    /// Names the server's socket from the daemon's event log at `path`.
    #[must_use]
    pub fn log(mut self, path: &std::path::Path) -> Self {
        self.log = Some(path.to_path_buf());
        self
    }

    /// Writes start scripts to `folder`, made with mode 0700.
    #[must_use]
    pub fn scripts(mut self, folder: &std::path::Path) -> Self {
        self.scripts = Some(folder.to_path_buf());
        self
    }

    /// Numbers session names from `n`, so the same steps give the same names.
    #[must_use]
    pub fn seed(self, n: u64) -> Self {
        self.next.store(n, Ordering::SeqCst);
        self
    }

    /// Starts no thread: a test polls with [`Tmux::poll_now`].
    #[must_use]
    pub fn by_hand(mut self) -> Self {
        self.by_hand = true;
        self
    }

    /// Waits `settle` between a paste and its Enter, as [`Server::settle`] says.
    #[must_use]
    pub fn settle(mut self, settle: Duration) -> Self {
        self.settle = settle;
        self
    }

    /// The socket of the server this runner uses.
    pub fn socket_name(&self) -> String {
        self.socket
            .clone()
            .unwrap_or_else(|| socket_for(self.log.as_deref()))
    }

    /// The server this runner uses.
    pub fn server(&self) -> Server {
        let socket = self.socket_name();
        let scripts = self.scripts.clone().unwrap_or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                // mike-keep: rust-temp-dir the server writes a script only in a real folder whose mode it could set to 0700, which only its owner can, so a folder another user made there fails the start
                .unwrap_or_else(std::env::temp_dir)
                .join(format!("{socket}-scripts"))
        });
        Server::new(Arc::clone(&self.shell), socket, scripts).settle(self.settle)
    }

    /// Reads every session once on this thread, as the poll thread does each
    /// second.
    pub fn poll_now(&self) {
        poll(&self.server(), &self.shared);
    }

    fn refused(&self) -> Option<RunnerError> {
        (!self.own && sandboxed()).then(|| {
            RunnerError::Unreached("TEMET_WORK_SANDBOX is set: tmux is not reached".into())
        })
    }

    /// Starts the poll thread when none runs.
    fn start_polling(&self) {
        {
            let mut s = lock(&self.shared);
            s.following = true;
            if self.by_hand || s.polling {
                return;
            }
            s.polling = true;
        }
        let (server, shared) = (self.server(), Arc::clone(&self.shared));
        std::thread::spawn(move || {
            loop {
                poll(&server, &shared);
                std::thread::sleep(POLL_EVERY);
            }
        });
    }

    fn here(machine: Option<&str>) -> Result<(), RunnerError> {
        match machine {
            Some(m) => Err(RunnerError::Other(format!(
                "the tmux runner runs agents on this machine only; {m} needs a runner that \
                 reaches it, such as herdr"
            ))),
            None => Ok(()),
        }
    }
}

/// What `program` run to its end came to, as the runner reports it.
fn exec_outcome(
    program: &Program,
    limit: Duration,
    result: Result<crate::shell::Ran, ShellError>,
) -> Result<String, RunnerError> {
    let name = program.argv.first().map_or("the program", String::as_str);
    let ran = match result {
        Ok(ran) => ran,
        Err(ShellError::NotFound(_)) => {
            return Err(RunnerError::Other(format!(
                "{name} is not on this machine's PATH"
            )));
        }
        Err(ShellError::TimedOut) => {
            return Err(RunnerError::Other(format!(
                "{name} did not finish on this machine within {} s",
                limit.as_secs()
            )));
        }
        Err(ShellError::Other(e)) => return Err(RunnerError::Other(e)),
    };
    let first = ran.first_error();
    let said = if first.is_empty() {
        String::new()
    } else {
        format!(": {first}")
    };
    let no_command = program
        .argv
        .get(1)
        .is_some_and(|c| first.strip_prefix("no command ") == Some(c.as_str()));
    match ran.code {
        Some(0) => Ok(ran.stdout),
        Some(127) => Err(RunnerError::Other(format!(
            "{name} is not on this machine's PATH (exit 127){said}"
        ))),
        Some(2) if no_command => Err(RunnerError::Other(format!(
            "{name} on this machine is older than this daemon: update it"
        ))),
        Some(code) => Err(RunnerError::Other(format!(
            "{name} exited {code} on this machine{said}"
        ))),
        None => Err(RunnerError::Other(format!(
            "{name} was ended by a signal on this machine{said}"
        ))),
    }
}

/// The runner's feed: what its polls have read.
struct Polled(Arc<Mutex<Shared>>);

impl Feed for Polled {
    fn updates(&self) -> Vec<Update> {
        std::mem::take(&mut lock(&self.0).updates)
    }

    fn listed(&self) -> Option<Vec<Update>> {
        lock(&self.0).listed.take()
    }

    fn latest(&self, terminal: &TerminalId) -> Option<Status> {
        ::runner::latest_of(&lock(&self.0).updates, terminal)
    }

    fn problem(&self) -> Option<String> {
        lock(&self.0).problem.clone()
    }

    fn following(&self) -> bool {
        lock(&self.0).following
    }

    fn wake_with(&self, wake: Wake) {
        lock(&self.0).wake = wake;
    }
}

impl Runner for Tmux {
    fn id(&self) -> &'static str {
        self.id
    }

    /// Starts the program in a new session named for its `agent` label (else
    /// its `item` label) and a number, labelled with its labels, `owner` and
    /// `program`. A name tmux finds taken is tried with the next number.
    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        Self::here(start.machine.as_deref())?;
        if let Some(e) = self.refused() {
            return Err(e);
        }
        let mut labels = start.labels.clone();
        labels.insert(OWNER.0.into(), OWNER.1.into());
        if let Some(program) = start.program.argv.first() {
            labels.insert(PROGRAM.into(), program.clone());
        }
        let base = name_part(
            start
                .labels
                .get("agent")
                .or_else(|| start.labels.get("item"))
                .map_or("agent", String::as_str),
        );
        let server = self.server();
        for _ in 0..100 {
            let name = format!("{base}-{}", self.next.fetch_add(1, Ordering::SeqCst));
            lock(&self.shared).started.insert(name.clone());
            let started = server.start(
                &name,
                &start.cwd,
                &start.program.argv,
                &start.program.env,
                &labels,
            );
            if started.is_err() {
                lock(&self.shared).started.remove(&name);
            }
            match started {
                Ok(()) => {
                    if labels.contains_key("schedule") {
                        let mut s = lock(&self.shared);
                        if let Some(list) = &mut s.listed
                            && !list.iter().any(|u| u.terminal.0 == name)
                        {
                            list.push(starting(&name, &labels));
                        }
                        s.scheduled.insert(name.clone(), labels.clone());
                    }
                    self.start_polling();
                    return Ok(TerminalId(name));
                }
                Err(ServerError::Taken) => {}
                Err(ServerError::NoTmux) => {
                    return Err(RunnerError::Unreached("tmux is not on PATH".into()));
                }
                Err(e) => return Err(RunnerError::Other(e.to_string())),
            }
        }
        Err(RunnerError::Other(format!(
            "every tmux session name from {base} tried was taken"
        )))
    }

    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        self.exec_within(machine, program, EXEC_LIMIT)
    }

    fn exec_within(
        &self,
        machine: Option<&str>,
        program: &Program,
        limit: Duration,
    ) -> Result<String, RunnerError> {
        Self::here(machine)?;
        if let Some(e) = self.refused() {
            return Err(e);
        }
        let result = self.server().exec(&program.argv, &program.env, limit);
        exec_outcome(program, limit, result)
    }

    /// Reads the screen first: at a prompt nothing is typed, and with `only_if_idle` a
    /// screen in a turn or one it cannot read is refused as busy. Whether a turn
    /// started is [`Delivery::Unknown`].
    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError> {
        if let Some(e) = self.refused() {
            return Err(e);
        }
        let server = self.server();
        match server
            .status(&terminal.0)
            .map_err(|e| mapped(terminal, e))?
        {
            Classified::Prompt(_) => return Err(RunnerError::Blocked),
            Classified::Turn | Classified::Unknown if only_if_idle => {
                return Err(RunnerError::Busy);
            }
            _ => {}
        }
        server
            .send(&terminal.0, text)
            .map(|()| Delivery::Unknown)
            .map_err(|e| mapped(terminal, e))
    }

    /// `send-keys Enter`, typing nothing else.
    fn enter(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        if let Some(e) = self.refused() {
            return Err(e);
        }
        self.server()
            .send_keys(&terminal.0, &["Enter"])
            .map_err(|e| mapped(terminal, e))
    }

    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError> {
        if let Some(e) = self.refused() {
            return Err(e);
        }
        self.server()
            .screen(&terminal.0)
            .map_err(|e| mapped(terminal, e))
    }

    /// Reads the screen now; the turns are the ones the polls have counted.
    fn status(&self, terminal: &TerminalId) -> Result<Seen, RunnerError> {
        if let Some(e) = self.refused() {
            return Err(e);
        }
        let status = self
            .server()
            .status(&terminal.0)
            .map(status_of)
            .map_err(|e| mapped(terminal, e))?;
        let turns = lock(&self.shared).known.get(&terminal.0).map(|k| k.turns);
        Ok(Seen { status, turns })
    }

    /// A session already gone is stopped.
    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        if let Some(e) = self.refused() {
            return Err(e);
        }
        match self.server().stop(&terminal.0) {
            Ok(()) | Err(ServerError::NoSession | ServerError::NoServer) => Ok(()),
            Err(ServerError::NoTmux) => Err(RunnerError::Unreached("tmux is not on PATH".into())),
            Err(e) => Err(RunnerError::Other(e.to_string())),
        }
    }

    /// Starts the poll thread when tmux is here. A machine without tmux, or a
    /// runner in the sandbox, has nothing to follow and says nothing is
    /// wrong: a start there says why it fails.
    fn follow(&self) -> Result<(), RunnerError> {
        if self.refused().is_some() {
            lock(&self.shared).following = true;
            return Ok(());
        }
        match self.server().version() {
            Ok(_) => {
                self.start_polling();
                Ok(())
            }
            Err(ServerError::NoTmux) => {
                lock(&self.shared).following = true;
                Ok(())
            }
            Err(e) => Err(RunnerError::Unreached(e.to_string())),
        }
    }

    fn feed(&self) -> Arc<dyn Feed> {
        Arc::new(Polled(Arc::clone(&self.shared)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emulated::Emulated;
    use std::path::Path;

    fn folder(name: &str) -> PathBuf {
        // mike-keep: rust-temp-dir a test's scripts folder; Server::write_script refuses one that is a symlink or whose mode it cannot set, which a folder another user made is
        let dir = std::env::temp_dir().join(format!("tmux-runner-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn emulated(name: &str) -> (Tmux, Emulated) {
        let tmux = Emulated::default();
        let runner = Tmux::default()
            .shell(Arc::new(tmux.clone()))
            .scripts(&folder(name))
            .seed(1)
            .by_hand();
        (runner, tmux)
    }

    fn start_of(agent: &str, argv: &[&str]) -> Start {
        Start {
            program: Program {
                argv: argv.iter().map(|a| a.to_string()).collect(),
                env: Vec::new(),
            },
            cwd: PathBuf::from("/srv/watch"),
            labels: BTreeMap::from([("agent".to_string(), agent.to_string())]),
            machine: None,
        }
    }

    fn statuses(runner: &Tmux) -> Vec<(String, Status, Option<u64>)> {
        runner
            .feed()
            .updates()
            .into_iter()
            .map(|u| (u.terminal.0, u.status, u.turns))
            .collect()
    }

    #[test]
    fn a_start_labels_its_session_and_its_first_poll_lists_it_in_full() {
        let (runner, tmux) = emulated("first");
        let t = runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        assert_eq!(t.0, "author-1-1");
        let labels = tmux.labels("author-1-1").expect("labels");
        assert_eq!(labels.get("owner").map(String::as_str), Some("temet-work"));
        assert_eq!(labels.get("program").map(String::as_str), Some("claude"));
        runner.poll_now();
        let listed = runner.feed().listed().expect("listed");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].labels, labels);
        runner.poll_now();
        assert_eq!(runner.feed().listed(), None, "only the first poll lists");
    }

    #[test]
    fn leaving_working_counts_a_turn_and_stores_it_on_the_session() {
        let (runner, tmux) = emulated("turns");
        runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        let t = TerminalId("author-1-1".into());
        let now = |status| {
            Ok(Seen {
                status,
                turns: Some(0),
            })
        };
        tmux.set_screen("author-1-1", "✢ Creating… (1s)\n  esc to interrupt\n");
        runner.poll_now();
        assert_eq!(runner.status(&t), now(Status::Working));
        tmux.set_screen("author-1-1", "❯ \n");
        assert_eq!(
            runner.status(&t),
            now(Status::Between),
            "not the last poll's"
        );
        runner.poll_now();
        runner.poll_now();
        assert_eq!(
            statuses(&runner),
            vec![
                ("author-1-1".into(), Status::Working, Some(0)),
                ("author-1-1".into(), Status::Between, Some(1)),
            ]
        );
        assert_eq!(tmux.turns("author-1-1"), Some(1));
    }

    #[test]
    fn a_count_stored_on_the_session_is_read_again_after_a_restart() {
        let (runner, tmux) = emulated("restart");
        runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        runner.server().set_turns("author-1-1", 4).expect("turns");
        tmux.set_screen("author-1-1", "❯ \n");
        let again = Tmux::default().shell(Arc::new(tmux)).by_hand();
        again.poll_now();
        assert_eq!(
            statuses(&again),
            vec![("author-1-1".into(), Status::Between, Some(4))]
        );
    }

    #[test]
    fn a_session_gone_from_the_list_or_whose_program_ended_is_gone() {
        let (runner, tmux) = emulated("gone");
        runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        runner
            .start(&start_of("author-2", &["claude"]))
            .expect("start");
        runner.poll_now();
        runner.feed().updates();
        tmux.end("author-1-1");
        tmux.kill_program("author-2-2");
        runner.poll_now();
        let gone: Vec<(String, Status)> = statuses(&runner)
            .into_iter()
            .map(|(t, s, _)| (t, s))
            .collect();
        assert_eq!(
            gone,
            vec![
                ("author-1-1".into(), Status::Gone),
                ("author-2-2".into(), Status::Gone)
            ]
        );
        assert!(
            tmux.sessions().is_empty(),
            "a dead pane's session is killed"
        );
    }

    #[test]
    fn a_session_temet_work_did_not_start_is_not_read() {
        let (runner, tmux) = emulated("others");
        runner
            .server()
            .start(
                "mine",
                Path::new("/srv"),
                &["sh".into()],
                &[],
                &BTreeMap::new(),
            )
            .expect("start");
        runner.poll_now();
        assert_eq!(runner.feed().listed(), Some(vec![]));
        assert!(
            !tmux
                .calls()
                .iter()
                .any(|c| c.contains(&"capture-pane".to_string())),
            "{:?}",
            tmux.calls()
        );
    }

    #[test]
    fn two_logs_have_two_sockets_and_one_log_the_same_socket_on_every_build() {
        let a = Tmux::default().log(Path::new(
            "/home/vimes/.local/state/temet-work/events.jsonl",
        ));
        let b = Tmux::default().log(Path::new("/tmp/second/events.jsonl"));
        assert_ne!(a.socket_name(), b.socket_name());
        assert_eq!(a.socket_name(), "temet-work-56c026ee");
        assert_eq!(fnv1a(b"a"), 0xe40c_292c, "FNV-1a's published value");
        assert_eq!(Tmux::default().socket_name(), "temet-work");
        assert_eq!(b.clone().socket("own").socket_name(), "own");
    }

    #[test]
    fn a_start_on_another_machine_is_refused_naming_it() {
        let (runner, _) = emulated("machine");
        let mut start = start_of("author-1", &["claude"]);
        start.machine = Some("mac".into());
        let Err(RunnerError::Other(why)) = runner.start(&start) else {
            panic!("started");
        };
        assert!(
            why.contains("mac") && why.contains("this machine only"),
            "{why}"
        );
        let program = Program {
            argv: vec!["true".into()],
            env: vec![],
        };
        assert!(runner.exec(Some("mac"), &program).is_err());
    }

    #[test]
    fn the_program_and_its_secret_go_in_the_script_and_never_on_a_tmux_command_line() {
        let (runner, tmux) = emulated("script");
        let task = "Mend the clock. ".repeat(100 * 1024 / 16);
        let mut start = start_of("author-1", &["claude", &task]);
        start.program.env = vec![("TEMET_WORK_AGENT_TOKEN".into(), "s3cret-of-vimes".into())];
        runner.start(&start).expect("start");
        for call in tmux.calls() {
            let line = call.join(" ");
            assert!(!line.contains("s3cret-of-vimes"), "{line}");
            assert!(
                !line.contains("Mend the clock"),
                "a tmux line holds the task"
            );
        }
        let path = runner.server().script_path("author-1-1");
        let script = std::fs::read_to_string(&path).expect("script");
        assert!(script.contains("export TEMET_WORK_AGENT_TOKEN='s3cret-of-vimes'"));
        assert!(script.contains("Mend the clock"));
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let dir = std::fs::metadata(path.parent().expect("dir")).expect("meta");
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn a_leftover_script_whose_session_is_not_on_the_server_goes_at_the_first_poll() {
        let (runner, _) = emulated("leftover");
        runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        let scripts = runner.server().scripts().to_path_buf();
        std::fs::write(scripts.join("author-9-9.sh"), "exec true\n").expect("write");
        runner.poll_now();
        assert!(!scripts.join("author-9-9.sh").exists());
        assert!(
            scripts.join("author-1-1.sh").exists(),
            "its pane has not read it"
        );
    }

    /// tmux in memory that starts a session through the runner just after the
    /// first list of sessions is read, as a start on the daemon's loop can
    /// while the poll thread reads screens.
    struct StartsDuringList {
        tmux: Emulated,
        runner: std::sync::OnceLock<Tmux>,
        done: std::sync::atomic::AtomicBool,
    }

    impl crate::shell::Shell for StartsDuringList {
        fn run(
            &self,
            call: &crate::shell::Call,
            limit: Duration,
        ) -> Result<crate::shell::Ran, crate::shell::ShellError> {
            let ran = self.tmux.run(call, limit);
            if call.argv.iter().any(|a| a == "list-panes")
                && !self.done.swap(true, Ordering::SeqCst)
                && let Some(runner) = self.runner.get()
            {
                runner
                    .start(&start_of("author-2", &["claude"]))
                    .expect("start");
                runner.start(&command_run()).unwrap();
            }
            ran
        }
    }

    fn command_run() -> Start {
        let mut start = start_of("watch", &["ring"]);
        start.labels = [
            ("schedule".into(), "bell".into()),
            ("attempt".into(), "0".into()),
            ("log".into(), "yard".into()),
        ]
        .into();
        start
    }

    #[test]
    fn a_session_started_while_the_first_poll_reads_keeps_its_script() {
        let shell = Arc::new(StartsDuringList {
            tmux: Emulated::default(),
            runner: std::sync::OnceLock::new(),
            done: std::sync::atomic::AtomicBool::new(false),
        });
        let runner = Tmux::default()
            .shell(shell.clone())
            .scripts(&folder("race"))
            .seed(1)
            .by_hand();
        let _ = shell.runner.set(runner.clone());
        runner.poll_now();
        let feed = runner.feed();
        let listed = feed.listed().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].labels["schedule"], "bell");
        assert!(feed.updates().is_empty());
        shell.tmux.end(&listed[0].terminal.0);
        runner.poll_now();
        let updates = feed.updates();
        assert_eq!(
            updates
                .iter()
                .filter(|u| u.labels.get("schedule").is_some_and(|v| v == "bell")
                    && u.status == Status::Gone)
                .count(),
            1
        );
        runner.poll_now();
        assert!(
            !feed
                .updates()
                .iter()
                .any(|u| u.terminal == listed[0].terminal)
        );
        assert!(
            shell.done.load(Ordering::SeqCst),
            "it started during the poll"
        );
        assert!(
            runner.server().script_path("author-2-1").exists(),
            "its pane has not read it"
        );
    }

    #[test]
    fn a_send_reads_the_screen_first_types_nothing_into_a_prompt_or_a_screen_it_cannot_read_and_cannot_tell_a_turn()
     {
        let (runner, tmux) = emulated("send");
        let t = runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        tmux.set_screen("author-1-1", "vimes$ ");
        assert_eq!(runner.send(&t, "fix it", true), Err(RunnerError::Busy));
        assert_eq!(tmux.screen("author-1-1").as_deref(), Some("vimes$ "));
        tmux.set_screen("author-1-1", " Do you want to proceed?\n ❯ 1. Yes\n");
        assert_eq!(runner.send(&t, "fix it", false), Err(RunnerError::Blocked));
        tmux.set_screen("author-1-1", "  esc to interrupt\n");
        assert_eq!(runner.send(&t, "fix it", true), Err(RunnerError::Busy));
        tmux.set_screen("author-1-1", "❯ \n");
        assert_eq!(
            runner.send(&t, "fix it\nand test it", true),
            Ok(Delivery::Unknown),
            "tmux waits for no turn, so it cannot tell whether one started"
        );
        assert_eq!(
            tmux.screen("author-1-1").as_deref(),
            Some("❯ \nfix it\nand test it\n")
        );
        assert_eq!(runner.enter(&t), Ok(()));
        let calls = tmux.calls();
        let last = calls.last().expect("a call");
        assert!(
            last.ends_with(&["send-keys", "-t", "=author-1-1:", "Enter"].map(String::from)),
            "{last:?}"
        );
        assert_eq!(
            tmux.screen("author-1-1").as_deref(),
            Some("❯ \nfix it\nand test it\n\n")
        );
        runner.stop(&t).expect("stop");
        assert_eq!(
            runner.send(&t, "after", false),
            Err(RunnerError::Unknown(t.clone()))
        );
    }

    #[test]
    fn without_tmux_following_says_nothing_is_wrong_and_a_start_says_why() {
        let runner = Tmux::default()
            .shell(Arc::new(Emulated::default().without_tmux()))
            .by_hand();
        let feed = runner.feed();
        assert!(!feed.following());
        runner.follow().expect("follow");
        assert!(feed.following());
        assert_eq!(feed.problem(), None);
        assert_eq!(
            runner.start(&start_of("author-1", &["claude"])),
            Err(RunnerError::Unreached("tmux is not on PATH".into()))
        );
    }

    #[test]
    fn a_list_that_fails_is_a_problem_until_one_works() {
        let (runner, tmux) = emulated("fails");
        let fast = runner.start(&command_run()).unwrap();
        tmux.end(&fast.0);
        runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        tmux.fail_lists(true);
        runner.poll_now();
        let feed = runner.feed();
        assert!(feed.problem().is_some_and(|p| p.contains("not coming in")));
        tmux.fail_lists(false);
        runner.poll_now();
        assert!(feed.problem().is_some(), "not retried before its deadline");
        let due = lock(&runner.shared).retry_at.expect("retry due");
        poll_with_clock(&runner.server(), &runner.shared, || due);
        assert_eq!(feed.problem(), None);
        assert_eq!(
            feed.updates()
                .iter()
                .filter(|u| u.terminal == fast
                    && u.status == Status::Gone
                    && u.labels["schedule"] == "bell")
                .count(),
            1
        );
        assert!(
            feed.listed().is_some(),
            "the first read after lists in full"
        );
    }

    #[test]
    fn failed_lists_back_off_to_a_minute_and_a_good_list_resets_the_wait() {
        let (runner, tmux) = emulated("retry");
        tmux.fail_lists(true);
        let mut now = Instant::now();
        for (n, seconds) in [1, 2, 4, 8, 16, 32, 60, 60].into_iter().enumerate() {
            poll_with_clock(&runner.server(), &runner.shared, || now);
            assert_eq!(
                lock(&runner.shared).retry_at,
                Some(now + Duration::from_secs(seconds))
            );
            let calls = tmux.calls().len();
            poll_with_clock(&runner.server(), &runner.shared, || {
                now + Duration::from_secs(seconds) - Duration::from_nanos(1)
            });
            assert_eq!(tmux.calls().len(), calls, "no early external request");
            assert_eq!(lock(&runner.shared).failures, (n + 1) as u32);
            now += Duration::from_secs(seconds);
        }
        tmux.fail_lists(false);
        poll_with_clock(&runner.server(), &runner.shared, || now);
        assert!(runner.feed().problem().is_none());
        tmux.fail_lists(true);
        poll_with_clock(&runner.server(), &runner.shared, || now);
        assert_eq!(lock(&runner.shared).retry_at, Some(now + POLL_EVERY));
        assert_eq!(lock(&runner.shared).failures, 1);
    }

    #[test]
    fn a_second_adapter_over_another_shell_shares_the_code() {
        let other = Emulated::default();
        let runner = Tmux::default()
            .id("other")
            .shell(Arc::new(other.clone()))
            .scripts(&folder("other"))
            .seed(7)
            .by_hand();
        assert_eq!(Runner::id(&runner), "other");
        assert!(!runner.is_default());
        runner
            .start(&start_of("author-1", &["claude"]))
            .expect("start");
        assert_eq!(other.sessions(), vec!["author-1-7".to_string()]);
        assert!(other.calls()[0].contains(&"new-session".to_string()));
    }

    #[test]
    fn in_the_sandbox_the_default_runner_reaches_no_tmux() {
        if !sandboxed() {
            return;
        }
        let runner = Tmux::default();
        assert!(matches!(
            runner.start(&start_of("author-1", &["claude"])),
            Err(RunnerError::Unreached(_))
        ));
        runner.follow().expect("follow");
        assert!(runner.feed().following());
        assert_eq!(runner.feed().problem(), None);
    }

    #[test]
    fn a_run_to_its_end_reports_its_output_or_why_it_failed() {
        let (runner, _) = emulated("exec");
        let program = |p: &str| Program {
            argv: vec![p.into()],
            env: vec![],
        };
        assert_eq!(runner.exec(None, &program("true")), Ok(String::new()));
        assert_eq!(
            runner.exec(None, &program("false")),
            Err(RunnerError::Other("false exited 1 on this machine".into()))
        );
    }
}
