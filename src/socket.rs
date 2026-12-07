//! The daemon's socket: one JSON line per request and one per reply, over a
//! Unix socket, and over TCP when the machine file sets `listen`, after a first
//! line that carries the token ([`Hello`]). The command line uses it; the app
//! and the MCP server will.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use temet_work_core::host::{Performed, Ticket};
use temet_work_core::{Host, Peer, Request};

pub use temet_work_core::Reply;

/// A line that asks the socket something about the daemon itself, such as
/// `{"ask":"build"}`. The socket code answers it; it never reaches the loop.
#[derive(Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
enum Question {
    /// The [`crate::BUILD`] of the process that holds the socket.
    Build,
}

/// Where the daemon listens: the core's rule
/// ([`temet_work_core::socket::path`]) over this process's environment.
pub fn path() -> PathBuf {
    let var = std::env::var_os;
    temet_work_core::socket::path(
        var("TEMET_WORK_SOCKET"),
        var("XDG_RUNTIME_DIR"),
        var("HOME"),
    )
}

/// A request waiting for the daemon's reply.
pub struct Pending {
    /// The request.
    pub request: Request,
    /// What the daemon learned about the process that sent it.
    pub peer: Peer,
    reply: Sender<Reply>,
}

impl Pending {
    /// `request` from `peer`, handed to the loop in this process, and where
    /// its reply comes: for a test that drives the loop through its inbox.
    pub fn new(request: Request, peer: Peer) -> (Self, Receiver<Reply>) {
        let (reply, replies) = mpsc::channel();
        (
            Self {
                request,
                peer,
                reply,
            },
            replies,
        )
    }

    /// Sends the reply back to whoever asked.
    pub fn answer(self, reply: Reply) {
        let _ = self.reply.send(reply);
    }
}

/// Listens at `path` and hands each request to the returned channel, from a
/// thread per connection. That thread answers `{"ask":"build"}` itself, with
/// this program's [`crate::BUILD`], without waiting for the daemon's loop, and
/// checks a request's person token against the file at `person`
/// ([`peer_of`]). Refuses when a daemon already answers there.
pub fn listen(path: &Path, person: &Path) -> Result<Receiver<Pending>, String> {
    listen_as(path, crate::BUILD, person)
}

/// [`listen`], answering the build question with `build`: for a test that needs
/// a daemon of another build.
pub fn listen_as(path: &Path, build: &str, person: &Path) -> Result<Receiver<Pending>, String> {
    Ok(listen_on_as(bind(path)?, build, None, person))
}

/// Whether `request` proved it came from the person: a request that changes
/// something and carries a person token is [`Peer::Person`] when the token is
/// the one in the file at `person`, read now, so a token made anew counts from
/// the next request. Otherwise it is [`Peer::Unproven`], with why when it
/// carried a token: the file could not be read ([`crate::token::read_as`]), or
/// holds another token. A request that only reads reads no file.
pub fn peer_of(request: &Request, person: &Path) -> Peer {
    let Some(token) = request.person.as_deref().filter(|t| !t.is_empty()) else {
        return Peer::NONE;
    };
    if !request.command.changes() {
        return Peer::NONE;
    }
    let why = match crate::token::read_as(person, crate::token::Kind::Person) {
        // Digests of equal length, so the comparison says nothing of the token.
        Ok(expected) if crate::token::digest(token) == crate::token::digest(&expected) => {
            return Peer::Person;
        }
        Ok(_) => format!(
            "it is not the token in the daemon's {}; copy that file again, or set {} to what \
             it holds",
            person.display(),
            temet_work_core::launch::PERSON_VAR
        ),
        Err(why) => why,
    };
    Peer::Unproven { why: Some(why) }
}

/// Binds the daemon's socket at `path`, making its folder. Refuses when a
/// daemon already answers there, and takes the place of a socket left by one
/// that stopped.
pub fn bind(path: &Path) -> Result<UnixListener, String> {
    if UnixStream::connect(path).is_ok() {
        return Err(format!(
            "a daemon is already listening at {}",
            path.display()
        ));
    }
    // Nothing answers: what is there is left from a daemon that stopped.
    let _ = std::fs::remove_file(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The listening socket a service manager opened for this daemon and handed it, as
/// systemd's socket activation does (`LISTEN_FDS`, `LISTEN_PID`), or `None` when it
/// handed none. A client that connects while no daemon runs then starts one, and waits
/// in the socket's queue until that daemon answers. Call it before the process starts
/// a thread: it takes those variables out of the environment, so no child takes the
/// socket too.
pub fn passed() -> Result<Option<UnixListener>, String> {
    listenfd::ListenFd::from_env()
        .take_unix_listener(0)
        .map_err(|e| format!("the socket the service manager handed over: {e}"))
}

/// [`listen`] on a socket bound already, such as the one [`passed`] returns. It stays
/// where its owner put it, and connections queued on it before this call are answered.
pub fn listen_on(listener: UnixListener, person: &Path) -> Receiver<Pending> {
    listen_on_as(listener, crate::BUILD, None, person)
}

/// [`listen_on`], where a connection that sends `watch` follows `views`: it is
/// answered as `view` is, then sent each view the daemon builds after that.
pub fn listen_on_with(
    listener: UnixListener,
    views: crate::daemon::Views,
    person: &Path,
) -> Receiver<Pending> {
    listen_on_as(listener, crate::BUILD, Some(views), person)
}

/// [`listen_on`], answering the build question with `build`, and following
/// `views` for `watch` when given.
fn listen_on_as(
    listener: UnixListener,
    build: &str,
    views: Option<crate::daemon::Views>,
    person: &Path,
) -> Receiver<Pending> {
    let (tx, rx) = mpsc::channel();
    accept_local(listener, build.into(), tx, views, person.into());
    rx
}

/// [`listen_on_with`], and on `tcp` too when given: both hand their requests to
/// the one channel returned, so both answer the same loop, and both check a
/// person token against the file at `person`.
pub fn listen_on_both(
    listener: UnixListener,
    tcp: Option<Listening>,
    views: crate::daemon::Views,
    person: &Path,
) -> Receiver<Pending> {
    let (tx, rx) = mpsc::channel();
    let person: Arc<Path> = person.into();
    if let Some(tcp) = tcp {
        accept_tcp(
            tcp,
            crate::BUILD.into(),
            tx.clone(),
            Some(views.clone()),
            Arc::clone(&person),
        );
    }
    accept_local(listener, crate::BUILD.into(), tx, Some(views), person);
    rx
}

/// Serves each connection to `listener` on a thread of its own.
fn accept_local(
    listener: UnixListener,
    build: Arc<str>,
    tx: Sender<Pending>,
    views: Option<crate::daemon::Views>,
    person: Arc<Path>,
) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (tx, build, views, person) = (
                tx.clone(),
                Arc::clone(&build),
                views.clone(),
                Arc::clone(&person),
            );
            std::thread::spawn(move || {
                let Ok(read) = stream.try_clone() else { return };
                serve(
                    BufReader::new(read),
                    stream,
                    &person,
                    false,
                    &build,
                    &tx,
                    views,
                );
            });
        }
    });
}

/// The longest the first line of a TCP connection may be, in bytes: a hello
/// holds a 64-digit token, a build and a machine name.
pub const HELLO_LIMIT: usize = 4096;

/// How long a TCP connection has to send its first line before it is closed.
pub const HELLO_WITHIN: Duration = Duration::from_secs(10);

/// The first line of every TCP connection, before any request: the token from
/// the daemon's token file ([`crate::token`]), and what the client says about
/// itself for the build check, as the relay's `--build` and `--host` do. A line
/// with any other field, a request among them, is not a hello.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    /// The token.
    pub token: String,
    /// The client's [`crate::BUILD`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// The client's machine name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

/// A TCP listener the daemon has bound, and the token file each of its
/// connections is checked against.
pub struct Listening {
    /// The listener.
    pub listener: TcpListener,
    /// The token file, read again for each connection, so a token made anew
    /// with `temet-work token --new` counts from the next connection.
    pub token: PathBuf,
    /// How long a connection has to send its hello; [`HELLO_WITHIN`].
    pub hello_within: Duration,
}

/// Binds `address` (`listen` in the machine file) for clients holding the token
/// in the file at `token`. Refused, in one line naming the cause, when the token
/// file is missing or open to others ([`crate::token::read`]), or when the
/// address cannot be bound.
pub fn listen_tcp(address: std::net::SocketAddr, token: &Path) -> Result<Listening, String> {
    crate::token::read(token).map_err(|e| format!("listen is set to {address}, but {e}"))?;
    let listener = TcpListener::bind(address)
        .map_err(|e| format!("cannot listen on {address}, as listen says: {e}"))?;
    Ok(Listening {
        listener,
        token: token.to_path_buf(),
        hello_within: HELLO_WITHIN,
    })
}

/// Hands each request a TCP connection to `tcp` sends, after its hello, to the
/// returned channel, answering the build question with `build` and checking a
/// person token against the file at `person`: for a test.
pub fn listen_tcp_on(tcp: Listening, build: &str, person: &Path) -> Receiver<Pending> {
    let (tx, rx) = mpsc::channel();
    accept_tcp(tcp, build.into(), tx, None, person.into());
    rx
}

/// Serves each connection to `tcp` on a thread of its own.
fn accept_tcp(
    tcp: Listening,
    build: Arc<str>,
    tx: Sender<Pending>,
    views: Option<crate::daemon::Views>,
    person: Arc<Path>,
) {
    let Listening {
        listener,
        token,
        hello_within,
    } = tcp;
    let token: Arc<Path> = token.into();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (tx, build, views, token, person) = (
                tx.clone(),
                Arc::clone(&build),
                views.clone(),
                Arc::clone(&token),
                Arc::clone(&person),
            );
            std::thread::spawn(move || {
                serve_tcp(stream, &token, &person, hello_within, &build, &tx, views);
            });
        }
    });
}

/// One TCP connection: its first line must be a [`Hello`] with the token, read
/// within `within` ([`HELLO_WITHIN`]) and [`HELLO_LIMIT`]. Anything else (no line in time,
/// a longer one, one that is not a hello, a wrong token) closes the connection
/// with nothing sent and nothing passed to the loop. After the right token, a
/// client at another build gets the relay's refusal and nothing more. The
/// hello's token admits the connection and nothing more: each request on it is
/// then judged as on the socket, by its person token ([`peer_of`]), and marked
/// as relayed, since it came from another machine.
fn serve_tcp(
    stream: TcpStream,
    token: &Path,
    person: &Path,
    within: Duration,
    build: &str,
    tx: &Sender<Pending>,
    views: Option<crate::daemon::Views>,
) {
    let Ok(read) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read);
    let Some(line) = first_line(&mut reader, within, HELLO_LIMIT) else {
        return;
    };
    let Ok(hello) = serde_json::from_str::<Hello>(&line) else {
        return;
    };
    let expected = match crate::token::read(token) {
        Ok(expected) => expected,
        Err(e) => {
            eprintln!("temet-workd: a TCP connection was closed unanswered: {e}");
            return;
        }
    };
    // Digests of equal length, so the comparison says nothing of the token.
    if crate::token::digest(&hello.token) != crate::token::digest(&expected) {
        return;
    }
    if stream.set_read_timeout(None).is_err() {
        return;
    }
    if hello.build.as_deref() != Some(build) {
        let why = other_build(hello.host.as_deref(), hello.build.as_deref(), build);
        // The request it answers is read first, so the reply is not lost to a
        // connection closed with a line unread; it goes nowhere.
        let _ = first_line(&mut reader, within, usize::MAX);
        if let Ok(text) = serde_json::to_string(&Reply::Refused { why }) {
            let mut writer = stream;
            let _ = writeln!(writer, "{text}");
        }
        return;
    }
    serve(reader, stream, person, true, build, tx, views);
}

/// The first line `reader` sends within `within`, without its newline: `None`
/// when it sends none in time, closes first, or sends more than `limit` bytes
/// before a newline.
fn first_line(reader: &mut BufReader<TcpStream>, within: Duration, limit: usize) -> Option<String> {
    let until = Instant::now() + within;
    let mut line = Vec::new();
    loop {
        let left = until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())?;
        reader.get_ref().set_read_timeout(Some(left)).ok()?;
        let buf = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        if buf.is_empty() {
            return None;
        }
        let (taken, ended) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i, true),
            None => (buf.len(), false),
        };
        if line.len() + taken > limit {
            return None;
        }
        line.extend_from_slice(&buf[..taken]);
        reader.consume(if ended { taken + 1 } else { taken });
        if ended {
            return String::from_utf8(line).ok();
        }
    }
}

/// The refusal a client at another build gets, over SSH from the relay and
/// over TCP from the daemon: `host` and `build` are what the client said.
fn other_build(host: Option<&str>, build: Option<&str>, daemon: &str) -> String {
    format!(
        "temet-work on {} is build {}, the daemon is build {daemon}: update it",
        host.unwrap_or("the other machine"),
        build.unwrap_or("unknown"),
    )
}

/// Writes each view the daemon builds after `views` subscribed to `writer`,
/// until the connection or the daemon goes; `sent` is the line already written,
/// the follower's first view. A view the same as the last one written is not
/// sent again, as the one built for the batch that answered the first. A
/// follower that reads slowly misses the views built meanwhile and gets the
/// latest. Between the views it writes each line of `news`, every one in
/// order; a follower so slow that it misses one is let go, and follows again
/// from a new view.
fn follow(
    writer: &mut impl Write,
    (mut views, mut news): (
        tokio::sync::watch::Receiver<Option<Arc<str>>>,
        tokio::sync::broadcast::Receiver<Arc<str>>,
    ),
    sent: String,
) {
    use tokio::sync::broadcast::error::RecvError;
    enum Next {
        News(Arc<str>),
        View,
        Gone,
    }
    let mut last: Arc<str> = sent.into();
    loop {
        let next = temet_work_core::work::block_on(async {
            tokio::select! {
                biased;
                heard = news.recv() => match heard {
                    Ok(line) => Next::News(line),
                    // A follower that missed news is let go, as is one whose
                    // daemon has gone.
                    Err(RecvError::Lagged(_) | RecvError::Closed) => Next::Gone,
                },
                changed = views.changed() => match changed {
                    Ok(()) => Next::View,
                    Err(_) => Next::Gone,
                },
            }
        });
        let line = match next {
            Next::Gone => return,
            Next::News(line) => line,
            Next::View => {
                let Some(line) = views.borrow_and_update().clone() else {
                    continue;
                };
                if line == last {
                    continue;
                }
                last = Arc::clone(&line);
                line
            }
        };
        if writeln!(writer, "{line}").is_err() {
            return;
        }
    }
}

/// Answers each request line `lines` sends on `writer`, each judged by its own
/// person token against the file at `person` ([`peer_of`]); `relayed` marks
/// every request as relayed, whatever it says.
fn serve(
    lines: impl BufRead,
    mut writer: impl Write,
    person: &Path,
    relayed: bool,
    build: &str,
    tx: &Sender<Pending>,
    views: Option<crate::daemon::Views>,
) {
    for line in lines.lines() {
        let Ok(line) = line else { return };
        let mut following = None;
        let reply = match serde_json::from_str::<Request>(&line) {
            Err(e) => match serde_json::from_str::<Question>(&line) {
                Ok(Question::Build) => Reply::Done { text: build.into() },
                Err(_) => Reply::Refused {
                    why: format!("not a request: {e}"),
                },
            },
            Ok(mut request) => {
                request.relayed |= relayed;
                // A follower subscribes before its request reaches the loop, so no
                // view built after its first reply is missed.
                if request.command == temet_work_core::Command::Watch {
                    following = views.as_ref().map(|v| (v.follow(), v.news()));
                }
                let (reply, answered) = mpsc::channel();
                let peer = peer_of(&request, person);
                if tx
                    .send(Pending {
                        request,
                        peer,
                        reply,
                    })
                    .is_err()
                {
                    return;
                }
                answered.recv().unwrap_or(Reply::Refused {
                    why: "the daemon stopped before it answered".into(),
                })
            }
        };
        let Ok(text) = serde_json::to_string(&reply) else {
            return;
        };
        if writeln!(writer, "{text}").is_err() {
            return;
        }
        // A follower's first view is its reply; the views after it follow, and
        // the connection carries nothing else.
        if let (Some(following), Reply::View { .. }) = (following, &reply) {
            follow(&mut writer, following, text);
            return;
        }
    }
}

/// The variable that picks how a request reaches the daemon: unset or empty is
/// the local socket, `ssh://[USER@]HOST[:PORT][/SOCKET/PATH]` is SSH, and
/// `tcp://HOST:PORT` is TCP with the token.
pub const DAEMON_VAR: &str = "TEMET_WORK_DAEMON";

/// How a request gets to the daemon and its reply back. The command line and the
/// MCP server send through this and nothing else, so another way to reach the
/// daemon needs no change in them.
pub trait Transport {
    /// Where it goes, for tests and messages: `local:PATH`, the ssh target and
    /// port, or `tcp://HOST:PORT`.
    fn describe(&self) -> (String, Option<String>);

    /// Sends one request and returns the daemon's reply. An `Err` is a failure to
    /// reach the daemon, in one line; a refusal is `Ok(Reply::Refused)`.
    fn send(&self, request: &Request) -> Result<Reply, String>;
}

/// The daemon's own Unix socket on this machine.
pub struct Local {
    /// The socket's path.
    pub path: PathBuf,
}

impl Transport for Local {
    fn describe(&self) -> (String, Option<String>) {
        (format!("local:{}", self.path.display()), None)
    }

    fn send(&self, request: &Request) -> Result<Reply, String> {
        send(&self.path, request)
    }
}

/// `ConnectTimeout`, in seconds: long enough for a slow VPN or mobile link to
/// connect, and short enough that an agent's own command timeout does not fire
/// first. Without it an unreachable host takes the kernel's 75 to 127 s.
pub const SSH_CONNECT_TIMEOUT_S: u32 = 10;

/// `ServerAliveInterval`, in seconds: how long an open link may be silent before
/// ssh asks the other end whether it is still there. Without it a dropped link
/// takes TCP keepalive, about two hours.
pub const SSH_ALIVE_INTERVAL_S: u32 = 15;

/// `ServerAliveCountMax`: how many of those questions may go unanswered. ssh
/// gives up when the next one falls due, so a silent link ends after about
/// `SSH_ALIVE_INTERVAL_S * (SSH_ALIVE_COUNT_MAX + 1)`, 45 s: inside
/// [`SSH_DEADLINE`], so a dropped link is still reported as ssh's own failure.
pub const SSH_ALIVE_COUNT_MAX: u32 = 2;

/// The longest a whole hop may take: the connect limit and time for the daemon to
/// answer. Above any normal reply, below the 120 s an agent's tool call is
/// typically given, so the agent reads why instead of being killed.
pub const SSH_DEADLINE: Duration = Duration::from_secs(60);

/// How long the output of an ssh that has exited may stay open. A process it left
/// behind (a `ControlPersist` master) can hold the pipe long after the reply.
pub const SSH_OUTPUT_GRACE: Duration = Duration::from_millis(500);

/// The daemon's socket on another machine, reached by running
/// `ssh -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=15
/// -o ServerAliveCountMax=2 HOST temet-work relay --build BUILD --host NAME`
/// there, with this client's [`crate::BUILD`] and machine name. No listener and no
/// secret beyond the SSH access that already exists; BatchMode makes a missing key
/// fail with ssh's own error instead of waiting for a password nobody can type.
/// The other three options limit the connect and the silence on an open link
/// ([`SSH_CONNECT_TIMEOUT_S`], [`SSH_ALIVE_INTERVAL_S`], [`SSH_ALIVE_COUNT_MAX`]),
/// and `deadline` limits the whole hop.
pub struct Ssh {
    /// `HOST` or `USER@HOST`, as ssh takes it.
    pub target: String,
    /// The port, when not the default.
    pub port: Option<String>,
    /// The daemon's socket on that machine, when not its default.
    pub socket: Option<String>,
    /// The ssh program; `ssh`.
    pub program: String,
    /// How long the program may run before it is killed; [`SSH_DEADLINE`].
    pub deadline: Duration,
    /// How long its output may stay open once it has exited; [`SSH_OUTPUT_GRACE`].
    pub grace: Duration,
}

/// What an ssh that ran to its end left behind.
struct Ran {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Ssh {
    fn hop(&self, what: &str) -> String {
        format!("ssh {}: {what}", self.target)
    }

    /// Gives `child` the request line and waits for it to exit, at most
    /// `deadline`; after that it is killed and reaped. Its pipes are written and
    /// drained on threads, so a full one cannot block the wait.
    fn wait(&self, mut child: Child, line: String) -> Result<Ran, String> {
        if let Some(mut stdin) = child.stdin.take() {
            std::thread::spawn(move || {
                // A hop that fails early closes its end before it reads: the exit
                // status says why, so a broken pipe here is not the answer.
                let _ = writeln!(stdin, "{line}");
            });
        }
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        if !exited_within(&child, self.deadline) {
            // Not reaped yet, so the kill reaches this child and no other.
            let _ = child.kill();
            let _ = child.wait();
            let limit = self.deadline.as_secs_f64();
            return Err(self.hop(&format!("no answer within {limit} s")));
        }
        let status = child.wait().map_err(|e| self.hop(&e.to_string()))?;
        let until = Instant::now() + self.grace;
        Ok(Ran {
            status,
            stdout: stdout.take(until),
            stderr: stderr.take(until),
        })
    }
}

/// Whether `child` exited within `limit`. A thread waits for it with `waitid`
/// and `WNOWAIT`, which does not reap it, so its pid stays its own until the
/// caller reaps it, after a kill if it did not exit: nothing checks it on a
/// timer, and a kill cannot reach a process that took over a reaped pid.
fn exited_within(child: &Child, limit: Duration) -> bool {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) else {
        return false;
    };
    let (ended, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let waited = waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        );
        // On macOS the wait status holds a raw pointer and cannot cross threads.
        let _ = ended.send(waited.is_ok());
    });
    matches!(end.recv_timeout(limit), Ok(true))
}

/// One of a child's pipes, being read on a thread of its own.
struct Drain {
    bytes: Arc<Mutex<Vec<u8>>>,
    /// Closes when the pipe does.
    open: Receiver<()>,
}

impl Drain {
    /// What was read, once the pipe has closed or at `until`.
    fn take(self, until: Instant) -> Vec<u8> {
        let _ = self
            .open
            .recv_timeout(until.saturating_duration_since(Instant::now()));
        std::mem::take(&mut *self.bytes.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> Drain {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let (closes, open) = mpsc::channel();
    let read = Arc::clone(&bytes);
    std::thread::spawn(move || {
        let _closes: Sender<()> = closes;
        let Some(mut pipe) = pipe else { return };
        let mut chunk = [0; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => return,
                Ok(n) => read
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return,
            }
        }
    });
    Drain { bytes, open }
}

impl Transport for Ssh {
    fn describe(&self) -> (String, Option<String>) {
        match &self.socket {
            Some(s) => (format!("{}{s}", self.target), self.port.clone()),
            None => (self.target.clone(), self.port.clone()),
        }
    }

    fn send(&self, request: &Request) -> Result<Reply, String> {
        let line = serde_json::to_string(request).map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&self.program);
        cmd.args(["-o", "BatchMode=yes"]);
        for option in [
            format!("ConnectTimeout={SSH_CONNECT_TIMEOUT_S}"),
            format!("ServerAliveInterval={SSH_ALIVE_INTERVAL_S}"),
            format!("ServerAliveCountMax={SSH_ALIVE_COUNT_MAX}"),
        ] {
            cmd.args(["-o", &option]);
        }
        if let Some(port) = &self.port {
            cmd.args(["-p", port]);
        }
        // `--` ends ssh's options, so the target is never read as one.
        cmd.args(["--", self.target.as_str(), "temet-work", "relay"]);
        cmd.args(["--build", &shell_word(crate::BUILD)]);
        if let Some(name) = machine_name() {
            cmd.args(["--host", &name]);
        }
        if let Some(socket) = &self.socket {
            cmd.args(["--socket", socket]);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = cmd
            .spawn()
            .map_err(|e| self.hop(&format!("cannot run {}: {e}", self.program)))?;
        let out = self.wait(child, line)?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stderr = stderr.trim().lines().last().unwrap_or("").to_string();
        match out.status.code() {
            Some(0) => {}
            Some(255) => return Err(self.hop(&format!("could not connect: {stderr}"))),
            Some(127) => {
                return Err(self.hop(
                    "temet-work is not on the other machine's PATH: install it there, on the PATH a non-interactive ssh gets",
                ));
            }
            Some(RELAY_NO_DAEMON) => return Err(self.hop(&stderr)),
            other => {
                return Err(self.hop(&format!(
                    "the relay failed ({}): {stderr}",
                    other.map_or("killed".to_string(), |c| format!("exit {c}"))
                )));
            }
        }
        serde_json::from_slice(&out.stdout)
            .map_err(|e| format!("the daemon's reply is not readable: {e}"))
    }
}

/// The exit code of `temet-work relay` when no daemon answers on its machine.
pub const RELAY_NO_DAEMON: i32 = 4;

/// How long a TCP client waits for its connection to be taken, as ssh's
/// `ConnectTimeout` ([`SSH_CONNECT_TIMEOUT_S`]).
pub const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(SSH_CONNECT_TIMEOUT_S as u64);

/// The daemon on another machine, reached over TCP at the address its machine
/// file's `listen` names. Each request goes on a connection of its own, after a
/// [`Hello`] with the token, this client's [`crate::BUILD`] and its machine
/// name. The connect is limited to [`TCP_CONNECT_TIMEOUT`] and the whole hop to
/// `deadline`, as over SSH. The token proves who the client is and nothing more:
/// the traffic is not encrypted.
pub struct Tcp {
    /// `HOST:PORT`, as written after `tcp://`; an IPv6 address in brackets.
    pub address: String,
    /// The token; `None` reads it when a request is sent, from
    /// [`crate::token::TOKEN_VAR`] or else the token file ([`crate::token::for_client`]).
    pub token: Option<String>,
    /// How long the whole hop may take; [`SSH_DEADLINE`].
    pub deadline: Duration,
}

impl Tcp {
    fn hop(&self, what: &str) -> String {
        format!("tcp://{}: {what}", self.address)
    }
}

impl Transport for Tcp {
    fn describe(&self) -> (String, Option<String>) {
        (format!("tcp://{}", self.address), None)
    }

    fn send(&self, request: &Request) -> Result<Reply, String> {
        let token = match &self.token {
            Some(token) => token.clone(),
            None => crate::token::for_client().map_err(|e| self.hop(&e))?,
        };
        let until = Instant::now() + self.deadline;
        let addresses = self
            .address
            .to_socket_addrs()
            .map_err(|e| self.hop(&format!("could not connect: {e}")))?;
        let mut stream = None;
        let mut failed = None;
        for address in addresses {
            match TcpStream::connect_timeout(&address, TCP_CONNECT_TIMEOUT) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => failed = Some(e),
            }
        }
        let mut stream = stream.ok_or_else(|| {
            self.hop(&format!(
                "could not connect: {}",
                failed.map_or_else(|| "the name has no address".into(), |e| e.to_string())
            ))
        })?;
        let left = until
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        stream
            .set_read_timeout(Some(left))
            .and_then(|()| stream.set_write_timeout(Some(left)))
            .map_err(|e| self.hop(&e.to_string()))?;
        let hello = Hello {
            token,
            build: Some(crate::BUILD.to_string()),
            host: machine_name(),
        };
        let lines = format!(
            "{}\n{}\n",
            serde_json::to_string(&hello).map_err(|e| e.to_string())?,
            serde_json::to_string(request).map_err(|e| e.to_string())?
        );
        let closed = || {
            self.hop(
                "the daemon closed the connection without answering: check that the token \
                 (TEMET_WORK_TOKEN, or the token file) is the one in the daemon's token file",
            )
        };
        let failed = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                let limit = self.deadline.as_secs_f64();
                self.hop(&format!("no answer within {limit} s"))
            }
            std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::BrokenPipe
            | std::io::ErrorKind::UnexpectedEof => closed(),
            _ => self.hop(&e.to_string()),
        };
        // A daemon that refuses the hello closes at once, so a write can fail
        // where the read would only have found the end.
        stream.write_all(lines.as_bytes()).map_err(failed)?;
        let mut reply = String::new();
        let read = BufReader::new(&stream)
            .read_line(&mut reply)
            .map_err(failed)?;
        if read == 0 {
            return Err(closed());
        }
        serde_json::from_str(&reply).map_err(|e| format!("the daemon's reply is not readable: {e}"))
    }
}

/// `HOST:PORT` from what follows `tcp://`, or `None` when it is not one: no
/// path, a host that is not empty, and a port from 1 to 65535. An IPv6
/// address goes in brackets, `[::1]:7420`.
fn tcp_address(rest: &str) -> Option<String> {
    if rest.contains('/') {
        return None;
    }
    let (host, port) = match rest.strip_prefix('[') {
        Some(inside) => {
            let (host, port) = inside.split_once("]:")?;
            (host, port)
        }
        None => {
            let (host, port) = rest.rsplit_once(':')?;
            if host.contains(':') {
                return None;
            }
            (host, port)
        }
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-_:%".contains(c);
    if host.is_empty() || !host.chars().all(plain) || host.starts_with('-') {
        return None;
    }
    match port.parse::<u16>() {
        Ok(p) if p > 0 && port.chars().all(|c| c.is_ascii_digit()) => Some(rest.to_string()),
        _ => None,
    }
}

/// Picks the transport from the value of `TEMET_WORK_DAEMON` (`None` or empty:
/// the local socket at `socket`).
pub fn transport_for(value: Option<&str>, socket: PathBuf) -> Result<Box<dyn Transport>, String> {
    let Some(value) = value.filter(|v| !v.is_empty()) else {
        return Ok(Box::new(Local { path: socket }));
    };
    let refused = || {
        format!(
            "{DAEMON_VAR}={value} is not understood: leave it unset for the local socket, write ssh://[USER@]HOST[:PORT], optionally followed by the daemon's socket path there, as ssh://HOST/run/user/1000/temet-work/daemon.sock, or write tcp://HOST:PORT for the address the daemon's listen names, as tcp://100.64.0.2:7420 or tcp://[::1]:7420"
        )
    };
    if let Some(rest) = value.strip_prefix("tcp://") {
        let address = tcp_address(rest).ok_or_else(refused)?;
        return Ok(Box::new(Tcp {
            address,
            token: None,
            deadline: SSH_DEADLINE,
        }));
    }
    let rest = value.strip_prefix("ssh://").ok_or_else(refused)?;
    // `HOST/ABSOLUTE/SOCKET/PATH`: the path names the daemon's socket there.
    let (rest, socket) = match rest.find('/') {
        Some(i) => (&rest[..i], Some(rest[i..].to_string()).filter(|p| p != "/")),
        None => (rest, None),
    };
    let (target, port) = match rest.rsplit_once(':') {
        Some((t, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (t, Some(p.to_string()))
        }
        _ => (rest, None),
    };
    // A leading `-` would be read by ssh as an option (`-oProxyCommand=...`).
    if target.is_empty() || target.ends_with('@') || target.starts_with('-') || target.contains('/')
    {
        return Err(refused());
    }
    Ok(Box::new(Ssh {
        target: target.to_string(),
        port,
        socket,
        program: "ssh".into(),
        deadline: SSH_DEADLINE,
        grace: SSH_OUTPUT_GRACE,
    }))
}

/// The transport the environment names: `TEMET_WORK_DAEMON`, else the local socket.
pub fn from_env() -> Result<Box<dyn Transport>, String> {
    transport_for(std::env::var(DAEMON_VAR).ok().as_deref(), path())
}

/// `text` as one word the far machine's shell reads unchanged: ssh joins the
/// command into one line, so any other character becomes `_`.
fn shell_word(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-+/".contains(c);
    text.chars()
        .map(|c| if plain(c) { c } else { '_' })
        .collect()
}

/// This machine's name, as `uname -n` says it on Linux and macOS.
fn machine_name() -> Option<String> {
    let out = Command::new("uname").arg("-n").output().ok()?;
    let name = String::from_utf8(out.stdout).ok()?;
    Some(shell_word(name.trim())).filter(|n| !n.is_empty())
}

/// What the client on the other end of a hop says about itself on the relay
/// call. A client from before builds were sent says nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Caller<'a> {
    /// Its [`crate::BUILD`].
    pub build: Option<&'a str>,
    /// Its machine's name.
    pub host: Option<&'a str>,
}

/// `temet-work relay`: copies one request line from `input` to the daemon's
/// socket at `path` and its reply line to `out`, so the other end of an SSH hop
/// speaks the daemon's own wire format. The relay is only a pipe for that line,
/// so its own build does not matter: it asks the daemon which build it is
/// (`{"ask":"build"}`) and sends the request on the same connection, so one
/// process answers both. A `caller` at another build gets a refusal naming both
/// builds, and a daemon that does not say its build gets one saying to restart
/// it; neither is sent the request. The request is marked as relayed, so the
/// daemon knows it came from another machine; the mark decides nothing, and the
/// relay adds no person token: a request is the person's only when it carried
/// one from the machine it was sent on.
///
/// The build is asked over the socket because the answer comes from the process
/// that holds it. A `<socket>.build` file can be left by an earlier daemon, or
/// stay behind after a rollback to a daemon that writes none. A path to the
/// daemon's own `temet-work` in an agent's [`DAEMON_VAR`] runs whatever is
/// installed there now, which after a reinstall without a restart is not what
/// the daemon runs.
pub fn relay(
    path: &Path,
    caller: Caller,
    input: impl BufRead,
    mut out: impl Write,
) -> Result<(), String> {
    let mut line = String::new();
    let mut input = input;
    input.read_line(&mut line).map_err(|e| e.to_string())?;
    let stream = connect(path)?;
    let mut replies = BufReader::new(&stream);
    let question = serde_json::to_string(&Question::Build).map_err(|e| e.to_string())?;
    let answer = exchange(&stream, &mut replies, &question)
        .ok()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| {
            format!(
                "no temet-work daemon answers at {} (it closed the connection before it said its build); it may be restarting: run the command again in a minute",
                path.display()
            )
        })?;
    let refusal = match serde_json::from_str::<Reply>(&answer) {
        Ok(Reply::Done { text: build }) if caller.build == Some(shell_word(&build).as_str()) => {
            None
        }
        Ok(Reply::Done { text: build }) => Some(other_build(caller.host, caller.build, &build)),
        _ => Some(format!(
            "the daemon at {} does not say its build: it was started from an older temet-work; restart it",
            path.display()
        )),
    };
    let reply = match refusal {
        Some(why) => {
            let refusal = Reply::Refused { why };
            serde_json::to_string(&refusal).map_err(|e| e.to_string())? + "\n"
        }
        None => exchange(&stream, &mut replies, &relayed(line.trim_end()))?,
    };
    out.write_all(reply.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|e| e.to_string())
}

/// Writes one line to the daemon and reads the line it replies with, which is
/// empty when it closed the connection instead.
fn exchange(
    mut stream: &UnixStream,
    replies: &mut impl BufRead,
    line: &str,
) -> Result<String, String> {
    stream
        .write_all(format!("{line}\n").as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = String::new();
    replies.read_line(&mut reply).map_err(|e| e.to_string())?;
    Ok(reply)
}

/// A request line marked as relayed. A line that is not a JSON object goes on
/// as it is, and the daemon refuses it.
fn relayed(line: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(line) {
        Ok(serde_json::Value::Object(mut fields)) => {
            fields.insert("relayed".into(), true.into());
            serde_json::Value::Object(fields).to_string()
        }
        _ => line.to_string(),
    }
}

fn connect(path: &Path) -> Result<UnixStream, String> {
    UnixStream::connect(path).map_err(|e| {
        format!(
            "no temet-work daemon answers at {} ({e}); it may be restarting: run the command again in a minute",
            path.display()
        )
    })
}

/// The longest [`send`] waits for the daemon on this machine to answer. A socket a
/// service manager holds ([`passed`]) takes the connection while its daemon is still
/// starting, or cannot start, so without a limit a daemon that never comes up would keep
/// the command waiting for good. The same as [`SSH_DEADLINE`], for the same reasons.
pub const LOCAL_DEADLINE: Duration = SSH_DEADLINE;

/// Sends one request to the daemon at `path` and returns its reply, within
/// [`LOCAL_DEADLINE`].
pub fn send(path: &Path, request: &Request) -> Result<Reply, String> {
    send_within(path, request, LOCAL_DEADLINE)
}

/// What [`send`] says when the daemon took the request and closed the
/// connection before it answered, so the request may have been carried out.
pub const ANSWER_LOST: &str =
    "the temet-work daemon took the request and closed the connection before it answered";

/// Sends `request` through `transport`, as the command line and the MCP server
/// do. A note, which the daemon records once by its id however often it comes,
/// is sent once more with the same id after a lost answer ([`ANSWER_LOST`]); if
/// that fails too, the error names the id to give `temet-work note --id`.
pub fn send_request(transport: &dyn Transport, request: &Request) -> Result<Reply, String> {
    let temet_work_core::Command::Note { id, .. } = &request.command else {
        return transport.send(request);
    };
    match transport.send(request) {
        Err(e) if e.starts_with(ANSWER_LOST) => transport.send(request),
        sent => sent,
    }
    .map_err(|e| {
        format!(
            "{e}; the note's id is {id}: give --id {id} when you send it again, so it is recorded once"
        )
    })
}

fn send_within(path: &Path, request: &Request, deadline: Duration) -> Result<Reply, String> {
    let mut stream = connect(path)?;
    let late = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => format!(
            "the temet-work daemon at {} took the request and did not answer within {} s; it may still be starting, or be failing to start",
            path.display(),
            deadline.as_secs_f32()
        ),
        _ => e.to_string(),
    };
    stream
        .set_read_timeout(Some(deadline))
        .and_then(|()| stream.set_write_timeout(Some(deadline)))
        .map_err(|e| e.to_string())?;
    let line = serde_json::to_string(request).map_err(|e| e.to_string())?;
    writeln!(stream, "{line}").map_err(late)?;
    let mut reply = String::new();
    let lost = || format!("{ANSWER_LOST} at {}", path.display());
    match BufReader::new(stream).read_line(&mut reply) {
        Ok(0) => return Err(lost()),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::UnexpectedEof
            ) =>
        {
            return Err(lost());
        }
        Err(e) => return Err(late(e)),
        Ok(_) => {}
    }
    serde_json::from_str(&reply).map_err(|e| format!("the daemon's reply is not readable: {e}"))
}

/// What finishes a command that waits on a part's work, once
/// [`Host::settle`] answers its ticket: it takes the host, the time and the
/// events the effect led to, or why it failed.
pub type Then = Box<
    dyn FnOnce(
            &mut Host,
            u64,
            Result<Vec<temet_work_core::Event>, String>,
        ) -> Result<Answered, String>
        + Send,
>;

/// A reply, or the work that makes one away from the daemon's loop.
pub enum Answered {
    /// The reply, made now.
    Now(Box<Reply>),
    /// A read of code that may fetch from a code host and blocks: run it on a
    /// thread of the daemon's pool and send what it gives.
    Later(Box<dyn FnOnce() -> Reply + Send>),
    /// The same as a future: run it on the daemon's runtime.
    Future(std::pin::Pin<Box<dyn std::future::Future<Output = Reply> + Send>>),
    /// A command waiting on a part's work, such as filing an issue: once the
    /// host answers `ticket`, `then` makes the reply, or waits again.
    Waiting {
        /// What the host answers.
        ticket: Ticket,
        /// What makes the reply from the answer.
        then: Then,
    },
}

impl std::fmt::Debug for Answered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Now(reply) => f.debug_tuple("Now").field(reply).finish(),
            Self::Later(_) => f.write_str("Later(..)"),
            Self::Future(_) => f.write_str("Future(..)"),
            Self::Waiting { ticket, .. } => f
                .debug_struct("Waiting")
                .field("ticket", ticket)
                .finish_non_exhaustive(),
        }
    }
}

impl Answered {
    /// An immediate reply kept off the stack, like deferred replies.
    pub fn now(reply: Reply) -> Self {
        Self::Now(Box::new(reply))
    }

    /// The reply, making it now for [`Answered::Later`]. A host that defers its
    /// work can leave a command waiting, which this cannot finish: only a host
    /// that runs work in place, as a test's does, is answered here.
    pub fn wait(self) -> Reply {
        match self {
            Self::Now(reply) => *reply,
            Self::Later(work) => work(),
            Self::Future(future) => temet_work_core::work::block_on(future),
            Self::Waiting { .. } => Reply::Refused {
                why: "the command waits on work the daemon runs apart".into(),
            },
        }
    }
}

/// `then` once `performed` is answered: now, or when the host answers its ticket.
fn after(
    host: &mut Host,
    now_ms: u64,
    performed: Performed,
    then: Then,
) -> Result<Answered, String> {
    match performed {
        Performed::Now(result) => then(host, now_ms, result),
        Performed::Later(ticket) => Ok(Answered::Waiting { ticket, then }),
    }
}

/// Answers `request` once `read` has taken its issue in from its tracker
/// ([`temet_work_core::World::unread_issue`]), as a request on an issue the
/// daemon had. An issue its tracker has none of stays unknown, and the world
/// refuses the request; a read that failed refuses it with why. In a build
/// with no tracker it is answered as before.
fn read_issue_first(
    host: &mut Host,
    now_ms: u64,
    request: &Request,
    peer: &Peer,
    read: &temet_work_core::Effect,
) -> Result<Answered, String> {
    let no_part = temet_work_core::host::no_part(read);
    let performed = host.perform(now_ms, read)?;
    let (request, peer) = (request.clone(), peer.clone());
    after(
        host,
        now_ms,
        performed,
        Box::new(move |host, now_ms, result| match result {
            Err(why) if why != no_part => Ok(Answered::now(Reply::Refused { why })),
            _ => answer_here(host, now_ms, &request, &peer).map(Answered::now),
        }),
    )
}

/// Who sent `request`, and whether it proved it came from the person (`peer`).
pub fn sender_of(request: &Request, peer: &Peer) -> temet_work_core::Sender {
    temet_work_core::Sender {
        by: request.by.clone(),
        proof: request
            .secret
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(crate::token::digest),
        peer: peer.clone(),
    }
}

/// Answers one request against the host, from a sender the daemon learned
/// `peer` about, making a read of code now ([`answer_or_defer`] hands it back
/// to run apart). The error stops the daemon: an event could not be logged.
pub fn answer(
    host: &mut Host,
    now_ms: u64,
    request: &Request,
    peer: &Peer,
) -> Result<Reply, String> {
    answer_or_defer(host, now_ms, request, peer).map(Answered::wait)
}

/// Answers one request against the host, from a sender the daemon learned
/// `peer` about. The sender is checked first ([`temet_work_core::World::admit`]).
/// `change`, `show`, `search` and `screen` come back as work to run away from
/// the loop, since they may fetch from a code host or ask a terminal's runner.
/// The error stops the daemon: an event could not be logged.
pub fn answer_or_defer(
    host: &mut Host,
    now_ms: u64,
    request: &Request,
    peer: &Peer,
) -> Result<Answered, String> {
    let refused = |why| Ok(Answered::now(Reply::Refused { why }));
    // The window's Add project: run as `temet-work add` runs, away from the
    // loop, since it reads a repository and may clone, push and write the
    // machine file (`crate::onboard`).
    if matches!(
        request.command,
        temet_work_core::Command::ReadRepo { .. } | temet_work_core::Command::AddProject { .. }
    ) {
        if let Err(why) = host
            .world()
            .admit(&sender_of(request, peer), &request.command)
        {
            return refused(why);
        }
        if let Err(why) = host.world().events(request.by.as_ref(), &request.command) {
            return refused(why);
        }
        let command = request.command.clone();
        return Ok(Answered::Later(Box::new(
            move || match crate::onboard::answer(&command, &crate::onboard::Cli) {
                Ok(text) => Reply::Done { text },
                Err(why) => Reply::Refused { why },
            },
        )));
    }
    let waits = matches!(
        request.command,
        temet_work_core::Command::File { .. }
            | temet_work_core::Command::Depend { .. }
            | temet_work_core::Command::Refine { .. }
            | temet_work_core::Command::Ready { .. }
    );
    if waits {
        if let Err(why) = host
            .world()
            .admit(&sender_of(request, peer), &request.command)
        {
            return refused(why);
        }
        return match &request.command {
            temet_work_core::Command::File { .. } => file(host, now_ms, request),
            temet_work_core::Command::Depend { .. } => depend(host, now_ms, request),
            temet_work_core::Command::Ready { .. } => ready(host, now_ms, request, peer),
            _ => refine(host, now_ms, request),
        };
    }
    // History that names an issue the daemon never took in, as one closed
    // before it started, waits for the issue to be read from its tracker.
    if let Some(read) = host
        .world()
        .unread_issue(request.by.as_ref(), &request.command)
    {
        if let Err(why) = host
            .world()
            .admit(&sender_of(request, peer), &request.command)
        {
            return refused(why);
        }
        return read_issue_first(host, now_ms, request, peer, &read);
    }
    // A screen asks the terminal's runner, so it is read away from the loop
    // like code is.
    let screen = matches!(request.command, temet_work_core::Command::Screen { .. });
    if !request.command.read_by_a_part() && !screen {
        return answer_here(host, now_ms, request, peer).map(Answered::now);
    }
    if let Err(why) = host
        .world()
        .admit(&sender_of(request, peer), &request.command)
    {
        return refused(why);
    }
    // The loop checks the issue or project is known before a part reads it.
    if let Err(why) = host.world().events(request.by.as_ref(), &request.command) {
        return refused(why);
    }
    let answer = match &request.command {
        temet_work_core::Command::Screen { agent } => host.screen(agent),
        command => host.read(command),
    };
    // A repository's state is JSON, and goes out as JSON.
    let repo = matches!(request.command, temet_work_core::Command::Repo { .. });
    let reply = move |read: Result<String, String>| match read {
        Ok(text) if repo => match serde_json::from_str(&text) {
            Ok(state) => Reply::Repo { state },
            Err(e) => Reply::Refused {
                why: format!("the repository's state is not JSON: {e}"),
            },
        },
        Ok(text) => Reply::Done { text },
        Err(why) => Reply::Refused { why },
    };
    Ok(match answer {
        Ok(temet_work_core::Answer::Now(text)) => Answered::now(reply(Ok(text))),
        Ok(temet_work_core::Answer::Later(work)) => {
            Answered::Later(Box::new(move || reply(work())))
        }
        Ok(temet_work_core::Answer::Future(future)) => {
            Answered::Future(Box::pin(async move { reply(future.await) }))
        }
        Err(why) => Answered::now(Reply::Refused { why }),
    })
}

/// Where the write `id` is, as the `write` command answers.
fn write_reply(host: &Host, id: &str) -> Reply {
    match host.world().writes.get(id) {
        Some(w) => Reply::Write {
            id: id.to_string(),
            progress: w.progress.clone(),
        },
        None => Reply::Refused {
            why: format!("there is no write {id}"),
        },
    }
}

/// The refusal of a client's record and text commands by a daemon with no
/// store, which keeps no body or text to read back.
pub(crate) const NO_RECORD_STORE: &str =
    "this daemon keeps no store, so it keeps no records or texts";

/// Answers a request that reads no code, now.
fn answer_here(
    host: &mut Host,
    now_ms: u64,
    request: &Request,
    peer: &Peer,
) -> Result<Reply, String> {
    let sender = sender_of(request, peer);
    if let Err(why) = host.world().admit(&sender, &request.command) {
        return Ok(Reply::Refused { why });
    }
    // What `status` shows of the accounts' windows is as of now.
    host.set_clock(now_ms);
    if let Some(reply) = host.step_command(now_ms, request.by.as_ref(), &request.command) {
        return reply;
    }
    if let Some(reply) = host.record_command(now_ms, request.by.as_ref(), &request.command) {
        return reply;
    }
    if let Some(reply) = host.lease_command(now_ms, request.by.as_ref(), &request.command) {
        return reply;
    }
    // A note on a done issue waits for the notes its store keeps of it.
    if let Some(why) = host.rows_wait(request.by.as_ref(), &request.command) {
        return Ok(Reply::Refused { why });
    }
    match host.world().events(request.by.as_ref(), &request.command) {
        Err(why) => Ok(Reply::Refused { why }),
        Ok(events) if events.is_empty() => Ok(match &request.command {
            // Sent before: where the first is.
            temet_work_core::Command::Write { id, .. } => write_reply(host, id),
            temet_work_core::Command::Settings { target, role } => {
                match temet_work_core::text::settings(host.world(), target, *role) {
                    Ok(text) => Reply::Done { text },
                    Err(why) => Reply::Refused { why },
                }
            }
            temet_work_core::Command::View | temet_work_core::Command::Watch => Reply::View {
                view: temet_work_core::View::new(host.world(), host.problems()),
            },
            temet_work_core::Command::Issue { issue } => Reply::Done {
                text: temet_work_core::text::issue(host.world(), issue, &host.issue_text(issue))
                    .unwrap_or_default(),
            },
            temet_work_core::Command::Closed { group } => Reply::Done {
                text: temet_work_core::text::closed(host.world(), group).unwrap_or_default(),
            },
            // Sent before: the note is kept already.
            temet_work_core::Command::Note { issue, id, .. } => Reply::Done {
                text: format!("note {id} is recorded on {issue}"),
            },
            // An open issue's notes are all in the world; the daemon reads a
            // done issue's, a search, a timeline and decisions from its store
            // (`Daemon::with_the_store`), and without one says what it holds.
            temet_work_core::Command::Notes {
                issue: Some(issue),
                kind,
                stage,
                ..
            } => {
                let notes: Vec<temet_work_core::model::Note> = host
                    .world()
                    .notes_on(issue)
                    .into_iter()
                    .filter(|n| kind.as_ref().is_none_or(|k| n.kind.name() == k))
                    .filter(|n| stage.as_ref().is_none_or(|s| n.stage.as_ref() == Some(s)))
                    .cloned()
                    .collect();
                Reply::Done {
                    text: temet_work_core::text::notes_page(&notes, "", None),
                }
            }
            // A client's records and texts keep their bodies and texts in the
            // store; the daemon reads them there (`Daemon::client_records`).
            temet_work_core::Command::Records { .. } | temet_work_core::Command::Text { .. } => {
                Reply::Refused {
                    why: NO_RECORD_STORE.into(),
                }
            }
            temet_work_core::Command::Notes { .. }
            | temet_work_core::Command::Timeline { .. }
            | temet_work_core::Command::Scores { .. } => Reply::Done {
                text: "this daemon keeps no store, so it has no history to read\n".into(),
            },
            // With no store to fold the scores from, the arms so far show
            // joined and done members only (`Daemon::experiments_answer`).
            temet_work_core::Command::Experiments => Reply::Done {
                text: temet_work_core::text::experiments_page(host.world(), None),
            },
            // The same set again, or one older than the workflow kept.
            temet_work_core::Command::SetWorkflow { issue, at_ms, .. } => Reply::Done {
                text: match host.world().set_workflow(None, &request.command) {
                    Ok(set) => temet_work_core::workflow::unchanged(issue, *at_ms, &set),
                    Err(why) => return Ok(Reply::Refused { why }),
                },
            },
            // Every issue's workflow is in the world, a done issue's too.
            temet_work_core::Command::Workflow { issue, project } => Reply::Workflow {
                workflows: host.world().workflows_of(issue.as_ref(), project.as_ref()),
            },
            temet_work_core::Command::Decisions { issue, .. } => {
                let made: Vec<temet_work_core::model::Decision> = host
                    .world()
                    .decisions
                    .values()
                    .filter(|d| d.issue == *issue)
                    .cloned()
                    .collect();
                Reply::Done {
                    text: temet_work_core::text::decisions_page(issue, &made, None),
                }
            }
            _ => Reply::Done {
                text: temet_work_core::text::text(host.world(), host.problems()),
            },
        }),
        Ok(events) => {
            let changed = changed_setting(&request.command, events.first());
            // What a move drops, read before it is applied.
            let dropped = match &request.command {
                temet_work_core::Command::Move { issue, .. } => host.world().open_pulls(issue),
                _ => Vec::new(),
            };
            // Said from the world before the change, which names the agents
            // the change takes off and starts.
            let moved = assignment(host.world(), &request.command);
            let decided = events.iter().find_map(|e| match e {
                temet_work_core::Event::DecisionMade { decision } => Some(decision.id),
                _ => None,
            });
            let sent = events.iter().find_map(|e| match e {
                temet_work_core::Event::MessageSent { message } => {
                    Some(temet_work_core::text::sent(host.world(), message))
                }
                _ => None,
            });
            for event in events {
                host.handle(now_ms, event)?;
            }
            if let temet_work_core::Command::Write { id, .. } = &request.command {
                return Ok(write_reply(host, id));
            }
            if let Some(text) = changed.or(moved) {
                return Ok(Reply::Done { text });
            }
            match &request.command {
                temet_work_core::Command::Choose { .. } => {
                    if let Some(id) = decided {
                        return Ok(Reply::Done {
                            text: format!("decision {} is recorded", id.0),
                        });
                    }
                }
                temet_work_core::Command::Note { issue, id, .. } => {
                    return Ok(Reply::Done {
                        text: format!("note {id} is recorded on {issue}"),
                    });
                }
                temet_work_core::Command::Tell { .. } => {
                    if let Some(text) = sent {
                        return Ok(Reply::Done { text });
                    }
                }
                temet_work_core::Command::Overturn {
                    decision, option, ..
                } => {
                    return Ok(Reply::Done {
                        text: format!("decision {} is overturned to option {option}", decision.0),
                    });
                }
                temet_work_core::Command::Proposal { rule, keep } => {
                    let state = if *keep { "kept" } else { "dropped" };
                    return Ok(Reply::Done {
                        text: format!("rule {} is {state}", rule.0),
                    });
                }
                temet_work_core::Command::Trial { rule } => {
                    let trial = host.world().rules.get(rule).and_then(|r| r.trial.as_ref());
                    return Ok(Reply::Done {
                        text: match trial {
                            Some(t) => format!(
                                "rule {} is on trial for {} issues of {}",
                                rule.0, t.size, t.group
                            ),
                            None => format!("rule {} is on trial", rule.0),
                        },
                    });
                }
                temet_work_core::Command::SetWorkflow { issue, .. } => {
                    return Ok(Reply::Done {
                        text: temet_work_core::workflow::kept(issue),
                    });
                }
                temet_work_core::Command::Hold => {
                    return Ok(Reply::Done {
                        text: "held: no issue is taken and no investigation starts; an issue \
                               with nothing merged gets no new agent, fix, review or merge, and \
                               agents at work finish their turn. temet-work resume lifts it"
                            .into(),
                    });
                }
                temet_work_core::Command::Resume => {
                    return Ok(Reply::Done {
                        text: "resumed: work starts again".into(),
                    });
                }
                temet_work_core::Command::Move { issue, .. } => {
                    return Ok(Reply::Done {
                        text: temet_work_core::text::moved(host.world(), issue, &dropped),
                    });
                }
                temet_work_core::Command::Stop { agent } => {
                    return Ok(Reply::Done {
                        text: stopped_reply(host, agent),
                    });
                }
                temet_work_core::Command::Start { issue } => {
                    return Ok(Reply::Done {
                        text: started_reply(host.world(), issue),
                    });
                }
                temet_work_core::Command::Investigated { group } => {
                    let filed = host
                        .world()
                        .investigations
                        .get(group)
                        .map_or(0, |i| i.filed.len());
                    return Ok(Reply::Done {
                        text: format!(
                            "the investigation for {group} has ended with {filed} issue{} filed; \
                             your session is stopped",
                            if filed == 1 { "" } else { "s" }
                        ),
                    });
                }
                _ => (),
            };
            Ok(Reply::Done {
                text: stage_reply(host.world(), &request.command),
            })
        }
    }
}

/// The reply to a command that moved an issue: the stage it is at now.
fn stage_reply(world: &temet_work_core::World, command: &temet_work_core::Command) -> String {
    command
        .issue()
        .and_then(|i| world.issues.get(i))
        .map_or_else(
            || "done".to_string(),
            |i| format!("{} is {}", i.id, temet_work_core::text::stage(i.stage)),
        )
}

/// Carries out an author's ready. The world's check gives the events; the
/// pull request ready among them waits on the part that reads pull requests
/// ([`temet_work_core::Effect::CheckReady`]), which refuses one whose change
/// adds, edits or removes a file under `.temet-work/` and otherwise logs it,
/// and the rest are logged after it. In a build where no part carries the
/// check, such as one without the code host, the events are logged as before.
/// The reply on success is the issue's stage.
fn ready(host: &mut Host, now_ms: u64, request: &Request, peer: &Peer) -> Result<Answered, String> {
    use temet_work_core::{Effect, Event};
    let events = match host.world().events(request.by.as_ref(), &request.command) {
        Ok(events) => events,
        Err(why) => return Ok(Answered::now(Reply::Refused { why })),
    };
    let Some(at) = events
        .iter()
        .position(|e| matches!(e, Event::PullRequestReady { .. }))
    else {
        return answer_here(host, now_ms, request, peer).map(Answered::now);
    };
    let check = Effect::CheckReady {
        event: Box::new(events[at].clone()),
    };
    // What the host answers when no part carries the check out
    // (`Host::perform`).
    let no_part = temet_work_core::host::no_part(&check);
    let performed = host.perform(now_ms, &check)?;
    let command = request.command.clone();
    after(
        host,
        now_ms,
        performed,
        Box::new(move |host, now_ms, result| {
            let rest: Vec<Event> = match result {
                // The part logged the pull request ready.
                Ok(_) => events
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, e)| (i != at).then_some(e))
                    .collect(),
                Err(why) if why == no_part => events,
                Err(why) => return Ok(Answered::now(Reply::Refused { why })),
            };
            for event in rest {
                host.handle(now_ms, event)?;
            }
            Ok(Answered::now(Reply::Done {
                text: stage_reply(host.world(), &command),
            }))
        }),
    )
}

/// The reply to a person's stop of `agent`, once the daemon has asked for it:
/// its terminal is being stopped, what that holds back, and, when the first try
/// failed, why and that the daemon tries again.
fn stopped_reply(host: &Host, agent: &temet_work_core::ids::AgentId) -> String {
    let world = host.world();
    let a = world.agents.get(agent);
    let held_back = match a.and_then(|a| a.issue.as_ref()) {
        Some(issue) => format!(
            "no agent starts on {issue} until temet-work start {issue}; its other agents carry \
             on, and its merge still runs"
        ),
        None => format!(
            "its investigation ends with its session, and {}'s next investigation waits \
             investigate_every",
            a.map_or_else(String::new, |a| a.group.to_string())
        ),
    };
    let stop = temet_work_core::Effect::StopAgent {
        agent: agent.clone(),
    };
    let tries = match host.problems().get(&stop.describe()) {
        Some(why) => format!(
            ". The first try failed ({why}); the daemon tries again a minute after each try, and \
             Problems lists it until it works"
        ),
        None => String::new(),
    };
    format!("{agent}'s terminal is being stopped: {held_back}{tries}")
}

/// The reply to a person's start of `issue`: agents start on it again, and an
/// agent a person stopped that still runs is stopped first.
fn started_reply(world: &temet_work_core::World, issue: &temet_work_core::ids::IssueId) -> String {
    let running: Vec<String> = world
        .agents
        .values()
        .filter(|a| {
            a.issue.as_ref() == Some(issue)
                && a.state != temet_work_core::model::AgentState::Ended
                && world.person_stopped(&a.id).is_some()
        })
        .map(|a| a.id.to_string())
        .collect();
    let after = if running.is_empty() {
        String::new()
    } else {
        format!(
            ", once {} {} ended: the daemon still stops what a person stopped",
            running.join(" and "),
            if running.len() == 1 { "has" } else { "have" }
        )
    };
    format!("started: the next round starts what {issue} needs{after}")
}

/// What a person's accepted `assign` or `unassign` did, worked out from the world
/// before it: which agent moved or was taken off, which agent the issue had in
/// its place, and which issue gets a fresh agent, now or once the stopped one has
/// ended. `None` for any other command.
fn assignment(
    world: &temet_work_core::World,
    command: &temet_work_core::Command,
) -> Option<String> {
    use temet_work_core::{Command, World};
    let (issue, agent, assign) = match command {
        Command::Assign { issue, agent } => (issue, agent, true),
        Command::Unassign { issue, agent } => (issue, agent, false),
        _ => return None,
    };
    let a = world.agents.get(agent)?;
    let role = a.role.name();
    let needs = |id| {
        world
            .issues
            .get(id)
            .and_then(World::stage_needs)
            .is_some_and(|r| r == a.role)
    };
    if !assign {
        let after = if needs(issue) {
            format!("once it has ended, {issue} gets a fresh {role}")
        } else {
            format!("{issue} needs no {role} now, so none starts")
        };
        return Some(format!(
            "{agent} is unassigned from {issue} and its session is being stopped; {after}"
        ));
    }
    let from = a.issue.as_ref()?;
    let had: Vec<String> = world
        .agents
        .values()
        .filter(|o| o.id != *agent && o.role == a.role && o.works_on(issue))
        .map(|o| o.id.to_string())
        .collect();
    let had = match had.as_slice() {
        [] => String::new(),
        [one] => format!("; {one}, its {role} until now, is unassigned and stopped"),
        many => format!(
            "; {}, its {role}s until now, are unassigned and stopped",
            many.join(", ")
        ),
    };
    let fresh = if needs(from) {
        format!("; {from} gets a fresh {role}")
    } else {
        String::new()
    };
    Some(format!(
        "{agent} works on {issue} now, moved from {from}; it hears its brief for {issue} when its \
         turn ends{had}{fresh}"
    ))
}

/// The daemon's request log: who sent a command and what came of it. A command
/// that only reads and was answered has no line, so the app's `view` once a
/// second does not bury the commands that changed something or were refused.
pub fn request_line(request: &Request, reply: &Reply) -> Option<String> {
    let came_of_it = match reply {
        Reply::Refused { why } => format!("refused: {why}"),
        Reply::Write { id, progress } => {
            let state = serde_json::to_value(progress)
                .ok()
                .and_then(|v| v["state"].as_str().map(str::to_string))
                .unwrap_or_default();
            format!("write {id} {state}")
        }
        Reply::Steps { steps } if request.command.changes() => {
            let named: Vec<String> = steps
                .iter()
                .map(|s| format!("{} step {}", s.issue, s.step))
                .collect();
            format!("steps {}", named.join(", "))
        }
        Reply::Records { records, .. } if request.command.changes() => {
            let named: Vec<String> = records
                .iter()
                .map(|r| format!("{}/{} at version {}", r.kind, r.key, r.version))
                .collect();
            format!("records {}", named.join(", "))
        }
        // A text's reply holds the text, which the log leaves out.
        Reply::Text { key, version, .. } if request.command.changes() => {
            format!("text {key} at version {version}")
        }
        Reply::Leases { leases } if request.command.changes() => {
            let named: Vec<String> = leases
                .iter()
                .map(|l| format!("{} {} epoch {}", l.project, l.named(), l.epoch))
                .collect();
            format!("leases {}", named.join(", "))
        }
        Reply::Done { .. } | Reply::View { .. } | Reply::Repo { .. } | Reply::Workflow { .. }
            if request.command.changes() =>
        {
            "done".to_string()
        }
        Reply::Done { .. }
        | Reply::View { .. }
        | Reply::Repo { .. }
        | Reply::Workflow { .. }
        | Reply::Steps { .. }
        | Reply::Notes { .. }
        | Reply::Records { .. }
        | Reply::Text { .. }
        | Reply::Leases { .. } => {
            return None;
        }
    };
    // The variant's name alone: its fields may be long.
    let debug = format!("{:?}", request.command);
    Some(format!(
        "request: by={} {} -> {came_of_it}",
        request.by.as_ref().map_or("none", |a| a.0.as_str()),
        debug.split([' ', '{', '(']).next().unwrap_or_default(),
    ))
}

/// Carries out a person's refine: a new title is written to the issue in its
/// tracker before anything is logged, and a tracker that refuses it or cannot be
/// reached refuses the whole refine with its reason. The reply says what changed,
/// and for a send which agents were stopped and which pull requests stay open on
/// the code host.
fn refine(host: &mut Host, now_ms: u64, request: &Request) -> Result<Answered, String> {
    let now = |reply| Ok(Answered::now(reply));
    let events = match host.world().events(request.by.as_ref(), &request.command) {
        Ok(events) => events,
        Err(why) => return now(Reply::Refused { why }),
    };
    let Some(issue) = request.command.issue().cloned() else {
        return now(Reply::Refused {
            why: "refine names no issue".into(),
        });
    };
    if events.is_empty() {
        return now(Reply::Done {
            text: format!("nothing changed on {issue}"),
        });
    }
    retitle_then_refine(host, now_ms, events, issue, 0)
}

/// Sets in the tracker the title of each of `events` from the `from`th on that
/// changes one, each once the one before is set, then logs `events` and
/// answers what changed. A tracker that refuses a title refuses the refine,
/// and nothing is logged.
fn retitle_then_refine(
    host: &mut Host,
    now_ms: u64,
    events: Vec<temet_work_core::Event>,
    issue: temet_work_core::ids::IssueId,
    from: usize,
) -> Result<Answered, String> {
    use temet_work_core::{Effect, Event};
    let next = events
        .iter()
        .enumerate()
        .skip(from)
        .find_map(|(i, e)| match e {
            Event::Refined {
                issue,
                title: Some(title),
                ..
            } => Some((
                i,
                Effect::Retitle {
                    issue: issue.clone(),
                    title: title.clone(),
                },
            )),
            _ => None,
        });
    let Some((i, retitle)) = next else {
        let before = host.world().clone();
        for event in events {
            host.handle(now_ms, event)?;
        }
        return Ok(Answered::now(Reply::Done {
            text: temet_work_core::text::refined(&before, host.world(), &issue),
        }));
    };
    let performed = host.perform(now_ms, &retitle)?;
    after(
        host,
        now_ms,
        performed,
        Box::new(move |host, now_ms, result| match result {
            Err(why) => Ok(Answered::now(Reply::Refused { why })),
            Ok(_) => retitle_then_refine(host, now_ms, events, issue, i + 1),
        }),
    )
}

/// Links an issue in its tracker as blocked by each issue a `depend` names that
/// it does not wait for yet, one link once the one before is answered. Each
/// link made reaches the world at once, as the issue synced. The reply says
/// which were linked and, for each the tracker did not make, why; a depend
/// whose links all failed is refused.
fn depend(host: &mut Host, now_ms: u64, request: &Request) -> Result<Answered, String> {
    let links = match host
        .world()
        .depending(request.by.as_ref(), &request.command)
    {
        Ok(links) => links,
        Err(why) => return Ok(Answered::now(Reply::Refused { why })),
    };
    let temet_work_core::Command::Depend { issue, .. } = &request.command else {
        return Ok(Answered::now(Reply::Refused {
            why: "depend names no issue".into(),
        }));
    };
    if links.is_empty() {
        return Ok(Answered::now(Reply::Done {
            text: format!("nothing changed: {issue} waits for each of them already"),
        }));
    }
    link_each(host, now_ms, issue.clone(), links, Vec::new(), Vec::new())
}

/// Carries out the first of `links`, then the rest, keeping what was `linked`
/// and what was not, with why; answers once none is left.
fn link_each(
    host: &mut Host,
    now_ms: u64,
    issue: temet_work_core::ids::IssueId,
    mut links: Vec<temet_work_core::Effect>,
    mut linked: Vec<String>,
    mut unlinked: Vec<String>,
) -> Result<Answered, String> {
    if links.is_empty() {
        return Ok(Answered::now(depended(&issue, &linked, &unlinked)));
    }
    let link = links.remove(0);
    let on = match &link {
        temet_work_core::Effect::BlockedBy { on, .. } => on.to_string(),
        other => other.describe(),
    };
    let performed = host.perform(now_ms, &link)?;
    after(
        host,
        now_ms,
        performed,
        Box::new(move |host, now_ms, result| {
            match result {
                Ok(_) => linked.push(on),
                Err(why) => unlinked.push(format!("{on}: {why}")),
            }
            link_each(host, now_ms, issue, links, linked, unlinked)
        }),
    )
}

/// The reply to a `depend`, from the links made and those that failed with why.
fn depended(
    issue: &temet_work_core::ids::IssueId,
    linked: &[String],
    unlinked: &[String],
) -> Reply {
    let failed = if unlinked.is_empty() {
        String::new()
    } else {
        format!(
            "; its tracker did not link it as blocked by {}",
            unlinked.join("; ")
        )
    };
    if linked.is_empty() {
        return Reply::Refused {
            why: format!("{issue} was not linked{failed}"),
        };
    }
    Reply::Done {
        text: format!(
            "{issue} is linked in its tracker as blocked by {}{failed}",
            linked.join(", ")
        ),
    }
}

/// Files an issue for an investigator through the tracker, links it as blocked
/// by each issue it depends on, and answers with the new issue's id, the links
/// the tracker did not make, and how a later issue that waits for it is filed.
fn file(host: &mut Host, now_ms: u64, request: &Request) -> Result<Answered, String> {
    let effect = match host.world().filing(request.by.as_ref(), &request.command) {
        Ok(effect) => effect,
        Err(why) => return Ok(Answered::now(Reply::Refused { why })),
    };
    let performed = host.perform(now_ms, &effect)?;
    after(
        host,
        now_ms,
        performed,
        Box::new(|_, _, result| Ok(Answered::now(filed(result)))),
    )
}

/// The reply to a filing, from the events it led to or why it failed.
fn filed(result: Result<Vec<temet_work_core::Event>, String>) -> Reply {
    let events = match result {
        Ok(events) => events,
        Err(why) => return Reply::Refused { why },
    };
    let Some((issue, milestone, unlinked)) = events.iter().find_map(|e| match e {
        temet_work_core::Event::IssueFiled {
            issue,
            milestone,
            unlinked,
            ..
        } => Some((issue, milestone, unlinked)),
        _ => None,
    }) else {
        return Reply::Refused {
            why: "the tracker filed nothing".into(),
        };
    };
    let waits: Vec<String> = events
        .iter()
        .find_map(|e| match e {
            temet_work_core::Event::IssueSynced {
                issue: synced,
                depends_on,
                ..
            } if synced == issue => Some(depends_on.iter().map(ToString::to_string).collect()),
            _ => None,
        })
        .unwrap_or_default();
    let milestone = milestone.as_ref().map_or_else(
        || " with no milestone".to_string(),
        |m| format!(" in milestone {m}"),
    );
    let waits = if waits.is_empty() {
        String::new()
    } else {
        format!(", blocked by {}", waits.join(", "))
    };
    let unlinked = if unlinked.is_empty() {
        String::new()
    } else {
        let each: Vec<String> = unlinked
            .iter()
            .map(|(on, why)| format!("{on} ({why}); retry: temet-work depend {issue} {on}"))
            .collect();
        format!(
            "; it stays filed, and its tracker did not link it as blocked by {}",
            each.join("; ")
        )
    };
    Reply::Done {
        text: format!(
            "filed {issue}{milestone}{waits}{unlinked}; an issue that waits for it is filed with \
             --depends-on {issue}"
        ),
    }
}

/// What a `set` or `unset` is answered with, read from the event it was recorded
/// as: an agent's value may be recorded for a role the command did not name.
fn changed_setting(
    command: &temet_work_core::Command,
    recorded: Option<&temet_work_core::Event>,
) -> Option<String> {
    use temet_work_core::{Command, Event};
    let for_role = |role: &Option<temet_work_core::model::Role>| {
        role.map_or_else(String::new, |r| format!(" for {}", r.name()))
    };
    match (command, recorded?) {
        (
            Command::Set { target, .. },
            Event::SettingSet {
                role, key, value, ..
            },
        ) => Some(format!("{key} is {value} at {target}{}", for_role(role))),
        (Command::Unset { target, .. }, Event::SettingUnset { role, key, .. }) => Some(format!(
            "{key} is no longer set at {target}{}",
            for_role(role)
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(value: Option<&str>) -> Result<(String, Option<String>), String> {
        // Reads the choice back through the Ssh fields by sending nothing: the
        // parse is checked through `describe`.
        transport_for(value, PathBuf::from("/s")).map(|t| t.describe())
    }

    #[test]
    fn unset_or_empty_is_the_local_socket() {
        assert_eq!(target(None), Ok(("local:/s".into(), None)));
        assert_eq!(target(Some("")), Ok(("local:/s".into(), None)));
    }

    #[test]
    fn ssh_takes_a_host_a_user_and_a_port() {
        assert_eq!(target(Some("ssh://omit")), Ok(("omit".into(), None)));
        assert_eq!(
            target(Some("ssh://dawid@omit:2222")),
            Ok(("dawid@omit".into(), Some("2222".into())))
        );
    }

    /// An `Ssh` to a host that does not exist, whose program is a shell script
    /// with this body. The second value is the script's path, removed with its
    /// folder by the caller.
    fn fake_ssh(name: &str, body: &str) -> (Ssh, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        // Under this checkout's build folder, never the shared temp folder.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/tmp/ssh-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        let script = dir.join("ssh");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let ssh = Ssh {
            target: "unseen-university.invalid".into(),
            port: None,
            socket: None,
            program: script.display().to_string(),
            deadline: SSH_DEADLINE,
            grace: SSH_OUTPUT_GRACE,
        };
        (ssh, script)
    }

    fn remove(script: &Path) {
        let _ = std::fs::remove_dir_all(script.parent().expect("dir"));
    }

    fn status(by: Option<String>) -> Request {
        Request::new(
            by.map(temet_work_core::ids::AgentId::new),
            temet_work_core::Command::Status,
        )
    }

    #[test]
    fn request_line_logs_changes_and_refusals_and_no_answered_read() {
        use temet_work_core::ids::{AgentId, IssueId};
        use temet_work_core::settings::Target;
        use temet_work_core::{Command, View, World};

        let line = |by: Option<&str>, command: Command, reply: &Reply| {
            request_line(&Request::new(by.map(AgentId::new), command), reply)
        };
        let done = Reply::Done {
            text: "all quiet".into(),
        };
        let refused = Reply::Refused {
            why: "the clacks are down".into(),
        };
        let view = Reply::View {
            view: View::new(&World::default(), &Default::default()),
        };
        let issue = || IssueId::new("ankh", "1");
        let screen = || Command::Screen {
            agent: AgentId::new("author-1"),
        };
        let plan = || Command::Plan {
            issue: issue(),
            plan: temet_work_core::model::Plan {
                checks: Vec::new(),
                repos: Vec::new(),
                settings: Default::default(),
                bug_test: None,
            },
        };
        let set = Command::Set {
            target: Target::Global,
            role: None,
            key: "model".into(),
            value: "sonnet".into(),
        };
        let settings = Command::Settings {
            target: Target::Global,
            role: None,
        };

        assert_eq!(line(None, Command::View, &view), None);
        assert_eq!(line(None, Command::Status, &done), None);
        let read = Command::Issue { issue: issue() };
        assert_eq!(line(Some("author-1"), read, &done), None);
        let closed = Command::Closed {
            group: temet_work_core::ids::GroupId::new("watch"),
        };
        assert_eq!(line(Some("investigator-1"), closed, &done), None);
        assert_eq!(line(None, screen(), &done), None);
        assert_eq!(line(None, settings, &done), None);

        for (by, command, name) in [
            (None, Command::View, "none View"),
            (Some("author-1"), Command::Status, "author-1 Status"),
            (Some("author-1"), screen(), "author-1 Screen"),
            (Some("refiner-1"), plan(), "refiner-1 Plan"),
        ] {
            assert_eq!(
                line(by, command, &refused),
                Some(format!(
                    "request: by={name} -> refused: the clacks are down"
                ))
            );
        }

        assert_eq!(
            line(Some("refiner-1"), plan(), &done).as_deref(),
            Some("request: by=refiner-1 Plan -> done")
        );
        assert_eq!(
            line(None, set, &done).as_deref(),
            Some("request: by=none Set -> done")
        );
    }

    #[test]
    fn the_daemon_answers_closed_with_the_issues_a_person_closed() {
        use temet_work_core::ids::{GroupId, IssueId, ProjectId};
        use temet_work_core::{Command, Event, World};

        let ankh = ProjectId::new("ankh");
        let sync = |closed| Event::IssueSynced {
            issue: IssueId::new("ankh", "3"),
            title: "Wind the clock".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 3,
            closed,
        };
        let (world, _) = World::replay(&[
            Event::ProjectAdded {
                project: ankh.clone(),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ankh],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            sync(false),
            sync(true),
        ]);
        let mut host = Host::new(world, Vec::new());
        let mut ask = |group: &str| {
            let group = GroupId::new(group);
            let request = Request::new(None, Command::Closed { group });
            answer(&mut host, 0, &request, &Peer::Person).expect("logged")
        };
        assert_eq!(
            ask("watch"),
            Reply::Done {
                text: "ankh#3 Wind the clock\n".into()
            }
        );
        assert_eq!(
            ask("guild"),
            Reply::Refused {
                why: "there is no group guild".into()
            }
        );
    }

    /// A person-token file no test makes.
    const NO_PERSON: &str = "/nonexistent/temet-work/person-token";

    fn carrying(person: Option<&str>, command: temet_work_core::Command) -> Request {
        Request {
            person: person.map(String::from),
            ..Request::new(None, command)
        }
    }

    #[test]
    fn a_request_is_the_persons_only_with_the_token_in_the_file_read_for_each_request() {
        use std::os::unix::fs::PermissionsExt;
        use temet_work_core::Command;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/tmp/peer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("person-token");
        crate::token::make_person(&file, false).expect("made");
        let token = crate::token::read_as(&file, crate::token::Kind::Person).expect("read");
        let hold = |person: Option<&str>| peer_of(&carrying(person, Command::Hold), &file);
        assert_eq!(hold(Some(&token)), Peer::Person);
        assert_eq!(hold(None), Peer::NONE);
        assert_eq!(hold(Some("")), Peer::NONE);
        let Peer::Unproven { why: Some(why) } = hold(Some("not-the-token")) else {
            panic!("{:?}", hold(Some("not-the-token")));
        };
        assert!(
            why.starts_with("it is not the token in the daemon's")
                && why.contains(&file.display().to_string()),
            "{why}"
        );
        // A read needs no token, and reads no file.
        assert_eq!(
            peer_of(&carrying(Some("not-the-token"), Command::Status), &file),
            Peer::NONE
        );
        // Made anew: the old token no longer counts and the new one does, with
        // no restart.
        crate::token::make_person(&file, true).expect("made anew");
        let new = crate::token::read_as(&file, crate::token::Kind::Person).expect("read");
        assert!(matches!(
            hold(Some(&token)),
            Peer::Unproven { why: Some(_) }
        ));
        assert_eq!(hold(Some(&new)), Peer::Person);
        // A file others may read refuses the request, naming the file.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let peer = hold(Some(&new));
        let Peer::Unproven { why: Some(why) } = &peer else {
            panic!("{peer:?}");
        };
        assert!(
            why.contains(&file.display().to_string()) && why.contains("0644"),
            "{why}"
        );
        let refused = temet_work_core::World::default()
            .admit(
                &sender_of(&carrying(Some(&new), Command::Hold), &peer),
                &Command::Hold,
            )
            .expect_err("refused");
        assert!(
            refused.contains(&file.display().to_string()) && refused.contains("0644"),
            "{refused}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_relay_marks_a_request_and_passes_anything_else_on() {
        let line = r#"{"by":"author-1","secret":"s","command":{"command":"status"}}"#;
        let marked: Request = serde_json::from_str(&relayed(line)).expect("a request");
        assert!(marked.relayed);
        assert_eq!(marked.secret.as_deref(), Some("s"));
        // It adds no person token, and keeps one the request carried.
        assert_eq!(marked.person, None);
        let hold = r#"{"by":null,"person":"p","command":{"command":"hold"}}"#;
        let marked: Request = serde_json::from_str(&relayed(hold)).expect("a request");
        assert_eq!(marked.person.as_deref(), Some("p"));
        // A request that says it was not relayed is marked all the same.
        let lying = r#"{"by":null,"relayed":false,"command":{"command":"status"}}"#;
        assert!(
            serde_json::from_str::<Request>(&relayed(lying))
                .expect("request")
                .relayed
        );
        assert_eq!(relayed("not json"), "not json");
    }

    #[test]
    fn a_request_without_the_new_fields_still_parses_and_debug_hides_the_secret() {
        let old: Request =
            serde_json::from_str(r#"{"by":"author-1","command":{"command":"status"}}"#)
                .expect("an old request");
        assert_eq!(old.secret, None);
        assert!(!old.relayed);
        assert_eq!(old.person, None);
        let mut new = old.clone();
        new.secret = Some("0123456789abcdef".into());
        new.person = Some("fedcba9876543210".into());
        let shown = format!("{new:?}");
        assert!(
            !shown.contains("0123456789abcdef")
                && !shown.contains("fedcba9876543210")
                && shown.matches("<hidden>").count() == 2,
            "{shown}"
        );
        // A request without a secret is sent as before.
        assert_eq!(
            serde_json::to_string(&old).expect("json"),
            r#"{"by":"author-1","command":{"command":"status"}}"#
        );
    }

    const REPLY: &str = r#"printf '{"reply":"done","text":"all quiet"}\n'"#;

    fn all_quiet() -> Result<Reply, String> {
        Ok(Reply::Done {
            text: "all quiet".into(),
        })
    }

    #[test]
    fn every_hop_limits_the_connect_and_the_silence_before_the_target() {
        let (ssh, script) = fake_ssh(
            "options",
            &format!("printf '%s\\n' \"$@\" >\"$0.args\"\n{REPLY}"),
        );
        let reply = ssh.send(&status(None));
        let args = std::fs::read_to_string(script.with_extension("args")).expect("args");
        remove(&script);
        assert_eq!(reply, all_quiet());
        let build = shell_word(crate::BUILD);
        let name = machine_name().expect("this machine's name");
        assert_eq!(
            args.lines().collect::<Vec<_>>(),
            [
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=10",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=2",
                "--",
                "unseen-university.invalid",
                "temet-work",
                "relay",
                "--build",
                &build,
                "--host",
                &name,
            ]
        );
    }

    /// A short, process-specific socket path, also in deeply nested worktrees.
    fn socket_at(name: &str) -> PathBuf {
        // Unix socket paths have a small fixed limit on Linux and macOS.
        let dir = PathBuf::from("/tmp");
        std::fs::create_dir_all(&dir).expect("scratch");
        let path = dir.join(format!("{}-{name}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    const STATUS: &str = r#"{"by":null,"command":{"command":"status"}}"#;

    /// What the relay writes back for a status request from `caller`.
    fn relayed_status(path: &Path, caller: Caller) -> Reply {
        let mut out = Vec::new();
        let input = format!("{STATUS}\n");
        assert_eq!(relay(path, caller, input.as_bytes(), &mut out), Ok(()));
        serde_json::from_slice(&out).expect("a reply")
    }

    fn at_octarine() -> Caller<'static> {
        Caller {
            build: Some("octarine"),
            host: Some("lancre"),
        }
    }

    #[test]
    fn the_socket_says_its_build_and_still_answers_the_next_request() {
        let path = socket_at("ask-build");
        let requests = listen(&path, Path::new(NO_PERSON)).expect("listen");
        let stream = UnixStream::connect(&path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("timeout");
        let mut replies = BufReader::new(&stream);
        let mut ask = |line: &str| {
            let reply = exchange(&stream, &mut replies, line)?;
            serde_json::from_str::<Reply>(&reply).map_err(|e| e.to_string())
        };
        // Answered with nothing reading the channel: the loop plays no part.
        assert_eq!(
            ask(r#"{"ask":"build"}"#),
            Ok(Reply::Done {
                text: crate::BUILD.into()
            })
        );
        let daemon = std::thread::spawn(move || {
            let pending = requests
                .recv_timeout(Duration::from_secs(1))
                .expect("a request");
            assert_eq!(pending.request, status(None));
            pending.answer(Reply::Done {
                text: "all quiet".into(),
            });
        });
        let reply = ask(STATUS);
        daemon.join().expect("daemon");
        let _ = std::fs::remove_file(&path);
        assert_eq!(reply, all_quiet());
    }

    #[test]
    fn a_request_sent_before_the_daemon_takes_its_socket_is_answered_on_it() {
        // The service manager's socket, bound while no daemon runs.
        let path = socket_at("handed-over");
        let held = UnixListener::bind(&path).expect("bind");
        let stream = UnixStream::connect(&path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("timeout");
        (&stream)
            .write_all(format!("{STATUS}\n").as_bytes())
            .expect("sent");
        let requests = listen_on(held, Path::new(NO_PERSON));
        let pending = requests
            .recv_timeout(Duration::from_secs(1))
            .expect("the queued request");
        assert_eq!(pending.request, status(None));
        pending.answer(Reply::Done {
            text: "all quiet".into(),
        });
        let mut reply = String::new();
        BufReader::new(&stream)
            .read_line(&mut reply)
            .expect("a reply");
        assert!(path.exists(), "the owner's socket stays where it put it");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            serde_json::from_str::<Reply>(&reply).map_err(|e| e.to_string()),
            all_quiet()
        );
    }

    #[test]
    fn a_socket_that_takes_the_request_and_never_answers_is_given_up_on() {
        // A service manager's socket whose daemon cannot start: the connection waits.
        let path = socket_at("never-answers");
        let _held = UnixListener::bind(&path).expect("bind");
        let sent = send_within(&path, &status(None), Duration::from_millis(20));
        let _ = std::fs::remove_file(&path);
        let why = sent.expect_err("no answer");
        assert!(why.contains("did not answer within 0.02 s"), "{why}");
    }

    /// A daemon that reads one line on each of `drops + 1` connections, closes
    /// the first `drops` without answering and answers the last done. Joining
    /// it gives the lines it got.
    fn dropping(path: &Path, drops: usize) -> std::thread::JoinHandle<Vec<String>> {
        let listener = UnixListener::bind(path).expect("bind");
        std::thread::spawn(move || {
            let mut lines = Vec::new();
            for n in 0..=drops {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut line = String::new();
                BufReader::new(stream.try_clone().expect("clone"))
                    .read_line(&mut line)
                    .expect("a line");
                lines.push(line.trim_end().to_string());
                // The last connection may be the test's own, already closed.
                if n == drops {
                    let _ = writeln!(stream, r#"{{"reply":"done","text":"noted"}}"#);
                }
            }
            lines
        })
    }

    fn note(id: &str) -> Request {
        Request {
            by: None,
            secret: None,
            relayed: false,
            person: None,
            command: temet_work_core::Command::Note {
                issue: temet_work_core::ids::IssueId::new("ankh", "1"),
                id: id.into(),
                kind: "finding".into(),
                text: "The clock is wound backwards".into(),
                replaces: None,
                step: None,
            },
        }
    }

    #[test]
    fn a_note_whose_answer_is_lost_is_sent_once_more_with_the_same_id() {
        let id = "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b";
        let path = socket_at("note-lost-once");
        let daemon = dropping(&path, 1);
        let local = Local { path: path.clone() };
        let reply = send_request(&local, &note(id));
        let lines = daemon.join().expect("daemon");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            reply,
            Ok(Reply::Done {
                text: "noted".into()
            })
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], lines[1], "the same request, with the same id");
        assert!(lines[0].contains(id), "{lines:?}");

        // Lost twice, it says so with the id to send it again with.
        let path = socket_at("note-lost-twice");
        let daemon = dropping(&path, 2);
        let local = Local { path: path.clone() };
        let why = send_request(&local, &note(id)).expect_err("lost twice");
        drop(UnixStream::connect(&path));
        let lines = daemon.join().expect("daemon");
        let _ = std::fs::remove_file(&path);
        assert!(why.starts_with(ANSWER_LOST), "{why}");
        assert!(why.contains(&format!("give --id {id}")), "{why}");
        assert_eq!(lines.len(), 3, "{lines:?}");

        // Any other request is sent once.
        let path = socket_at("status-lost");
        let daemon = dropping(&path, 1);
        let local = Local { path: path.clone() };
        let why = send_request(&local, &status(None)).expect_err("lost");
        drop(UnixStream::connect(&path));
        let lines = daemon.join().expect("daemon");
        let _ = std::fs::remove_file(&path);
        assert!(why.starts_with(ANSWER_LOST), "{why}");
        assert!(!why.contains("--id"), "{why}");
        assert_eq!(lines.len(), 2, "the second connection is the test's own");
        assert_eq!(lines[1], "", "{lines:?}");
    }

    /// A daemon that takes one connection, closes its listener, and answers each
    /// line on that connection with what `reply` makes of it. Joining it gives
    /// the lines it got.
    fn one_connection(
        path: &Path,
        reply: impl Fn(&str) -> &'static str + Send + 'static,
    ) -> std::thread::JoinHandle<Vec<String>> {
        let listener = UnixListener::bind(path).expect("bind");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            drop(listener);
            let lines = BufReader::new(stream.try_clone().expect("clone")).lines();
            lines
                .map(|line| {
                    let line = line.expect("a line");
                    writeln!(stream, "{}", reply(&line)).expect("reply");
                    line
                })
                .collect()
        })
    }

    #[test]
    fn the_relay_asks_and_sends_the_request_on_one_connection() {
        let path = socket_at("one-connection");
        let daemon = one_connection(&path, |line| {
            if line == r#"{"ask":"build"}"# {
                r#"{"reply":"done","text":"octarine"}"#
            } else {
                r#"{"reply":"done","text":"all quiet"}"#
            }
        });
        let reply = relayed_status(&path, at_octarine());
        let lines = daemon.join().expect("daemon");
        let again = UnixStream::connect(&path);
        let _ = std::fs::remove_file(&path);
        assert_eq!(Ok(reply), all_quiet());
        assert_eq!(lines, [r#"{"ask":"build"}"#.to_string(), relayed(STATUS)]);
        assert!(again.is_err(), "a second connection was taken");
    }

    #[test]
    fn a_daemon_that_does_not_say_its_build_is_sent_no_request() {
        let path = socket_at("older-daemon");
        // What a daemon from before the question says to a line it cannot read.
        let daemon = one_connection(
            &path,
            |_| r#"{"reply":"refused","why":"not a request: missing field `command`"}"#,
        );
        let reply = relayed_status(&path, at_octarine());
        let lines = daemon.join().expect("daemon");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            reply,
            Reply::Refused {
                why: format!(
                    "the daemon at {} does not say its build: it was started from an older temet-work; restart it",
                    path.display()
                )
            }
        );
        assert_eq!(lines, [r#"{"ask":"build"}"#]);
    }

    #[test]
    fn relay_asks_the_daemon_its_build_to_refuse_a_caller_that_sends_none() {
        let path = socket_at("no-build");
        let requests = listen_as(&path, "octarine", Path::new(NO_PERSON)).expect("listen");
        let reply = relayed_status(&path, Caller::default());
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            reply,
            Reply::Refused {
                why: "temet-work on the other machine is build unknown, the daemon is build octarine: update it".into()
            }
        );
        assert!(requests.try_recv().is_err(), "the request was forwarded");
    }

    #[test]
    fn a_hop_that_never_answers_is_killed_at_the_deadline() {
        let (mut ssh, script) = fake_ssh("silent", "echo $$ >\"$0.pid\"\nexec sleep 30");
        ssh.deadline = Duration::from_millis(100);
        let started = Instant::now();
        // More than a pipe holds, and never read: writing it must not block either.
        let reply = ssh.send(&status(Some("x".repeat(1 << 20))));
        let took = started.elapsed();
        // On macOS the script is sometimes killed at the deadline before it has
        // written its pid, and then no process of it is left to look for.
        let pid = std::fs::read_to_string(script.with_extension("pid")).ok();
        if cfg!(target_os = "linux") {
            assert!(pid.is_some(), "the script wrote its pid");
        }
        remove(&script);
        assert_eq!(
            reply,
            Err("ssh unseen-university.invalid: no answer within 0.1 s".to_string())
        );
        assert!(took < Duration::from_millis(900), "{took:?}");
        if let Some(pid) = pid {
            // `kill -0` still succeeds for a child that was killed and never reaped.
            let alive = Command::new("kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .expect("kill");
            assert!(!alive.success(), "process {pid} is still there");
        }
    }

    #[test]
    fn a_chatty_hop_that_answers_in_time_returns_the_reply() {
        let (ssh, script) = fake_ssh(
            "chatty",
            &format!("head -c 1000000 /dev/zero >&2\ncat >/dev/null\n{REPLY}"),
        );
        let reply = ssh.send(&status(None));
        remove(&script);
        assert_eq!(reply, all_quiet());
    }

    #[test]
    fn a_reply_counts_when_a_process_left_behind_holds_the_pipe_open() {
        let (mut ssh, script) = fake_ssh(
            "lingering",
            &format!("sleep 5 >/dev/null &\necho $! >\"$0.pid\"\n{REPLY}"),
        );
        // The reply comes once the script exits, well inside the deadline, which
        // leaves room for macOS to check the new script before it first runs.
        ssh.deadline = Duration::from_secs(10);
        // The left-behind sleep holds the pipe well past this.
        ssh.grace = Duration::from_millis(50);
        let reply = ssh.send(&status(None));
        let pid = std::fs::read_to_string(script.with_extension("pid")).expect("pid");
        let _ = Command::new("kill").arg(pid.trim()).status();
        remove(&script);
        assert_eq!(reply, all_quiet());
    }

    #[test]
    fn an_unreachable_host_says_it_could_not_connect() {
        let (ssh, script) = fake_ssh(
            "unreachable",
            "echo 'ssh: Could not resolve hostname unseen-university.invalid' >&2\nexit 255",
        );
        let reply = ssh.send(&status(None));
        remove(&script);
        assert_eq!(
            reply,
            Err("ssh unseen-university.invalid: could not connect: ssh: Could not resolve hostname unseen-university.invalid".to_string())
        );
    }

    #[test]
    fn tcp_takes_a_host_and_a_port_and_an_ipv6_address_in_brackets() {
        assert_eq!(
            target(Some("tcp://100.64.0.2:7420")),
            Ok(("tcp://100.64.0.2:7420".into(), None))
        );
        assert_eq!(
            target(Some("tcp://[::1]:7420")),
            Ok(("tcp://[::1]:7420".into(), None))
        );
        assert_eq!(
            target(Some("tcp://hex.example.com:7420")),
            Ok(("tcp://hex.example.com:7420".into(), None))
        );
    }

    #[test]
    fn tcp_without_a_port_or_a_host_or_with_a_path_is_refused_naming_the_forms() {
        for bad in [
            "tcp://100.64.0.2",
            "tcp://100.64.0.2:",
            "tcp://:7420",
            "tcp://[]:7420",
            "tcp://100.64.0.2:7420/run/s.sock",
            "tcp://100.64.0.2:7420/",
            "tcp://100.64.0.2:port",
            "tcp://100.64.0.2:0",
            "tcp://100.64.0.2:70000",
            "tcp://::1:7420",
            "tcp://",
        ] {
            let e = target(Some(bad)).expect_err(bad);
            assert!(
                e.contains("TEMET_WORK_DAEMON") && e.contains("tcp://HOST:PORT"),
                "{bad}: {e}"
            );
        }
    }

    #[test]
    fn any_other_scheme_is_refused_naming_the_variable_and_the_forms() {
        let e = target(Some("http://x")).expect_err("refused");
        assert!(
            e.contains("TEMET_WORK_DAEMON")
                && e.contains("ssh://HOST")
                && e.contains("tcp://HOST:PORT"),
            "{e}"
        );
        assert!(target(Some("ssh://")).is_err());
        assert!(target(Some("ssh://-oProxyCommand=touch%20x")).is_err());
        assert!(target(Some("ssh://-oProxyCommand=x/run/s.sock")).is_err());
        assert_eq!(
            target(Some("ssh://omit/run/user/1000/temet-work/daemon.sock")),
            Ok(("omit/run/user/1000/temet-work/daemon.sock".into(), None))
        );
        assert_eq!(target(Some("ssh://omit/")), Ok(("omit".into(), None)));
    }

    fn watch_12() -> temet_work_core::ids::IssueId {
        temet_work_core::ids::IssueId::new("watch", "12")
    }

    /// watch#12 being worked on by author-1, in group night of project watch
    /// on the fake code host.
    fn working() -> temet_work_core::World {
        use temet_work_core::ids::{AgentId, GroupId, MachineId, ProjectId};
        use temet_work_core::model::{Role, Stage};
        use temet_work_core::{Event, World};

        let watch = ProjectId::new("watch");
        let (mut world, _) = World::replay(&[
            Event::ProjectAdded {
                project: watch.clone(),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::GroupCreated {
                group: GroupId::new("night"),
                name: "Night watch".into(),
                projects: vec![watch],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            Event::IssueSynced {
                issue: watch_12(),
                title: "A night shift on the rota".into(),
                milestone: None,
                depends_on: Vec::new(),
                order: 1,
                closed: false,
            },
            Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: AgentId::new("author-1"),
                group: GroupId::new("night"),
                role: Role::Author,
                issue: Some(watch_12()),
                machine: MachineId::new("morpork"),
                folder: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            },
        ]);
        world.issues.get_mut(&watch_12()).expect("issue").stage = Stage::Working;
        world
    }

    /// author-1's ready for watch#12 naming pull request `number`.
    fn ready_of(number: &str) -> Request {
        Request::new(
            Some(temet_work_core::ids::AgentId::new("author-1")),
            temet_work_core::Command::Ready {
                issue: watch_12(),
                pull: Some(number.into()),
                pulls: Default::default(),
                replies: Vec::new(),
            },
        )
    }

    #[test]
    fn ready_in_a_build_without_the_code_host_counts_as_before() {
        use temet_work_core::model::Stage;

        let mut host = Host::new(working(), Vec::new());
        let reply = answer(&mut host, 1, &ready_of("57"), &Peer::Person).expect("logged");
        assert_eq!(
            reply,
            Reply::Done {
                text: "watch#12 is in review, round 1".into()
            }
        );
        let issue = &host.world().issues[&watch_12()];
        assert_eq!(issue.stage, Stage::InReview { round: 1 });
        assert_eq!(
            issue
                .pulls
                .get(&temet_work_core::ids::ProjectId::new("watch")),
            Some(&"57".to_string())
        );
    }

    /// Runs git in `dir` with a fixed author and none of the person's hooks
    /// or signing.
    #[cfg(feature = "codehost")]
    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=Sam Vimes",
                "-c",
                "user.email=vimes@example.com",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .expect("git runs");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The watch repository in `dir`: main with a project file and the rota,
    /// and two pull requests from it, 57 editing the project file and 59 the
    /// rota.
    #[cfg(feature = "codehost")]
    fn watch_origin(dir: &Path) -> PathBuf {
        let repo = dir.join("watch");
        std::fs::create_dir_all(repo.join(".temet-work")).expect("repo");
        std::fs::create_dir_all(repo.join("src")).expect("src");
        let write = |path: &str, text: &str| std::fs::write(repo.join(path), text).expect("write");
        git(&repo, &["init", "--quiet", "-b", "main"]);
        write(".temet-work/config.toml", "[review]\nrounds = 2\n");
        write("src/rota.rs", "pub fn rota() {}\n");
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "--quiet", "-m", "The watch house"]);
        for (number, path, text) in [
            ("57", ".temet-work/config.toml", "[review]\nrounds = 1\n"),
            ("59", "src/rota.rs", "pub fn rota() { night() }\n"),
        ] {
            git(&repo, &["checkout", "--quiet", "--detach", "main"]);
            write(path, text);
            git(&repo, &["commit", "--quiet", "-am", "A change"]);
            git(
                &repo,
                &["update-ref", &format!("refs/pull/{number}/head"), "HEAD"],
            );
        }
        git(&repo, &["checkout", "--quiet", "main"]);
        repo
    }

    /// Answers `request` as the daemon does: a command that waits on a part's
    /// work is answered once the work the host hands out has run and been
    /// settled.
    #[cfg(feature = "codehost")]
    fn as_the_daemon(host: &mut Host, request: &Request) -> Reply {
        let mut answered = answer_or_defer(host, 1, request, &Peer::Person).expect("logged");
        loop {
            let Answered::Waiting { ticket, then } = answered else {
                return answered.wait();
            };
            let result = loop {
                let jobs = host.flush(1).expect("flushed").jobs;
                assert!(!jobs.is_empty(), "nothing to wait on");
                let mut got = None;
                for job in jobs {
                    for (t, result) in host.settle(1, job.run()).expect("settled") {
                        if t == ticket {
                            got = Some(result);
                        }
                    }
                }
                if let Some(result) = got {
                    break result;
                }
            };
            answered = then(host, 1, result).expect("logged");
        }
    }

    #[test]
    #[cfg(feature = "tracker")]
    fn history_naming_an_issue_never_taken_in_waits_for_it_to_be_read_from_its_tracker() {
        use temet_work_core::Command;
        use temet_work_core::ids::{IssueId, MachineId};
        use temet_work_core::model::{ImportedStep, Stage, StepKind, StepResult};

        let mut fake = tracker::FakeTracker::default();
        fake.issues.push((
            "ankh-morpork/watch".into(),
            tracker::TrackedIssue {
                key: "3".into(),
                title: "Light the lamps".into(),
                body: String::new(),
                milestone: None,
                depends_on: Vec::new(),
                order: 3,
                closed: true,
            },
        ));
        fake.issues.push((
            "ankh-morpork/watch".into(),
            tracker::TrackedIssue {
                key: "5".into(),
                title: "Wind the clock".into(),
                body: String::new(),
                milestone: None,
                depends_on: Vec::new(),
                order: 5,
                closed: true,
            },
        ));
        let mut part = tracker::Trackers::default();
        part.add(Box::new(fake));
        let mut host = Host::new(working(), vec![Box::new(part)]).defer();
        let import = |key: &str| {
            Request::new(
                None,
                Command::ImportSteps {
                    issue: IssueId::new("watch", key),
                    machine: MachineId::new("ankh"),
                    steps: vec![ImportedStep {
                        step: 1,
                        stage: "plan".into(),
                        seat: None,
                        kind: StepKind::Session,
                        started_ms: 1,
                        ended_ms: Some(2),
                        result: Some(StepResult::Note(
                            "0193a0c4-5b6e-7f00-8000-000000000001".into(),
                        )),
                        body: Default::default(),
                    }],
                },
            )
        };
        let reply = as_the_daemon(&mut host, &import("3"));
        assert!(
            matches!(reply, Reply::Steps { ref steps } if steps.len() == 1),
            "{reply:?}"
        );
        let three = &host.world().issues[&IssueId::new("watch", "3")];
        assert_eq!(
            (three.title.as_str(), three.stage),
            ("Light the lamps", Stage::Done)
        );
        assert_eq!(
            as_the_daemon(&mut host, &import("4")),
            Reply::Refused {
                why: "there is no issue watch#4".into()
            }
        );
        // A workflow set waits for its issue's read as an import does.
        let five = IssueId::new("watch", "5");
        let workflow = Request::new(
            None,
            Command::SetWorkflow {
                issue: five.clone(),
                stages: Some(vec![serde_json::json!({"key": "plan"})]),
                planned: false,
                runs: false,
                until: None,
                at_ms: 1_764_770_000_000,
                expect: None,
            },
        );
        assert_eq!(
            as_the_daemon(&mut host, &workflow),
            Reply::Done {
                text: "the workflow of watch#5 is kept".into()
            }
        );
        assert_eq!(host.world().issues[&five].stage, Stage::Done);
        assert_eq!(host.world().workflows[&five].at_ms, 1_764_770_000_000);
    }

    #[test]
    #[cfg(feature = "codehost")]
    fn ready_waits_on_the_code_host_which_refuses_a_change_to_the_projects_configuration() {
        use temet_work_core::model::Stage;

        // On tmpfs where the machine has it, as git waits on a busy disk;
        // else under this checkout's build folder, never the shared temp
        // folder.
        let shm = Path::new("/dev/shm");
        let dir = if shm.is_dir() {
            shm.join(format!("temet-work-ready-{}", std::process::id()))
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/tmp/ready-{}", std::process::id()))
        };
        let _ = std::fs::remove_dir_all(&dir);
        let origin = watch_origin(&dir);
        let mut fake = codehost::FakeCodeHost::default();
        fake.clones
            .insert("ankh-morpork/watch".into(), origin.display().to_string());
        let mut part = codehost::CodeHosts::default().copies(dir.join("copies"));
        part.add(Box::new(fake));
        let mut host = Host::new(working(), vec![Box::new(part)]).defer();
        assert_eq!(
            as_the_daemon(&mut host, &ready_of("57")),
            Reply::Refused {
                why:
                    "pull request 57 in watch (ankh-morpork/watch) edits .temet-work/config.toml; \
                      only a person changes the project's configuration under .temet-work/, so \
                      take that change out of the pull request and run ready again"
                        .into()
            }
        );
        assert_eq!(host.world().issues[&watch_12()].stage, Stage::Working);
        assert_eq!(
            as_the_daemon(&mut host, &ready_of("59")),
            Reply::Done {
                text: "watch#12 is in review, round 1".into()
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
