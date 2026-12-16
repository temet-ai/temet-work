//! The daemon's socket: one JSON line per request and one per reply, over a
//! Unix socket, and over TCP when the machine file sets `listen`, after a first
//! line that carries the token ([`Hello`]).

use temet_work_core::Commands as _;

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use temet_work_core::follow::{Change, Followed, Following, Key, Snapshot};
use temet_work_core::host::{Performed, Ticket};
use temet_work_core::{Host, Peer, Request};

use crate::tls;
pub use temet_work_core::Reply;

/// A line that asks the socket something about the daemon itself, such as
/// `{"ask":"build"}`. The socket code answers it; it never reaches the loop.
#[derive(Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
enum Question {
    /// The [`crate::BUILD`] of the process that holds the socket.
    Build,
    /// The id of this one run of the daemon's process ([`fresh_run`]).
    Run,
}

/// What the socket answers about the daemon itself.
#[derive(Clone)]
struct About {
    build: Arc<str>,
    /// None where the caller gave none.
    run: Option<Arc<str>>,
}

impl About {
    fn build(build: &str) -> Self {
        Self {
            build: build.into(),
            run: None,
        }
    }

    fn answer(&self, question: &Question) -> Reply {
        match (question, &self.run) {
            (Question::Build, _) => Reply::Done {
                text: self.build.to_string(),
            },
            (Question::Run, Some(run)) => Reply::Done {
                text: run.to_string(),
            },
            (Question::Run, None) => Reply::Refused {
                conflict: None,
                why: "this socket was given no run id".into(),
            },
        }
    }
}

/// An id for one run of the daemon's process, made at random and kept nowhere: a daemon that
/// starts again, on the same database and socket too, has another.
pub fn fresh_run() -> Result<String, String> {
    crate::cli::fresh_id()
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

/// The absolute pathname of the daemon's listener, including a passed socket.
pub fn daemon_path(
    configured: &Path,
    startup: &Path,
    passed: Option<&UnixListener>,
) -> Result<PathBuf, String> {
    if let Some(listener) = passed {
        let address = listener
            .local_addr()
            .map_err(|e| format!("the service manager's socket: {e}"))?;
        return address
            .as_pathname()
            .filter(|path| path.is_absolute())
            .map(Path::to_path_buf)
            .ok_or_else(|| "the service manager's socket needs an absolute pathname".into());
    }
    Ok(startup.join(configured))
}

/// A request waiting for the daemon's reply.
pub struct Pending {
    /// The request.
    pub request: Request,
    /// What the daemon learned about the process that sent it.
    pub peer: Peer,
    reply: Sender<Reply>,
    pub(crate) progress_id: Option<String>,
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
                progress_id: None,
            },
            replies,
        )
    }

    /// Sends the reply back to whoever asked.
    pub fn answer(self, reply: Reply) {
        let _ = self.reply.send(reply);
    }
}

/// Listens at `path` and hands each request to the returned channel, from a thread
/// per connection that answers `{"ask":"build"}` itself and checks a request's person
/// token against the file at `person` ([`peer_of`]). Refuses when a daemon answers there.
pub fn listen(path: &Path, person: &Path) -> Result<Receiver<Pending>, String> {
    listen_as(path, crate::BUILD, person)
}

/// [`listen`], answering the build question with `build`: for a test that needs
/// a daemon of another build.
pub fn listen_as(path: &Path, build: &str, person: &Path) -> Result<Receiver<Pending>, String> {
    Ok(listen_on_as(bind(path)?, build, None, person))
}

/// Whether `request` proved it came from the person: a request that changes something, or
/// that only a person may send, is [`Peer::Person`] when its person token matches the file
/// at `person`, read now, and otherwise [`Peer::Unproven`], with why. Other reads read no file.
pub fn peer_of(request: &Request, person: &Path) -> Peer {
    let Some(token) = request.person.as_deref().filter(|t| !t.is_empty()) else {
        return Peer::NONE;
    };
    if !request.command.changes() && !request.command.person_only() {
        return Peer::NONE;
    }
    let why = match crate::token::read_as(person, crate::token::Kind::Person) {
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
    let _ = std::fs::remove_file(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The listening socket a service manager handed this daemon through `LISTEN_FDS` and
/// `LISTEN_PID`, or `None` when it handed none. Call it before the process starts a
/// thread: it takes those variables out of the environment.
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
    accept_local(listener, About::build(build), tx, views, person.into());
    rx
}

/// [`listen_on_with`], and on `tcp` too when given: both hand their requests to
/// the one channel returned, both check a person token against the file at `person`, and
/// both answer the run question with `run`.
pub fn listen_on_both(
    listener: UnixListener,
    tcp: Option<Listening>,
    views: crate::daemon::Views,
    person: &Path,
    run: Option<&str>,
) -> Receiver<Pending> {
    let (tx, rx) = mpsc::channel();
    let person: Arc<Path> = person.into();
    let about = About {
        run: run.map(Into::into),
        ..About::build(crate::BUILD)
    };
    if let Some(tcp) = tcp {
        accept_tcp(
            tcp,
            about.clone(),
            tx.clone(),
            Some(views.clone()),
            Arc::clone(&person),
        );
    }
    accept_local(listener, about, tx, Some(views), person);
    rx
}

/// Serves each connection to `listener` on a thread of its own.
fn accept_local(
    listener: UnixListener,
    about: About,
    tx: Sender<Pending>,
    views: Option<crate::daemon::Views>,
    person: Arc<Path>,
) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (tx, about, views, person) = (
                tx.clone(),
                about.clone(),
                views.clone(),
                Arc::clone(&person),
            );
            std::thread::spawn(move || {
                let mut stream = stream;
                let Ok(read) = stream.try_clone() else { return };
                serve(
                    BufReader::new(read),
                    &mut stream,
                    &person,
                    false,
                    &about,
                    &tx,
                    views,
                );
                let _ = stream.shutdown(std::net::Shutdown::Both);
            });
        }
    });
}

/// The longest the first line of a TCP connection may be, in bytes: a hello
/// holds a 64-digit token, a build and a machine name.
pub const HELLO_LIMIT: usize = 4096;

/// How long a TCP connection has to send its first line before it is closed.
pub const HELLO_WITHIN: Duration = Duration::from_secs(10);

/// The first line of every TCP connection, before any request: the token from the
/// daemon's token file ([`crate::token`]) and the client's build and machine name.
/// A line with any other field is not a hello.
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
    /// The TLS files and the fingerprint at bind time.
    pub tls: Option<(tls::Files, String)>,
    /// How long a connection has to send its hello; [`HELLO_WITHIN`].
    pub hello_within: Duration,
}

/// Binds a TCP listener after checking its token and any TLS files.
pub fn listen_tcp(
    address: std::net::SocketAddr,
    token: &Path,
    tls: Option<tls::Files>,
) -> Result<Listening, String> {
    let refused = |e| format!("listen is set to {address}, but {e}");
    crate::token::read(token).map_err(refused)?;
    let tls = tls
        .map(|files| files.load().map(|(_, fingerprint)| (files, fingerprint)))
        .transpose()
        .map_err(refused)?;
    let listener = TcpListener::bind(address)
        .map_err(|e| format!("cannot listen on {address}, as listen says: {e}"))?;
    Ok(Listening {
        listener,
        token: token.to_path_buf(),
        tls,
        hello_within: HELLO_WITHIN,
    })
}

/// Hands each request a TCP connection to `tcp` sends, after its hello, to the
/// returned channel, answering the build question with `build` and checking a
/// person token against the file at `person`: for a test.
pub fn listen_tcp_on(tcp: Listening, build: &str, person: &Path) -> Receiver<Pending> {
    let (tx, rx) = mpsc::channel();
    accept_tcp(tcp, About::build(build), tx, None, person.into());
    rx
}

/// Serves each connection to `tcp` on a thread of its own.
fn accept_tcp(
    tcp: Listening,
    about: About,
    tx: Sender<Pending>,
    views: Option<crate::daemon::Views>,
    person: Arc<Path>,
) {
    let Listening {
        listener,
        token,
        tls,
        hello_within,
    } = tcp;
    let files = tls.map(|(files, _)| Arc::new(files));
    let token: Arc<Path> = token.into();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (tx, about, views, token, person) = (
                tx.clone(),
                about.clone(),
                views.clone(),
                Arc::clone(&token),
                Arc::clone(&person),
            );
            let files = files.clone();
            std::thread::spawn(move || {
                let _ = stream.set_nodelay(true);
                let tls = match files.as_deref().map(tls::Server::open).transpose() {
                    Ok(tls) => tls,
                    Err(e) => {
                        eprintln!("temet-workd: a TLS connection was closed unanswered: {e}");
                        return;
                    }
                };
                let stream = Channel {
                    io: TimedSocket {
                        stream,
                        until: None,
                    },
                    tls,
                };
                serve_tcp(stream, &token, &person, hello_within, &about, &tx, views);
            });
        }
    });
}

/// A socket with one deadline across all reads and writes, including TLS records.
struct TimedSocket {
    stream: TcpStream,
    until: Option<Instant>,
}

impl TimedSocket {
    fn remaining(until: Instant) -> io::Result<Duration> {
        until
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(io::ErrorKind::TimedOut.into())
    }
}

impl Read for TimedSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(until) = self.until {
            self.stream
                .set_read_timeout(Some(Self::remaining(until)?))?;
        }
        self.stream.read(buf)
    }
}

impl Write for TimedSocket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(until) = self.until {
            self.stream
                .set_write_timeout(Some(Self::remaining(until)?))?;
        }
        self.stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

/// One half of a plain or encrypted TCP connection.
struct Channel {
    io: TimedSocket,
    tls: Option<tls::Server>,
}

impl Read for Channel {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match &self.tls {
            Some(tls) => tls.read(&mut self.io, buf),
            None => self.io.read(buf),
        }
    }
}

impl Write for Channel {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match &self.tls {
            Some(tls) => tls.write(&mut self.io, buf),
            None => self.io.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        self.io.flush()
    }
}

/// One TCP connection: its first line must be a [`Hello`] with the token, within
/// `within` and [`HELLO_LIMIT`], or it closes with nothing sent; a client at another
/// build gets the relay's refusal. Each request is judged by [`peer_of`], as relayed.
fn serve_tcp(
    mut stream: Channel,
    token: &Path,
    person: &Path,
    within: Duration,
    about: &About,
    tx: &Sender<Pending>,
    views: Option<crate::daemon::Views>,
) {
    let Ok(read) = stream.io.stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(Channel {
        io: TimedSocket {
            stream: read,
            until: None,
        },
        tls: stream.tls.clone(),
    });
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
    if crate::token::digest(&hello.token) != crate::token::digest(&expected) {
        return;
    }
    reader.get_mut().io.until = None;
    if stream.io.stream.set_read_timeout(None).is_err()
        || stream.io.stream.set_write_timeout(None).is_err()
    {
        return;
    }
    let build = &*about.build;
    if hello.build.as_deref() != Some(build) {
        let why = other_build(hello.host.as_deref(), hello.build.as_deref(), build);
        let _ = first_line(&mut reader, within, usize::MAX);
        if let Ok(text) = serde_json::to_string(&Reply::Refused {
            conflict: None,
            why,
        }) {
            let mut writer = stream;
            let _ = writeln!(writer, "{text}");
        }
        return;
    }
    serve(reader, &mut stream, person, true, about, tx, views);
    let _ = stream.io.stream.shutdown(std::net::Shutdown::Both);
}

/// The first line `reader` sends within `within`, without its newline: `None`
/// when it sends none in time, closes first, or sends more than `limit` bytes
/// before a newline.
fn first_line(reader: &mut BufReader<Channel>, within: Duration, limit: usize) -> Option<String> {
    reader.get_mut().io.until = Some(Instant::now() + within);
    let mut line = Vec::new();
    loop {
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

/// Writes each new view from `views`, and between them each line of `notices` and `news`
/// in order, to `writer` until the connection or the daemon goes; `sent` is the first view,
/// already written. A slow follower gets the latest view, and is let go if it misses news.
fn follow(
    writer: &mut impl Write,
    mut views: tokio::sync::watch::Receiver<Option<Arc<str>>>,
    mut news: tokio::sync::broadcast::Receiver<Arc<str>>,
    mut notices: tokio::sync::broadcast::Receiver<Arc<str>>,
    mut progress: tokio::sync::broadcast::Receiver<Option<Arc<str>>>,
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
                line = progress.recv() => match line {
                    Ok(Some(line)) => Next::News(line),
                    _ => Next::Gone,
                },
                line = notices.recv() => line.map_or(Next::Gone, Next::News),
                heard = news.recv() => match heard {
                    Ok(line) => Next::News(line),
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

/// Hands `request` to the loop and waits for its answer: relayed when the connection is.
/// `None` when the loop has stopped.
fn ask(mut request: Request, relayed: bool, person: &Path, tx: &Sender<Pending>) -> Option<Reply> {
    request.relayed |= relayed;
    if request.command.changes() && request.client_id.is_none() {
        match crate::cli::fresh_id() {
            Ok(id) => request.client_id = Some(id),
            Err(why) => {
                return Some(Reply::Refused {
                    why,
                    conflict: None,
                });
            }
        }
    }
    let (reply, answered) = mpsc::channel();
    let peer = peer_of(&request, person);
    tx.send(Pending {
        request,
        peer,
        reply,
        progress_id: None,
    })
    .ok()?;
    Some(answered.recv().unwrap_or(Reply::Refused {
        conflict: None,
        why: "the daemon stopped before it answered".into(),
    }))
}

trait Connection: Write {
    fn disconnect_handle(&self) -> std::io::Result<crate::listeners::Disconnect>;
}

impl Connection for UnixStream {
    fn disconnect_handle(&self) -> std::io::Result<crate::listeners::Disconnect> {
        let stream = self.try_clone()?;
        Ok(Arc::new(move || {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }))
    }
}

impl Connection for TcpStream {
    fn disconnect_handle(&self) -> std::io::Result<crate::listeners::Disconnect> {
        let stream = self.try_clone()?;
        Ok(Arc::new(move || {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }))
    }
}

impl Connection for Channel {
    fn disconnect_handle(&self) -> io::Result<crate::listeners::Disconnect> {
        self.io.stream.disconnect_handle()
    }
}

/// Answers each request line `lines` sends on `writer`, each judged by its own
/// person token against the file at `person` ([`peer_of`]); `relayed` marks
/// every request as relayed, whatever it says.
fn serve(
    lines: impl BufRead + Send + 'static,
    writer: &mut impl Connection,
    person: &Path,
    relayed: bool,
    about: &About,
    tx: &Sender<Pending>,
    views: Option<crate::daemon::Views>,
) {
    let mut lines = lines.lines();
    while let Some(line) = lines.next() {
        let Ok(line) = line else { return };
        let mut following = None;
        let mut summary = None;
        let reply = match serde_json::from_str::<Request>(&line) {
            Err(e) => match serde_json::from_str::<Question>(&line) {
                Ok(question) => about.answer(&question),
                Err(_) => Reply::Refused {
                    conflict: None,
                    why: format!("not a request: {e}"),
                },
            },
            Ok(request) => {
                if request.command == temet_work_core::Command::Watch {
                    following = views.as_ref().map(|v| (v.follow(), v.news(), v.progress()));
                }
                if request.command == temet_work_core::Command::WatchSummary {
                    let Ok(disconnect) = writer.disconnect_handle() else {
                        return;
                    };
                    summary = views.as_ref().map(|v| {
                        (
                            v.summary(),
                            v.progress(),
                            (v.repository_changes(), v.lists(disconnect)),
                        )
                    });
                }
                let Some(reply) = ask(request, relayed, person, tx) else {
                    return;
                };
                reply
            }
        };
        let mut reply = reply;
        let notices = views
            .as_ref()
            .filter(|_| following.is_some() || summary.is_some())
            .map(crate::daemon::Views::notices);
        if let (Some(heard), Reply::Changed { changes, .. }) = (&notices, &mut reply) {
            changes.extend(heard.shown.iter().cloned());
        }
        let Ok(text) = serde_json::to_string(&reply) else {
            return;
        };
        if writeln!(writer, "{text}").is_err() {
            return;
        }
        let Some(notices) = notices else {
            continue;
        };
        if let (Some((views, news, progress)), Reply::View { .. }) = (following, &reply) {
            if !notices.shown.is_empty() {
                let first = Reply::Changed {
                    version: notices.cursor,
                    changes: notices.shown,
                };
                let Ok(line) = serde_json::to_string(&first) else {
                    return;
                };
                if writeln!(writer, "{line}").is_err() {
                    return;
                }
            }
            follow(writer, views, news, notices.lines, progress, text);
            return;
        }
        if let (Some((snapshots, progress, projects)), Reply::Changed { changes, .. }) =
            (summary, &reply)
        {
            let mut sent = Snapshot::default();
            sent.apply(changes);
            let mut asker = |request: Request| ask(request, relayed, person, tx);
            follow_summary(
                writer,
                lines,
                snapshots,
                (progress, notices.lines),
                projects,
                sent,
                &mut asker,
            );
            return;
        }
    }
}

/// Writes `changes` as a [`Reply::Changed`] and takes them into `sent`; false when the write fails.
fn write_changed(
    writer: &mut impl Write,
    sent: &mut Snapshot,
    changes: Vec<Change>,
    version: u64,
) -> bool {
    sent.apply(&changes);
    let reply = Reply::Changed { version, changes };
    serde_json::to_string(&reply).is_ok_and(|text| writeln!(writer, "{text}").is_ok())
}

/// What a connection that sent `watch_summary` hears and sends after its first answer.
enum Heard {
    /// A line to pass on as it is: a command's progress or a notice change.
    Told(Arc<str>),
    Project(crate::daemon::ProjectLine),
    List(temet_work_core::list::Frame),
    /// The daemon built a newer snapshot.
    Snapshot(Arc<Snapshot>),
    /// A request line.
    Line(String),
    /// The connection or the daemon ended.
    Gone,
}

/// After the first answer to `watch_summary`, `sent` being what it held: writes each change
/// that turns it into the newest snapshot heard, and answers the `follow` and `unfollow`
/// lines read from `lines`; `ask` gives the loop a request. Nothing is sent while nothing changes.
fn follow_summary(
    writer: &mut impl Write,
    lines: impl Iterator<Item = std::io::Result<String>> + Send + 'static,
    mut snapshots: tokio::sync::watch::Receiver<Option<Arc<Snapshot>>>,
    (mut progress, mut notices): (
        tokio::sync::broadcast::Receiver<Option<Arc<str>>>,
        tokio::sync::broadcast::Receiver<Arc<str>>,
    ),
    (mut projects, mut lists): (
        tokio::sync::broadcast::Receiver<crate::daemon::ProjectLine>,
        crate::listeners::Listener,
    ),
    mut sent: Snapshot,
    ask: &mut dyn FnMut(Request) -> Option<Reply>,
) {
    let (requests, mut read) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in lines {
            let Ok(line) = line else { return };
            if requests.send(line).is_err() {
                return;
            }
        }
    });
    let mut following = Following::default();
    loop {
        let heard = temet_work_core::work::block_on(async {
            tokio::select! {
                biased;
                line = progress.recv() => match line {
                    Ok(Some(line)) => Heard::Told(line),
                    _ => Heard::Gone,
                },
                line = notices.recv() => line.map_or(Heard::Gone, Heard::Told),
                item = projects.recv() => match item {
                    Ok(change) => Heard::Project(change),
                    Err(_) => Heard::Gone,
                },
                item = lists.recv() => item.map_or(Heard::Gone, Heard::List),
                line = read.recv() => line.map_or(Heard::Gone, Heard::Line),
                changed = snapshots.changed() => match changed {
                    Ok(()) => snapshots
                        .borrow_and_update()
                        .clone()
                        .map_or(Heard::Gone, Heard::Snapshot),
                    Err(_) => Heard::Gone,
                },
            }
        });
        match heard {
            Heard::Gone => return,
            Heard::List(frame) => {
                let Some(changes) = frame.changes else {
                    return;
                };
                if !write_changed(
                    writer,
                    &mut sent,
                    Arc::unwrap_or_clone(changes),
                    frame.version,
                ) {
                    return;
                }
            }
            Heard::Project((project, line)) => {
                if following.follows_project(&project) && writeln!(writer, "{line}").is_err() {
                    return;
                }
            }
            Heard::Told(line) => {
                if writeln!(writer, "{line}").is_err() {
                    return;
                }
            }
            Heard::Snapshot(snapshot) => {
                let changes = sent.summary_diff(&snapshot.heard_by(&following));
                if !changes.is_empty()
                    && !write_changed(writer, &mut sent, changes, snapshot.version)
                {
                    return;
                }
            }
            Heard::Line(line) => {
                let refuse = |why: String| Reply::Refused {
                    conflict: None,
                    why,
                };
                let reply = match serde_json::from_str::<Request>(&line) {
                    Ok(request) => match request.command.clone() {
                        temet_work_core::Command::Follow { what } => {
                            let registration = if let Followed::List(project) = &what {
                                if let Some(version) = lists.version(project) {
                                    if !write_changed(writer, &mut sent, Vec::new(), version) {
                                        return;
                                    }
                                    continue;
                                }
                                Some((project.clone(), lists.register(project)))
                            } else {
                                None
                            };
                            let mut now = following.clone();
                            now.follow(&what);
                            match ask(request) {
                                Some(Reply::Changed { version, changes }) => {
                                    if let Some((project, slot)) = registration {
                                        lists.accept(project, slot, version);
                                    }
                                    following = now;
                                    let changes = changes
                                        .into_iter()
                                        .filter(|c| following.hears(&c.key()))
                                        .collect();
                                    if !write_changed(writer, &mut sent, changes, version) {
                                        return;
                                    }
                                    continue;
                                }
                                Some(other) => other,
                                None => return,
                            }
                        }
                        temet_work_core::Command::Unfollow { what } => {
                            if let Followed::List(project) = &what {
                                lists.remove(project);
                            }
                            following.unfollow(&what);
                            let gone = sent
                                .items
                                .keys()
                                .filter(|key| !following.hears(key))
                                .map(|key| Change::Gone(key.clone()))
                                .collect();
                            if !write_changed(writer, &mut sent, gone, 0) {
                                return;
                            }
                            continue;
                        }
                        _ => refuse(
                            "this connection follows a summary: it takes follow and unfollow"
                                .into(),
                        ),
                    },
                    Err(e) => refuse(format!("not a request: {e}")),
                };
                let Ok(text) = serde_json::to_string(&reply) else {
                    return;
                };
                if writeln!(writer, "{text}").is_err() {
                    return;
                }
            }
        }
    }
}

/// The variable that picks how a request reaches the daemon: unset or empty is
/// the local socket, `ssh://[USER@]HOST[:PORT][/SOCKET/PATH]` is SSH, and
/// `tcp://HOST:PORT` or `tcps://HOST:PORT` is TCP with the token, plain or with TLS.
pub const DAEMON_VAR: &str = "TEMET_WORK_DAEMON";

/// How a request gets to the daemon and its reply back. The command line and the
/// MCP server send through this and nothing else.
pub trait Transport {
    /// Where it goes, for tests and messages: `local:PATH`, the ssh target and
    /// port, or the TCP address including its scheme.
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

/// `ServerAliveCountMax`: how many of those questions may go unanswered before ssh
/// gives up on a silent link, inside [`SSH_DEADLINE`].
pub const SSH_ALIVE_COUNT_MAX: u32 = 2;

/// The longest a whole hop may take: the connect limit and time for the daemon to
/// answer, shorter than an agent's tool call is given.
pub const SSH_DEADLINE: Duration = Duration::from_secs(60);

/// How long the output of an ssh that has exited may stay open. A process it left
/// behind (a `ControlPersist` master) can hold the pipe long after the reply.
pub const SSH_OUTPUT_GRACE: Duration = Duration::from_millis(500);

/// The daemon's socket on another machine, reached by running
/// `ssh -o BatchMode=yes HOST temet-work relay --build BUILD --host NAME` there, with
/// limits on the connect, a silent link and, through `deadline`, the whole hop.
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
                let _ = writeln!(stdin, "{line}");
            });
        }
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        if !exited_within(&child, self.deadline) {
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

/// Whether `child` exited within `limit`. A thread waits for it with `waitid` and
/// `WNOWAIT`, which leaves it for the caller to reap.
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

/// The daemon on another machine, reached over TCP at its machine file's `listen`, one
/// connection per request after a [`Hello`], within [`TCP_CONNECT_TIMEOUT`] and
/// `deadline`. With a fingerprint it uses TLS before sending the hello.
pub struct Tcp {
    /// `HOST:PORT`, as written after `tcp://`; an IPv6 address in brackets.
    pub address: String,
    /// The token; `None` reads it when a request is sent, from
    /// [`crate::token::TOKEN_VAR`] or else the token file ([`crate::token::for_client`]).
    pub token: Option<String>,
    /// The daemon's pinned certificate for `tcps://`, or plain TCP when absent.
    pub tls: Option<tls::Fingerprint>,
    /// How long the whole hop may take; [`SSH_DEADLINE`].
    pub deadline: Duration,
}

impl Tcp {
    fn hop(&self, what: &str) -> String {
        format!("{}: {what}", self.describe().0)
    }
}

impl Transport for Tcp {
    fn describe(&self) -> (String, Option<String>) {
        let scheme = if self.tls.is_some() { "tcps" } else { "tcp" };
        (format!("{scheme}://{}", self.address), None)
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
                    let _ = s.set_nodelay(true);
                    stream = Some(s);
                    break;
                }
                Err(e) => failed = Some(e),
            }
        }
        let stream = stream.ok_or_else(|| {
            self.hop(&format!(
                "could not connect: {}",
                failed.map_or_else(|| "the name has no address".into(), |e| e.to_string())
            ))
        })?;
        let stream = TimedSocket {
            stream,
            until: Some(until),
        };
        match &self.tls {
            Some(pin) => {
                let tls = tls::connect(stream, pin.clone())
                    .map_err(|e| self.hop(&format!("TLS handshake failed: {e}")))?;
                self.exchange(tls, token, request)
            }
            None => self.exchange(stream, token, request),
        }
    }
}

impl Tcp {
    fn exchange(
        &self,
        mut stream: impl Read + Write,
        token: String,
        request: &Request,
    ) -> Result<Reply, String> {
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
        stream.write_all(lines.as_bytes()).map_err(failed)?;
        stream.flush().map_err(failed)?;
        let mut reply = String::new();
        let read = BufReader::new(stream)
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
            "{DAEMON_VAR}={value} is not understood: leave it unset for the local socket, write ssh://[USER@]HOST[:PORT], optionally followed by the daemon's socket path there, as ssh://HOST/run/user/1000/temet-work/daemon.sock, or write tcps://HOST:PORT?sha256=HEX for TLS or tcp://HOST:PORT for plain TCP"
        )
    };
    if let Some(rest) = value
        .strip_prefix("tcps://")
        .or_else(|| value.strip_prefix("tcp://"))
    {
        let (host, query) = rest
            .split_once("?sha256=")
            .map_or((rest, None), |(h, q)| (h, Some(q)));
        let address = tcp_address(host).ok_or_else(refused)?;
        let tls = if value.starts_with("tcps://") {
            Some(
                tls::Fingerprint::for_client(query)
                    .map_err(|e| format!("tcps://{address}: {e}"))?,
            )
        } else if query.is_some() {
            return Err(refused());
        } else {
            None
        };
        return Ok(Box::new(Tcp {
            address,
            tls,
            token: None,
            deadline: SSH_DEADLINE,
        }));
    }
    let rest = value.strip_prefix("ssh://").ok_or_else(refused)?;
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
    let system = rustix::system::uname();
    let name = system.nodename().to_str().ok()?;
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

/// `temet-work relay`: copies one request line from `input`, marked as relayed and with
/// no person token added, to the daemon's socket at `path`, and its reply line to `out`.
/// A `caller` at another build, or a daemon that does not say its build, gets a refusal and is not sent the request.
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
            let refusal = Reply::Refused {
                conflict: None,
                why,
            };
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

/// The longest [`send`] waits for the daemon on this machine to answer, the same as
/// [`SSH_DEADLINE`].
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

/// The line front ends show for a refused command.
pub fn refusal_text(why: &str, conflict: Option<&temet_work_core::reply::Conflict>) -> String {
    match conflict {
        Some(conflict) => format!("changed (current version {}): {why}", conflict.current),
        None => why.into(),
    }
}

/// Reads a guarded command's baseline over the same transport, then sends it once.
pub fn send_prepared(
    request: &Request,
    mut send: impl FnMut(&Request) -> Result<Reply, String>,
) -> Result<Reply, String> {
    use temet_work_core::version::Guard;
    use temet_work_core::{Command, workflow::Member};
    let mut request = request.clone();
    if matches!(request.command, Command::PreviewWorkflow { .. }) {
        return send(&request);
    }
    if let Command::ApplyWorkflow {
        edit,
        members,
        force,
    } = &request.command
        && members.is_empty()
    {
        let preview = Request {
            command: Command::PreviewWorkflow { edit: edit.clone() },
            client_id: None,
            ..request.clone()
        };
        let workflows = match send(&preview)? {
            Reply::Workflow { workflows } => workflows,
            refused @ Reply::Refused { .. } => return Ok(refused),
            _ => return Err("the daemon did not give a workflow preview".into()),
        };
        let mut seen = std::collections::BTreeSet::new();
        if workflows.first().is_none_or(|row| row.issue != edit.issue)
            || (!edit.chain && workflows.len() != 1)
            || workflows.iter().any(|row| !seen.insert(&row.issue))
        {
            return Err("the daemon returned invalid workflow members".into());
        }
        request.command = Command::ApplyWorkflow {
            edit: edit.clone(),
            members: workflows
                .into_iter()
                .map(|row| Member {
                    issue: row.issue,
                    expect: (!*force).then_some(row.at_ms),
                })
                .collect(),
            force: *force,
        };
        if request.client_id.is_none() {
            request.client_id = Some(crate::cli::fresh_id()?);
        }
        return send(&request);
    }
    if request.command.version_target().is_some() && request.client_id.is_none() {
        request.client_id = Some(crate::cli::fresh_id()?);
    }
    if let (
        Some(target),
        Some(Guard {
            expect: None,
            force: false,
        }),
    ) = (request.command.version_target(), request.command.guard())
    {
        let read = Request {
            command: temet_work_core::Command::Version { target },
            client_id: None,
            ..request.clone()
        };
        let version = match send(&read)? {
            Reply::Version { version } => version,
            refused @ Reply::Refused { .. } => return Ok(refused),
            _ => return Err("the daemon did not give the record's version".into()),
        };
        let version = if let temet_work_core::Command::Order { edit, .. } = &mut request.command {
            use temet_work_core::version::Version;
            let Version::Order { revision, repo } = version else {
                return Err("order needs the tracker repository with the list version".into());
            };
            match send(&Request {
                command: temet_work_core::Command::Repo { repo: repo.clone() },
                ..read
            })? {
                Reply::Repo { state } => edit.observe(&repo, &state)?,
                refused @ Reply::Refused { .. } => return Ok(refused),
                _ => return Err("the daemon did not give the repository snapshot".into()),
            }
            Version::Revision(revision)
        } else {
            version
        };
        request.command.set_guard(Guard {
            expect: Some(version),
            force: false,
        })?;
    }
    send(&request)
}

/// Sends `request` through `transport`. A note is sent once more with the same id
/// after a lost answer ([`ANSWER_LOST`]); if that fails too, the error names the id
/// to give `temet-work note --id`.
pub fn send_request(transport: &dyn Transport, request: &Request) -> Result<Reply, String> {
    send_prepared(request, |request| {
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
                conflict: None,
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

fn answer_with_roles(
    host: &mut Host,
    now_ms: u64,
    request: &Request,
    peer: &Peer,
) -> Result<Answered, String> {
    let issue = match &request.command {
        temet_work_core::Command::SetWorkflow { issue, .. }
        | temet_work_core::Command::PlanStages { issue, .. } => issue,
        _ => return answer_here(host, now_ms, request, peer).map(Answered::now),
    };
    let refused = |why| {
        Answered::now(Reply::Refused {
            why,
            conflict: None,
        })
    };
    let admitted = match admitted(host, request, peer) {
        Ok(r) => r,
        Err(why) => return Ok(refused(why)),
    };
    if let Err(e) = temet_work_core::version::check_version(
        host.world(),
        admitted.by.as_ref(),
        &admitted.command,
    ) {
        return Ok(Answered::now(Reply::version_refused(e)));
    }
    let read = match temet_work_core::workflow::workflow_read_for(
        host.world(),
        admitted.by.as_ref(),
        &admitted.command,
    ) {
        Ok(Some(read)) => read,
        Ok(None) => return answer_here(host, now_ms, request, peer).map(Answered::now),
        Err(why) => return Ok(refused(why)),
    };
    let expected = match &admitted.command {
        temet_work_core::Command::PlanStages { expect, .. } => *expect,
        _ => None,
    };
    let issue = issue.clone();
    let performed = host.perform(
        now_ms,
        &temet_work_core::Effect::CheckWorkflow(Box::new(read)),
    )?;
    after(
        host,
        now_ms,
        performed,
        Box::new(move |host, _, result| {
            Ok(match result {
                Err(why) => {
                    let current = host.world().workflows.get(&issue).map_or(0, |w| w.at_ms);
                    if expected.is_some_and(|version| version != current) {
                        Answered::now(Reply::version_refused(temet_work_core::version::Refusal {
                            why,
                            current: Some(temet_work_core::version::Version::Revision(current)),
                        }))
                    } else {
                        refused(why)
                    }
                }
                Ok(_) => match host.world().workflows.get(&issue) {
                    Some(w) => Answered::now(Reply::Applied {
                        text: temet_work_core::workflow::kept(&issue),
                        version: temet_work_core::version::Version::Revision(w.at_ms),
                    }),
                    None => refused(format!("no workflow kept for {issue}")),
                },
            })
        }),
    )
}

/// Answers `request` once `read` has taken its issue in from its tracker
/// ([`temet_work_core::World::unread_issue`]). An issue the tracker does not have
/// stays unknown and is refused, a failed read is refused with why, and a build with no tracker answers at once.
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
            Err(why) if why != no_part => Ok(Answered::now(Reply::Refused {
                conflict: None,
                why,
            })),
            _ => answer_with_roles(host, now_ms, &request, &peer),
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

/// `request` once its sender is admitted ([`temet_work_core::sender::admit`]), with its
/// command narrowed for that sender ([`temet_work_core::offering::narrowed`]), or why the
/// sender is refused.
pub(crate) fn admitted(host: &Host, request: &Request, peer: &Peer) -> Result<Request, String> {
    let sender = sender_of(request, peer);
    let world = host.world();
    let mut command = request.command.clone();
    temet_work_core::schedule::name_repository(world, &mut command);
    temet_work_core::sender::admit(world, &sender, &command)?;
    if let temet_work_core::Command::RunNote { text, .. } = &request.command
        && request
            .secret
            .as_ref()
            .is_some_and(|s| !s.is_empty() && text.contains(s))
    {
        return Err("result contains a credential".into());
    }
    Ok(Request {
        command: temet_work_core::offering::narrowed(world, sender.by.as_ref(), command),
        ..request.clone()
    })
}

/// The refusal of a command that changes something, from a read-only run
/// ([`Request::read_only`]), whoever sent it.
pub(crate) fn read_only_refusal(request: &Request) -> Option<Reply> {
    (request.read_only && request.command.changes()).then(|| Reply::Refused {
        conflict: None,
        why: format!(
            "{} changes work; this request is from a read-only run",
            request.command.name()
        ),
    })
}

/// What `read` gives, made for a read-only run ([`temet_work_core::reading`]) when `request`
/// is from one or from a discussion session, named or known by its secret alone, and as any
/// other read otherwise.
pub(crate) fn reading<T>(
    request: &Request,
    host: &mut Host,
    read: impl FnOnce(&mut Host) -> T,
) -> T {
    if request.read_only
        || temet_work_core::sender::discusses(host.world(), &sender_of(request, &Peer::NONE))
    {
        temet_work_core::reading::within(|| read(host))
    } else {
        read(host)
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

/// Answers one request from `peer` against the host, after checking the sender
/// ([`temet_work_core::sender::admit`]); `change`, `show`, `search`, `code` and `screen` come
/// back as work to run away from the loop. The error means an event could not be logged.
pub fn answer_or_defer(
    host: &mut Host,
    now_ms: u64,
    request: &Request,
    peer: &Peer,
) -> Result<Answered, String> {
    if let Some(refused) = read_only_refusal(request) {
        return Ok(Answered::now(refused));
    }
    let refused = |why| {
        Ok(Answered::now(Reply::Refused {
            conflict: None,
            why,
        }))
    };
    if let temet_work_core::Command::Tidy { project, dry_run } = &request.command {
        let request = match admitted(host, request, peer) {
            Ok(request) => request,
            Err(why) => return refused(why),
        };
        if let Err(why) = host.world().events(request.by.as_ref(), &request.command) {
            return refused(why);
        }
        let effect = temet_work_core::Effect::Tidy {
            project: project.clone(),
            dry_run: *dry_run,
        };
        let performed = host.perform(now_ms, &effect)?;
        return after(
            host,
            now_ms,
            performed,
            Box::new(|_, _, result| {
                Ok(Answered::now(match result {
                    Ok(events) => Reply::Done {
                        text: temet_work_core::tidy::render(&events),
                    },
                    Err(why) => Reply::Refused {
                        conflict: None,
                        why,
                    },
                }))
            }),
        );
    }
    if matches!(
        request.command,
        temet_work_core::Command::ReadRepo { .. } | temet_work_core::Command::AddProject { .. }
    ) {
        let request = match admitted(host, request, peer) {
            Ok(request) => request,
            Err(why) => return refused(why),
        };
        if let Err(why) = host.world().events(request.by.as_ref(), &request.command) {
            return refused(why);
        }
        let command = request.command;
        return Ok(Answered::Later(Box::new(
            move || match crate::onboard::answer(&command, &crate::onboard::Cli) {
                Ok(text) => Reply::Done { text },
                Err(why) => Reply::Refused {
                    conflict: None,
                    why,
                },
            },
        )));
    }
    let waits = matches!(
        request.command,
        temet_work_core::Command::File { .. }
            | temet_work_core::Command::Depend { .. }
            | temet_work_core::Command::Refine { .. }
            | temet_work_core::Command::Ready { .. }
            | temet_work_core::Command::Review { .. }
    );
    if waits {
        let request = &match admitted(host, request, peer) {
            Ok(request) => request,
            Err(why) => return refused(why),
        };
        return match &request.command {
            temet_work_core::Command::File { .. } => file(host, now_ms, request),
            temet_work_core::Command::Depend { .. } => depend(host, now_ms, request),
            temet_work_core::Command::Ready { .. } => ready(host, now_ms, request, peer),
            temet_work_core::Command::Review { .. } => review(host, now_ms, request, peer),
            _ => refine(host, now_ms, request),
        };
    }
    if let Some(read) = host
        .world()
        .unread_issue(request.by.as_ref(), &request.command)
    {
        let request = &match admitted(host, request, peer) {
            Ok(request) => request,
            Err(why) => return refused(why),
        };
        if let temet_work_core::Command::SetWorkflow { .. }
        | temet_work_core::Command::PlanStages { .. } = request.command
            && let Err(refusal) = temet_work_core::version::check_version(
                host.world(),
                request.by.as_ref(),
                &request.command,
            )
        {
            return Ok(Answered::now(Reply::version_refused(refusal)));
        }
        return read_issue_first(host, now_ms, request, peer, &read);
    }
    let screen = matches!(request.command, temet_work_core::Command::Screen { .. });
    if !request.command.read_by_a_part() && !screen {
        return answer_with_roles(host, now_ms, request, peer);
    }
    let request = &match admitted(host, request, peer) {
        Ok(request) => request,
        Err(why) => return refused(why),
    };
    host.set_clock(now_ms);
    if let Err(why) = host.world().events(request.by.as_ref(), &request.command) {
        return refused(why);
    }
    let answer = match &request.command {
        temet_work_core::Command::Screen { agent } => {
            reading(request, host, |host| host.screen(agent))
        }
        temet_work_core::Command::ProjectOf { machine, path } => {
            match host.world().project_at(machine, path) {
                Ok(Some(project)) => Ok(temet_work_core::Answer::Now(format!("{project}\n"))),
                Ok(None) => reading(request, host, |host| host.read(&request.command)),
                Err(why) => return refused(why),
            }
        }
        command @ temet_work_core::Command::List { .. } => {
            host.set_clock(now_ms);
            host.read(command)
        }
        command => reading(request, host, |host| host.read(command)),
    };
    Ok(read_answer(&request.command, answer))
}

pub(crate) fn read_answer(
    command: &temet_work_core::Command,
    answer: Result<temet_work_core::Answer, String>,
) -> Answered {
    let session = command.transcript().map(|(_, p)| p);
    let repo = matches!(command, temet_work_core::Command::Repo { .. });
    let pull = matches!(command, temet_work_core::Command::Pull { .. });
    let reply = move |read: Result<String, String>| match read {
        Ok(text) if session.is_some() => {
            use temet_work_core::transcript::Row;
            match serde_json::from_str::<Vec<Row>>(&text) {
                Ok(rows)
                    if rows
                        .iter()
                        .all(|r| matches!(r, Row::Point { .. }) == session.unwrap()) =>
                {
                    Reply::StepSession { rows }
                }
                _ => Reply::Refused {
                    conflict: None,
                    why: "invalid session helper reply".into(),
                },
            }
        }
        Ok(text) if repo => match serde_json::from_str(&text) {
            Ok(state) => Reply::Repo { state },
            Err(e) => Reply::Refused {
                conflict: None,
                why: format!("the repository's state is not JSON: {e}"),
            },
        },
        Ok(text) if pull => match serde_json::from_str(&text) {
            Ok(pull) => Reply::Pull { pull },
            Err(e) => Reply::Refused {
                conflict: None,
                why: format!("the pull request's page is not JSON: {e}"),
            },
        },
        Ok(text) => Reply::Done { text },
        Err(why) => Reply::Refused {
            conflict: None,
            why,
        },
    };
    match answer {
        Ok(temet_work_core::Answer::Now(text)) => Answered::now(reply(Ok(text))),
        Ok(temet_work_core::Answer::Later(work)) => {
            Answered::Later(Box::new(move || reply(work())))
        }
        Ok(temet_work_core::Answer::Future(future)) => {
            Answered::Future(Box::pin(async move { reply(future.await) }))
        }
        Err(why) => Answered::now(Reply::Refused {
            conflict: None,
            why,
        }),
    }
}

/// Where the write `id` is, as the `write` command answers.
fn write_reply(host: &Host, id: &str) -> Reply {
    match host.world().writes.get(id) {
        Some(w) => Reply::Write {
            id: id.to_string(),
            progress: w.progress.clone(),
        },
        None => Reply::Refused {
            conflict: None,
            why: format!("there is no write {id}"),
        },
    }
}

/// The first reply to a client watching the summary.
pub fn initial_summary(view: &temet_work_core::View) -> Reply {
    let first = Snapshot::of(view, 0).heard_by(&Following::default());
    Reply::Changed {
        version: 0,
        changes: first.puts(),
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
    let mut request = match admitted(host, request, peer) {
        Ok(request) => request,
        Err(why) => {
            return Ok(Reply::Refused {
                conflict: None,
                why,
            });
        }
    };
    host.mirror_guard(&mut request.command);
    let request = &request;
    let hidden = temet_work_core::offering::scores_hidden(host.world(), request.by.as_ref());
    let analyst = temet_work_core::offering::is_analyst(host.world(), request.by.as_ref());
    host.set_clock(now_ms);
    if matches!(
        request.command,
        temet_work_core::Command::PreviewWorkflow { .. }
            | temet_work_core::Command::ApplyWorkflow { .. }
    ) {
        return host.workflow_command(now_ms, request);
    }
    if let Some(reply) = host.step_command(now_ms, request.by.as_ref(), &request.command) {
        return reply.map(|reply| match reply {
            Reply::Steps { mut steps } => {
                steps.retain(|s| !hidden.contains(&s.issue));
                Reply::Steps { steps }
            }
            other => other,
        });
    }
    if let Some(reply) = host.schedule_command(now_ms, request.by.as_ref(), &request.command) {
        return reply;
    }
    if let Some(reply) = host.record_command(now_ms, request.by.as_ref(), &request.command) {
        return reply;
    }
    if let Some(reply) = host.lease_command(now_ms, request.by.as_ref(), &request.command) {
        return reply;
    }
    if let Some(why) = host.rows_wait(request.by.as_ref(), &request.command) {
        return Ok(Reply::Refused {
            conflict: None,
            why,
        });
    }
    if let temet_work_core::Command::Version { target } = &request.command {
        return Ok(
            match temet_work_core::version::version(host.world(), request.by.as_ref(), target) {
                Ok(version) => Reply::Version { version },
                Err(why) => Reply::Refused {
                    why,
                    conflict: None,
                },
            },
        );
    }
    let applied = |host: &Host, text: String| match request.command.version_target() {
        Some(target) => {
            match temet_work_core::version::version(host.world(), request.by.as_ref(), &target) {
                Ok(version) => Reply::Applied { text, version },
                Err(why) => Reply::Refused {
                    why,
                    conflict: None,
                },
            }
        }
        None => Reply::Done { text },
    };
    match host
        .world()
        .versioned_events(request.by.as_ref(), &request.command)
    {
        Err(refusal) => Ok(Reply::version_refused(refusal)),
        Ok(events) if events.is_empty() => Ok(match &request.command {
            temet_work_core::Command::Write { id, .. } => write_reply(host, id),
            temet_work_core::Command::Settings { target, role, json } => {
                let result = if *json {
                    temet_work_core::settings::settings_read(host.world(), target, *role)
                        .and_then(|rows| serde_json::to_string(&rows).map_err(|e| e.to_string()))
                } else {
                    temet_work_core::text::settings(host.world(), target, *role)
                };
                match result {
                    Ok(text) => Reply::Done { text },
                    Err(why) => Reply::Refused {
                        conflict: None,
                        why,
                    },
                }
            }
            temet_work_core::Command::View | temet_work_core::Command::Watch => {
                Reply::View { view: host.view() }
            }
            temet_work_core::Command::WatchSummary => initial_summary(&host.view()),
            temet_work_core::Command::Follow {
                what: temet_work_core::follow::Followed::List(project),
            } => host
                .follow_listing(project, now_ms)
                .unwrap_or_else(|why| Reply::Refused {
                    conflict: None,
                    why,
                }),
            temet_work_core::Command::Follow { what } => {
                let view = host.view();
                let mut following = Following::default();
                following.follow(what);
                let held = Snapshot::for_followers(&view, host.world(), 0).heard_by(&following);
                Reply::Changed {
                    version: 0,
                    changes: held
                        .items
                        .iter()
                        .filter(|(key, _)| {
                            matches!(key, Key::Issue(_) | Key::Detail(_) | Key::Tracker(_))
                        })
                        .map(|(_, item)| Change::Put(item.clone()))
                        .collect(),
                }
            }
            temet_work_core::Command::Unfollow { .. } => Reply::Refused {
                conflict: None,
                why: "unfollow belongs to a connection that sent watch_summary".into(),
            },
            temet_work_core::Command::Functions { issue } => Reply::Done {
                text: temet_work_core::text::functions(host.world(), request.by.as_ref(), issue),
            },
            temet_work_core::Command::Issue { issue, json: true } => match host.issue_text(issue) {
                Ok(read) => {
                    let mut read = temet_work_core::pane::IssueRead::from(read);
                    read.version = host.world().updated.revision(issue);
                    match serde_json::to_string(&read) {
                        Ok(text) => Reply::Done { text },
                        Err(e) => Reply::Refused {
                            conflict: None,
                            why: e.to_string(),
                        },
                    }
                }
                Err(why) => Reply::Refused {
                    conflict: None,
                    why,
                },
            },
            temet_work_core::Command::Issue { issue, json: false } => Reply::Done {
                text: temet_work_core::text::issue(host.world(), issue, &host.issue_text(issue))
                    .unwrap_or_default(),
            },
            temet_work_core::Command::Merged {
                project,
                label,
                file,
            } => {
                let records =
                    host.world()
                        .merged(project, &hidden, label.as_deref(), file.as_deref());
                Reply::Done {
                    text: serde_json::to_string_pretty(&records).map_err(|e| e.to_string())?,
                }
            }
            temet_work_core::Command::Closed { group } => Reply::Done {
                text: temet_work_core::text::closed(host.world(), group).unwrap_or_default(),
            },
            temet_work_core::Command::Note { issue, id, .. } => Reply::Done {
                text: format!("note {id} is recorded on {issue}"),
            },
            temet_work_core::Command::Notes {
                issue: Some(issue),
                kind,
                stage,
                after,
                ..
            } => {
                let after = match after.as_deref().map(str::parse::<u64>).transpose() {
                    Ok(after) => after,
                    Err(_) => {
                        return Ok(Reply::Refused {
                            conflict: None,
                            why: format!(
                                "--after takes the number the last page ended with, not {:?}",
                                after.as_deref().unwrap_or_default()
                            ),
                        });
                    }
                };
                let applied = host.world().applied;
                let reloaded = after.filter(|a| *a > applied);
                let after = after.filter(|_| reloaded.is_none());
                let notes: Vec<temet_work_core::model::Note> = host
                    .world()
                    .notes_on(issue)
                    .into_iter()
                    .filter(|n| after.is_none_or(|a| n.at > a))
                    .filter(|n| kind.as_ref().is_none_or(|k| n.kind.name() == k))
                    .filter(|n| stage.as_ref().is_none_or(|s| n.stage.as_ref() == Some(s)))
                    .cloned()
                    .collect();
                let again =
                    temet_work_core::text::notes_command(issue, kind.as_ref(), stage.as_ref());
                let page = temet_work_core::text::issue_notes_page(&notes, &again, None, after);
                Reply::Done {
                    text: match reloaded {
                        Some(a) => format!(
                            "--after {a} is past this daemon's count of events ({applied}), as \
                             after a reload, so every note on {issue} follows.\n{page}"
                        ),
                        None => page,
                    },
                }
            }
            temet_work_core::Command::NotesAsRead { .. }
            | temet_work_core::Command::Records { .. }
            | temet_work_core::Command::Text { .. } => Reply::Refused {
                conflict: None,
                why: NO_RECORD_STORE.into(),
            },
            temet_work_core::Command::Runs { issue } => Reply::Runs {
                issue: issue.clone(),
                stages: host.world().runs_of(issue),
            },
            temet_work_core::Command::Timeline { json: true, .. } => Reply::Done {
                text: serde_json::to_string(&temet_work_core::pane::TimelineRead::default())
                    .expect("timeline JSON"),
            },
            temet_work_core::Command::Notes { .. }
            | temet_work_core::Command::Timeline { .. }
            | temet_work_core::Command::Scores { .. } => Reply::Done {
                text: "this daemon keeps no store, so it has no history to read\n".into(),
            },
            temet_work_core::Command::Health | temet_work_core::Command::ReportProblem { .. } => {
                Reply::Refused {
                    conflict: None,
                    why: "health and report_problem are answered by the daemon's loop".into(),
                }
            }
            temet_work_core::Command::Notices { json } => Reply::Done {
                text: temet_work_core::notice::listing(
                    host.world()
                        .shown_notices()
                        .filter(|r| r.issue.as_ref().is_none_or(|i| !hidden.contains(i))),
                    *json,
                ),
            },
            temet_work_core::Command::Experiments => Reply::Done {
                text: temet_work_core::text::experiments_page(host.world(), None),
            },
            temet_work_core::Command::Offerings => Reply::Done {
                text: host.world().offerings_text(),
            },
            temet_work_core::Command::BriefParts {
                project,
                issue,
                files,
            } => match temet_work_core::stagetext::brief_parts(
                host.world(),
                project,
                issue.as_ref(),
                files,
            ) {
                Ok(text) => Reply::Done { text },
                Err(why) => Reply::Refused {
                    conflict: None,
                    why,
                },
            },
            temet_work_core::Command::Cases {
                project,
                holdout,
                case,
                json,
            } => match case {
                Some(_) => Reply::Done {
                    text: "this daemon keeps no store, so it holds no case's diff or text\n".into(),
                },
                None => {
                    let rows: Vec<temet_work_core::cases::CaseRow> = host
                        .world()
                        .cases_of(project)
                        .filter(|c| analyst_sees(analyst, c))
                        .map(|c| temet_work_core::cases::CaseRow {
                            case: c.clone(),
                            has_diff: false,
                            has_text: false,
                            review: false,
                        })
                        .collect();
                    if *json {
                        match serde_json::to_string(&temet_work_core::cases::listed(
                            &rows, *holdout,
                        )) {
                            Ok(text) => Reply::Done { text },
                            Err(e) => Reply::Refused {
                                conflict: None,
                                why: e.to_string(),
                            },
                        }
                    } else {
                        Reply::Done {
                            text: temet_work_core::cases::list_text(project, &rows, *holdout),
                        }
                    }
                }
            },
            temet_work_core::Command::Workflow { issue, project } => Reply::Workflow {
                workflows: temet_work_core::workflow::workflows_of(
                    host.world(),
                    issue.as_ref(),
                    project.as_ref(),
                ),
            },
            temet_work_core::Command::Questions { issue, before } => Reply::Done {
                text: temet_work_core::text::questions(&host.world().issues[issue], *before),
            },
            temet_work_core::Command::Hear => {
                let world = host.world();
                let taken = request
                    .by
                    .as_ref()
                    .and_then(|by| world.agents.get(by))
                    .map(|agent| temet_work_core::tell::hear(world, agent))
                    .unwrap_or_default();
                Reply::Heard {
                    text: world.heard_text(&taken),
                    messages: taken.iter().map(|m| m.n).collect(),
                }
            }
            temet_work_core::Command::Refusal | temet_work_core::Command::Heard { .. } => {
                Reply::Done {
                    text: String::new(),
                }
            }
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
            if let temet_work_core::Command::RunNote { run, text } = &request.command {
                host.keep_run_note(run, text, now_ms)?;
            }
            let changed = changed_setting(&request.command, events.first());
            let dropped = match &request.command {
                temet_work_core::Command::Move { issue, .. } => host.world().open_pulls(issue),
                _ => Vec::new(),
            };
            let moved = assignment(host.world(), &request.command);
            let decided = events.iter().find_map(|e| match e {
                temet_work_core::Event::DecisionMade { decision } => Some(decision.id),
                _ => None,
            });
            let offered = events.iter().find_map(|e| match e {
                temet_work_core::Event::Offered { offering } => Some(offering.id),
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
            if let temet_work_core::Command::Heard { .. } = &request.command {
                return Ok(Reply::Done {
                    text: String::new(),
                });
            }
            if let temet_work_core::Command::Write { id, .. } = &request.command {
                return Ok(write_reply(host, id));
            }
            if let Some(text) = changed.or(moved) {
                return Ok(applied(host, text));
            }
            match &request.command {
                temet_work_core::Command::Choose { .. } => {
                    if let Some(id) = decided {
                        return Ok(Reply::Done {
                            text: format!("decision {} is recorded", id.0),
                        });
                    }
                }
                temet_work_core::Command::RunNote { run, .. } => {
                    return Ok(Reply::Done {
                        text: format!("result recorded for run {run}"),
                    });
                }
                temet_work_core::Command::Note { issue, id, .. } => {
                    return Ok(Reply::Done {
                        text: format!("note {id} is recorded on {issue}"),
                    });
                }
                temet_work_core::Command::Tell { .. }
                | temet_work_core::Command::Ask { .. }
                | temet_work_core::Command::Answer { .. } => {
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
                temet_work_core::Command::PlanStages { .. } => {
                    return Ok(applied(host, stage_reply(host.world(), &request.command)));
                }
                temet_work_core::Command::SetWorkflow { issue, .. } => {
                    return Ok(applied(host, temet_work_core::workflow::kept(issue)));
                }
                temet_work_core::Command::ReadTracker { project } => {
                    return Ok(Reply::Done {
                        text: format!("Tracker read requested for {project}"),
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
                temet_work_core::Command::RunMilestone {
                    project, milestone, ..
                }
                | temet_work_core::Command::PauseMilestone {
                    project, milestone, ..
                }
                | temet_work_core::Command::ResumeMilestone {
                    project, milestone, ..
                }
                | temet_work_core::Command::StopMilestone {
                    project, milestone, ..
                }
                | temet_work_core::Command::CancelMilestoneAt {
                    project, milestone, ..
                } => {
                    let run = host
                        .world()
                        .milestone_runs
                        .get(&(project.clone(), milestone.clone()));
                    let state = run.map_or("with its group", |r| r.state.name());
                    let times = run.map_or(0, |r| r.pending.len());
                    return Ok(applied(
                        host,
                        format!(
                            "{project} milestone {milestone} is {state}, with {times} time(s) set"
                        ),
                    ));
                }
                temet_work_core::Command::DismissNotice { id, .. } => {
                    let version = host
                        .world()
                        .lasting_notice(id)
                        .map_or(0, |l| l.notice.version);
                    return Ok(Reply::Applied {
                        text: format!("{id} is dismissed until it clears"),
                        version: temet_work_core::version::Version::Revision(version),
                    });
                }
                temet_work_core::Command::BuildCases { project } => {
                    let w = host.world();
                    return Ok(Reply::Done {
                        text: format!(
                            "building the cases of {project}: {} held, set version {}; \
                             temet-work cases {project} shows where they stand",
                            w.cases_of(project).count(),
                            w.case_version(project)
                        ),
                    });
                }
                temet_work_core::Command::Move { issue, .. } => {
                    let retained = host.world().open_pulls(issue);
                    let dropped: Vec<_> = dropped
                        .into_iter()
                        .filter(|p| !retained.contains(p))
                        .collect();
                    return Ok(applied(
                        host,
                        temet_work_core::text::moved(host.world(), issue, &dropped),
                    ));
                }
                temet_work_core::Command::ResumeAgent { agent, .. } => {
                    let key = temet_work_core::Effect::ResumeAgent {
                        at: None,
                        agent: agent.clone(),
                    }
                    .describe();
                    return Ok(match host.problems().get(&key) {
                        Some(why) => Reply::Refused {
                            conflict: None,
                            why: why.clone(),
                        },
                        None => Reply::Done {
                            text: format!("resuming {agent}; a failed start is shown in status"),
                        },
                    });
                }
                temet_work_core::Command::Stop { agent } => {
                    return Ok(Reply::Done {
                        text: stopped_reply(host, agent),
                    });
                }
                temet_work_core::Command::Warm { project, stage, .. } => {
                    return Ok(applied(
                        host,
                        format!(
                            "a new warm session is asked for {stage} of {project}; status shows it"
                        ),
                    ));
                }
                temet_work_core::Command::StartStage { issue, stage, .. } => {
                    return Ok(applied(host, format!("requested {stage} on {issue}")));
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
                temet_work_core::Command::Offer { .. } => {
                    if let Some(id) = offered {
                        return Ok(Reply::Done {
                            text: offered_reply(host.world(), id),
                        });
                    }
                }
                temet_work_core::Command::Analysed { group } => {
                    return Ok(Reply::Done {
                        text: format!("the analysis for {group} is done; your session is stopped"),
                    });
                }
                temet_work_core::Command::OverturnOffering { id, gate, .. } => {
                    let state = host
                        .world()
                        .offerings
                        .get(id)
                        .map_or_else(String::new, |o| format!(": it is {} now", o.state.line()));
                    return Ok(Reply::Done {
                        text: format!("offering {} is overturned at {}{state}", id.0, gate.word()),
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

/// The reply to an analyst's offer: the offering's number and where it stands.
fn offered_reply(world: &temet_work_core::World, id: temet_work_core::ids::OfferingId) -> String {
    match world.offerings.get(&id) {
        Some(o) => format!(
            "offering {} is recorded: {}{}; temet-work offerings shows what comes of it",
            id.0,
            o.state.line(),
            o.why
                .as_ref()
                .map_or_else(String::new, |w| format!(" ({w})"))
        ),
        None => format!("offering {} is recorded", id.0),
    }
}

/// Whether a case is listed to the sender: an analyst sees the working set
/// alone, anyone else every case.
pub(crate) fn analyst_sees(analyst: bool, case: &temet_work_core::cases::Case) -> bool {
    !analyst || case.side == temet_work_core::cases::Side::Working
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

/// Carries out an author's ready: the pull request's ready waits on the part that
/// reads pull requests ([`temet_work_core::Effect::CheckReady`]), which refuses a change
/// to `.temet-work/`; with no such part the events are logged. Replies with the stage.
fn ready(host: &mut Host, now_ms: u64, request: &Request, peer: &Peer) -> Result<Answered, String> {
    use temet_work_core::{Effect, Event};
    let events = match host.world().events(request.by.as_ref(), &request.command) {
        Ok(events) => events,
        Err(why) => {
            return Ok(Answered::now(Reply::Refused {
                conflict: None,
                why,
            }));
        }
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
    let no_part = temet_work_core::host::no_part(&check);
    let performed = host.perform(now_ms, &check)?;
    let command = request.command.clone();
    after(
        host,
        now_ms,
        performed,
        Box::new(move |host, now_ms, result| {
            let rest: Vec<Event> = match result {
                Ok(_) => events
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, e)| (i != at).then_some(e))
                    .collect(),
                Err(why) if why == no_part => events,
                Err(why) => {
                    return Ok(Answered::now(Reply::Refused {
                        conflict: None,
                        why,
                    }));
                }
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

/// Records a verdict with the files its reviewer opened, or unread on failure.
fn review(
    host: &mut Host,
    now_ms: u64,
    request: &Request,
    peer: &Peer,
) -> Result<Answered, String> {
    use temet_work_core::Effect;
    let mut events = match host.world().events(request.by.as_ref(), &request.command) {
        Ok(events) => events,
        Err(why) => {
            return Ok(Answered::now(Reply::Refused {
                conflict: None,
                why,
            }));
        }
    };
    let Some(at) = events.iter().position(|e| e.measured_review().is_some()) else {
        return answer_here(host, now_ms, request, peer).map(Answered::now);
    };
    let world = host.world();
    let reviewer = request
        .by
        .as_ref()
        .and_then(|id| world.agents.get(id))
        .filter(|a| a.role == temet_work_core::model::Role::Reviewer);
    let since_ms = reviewer.and_then(|a| {
        let started = world.activity.started_ms(&a.id)?;
        let round = a
            .issue
            .as_ref()
            .and_then(|id| world.issues.get(id))
            .and_then(|i| i.tests.as_ref())
            .and_then(|t| t.started_ms);
        Some(started.max(round.unwrap_or(started)))
    });
    events[at].set_review_time(since_ms.map(|since| now_ms.saturating_sub(since)));
    let issue = events[at].measured_review().expect("review to measure");
    let check = Effect::ReadOpened {
        issue: issue.clone(),
        events: events.clone(),
        reviewer: reviewer.map(|a| a.id.clone()),
        since_ms,
    };
    let performed = host.perform(now_ms, &check)?;
    let command = request.command.clone();
    after(
        host,
        now_ms,
        performed,
        Box::new(move |host, now_ms, result| {
            match result {
                Ok(recorded) if !recorded.iter().any(|e| e.measured_review().is_some()) => {
                    return Ok(Answered::now(Reply::Refused { conflict: None,
                        why: "the review changed while its files were read; review the current round and head".into(),
                    }));
                }
                Err(_) => {
                    for event in events {
                        host.handle(now_ms, event)?;
                    }
                }
                Ok(_) => {}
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
/// before it: which agent moved or was taken off and which issue gets a fresh agent.
/// `None` for any other command.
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
        Reply::Refused { why, .. } => format!("refused: {why}"),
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
        Reply::Applied { .. }
        | Reply::Done { .. }
        | Reply::View { .. }
        | Reply::Repo { .. }
        | Reply::Pull { .. }
        | Reply::Workflow { .. }
            if request.command.changes() =>
        {
            "done".to_string()
        }
        Reply::Done { .. }
        | Reply::View { .. }
        | Reply::Repo { .. }
        | Reply::Pull { .. }
        | Reply::Workflow { .. }
        | Reply::Steps { .. }
        | Reply::StepSession { .. }
        | Reply::Runs { .. }
        | Reply::Notes { .. }
        | Reply::Records { .. }
        | Reply::Text { .. }
        | Reply::Leases { .. }
        | Reply::Heard { .. }
        | Reply::Version { .. }
        | Reply::RepositoryChange { .. }
        | Reply::Progress { .. }
        | Reply::Applied { .. }
        | Reply::Changed { .. }
        | Reply::Health { .. } => {
            return None;
        }
    };
    let debug = format!("{:?}", request.command);
    Some(format!(
        "request: by={} {} -> {came_of_it}",
        request.by.as_ref().map_or("none", |a| a.0.as_str()),
        debug.split([' ', '{', '(']).next().unwrap_or_default(),
    ))
}

/// Carries out a person's refine: a new title is written to the issue in its tracker
/// before anything is logged, and a tracker that refuses it refuses the whole refine.
/// The reply says what changed, and for a send which agents stopped and which pull requests stay open.
fn refine(host: &mut Host, now_ms: u64, request: &Request) -> Result<Answered, String> {
    let now = |reply| Ok(Answered::now(reply));
    let events = match host.world().events(request.by.as_ref(), &request.command) {
        Ok(events) => events,
        Err(why) => {
            return now(Reply::Refused {
                conflict: None,
                why,
            });
        }
    };
    let Some(issue) = request.command.issue().cloned() else {
        return now(Reply::Refused {
            conflict: None,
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

/// Sets in the tracker each title that `events` from the `from`th on change, one after
/// another, then logs `events` and answers what changed. A tracker that refuses a
/// title refuses the refine, and nothing is logged.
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
            Err(why) => Ok(Answered::now(Reply::Refused {
                conflict: None,
                why,
            })),
            Ok(_) => retitle_then_refine(host, now_ms, events, issue, i + 1),
        }),
    )
}

/// Links an issue in its tracker as blocked by each issue a `depend` names that it
/// does not wait for yet, one at a time. The reply says which were linked and why the
/// others were not; a depend whose links all failed is refused.
fn depend(host: &mut Host, now_ms: u64, request: &Request) -> Result<Answered, String> {
    let links = match temet_work_core::command::depending(
        host.world(),
        request.by.as_ref(),
        &request.command,
    ) {
        Ok(links) => links,
        Err(why) => {
            return Ok(Answered::now(Reply::Refused {
                conflict: None,
                why,
            }));
        }
    };
    let temet_work_core::Command::Depend { issue, .. } = &request.command else {
        return Ok(Answered::now(Reply::Refused {
            conflict: None,
            why: "depend names no issue".into(),
        }));
    };
    let already_owned = match &request.command {
        temet_work_core::Command::Depend { on, .. } => host
            .world()
            .issues
            .get(issue)
            .map(|i| {
                on.iter()
                    .filter(|on| {
                        i.publication
                            .owned
                            .contains(&temet_work_core::plans::Entry::Blocker((*on).clone()))
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    for on in already_owned {
        host.handle(
            now_ms,
            temet_work_core::Event::DependencyLinked {
                issue: issue.clone(),
                on,
                at_ms: now_ms,
            },
        )?;
    }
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
            conflict: None,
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

/// Files an issue through the tracker, links it as blocked
/// by each issue it depends on, and answers with the new issue's id, the links
/// the tracker did not make, and how a later issue that waits for it is filed.
fn file(host: &mut Host, now_ms: u64, request: &Request) -> Result<Answered, String> {
    let effect =
        match temet_work_core::command::filing(host.world(), request.by.as_ref(), &request.command)
        {
            Ok(effect) => effect,
            Err(why) => {
                return Ok(Answered::now(Reply::Refused {
                    conflict: None,
                    why,
                }));
            }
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
        Err(why) => {
            return Reply::Refused {
                conflict: None,
                why,
            };
        }
    };
    let Some((issue, milestone, unlinked, unlabelled, part_of)) =
        events.iter().find_map(|e| match e {
            temet_work_core::Event::IssueFiled {
                issue,
                milestone,
                unlinked,
                unlabelled,
                part_of,
                ..
            } => Some((issue, milestone, unlinked, unlabelled, part_of)),
            _ => None,
        })
    else {
        return Reply::Refused {
            conflict: None,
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
    let omitted = if unlabelled.is_empty() {
        String::new()
    } else {
        format!(
            "; filed without labels ({}) because the tracker sets none",
            unlabelled.join(", ")
        )
    };
    let piece = part_of
        .as_ref()
        .map_or_else(String::new, |parent| format!(", part of {parent}"));
    Reply::Done {
        text: format!(
            "filed {issue}{milestone}{piece}{waits}{unlinked}{omitted}; an issue that waits for it is filed with \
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
    use crate::short_dir;

    fn target(value: Option<&str>) -> Result<(String, Option<String>), String> {
        transport_for(value, PathBuf::from("/s")).map(|t| t.describe())
    }

    fn workflow_transport() {
        use temet_work_core::ids::IssueId;
        use temet_work_core::workflow::Member;
        use temet_work_core::{Command, Effect, Event, Outcome, Part, World};
        #[derive(Default, Clone)]
        struct Reads(Arc<Mutex<usize>>);
        impl Part for Reads {
            fn id(&self) -> &'static str {
                "reads"
            }
            fn carry_out(&mut self, e: &Effect, _: &World, _: u64) -> Outcome {
                if matches!(e, Effect::ReadIssue { .. } | Effect::CheckWorkflow(_)) {
                    *self.0.lock().unwrap() += 1;
                }
                Outcome::NotMine
            }
        }
        for case in [
            "dry",
            "apply",
            "force",
            "missing",
            "lost preview",
            "bad preview",
            "lost apply",
            "refused apply",
        ] {
            let seven = IssueId::new("watch", "7");
            let mut world = working();
            world
                .issues
                .get_mut(&watch_12())
                .unwrap()
                .depends_on
                .push(seven.clone());
            if case != "missing" {
                world.apply(&Event::IssueSynced {
                    issue: seven.clone(),
                    labels: None,
                    title: "Set the rota".into(),
                    milestone: None,
                    depends_on: vec![],
                    order: 2,
                    from_outside: false,
                    closed: false,
                });
                let workflow = serde_json::from_value(
                    serde_json::json!({"issue":seven,"stages":null,"runs":true,"at_ms":11}),
                )
                .unwrap();
                world.apply(&Event::WorkflowSet { workflow });
            }
            let reads = Reads::default();
            let mut host = Host::new(world, vec![Box::new(reads.clone())]);
            let flags = match case {
                "dry" => " --dry-run",
                "force" => " --force",
                _ => "",
            };
            let args = format!("workflow watch#12 wait --chain{flags}")
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            let mut req = crate::cli::request(&args, None, |_| unreachable!()).unwrap();
            req.person = Some("vimes".into());
            req.relayed = true;
            let mut calls = 0;
            let result = send_prepared(&req, |r| {
                calls += 1;
                assert_eq!(r.person, req.person);
                assert!(r.relayed && r.by.is_none());
                let wire: Request =
                    serde_json::from_str(&serde_json::to_string(r).unwrap()).unwrap();
                assert_eq!(&wire, r);
                if calls == 1 {
                    assert!(matches!(r.command, Command::PreviewWorkflow { .. }));
                    assert!(r.client_id.is_none());
                    if case == "lost preview" {
                        return Err(ANSWER_LOST.into());
                    }
                    if case == "bad preview" {
                        return Ok(Reply::Workflow { workflows: vec![] });
                    }
                    return answer(&mut host, 7, r, &Peer::Person);
                }
                assert_eq!(calls, 2);
                assert!(r.client_id.is_some());
                let Command::ApplyWorkflow { members, force, .. } = &r.command else {
                    panic!("{r:?}")
                };
                assert_eq!(*force, case == "force");
                assert_eq!(
                    members,
                    &[
                        Member {
                            issue: watch_12(),
                            expect: (!*force).then_some(0)
                        },
                        Member {
                            issue: seven.clone(),
                            expect: (!*force).then_some(11)
                        }
                    ]
                );
                if case == "lost apply" {
                    return Err(ANSWER_LOST.into());
                }
                if case == "refused apply" {
                    let mut workflow = host.world().workflows[&seven].clone();
                    workflow.at_ms += 1;
                    host.handle(12, Event::WorkflowSet { workflow })?;
                }
                answer(&mut host, 12, r, &Peer::Person)
            });
            assert_eq!(*reads.0.lock().unwrap(), 0, "{case}");
            assert_eq!(
                calls,
                if matches!(case, "dry" | "missing" | "lost preview" | "bad preview") {
                    1
                } else {
                    2
                },
                "{case}"
            );
            match case {
                "lost apply" | "lost preview" => assert_eq!(result.unwrap_err(), ANSWER_LOST),
                "bad preview" => assert!(result.is_err()),
                "missing" | "refused apply" => {
                    assert!(matches!(result, Ok(Reply::Refused{why,..}) if why.contains("watch#7")))
                }
                _ => {
                    let Reply::Workflow { workflows } = result.unwrap() else {
                        panic!("{case}")
                    };
                    assert_eq!(
                        crate::cli::workflow_text(&workflows),
                        "watch#12 wait until end\nwatch#7 wait until end"
                    );
                }
            }
        }
    }

    fn the_plan_writer_sends_the_version_it_read_or_stops_without_a_write() {
        use temet_work_core::Command;
        use temet_work_core::version::{Target, Version};
        let args = "plan ankh#1 --stages -"
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let yaml = "checks:\n  - done_when: the clock strikes on time\n    proven_by: listening at noon\nstages:\n  - name: plan\n  - name: implement\n    checkout: worktree\n    brief: Mend the clock at Pseudopolis Yard\n";
        let mut plan =
            crate::cli::request(&args, Some("cheery".into()), |_| Ok(yaml.into())).unwrap();
        plan.secret = Some("watch".into());
        for version in [
            None,
            Some(Version::Token("wrong".into())),
            Some(Version::Revision(42)),
        ] {
            let mut sent = Vec::new();
            let reply = send_prepared(&plan, |r| {
                assert_eq!((&r.by, &r.secret), (&plan.by, &plan.secret));
                sent.push(r.command.clone());
                match &r.command {
                    Command::Version {
                        target: Target::Workflow { issue },
                    } if *issue == temet_work_core::ids::IssueId::new("ankh", "1") => version
                        .clone()
                        .map(|version| Reply::Version { version })
                        .ok_or_else(|| "connection closed".to_string()),
                    Command::PlanStages {
                        expect: Some(42), ..
                    } => Ok(Reply::version_refused(temet_work_core::version::Refusal {
                        why: "changed".into(),
                        current: Some(Version::Revision(43)),
                    })),
                    other => panic!("unexpected request {other:?}"),
                }
            });
            if matches!(version, Some(Version::Revision(_))) {
                assert!(matches!(
                    reply,
                    Ok(Reply::Refused {
                        conflict: Some(_),
                        ..
                    })
                ));
                assert_eq!(sent.len(), 2);
            } else {
                assert!(reply.is_err());
                assert_eq!(sent.len(), 1);
            }
        }
        assert!(
            plan.command
                .set_guard(temet_work_core::version::Guard::FORCE)
                .is_err()
        );
    }

    fn a_notice_is_dismissed_at_the_version_read_and_never_sent_again() {
        use temet_work_core::{Command, version::Version};
        let parse = |line: &str| {
            let args: Vec<String> = line.split_whitespace().map(String::from).collect();
            crate::cli::request(&args, None, |_| unreachable!())
        };
        assert_eq!(
            parse("notices").unwrap().command,
            Command::Notices { json: false }
        );
        assert_eq!(
            parse("notices --json").unwrap().command,
            Command::Notices { json: true }
        );
        for bad in ["notices dismiss", "notices dismiss a b", "notices clear a"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        for stale in [false, true] {
            let mut sent = Vec::new();
            let reply = send_prepared(&parse("notices dismiss c0ffee-3").unwrap(), |r| {
                sent.push(r.clone());
                Ok(match &r.command {
                    Command::Version {
                        target: temet_work_core::version::Target::Notice { id },
                    } if id == "c0ffee-3" => Reply::Version {
                        version: Version::Revision(4),
                    },
                    Command::DismissNotice { .. } if stale => {
                        Reply::version_refused(temet_work_core::version::Refusal {
                            why: "the record changed since it was read".into(),
                            current: Some(Version::Revision(5)),
                        })
                    }
                    Command::DismissNotice { .. } => Reply::Applied {
                        text: "c0ffee-3 is dismissed until it clears".into(),
                        version: Version::Revision(5),
                    },
                    other => panic!("{other:?}"),
                })
            });
            assert_eq!(sent.len(), 2, "one read and one write");
            assert!(sent[1].client_id.is_some(), "its progress can be followed");
            assert_eq!(
                serde_json::to_value(&sent[1].command).unwrap(),
                serde_json::json!({"command": "dismiss_notice", "id": "c0ffee-3", "expect": 4})
            );
            match reply.unwrap() {
                Reply::Applied { version, .. } if !stale => {
                    assert_eq!(version, Version::Revision(5));
                }
                Reply::Refused {
                    conflict: Some(c), ..
                } if stale => assert_eq!(c.current, Version::Revision(5)),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_versioned_cli_request_reads_once_or_uses_the_supplied_guard() {
        workflow_transport();
        a_notice_is_dismissed_at_the_version_read_and_never_sent_again();
        the_plan_writer_sends_the_version_it_read_or_stops_without_a_write();
        use temet_work_core::Command;
        let args = "start ankh#1 --stage survey"
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let named = crate::cli::request(&args, None, |_| unreachable!()).unwrap();
        for fail in [true, false] {
            let mut calls = Vec::new();
            let reply = send_prepared(&named, |r| {
                calls.push(r.clone());
                if matches!(
                    r.command,
                    Command::Version {
                        target: temet_work_core::version::Target::Issue { .. }
                    }
                ) {
                    if fail {
                        return Err("read failed".into());
                    }
                    return Ok(Reply::Version {
                        version: Version::Revision(7),
                    });
                }
                assert!(r.client_id.is_some());
                assert_eq!(
                    r.command.guard().unwrap().expect,
                    Some(Version::Revision(7))
                );
                let wire = serde_json::to_value(&r.command).unwrap();
                assert_eq!(wire["command"], "start_stage");
                assert_eq!(wire["stage"], "survey");
                Ok(Reply::version_refused(temet_work_core::version::Refusal {
                    why: "the issue changed".into(),
                    current: Some(Version::Revision(8)),
                }))
            });
            assert_eq!(calls.len(), if fail { 1 } else { 2 });
            if fail {
                assert!(reply.is_err());
            } else {
                assert!(
                    matches!(reply,Ok(Reply::Refused{conflict:Some(c),..}) if c.current==Version::Revision(8))
                );
            }
        }
        use temet_work_core::version::{Guard, Version};
        let seen = Version::Token("v1-watch".into());
        for (name, args, fail_read, refused, calls) in [
            ("automatic", "", false, false, 2),
            ("explicit", "--expect v1-watch", false, false, 1),
            ("forced", "--force", false, false, 1),
            ("failed read", "", true, false, 1),
            ("stale", "", false, true, 2),
        ] {
            let args = format!("set global sync_every 30 --id vimes-4 {args}")
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            let mut request =
                crate::cli::request(&args, Some("vimes".into()), |_| unreachable!()).unwrap();
            request.secret = Some("vimes-secret".into());
            let mut got = Vec::new();
            let reply = send_prepared(&request, |r| {
                got.push(r.clone());
                if matches!(r.command, temet_work_core::Command::Version { .. }) {
                    return if fail_read {
                        Err("read failed".into())
                    } else {
                        Ok(Reply::Version {
                            version: seen.clone(),
                        })
                    };
                }
                Ok(if refused {
                    Reply::version_refused(temet_work_core::version::Refusal {
                        why: "the record changed since it was read".into(),
                        current: Some(Version::Token("v1-new".into())),
                    })
                } else {
                    Reply::Applied {
                        text: "kept".into(),
                        version: seen.clone(),
                    }
                })
            });
            assert_eq!(got.len(), calls, "{name}");
            assert!(
                got.iter()
                    .all(|r| r.by == request.by && r.secret == request.secret),
                "{name}"
            );
            if fail_read {
                assert_eq!(reply, Err("read failed".into()));
                assert!(matches!(
                    got[0].command,
                    temet_work_core::Command::Version { .. }
                ));
                continue;
            }
            match reply.unwrap() {
                Reply::Refused {
                    conflict: Some(conflict),
                    ..
                } if refused => {
                    assert_eq!(conflict.current, Version::Token("v1-new".into()), "{name}")
                }
                Reply::Applied { .. } if !refused => {}
                other => panic!("{name}: {other:?}"),
            }
            let last = got.last().unwrap();
            assert_eq!(last.client_id.as_deref(), Some("vimes-4"), "{name}");
            let guard = if name == "forced" {
                Guard::FORCE
            } else {
                Guard {
                    expect: Some(seen.clone()),
                    force: false,
                }
            };
            assert_eq!(last.command.guard(), Some(guard), "{name}");
        }
    }

    #[test]
    fn the_daemon_variable_names_a_socket_ssh_or_tcp_and_anything_else_is_refused() {
        cases![
            unset_or_empty_is_the_local_socket,
            ssh_takes_a_host_a_user_and_a_port,
            tcp_takes_a_host_and_a_port_and_an_ipv6_address_in_brackets,
            tcp_without_a_port_or_a_host_or_with_a_path_is_refused_naming_the_forms,
            any_other_scheme_is_refused_naming_the_variable_and_the_forms,
        ];
    }

    #[test]
    fn requests_carry_their_sender_and_build_and_the_socket_answers_them() {
        cases![
            request_line_logs_changes_and_refusals_and_no_answered_read,
            the_daemon_answers_closed_with_the_issues_a_person_closed,
            a_depend_request_retires_ownership_of_an_existing_plan_blocker,
            a_request_is_the_persons_only_with_the_token_in_the_file_read_for_each_request,
            the_relay_marks_a_request_and_passes_anything_else_on,
            a_request_without_the_new_fields_still_parses_and_debug_hides_the_secret,
            the_socket_says_its_build_and_still_answers_the_next_request,
            a_request_sent_before_the_daemon_takes_its_socket_is_answered_on_it,
            a_socket_that_takes_the_request_and_never_answers_is_given_up_on,
            a_note_whose_answer_is_lost_is_sent_once_more_with_the_same_id,
            the_relay_asks_and_sends_the_request_on_one_connection,
            a_daemon_that_does_not_say_its_build_is_sent_no_request,
            relay_asks_the_daemon_its_build_to_refuse_a_caller_that_sends_none,
        ];
    }

    #[test]
    fn each_hop_is_held_to_its_deadlines_and_says_why_it_failed() {
        cases![
            every_hop_limits_the_connect_and_the_silence_before_the_target,
            a_hop_that_never_answers_is_killed_at_the_deadline,
            a_chatty_hop_that_answers_in_time_returns_the_reply,
            a_reply_counts_when_a_process_left_behind_holds_the_pipe_open,
            a_failed_ssh_hop_says_which_step_failed,
        ];
    }

    #[test]
    fn the_daemon_answers_ready_and_notes() {
        cases![
            ready_in_a_build_without_the_code_host_counts_as_before,
            an_open_issues_notes_after_the_last_read_are_only_the_new_ones,
        ];
    }

    fn unset_or_empty_is_the_local_socket() {
        assert_eq!(target(None), Ok(("local:/s".into(), None)));
        assert_eq!(target(Some("")), Ok(("local:/s".into(), None)));
    }

    fn ssh_takes_a_host_a_user_and_a_port() {
        assert_eq!(
            target(Some("ssh://watch.invalid")),
            Ok(("watch.invalid".into(), None))
        );
        assert_eq!(
            target(Some("ssh://vimes@watch.invalid:2222")),
            Ok(("vimes@watch.invalid".into(), Some("2222".into())))
        );
    }

    /// An `Ssh` to a host that does not exist, whose program is a shell script
    /// with this body. The second value is the script's path, removed with its
    /// folder by the caller.
    fn fake_ssh(name: &str, body: &str) -> (Ssh, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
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
            conflict: None,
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
                ..Default::default()
            },
        };
        let set = Command::Set {
            guard: temet_work_core::version::Guard::FORCE,
            target: Target::Global,
            role: None,
            key: "model".into(),
            value: "sonnet".into(),
        };
        let settings = Command::Settings {
            json: false,
            target: Target::Global,
            role: None,
        };

        assert_eq!(line(None, Command::View, &view), None);
        assert_eq!(line(None, Command::Status, &done), None);
        let read = Command::Issue {
            json: false,
            issue: issue(),
        };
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

    fn the_daemon_answers_closed_with_the_issues_a_person_closed() {
        use temet_work_core::ids::{GroupId, IssueId, ProjectId};
        use temet_work_core::{Command, Event, World};

        let ankh = ProjectId::new("ankh");
        let sync = |key, closed| Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", key),
            title: "Wind the clock".into(),
            milestone: None,
            depends_on: Vec::new(),
            order: 3,
            from_outside: false,
            closed,
        };
        let planned = |key| Event::PlanWritten {
            issue: IssueId::new("ankh", key),
            plan: temet_work_core::model::Plan {
                functions: vec!["wind_clock".into()],
                ..Default::default()
            },
        };
        let compared = |key| Event::PlanCompared {
            issue: IssueId::new("ankh", key),
            revision: 1,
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
            sync("3", false),
            planned("3"),
            compared("3"),
            sync("4", false),
            planned("4"),
            compared("4"),
            sync("3", true),
        ]);
        let mut host = Host::new(world, Vec::new());
        let functions = Request::new(
            None,
            Command::Functions {
                issue: IssueId::new("ankh", "3"),
            },
        );
        assert_eq!(
            answer(&mut host, 0, &functions, &Peer::Person).unwrap(),
            Reply::Done {
                text: "wind_clock  ankh#4".into()
            }
        );
        let loaded = temet_work_core::World::from_loaded(
            host.world().objects().without_done_plans(),
            Default::default(),
        );
        let mut reloaded = Host::new(loaded, Vec::new());
        assert_eq!(
            answer(&mut reloaded, 0, &functions, &Peer::Person).unwrap(),
            Reply::Done {
                text: "wind_clock  ankh#4".into()
            }
        );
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
                conflict: None,
                why: "there is no group guild".into()
            }
        );
    }

    fn a_depend_request_retires_ownership_of_an_existing_plan_blocker() {
        use temet_work_core::{
            Event, World,
            ids::{IssueId, ProjectId},
            model::Plan,
            plans::Entry,
        };
        let target = IssueId::new("ankh", "12");
        let blocker = IssueId::new("ankh", "7");
        let (mut world, _) = World::replay(&[
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::IssueSynced {
                labels: None,
                issue: target.clone(),
                title: "Wind the clock".into(),
                milestone: None,
                depends_on: vec![blocker.clone()],
                order: 12,
                from_outside: false,
                closed: false,
            },
            Event::IssueSynced {
                labels: None,
                issue: blocker.clone(),
                title: "Oil the clock".into(),
                milestone: None,
                depends_on: Vec::new(),
                order: 7,
                from_outside: false,
                closed: false,
            },
        ]);
        let entry = Entry::Blocker(blocker.clone());
        let issue = world.issues.get_mut(&target).unwrap();
        issue.plan = Some(Plan {
            depends_on: vec![blocker.clone()],
            ..Default::default()
        });
        issue.publication.owned.insert(entry.clone());
        issue.publication.present.insert(entry.clone());
        let mut host = Host::new(world, Vec::new());
        let request = Request::new(
            None,
            temet_work_core::Command::Depend {
                issue: target.clone(),
                on: vec![blocker],
            },
        );
        let response = answer(&mut host, 1, &request, &Peer::Person).unwrap();
        assert!(matches!(response, Reply::Done { .. }));
        let loaded = World::from_loaded(host.world().objects(), Default::default());
        assert!(!loaded.issues[&target].publication.owned.contains(&entry));
        let mut loaded = loaded;
        loaded.issues.get_mut(&target).unwrap().plan = Some(Plan::default());
        assert!(!loaded.plan_delta(&target).remove.contains(&entry));
    }

    /// A person-token file no test makes.
    const NO_PERSON: &str = "/nonexistent/temet-work/person-token";

    fn carrying(person: Option<&str>, command: temet_work_core::Command) -> Request {
        Request {
            person: person.map(String::from),
            ..Request::new(None, command)
        }
    }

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
        for command in [
            Command::Called {
                step: "watch#12:3".parse().unwrap(),
            },
            Command::Points {
                step: "watch#12:3".parse().unwrap(),
            },
        ] {
            assert_eq!(peer_of(&carrying(None, command.clone()), &file), Peer::NONE);
            assert_eq!(
                peer_of(&carrying(Some(&token), command.clone()), &file),
                Peer::Person
            );
            assert!(matches!(
                read_answer(&command, Ok(temet_work_core::Answer::Now("invalid".into()))).wait(),
                Reply::Refused { .. }
            ));
        }
        assert_eq!(hold(Some(&token)), Peer::Person);
        let named = Command::StartStage {
            issue: temet_work_core::ids::IssueId::new("ankh", "1"),
            stage: "plan".into(),
            guard: Default::default(),
        };
        let world = temet_work_core::World::default();
        for (person, by, ok) in [
            (Some(token.as_str()), None, true),
            (None, None, false),
            (Some(token.as_str()), Some("carrot"), false),
        ] {
            let mut r = carrying(person, named.clone());
            r.by = by.map(temet_work_core::ids::AgentId::new);
            let sender = sender_of(&r, &peer_of(&r, &file));
            assert_eq!(
                temet_work_core::sender::admit(&world, &sender, &named).is_ok(),
                ok
            );
        }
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
        assert_eq!(
            peer_of(&carrying(Some("not-the-token"), Command::Status), &file),
            Peer::NONE
        );
        crate::token::make_person(&file, true).expect("made anew");
        let new = crate::token::read_as(&file, crate::token::Kind::Person).expect("read");
        assert!(matches!(
            hold(Some(&token)),
            Peer::Unproven { why: Some(_) }
        ));
        assert_eq!(hold(Some(&new)), Peer::Person);
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        let peer = hold(Some(&new));
        let Peer::Unproven { why: Some(why) } = &peer else {
            panic!("{peer:?}");
        };
        assert!(
            why.contains(&file.display().to_string()) && why.contains("0644"),
            "{why}"
        );
        let refused = temet_work_core::sender::admit(
            &temet_work_core::World::default(),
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

    fn the_relay_marks_a_request_and_passes_anything_else_on() {
        let line = r#"{"by":"author-1","secret":"s","command":{"command":"status"}}"#;
        let marked: Request = serde_json::from_str(&relayed(line)).expect("a request");
        assert!(marked.relayed);
        assert_eq!(marked.secret.as_deref(), Some("s"));
        assert_eq!(marked.person, None);
        let hold = r#"{"by":null,"person":"p","command":{"command":"hold"}}"#;
        let marked: Request = serde_json::from_str(&relayed(hold)).expect("a request");
        assert_eq!(marked.person.as_deref(), Some("p"));
        let lying = r#"{"by":null,"relayed":false,"command":{"command":"status"}}"#;
        assert!(
            serde_json::from_str::<Request>(&relayed(lying))
                .expect("request")
                .relayed
        );
        assert_eq!(relayed("not json"), "not json");
    }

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
        let uname = Command::new("uname").arg("-n").output().expect("uname");
        assert!(uname.status.success());
        let name = String::from_utf8(uname.stdout).expect("this machine's name");
        let name = shell_word(name.trim());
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

    /// A socket path in a [`short_dir::ShortDir`] of its own, removed with it.
    struct Socket(
        PathBuf,
        #[expect(dead_code, reason = "removes the folder when dropped")] short_dir::ShortDir,
    );

    impl std::ops::Deref for Socket {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for Socket {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    /// A short socket path of its own, also in deeply nested worktrees.
    fn socket_at(name: &str) -> Socket {
        let dir = short_dir::ShortDir::new();
        Socket(dir.path().join(format!("{name}.sock")), dir)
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
        assert_eq!(
            ask(r#"{"ask":"build"}"#),
            Ok(Reply::Done {
                text: crate::BUILD.into()
            })
        );
        assert!(matches!(
            ask(r#"{"ask":"run"}"#),
            Ok(Reply::Refused { why, .. }) if why.contains("no run id")
        ));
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

    fn a_request_sent_before_the_daemon_takes_its_socket_is_answered_on_it() {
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

    fn a_socket_that_takes_the_request_and_never_answers_is_given_up_on() {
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
                if n == drops {
                    let _ = writeln!(stream, r#"{{"reply":"done","text":"noted"}}"#);
                }
            }
            lines
        })
    }

    fn note(id: &str) -> Request {
        Request {
            client_id: None,
            by: None,
            secret: None,
            relayed: false,
            read_only: false,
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

    fn a_note_whose_answer_is_lost_is_sent_once_more_with_the_same_id() {
        let id = "0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a1b";
        let path = socket_at("note-lost-once");
        let daemon = dropping(&path, 1);
        let local = Local {
            path: path.to_path_buf(),
        };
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

        let path = socket_at("note-lost-twice");
        let daemon = dropping(&path, 2);
        let local = Local {
            path: path.to_path_buf(),
        };
        let why = send_request(&local, &note(id)).expect_err("lost twice");
        drop(UnixStream::connect(&path));
        let lines = daemon.join().expect("daemon");
        let _ = std::fs::remove_file(&path);
        assert!(why.starts_with(ANSWER_LOST), "{why}");
        assert!(why.contains(&format!("give --id {id}")), "{why}");
        assert_eq!(lines.len(), 3, "{lines:?}");

        let path = socket_at("status-lost");
        let daemon = dropping(&path, 1);
        let local = Local {
            path: path.to_path_buf(),
        };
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

    fn a_daemon_that_does_not_say_its_build_is_sent_no_request() {
        let path = socket_at("older-daemon");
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
                conflict: None,
                why: format!(
                    "the daemon at {} does not say its build: it was started from an older temet-work; restart it",
                    path.display()
                )
            }
        );
        assert_eq!(lines, [r#"{"ask":"build"}"#]);
    }

    fn relay_asks_the_daemon_its_build_to_refuse_a_caller_that_sends_none() {
        let path = socket_at("no-build");
        let requests = listen_as(&path, "octarine", Path::new(NO_PERSON)).expect("listen");
        let reply = relayed_status(&path, Caller::default());
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            reply,
            Reply::Refused { conflict: None,
                why: "temet-work on the other machine is build unknown, the daemon is build octarine: update it".into()
            }
        );
        assert!(requests.try_recv().is_err(), "the request was forwarded");
    }

    fn a_hop_that_never_answers_is_killed_at_the_deadline() {
        let (mut ssh, script) = fake_ssh("silent", "echo $$ >\"$0.pid\"\nexec sleep 30");
        ssh.deadline = Duration::from_millis(100);
        let started = Instant::now();
        let reply = ssh.send(&status(Some("x".repeat(1 << 20))));
        let took = started.elapsed();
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
            let alive = Command::new("kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .expect("kill");
            assert!(!alive.success(), "process {pid} is still there");
        }
    }

    fn a_chatty_hop_that_answers_in_time_returns_the_reply() {
        let (ssh, script) = fake_ssh(
            "chatty",
            &format!("head -c 1000000 /dev/zero >&2\ncat >/dev/null\n{REPLY}"),
        );
        let reply = ssh.send(&status(None));
        remove(&script);
        assert_eq!(reply, all_quiet());
    }

    fn a_reply_counts_when_a_process_left_behind_holds_the_pipe_open() {
        let (mut ssh, script) = fake_ssh(
            "lingering",
            &format!("sleep 5 >/dev/null &\necho $! >\"$0.pid\"\n{REPLY}"),
        );
        ssh.deadline = Duration::from_secs(10);
        ssh.grace = Duration::from_millis(50);
        let reply = ssh.send(&status(None));
        let pid = std::fs::read_to_string(script.with_extension("pid")).expect("pid");
        let _ = Command::new("kill").arg(pid.trim()).status();
        remove(&script);
        assert_eq!(reply, all_quiet());
    }

    fn a_failed_ssh_hop_says_which_step_failed() {
        for (exit, stderr, why) in [
            (
                255,
                "ssh: Could not resolve hostname unseen-university.invalid",
                "could not connect: ssh: Could not resolve hostname unseen-university.invalid",
            ),
            (
                255,
                "ssh: connect to host unseen-university.invalid port 22: Connection refused",
                "could not connect: ssh: connect to host unseen-university.invalid port 22: Connection refused",
            ),
            (
                127,
                "sh: temet-work: not found",
                "temet-work is not on the other machine's PATH: install it there, on the PATH a non-interactive ssh gets",
            ),
            (
                4,
                "no temet-work daemon answers at /nobody.sock",
                "no temet-work daemon answers at /nobody.sock",
            ),
        ] {
            let (ssh, script) = fake_ssh("failed", &format!("echo '{stderr}' >&2\nexit {exit}"));
            let reply = ssh.send(&status(None));
            remove(&script);
            assert_eq!(
                reply,
                Err(format!("ssh unseen-university.invalid: {why}")),
                "exit {exit}: {stderr}"
            );
        }
    }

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
        let address = "tcps://[::1]:7420";
        let pin = "ab".repeat(32);
        assert_eq!(
            target(Some(&format!("{address}?sha256={pin}"))),
            Ok((address.into(), None))
        );
        for bad in [
            "",
            "aa",
            &format!(":{pin}"),
            &format!("{pin}:"),
            &"zz".repeat(32),
        ] {
            let error = target(Some(&format!("{address}?sha256={bad}"))).expect_err(bad);
            assert!(error.contains("fingerprint"), "{bad}: {error}");
        }
    }

    fn tcp_without_a_port_or_a_host_or_with_a_path_is_refused_naming_the_forms() {
        for bad in [
            "tcps://[::1]:7420?other=aa",
            "tcp://100.64.0.2:7420?sha256=aa",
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
                labels: None,
                issue: watch_12(),
                title: "A night shift on the rota".into(),
                milestone: None,
                depends_on: Vec::new(),
                order: 1,
                from_outside: false,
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
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            },
        ]);
        world.issues.get_mut(&watch_12()).expect("issue").stage = Stage::Working;
        world
    }

    /// A read through a part is made as a read-only run's when the sender is a discussion
    /// session, however the request says so, and as any other read for everyone else.
    #[test]
    fn a_discussion_sessions_reads_are_held_back_by_its_name_or_its_secret() {
        use temet_work_core::{Answer, Command, Part, World, ids::AgentId, ids::MachineId};
        struct Held(std::sync::Arc<std::sync::Mutex<Vec<bool>>>);
        impl Part for Held {
            fn id(&self) -> &'static str {
                "held"
            }
            fn read(&mut self, _: &World, _: &Command) -> Option<Result<Answer, String>> {
                let held = temet_work_core::reading::read_only();
                self.0.lock().expect("reads").push(held);
                Some(Ok(Answer::Now("read".into())))
            }
        }
        let mut world = working();
        let author = AgentId::new("author-1");
        let mut talker = world.agents[&author].clone();
        talker.id = AgentId::new("author-2");
        talker.discussion = Some(1);
        talker.secret_digest = Some(crate::token::digest("bell"));
        world.agents.insert(talker.id.clone(), talker);
        let named = world.agents.get_mut(&author).expect("the author");
        named.secret_digest = Some(crate::token::digest("lantern"));
        let held = std::sync::Arc::default();
        let part = Held(std::sync::Arc::clone(&held));
        let mut host = Host::new(world, vec![Box::new(part)]);
        for (by, secret, expected) in [
            (Some("author-2"), Some("bell"), Some(true)),
            (None, Some("bell"), Some(true)),
            (Some("author-1"), Some("bell"), None),
            (Some("author-9"), Some("bell"), None),
            (Some("author-2"), None, None),
            (Some("author-1"), Some("lantern"), Some(false)),
            (None, Some("lantern"), Some(false)),
            (None, None, Some(false)),
        ] {
            let request = Request {
                secret: secret.map(String::from),
                ..Request::new(
                    by.map(AgentId::new),
                    Command::ProjectOf {
                        machine: MachineId::new("pseudopolis"),
                        path: "/srv/nowhere".into(),
                    },
                )
            };
            let reply = super::answer(&mut host, 1, &request, &Peer::NONE).expect("an answer");
            let reads = std::mem::take(&mut *held.lock().expect("reads"));
            assert_eq!(
                reads,
                Vec::from_iter(expected),
                "{by:?} {secret:?}: {reply:?}"
            );
            assert!(!temet_work_core::reading::read_only(), "{by:?} {secret:?}");
        }
    }

    #[test]
    fn peer_question_commands() {
        use temet_work_core::{Command, ids::AgentId, model::Role};
        let mut w = working();
        let by = AgentId::new("author-1");
        let to = AgentId::new("refiner-1");
        let mut refiner = w.agents[&by].clone();
        refiner.id = to.clone();
        refiner.role = Role::Refiner;
        refiner.secret_digest = Some(crate::token::digest("lantern"));
        w.agents.insert(to.clone(), refiner);
        w.agents.get_mut(&by).unwrap().secret_digest = Some(crate::token::digest("bell"));
        let mut host = Host::new(w, vec![]);
        let mut send = |by, secret: Option<&str>, command| {
            let mut req = Request::new(by, command);
            req.secret = secret.map(String::from);
            answer(&mut host, 1, &req, &Peer::Person).unwrap()
        };
        let ask = Command::Ask {
            issue: watch_12(),
            role: "refiner".into(),
            text: "Which gate?".into(),
        };
        let reply = Command::Answer {
            issue: watch_12(),
            question: 1,
            text: "West".into(),
        };
        for cmd in [&ask, &reply] {
            assert!(matches!(
                send(None, None, cmd.clone()),
                Reply::Refused { .. }
            ));
            assert!(matches!(
                send(Some(by.clone()), Some("spoon"), cmd.clone()),
                Reply::Refused { .. }
            ));
        }
        assert!(
            matches!(send(Some(by),Some("bell"),ask), Reply::Done {text} if text == "question 1 on watch#12 recorded and queued for the refiner")
        );
        assert!(
            matches!(send(Some(to.clone()),Some("lantern"),reply.clone()), Reply::Done {text} if text == "answer to question 1 on watch#12 recorded and queued for the author")
        );
        assert!(matches!(
            send(Some(to), Some("lantern"), reply),
            Reply::Refused { .. }
        ));
        let read = |before| Command::Questions {
            issue: watch_12(),
            before,
        };
        assert!(
            matches!(send(None,None,read(None)), Reply::Done {text} if text.contains("Which gate?") && text.contains("Answer to question 1") && text.contains("West"))
        );
        assert!(
            matches!(send(None,None,read(Some(1))), Reply::Done {text} if !text.contains("West"))
        );
        assert_eq!(host.world().messages_on(&watch_12()).len(), 2);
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

    fn an_open_issues_notes_after_the_last_read_are_only_the_new_ones() {
        use temet_work_core::Command;
        let mut host = Host::new(working(), Vec::new());
        let write = |host: &mut Host, n: u8, text: &str| {
            let note = Request::new(
                None,
                Command::Note {
                    issue: watch_12(),
                    id: format!("0193a1b2-7c3d-7e4f-8a5b-6c7d8e9f0a{n:02x}"),
                    kind: "finding".into(),
                    text: text.into(),
                    replaces: None,
                    step: None,
                },
            );
            let reply = answer(host, 1, &note, &Peer::Person).expect("logged");
            assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
        };
        let read = |host: &mut Host, after: Option<&str>| {
            let notes = Request::new(
                None,
                Command::Notes {
                    issue: Some(watch_12()),
                    kind: None,
                    stage: None,
                    search: None,
                    project: None,
                    after: after.map(String::from),
                },
            );
            match answer(host, 1, &notes, &Peer::Person).expect("answered") {
                Reply::Done { text } => text,
                other => panic!("{other:?}"),
            }
        };
        let resume = |text: &str| -> String {
            let last = text.lines().last().unwrap_or_default();
            let (_, n) = last.rsplit_once("--after ").expect(text);
            assert!(
                last.starts_with("Newer notes only: temet-work notes watch#12 --after"),
                "{text}"
            );
            n.to_string()
        };
        write(&mut host, 1, "The clock is wound backwards");
        write(&mut host, 2, "Nobby has the key");
        let all = read(&mut host, None);
        assert!(
            all.contains("wound backwards") && all.contains("Nobby"),
            "{all}"
        );
        let after = resume(&all);
        write(&mut host, 3, "The bell rang at midnight");
        let new = read(&mut host, Some(&after));
        assert!(new.contains("bell rang"), "{new}");
        assert!(
            !new.contains("wound backwards") && !new.contains("Nobby"),
            "{new}"
        );
        let after = resume(&new);
        let none = read(&mut host, Some(&after));
        assert_eq!(
            none,
            format!(
                "no notes after {after}. Newer notes only: temet-work notes watch#12 --after \
                 {after}\n"
            )
        );
        let past = read(&mut host, Some("999999999"));
        assert!(
            past.starts_with("--after 999999999 is past this daemon's count of events"),
            "{past}"
        );
        assert!(
            past.contains("wound backwards") && past.contains("Nobby") && past.contains("bell"),
            "{past}"
        );
        let refused = answer(
            &mut host,
            1,
            &Request::new(
                None,
                Command::Notes {
                    issue: Some(watch_12()),
                    kind: None,
                    stage: None,
                    search: None,
                    project: None,
                    after: Some("yesterday".into()),
                },
            ),
            &Peer::Person,
        )
        .expect("answered");
        assert!(matches!(refused, Reply::Refused { .. }), "{refused:?}");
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
        use crate::git_history::{bare, commit};
        let repo = dir.join("watch");
        let mut stream = String::new();
        commit(
            &mut stream,
            1,
            "refs/heads/main",
            None,
            "The watch house",
            &[
                (".temet-work/config.toml", "[review]\nrounds = 2\n"),
                ("roles/vimes.md", "Read the roster"),
                ("src/rota.rs", "pub fn rota() {}\n"),
            ],
        );
        for (mark, number, path, text) in [
            (2, "57", ".temet-work/config.toml", "[review]\nrounds = 1\n"),
            (3, "59", "src/rota.rs", "pub fn rota() { night() }\n"),
        ] {
            let pull = format!("refs/pull/{number}/head");
            commit(
                &mut stream,
                mark,
                &pull,
                Some(1),
                "A change",
                &[(path, text)],
            );
        }
        bare(&repo.join(".git"), &stream);
        git(&repo, &["config", "core.bare", "false"]);
        git(&repo, &["reset", "--quiet", "--hard"]);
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
        use temet_work_core::version::{Refusal, Version};

        let mut fake = tracker::FakeTracker::default();
        fake.issues.push((
            "ankh-morpork/watch".into(),
            tracker::TrackedIssue {
                meta: None,
                key: "3".into(),
                title: "Light the lamps".into(),
                body: String::new(),
                milestone: None,
                depends_on: Vec::new(),
                order: 3,
                from_outside: false,
                closed: true,
            },
        ));
        fake.issues.push((
            "ankh-morpork/watch".into(),
            tracker::TrackedIssue {
                meta: None,
                key: "5".into(),
                title: "Wind the clock".into(),
                body: String::new(),
                milestone: None,
                depends_on: Vec::new(),
                order: 5,
                from_outside: false,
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
                conflict: None,
                why: "there is no issue watch#4".into()
            }
        );
        let five = IssueId::new("watch", "5");
        let workflow = |expect, force| {
            Request::new(
                None,
                Command::SetWorkflow {
                    force,
                    issue: five.clone(),
                    stages: Some(vec![serde_json::json!({"name": "plan"})]),
                    planned: false,
                    runs: false,
                    until: None,
                    at_ms: 1_764_770_000_000,
                    expect,
                },
            )
        };
        host.flush(1).expect("finish the previous request");
        for (expect, force, refusal) in [
            (
                None,
                false,
                "the edit needs the version read in expect, or force".into(),
            ),
            (
                Some(0),
                true,
                "expect and force cannot be used together".into(),
            ),
            (
                Some(17),
                false,
                Refusal {
                    why: "the record changed since it was read".into(),
                    current: Some(Version::Revision(0)),
                },
            ),
        ] {
            let result = answer_or_defer(&mut host, 1, &workflow(expect, force), &Peer::Person)
                .expect("an answer");
            assert!(matches!(result, Answered::Now(_)), "{expect:?} {force}");
            assert_eq!(result.wait(), Reply::version_refused(refusal));
            assert!(host.logged().is_empty(), "{expect:?} {force}");
            let flush = host.flush(1).expect("no import or workflow work");
            assert!(flush.jobs.is_empty(), "{expect:?} {force}");
            assert!(
                !host.world().issues.contains_key(&five),
                "{expect:?} {force}"
            );
            assert!(
                !host.world().workflows.contains_key(&five),
                "{expect:?} {force}"
            );
        }
        assert_eq!(
            as_the_daemon(&mut host, &workflow(Some(0), false)),
            Reply::Applied {
                text: "the workflow of watch#5 is kept".into(),
                version: temet_work_core::version::Version::Revision(1_764_770_000_000),
            }
        );
        assert_eq!(host.world().issues[&five].stage, Stage::Done);
        assert_eq!(host.world().workflows[&five].at_ms, 1_764_770_000_000);
    }

    #[test]
    #[cfg(feature = "codehost")]
    fn ready_waits_on_the_code_host_which_refuses_a_change_to_the_projects_configuration() {
        use temet_work_core::model::Stage;

        let shm = Path::new("/dev/shm");
        let dir = if shm.is_dir() {
            shm.join(format!("temet-work-ready-{}", std::process::id()))
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/tmp/ready-{}", std::process::id()))
        };
        let _ = std::fs::remove_dir_all(&dir);
        let origin = watch_origin(&dir);
        let code_host = |case: &str| {
            let mut fake = codehost::FakeCodeHost::default();
            fake.clones
                .insert("ankh-morpork/watch".into(), origin.display().to_string());
            let mut part = codehost::CodeHosts::default().copies(dir.join(case));
            part.add(Box::new(fake));
            part
        };
        std::thread::scope(|lanes| {
            lanes.spawn(|| {
                workflow_jobs_recheck_the_issue_and_project_before_writing(
                    &origin,
                    code_host("roles"),
                );
            });
            let part = code_host("ready");
            let mut host = Host::new(working(), vec![Box::new(part)]).defer();
            assert_eq!(
                as_the_daemon(&mut host, &ready_of("57")),
                Reply::Refused {
                    conflict: None,
                    why: "pull request 57 in watch (ankh-morpork/watch) edits \
                          .temet-work/config.toml; only a person changes the project's \
                          configuration under .temet-work/, so take that change out of the pull \
                          request and run ready again"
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
        });
        #[cfg(feature = "harness")]
        offers_cli_and_mcp_share_the_daemon_read(&origin, code_host("offers"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "codehost")]
    fn workflow_jobs_recheck_the_issue_and_project_before_writing(
        origin: &Path,
        part: codehost::CodeHosts,
    ) {
        use temet_work_core::{Command as Write, Effect, Event, Note, Outcome, Part, World};
        struct Roles(codehost::CodeHosts);
        impl Part for Roles {
            fn id(&self) -> &'static str {
                "roles"
            }
            fn native_agents(&self) -> std::collections::BTreeSet<String> {
                ["hex".into()].into()
            }
            fn carry_out(&mut self, effect: &Effect, w: &World, now: u64) -> Outcome {
                self.0.carry_out(effect, w, now)
            }
            fn settled(&mut self, note: Note, w: &World, now: u64) -> Outcome {
                self.0.settled(note, w, now)
            }
        }
        let commit = std::fs::read_to_string(origin.join(".git/refs/heads/main")).unwrap();
        let project = |commit: &str| Event::ProjectFileRead {
            project: watch_12().project,
            commit: commit.trim().into(),
            text: None,
            briefs: [
                (
                    temet_work_core::flow::FILE.into(),
                    "[project]\nagents='roles'\n[[stage]]\nname='inspect'\nreviewers=['carrot']"
                        .into(),
                ),
                ("roles/carrot.md".into(), "Day watch".into()),
            ]
            .into(),
        };
        let copies = part.copies_kept().unwrap();
        let mut w = working();
        w.apply(&project(&commit));
        let mut host = Host::new(w, vec![Box::new(Roles(part))]).defer();
        let request = |name: &str, program: &str| {
            Request::new(
                None,
                Write::SetWorkflow {
                    issue: watch_12(),
                    stages: Some(vec![
                        serde_json::json!({"name":"plan","agent":name,"program":program}),
                    ]),
                    planned: false,
                    runs: false,
                    until: None,
                    at_ms: 1,
                    force: true,
                    expect: None,
                },
            )
        };
        assert!(host.flush(1).unwrap().jobs.is_empty());
        for (name, program) in [
            ("carrot", "octavo"),
            ("arbiter", "octavo"),
            ("nobby", "hex"),
            ("../rota", "octavo"),
        ] {
            let reply = answer_or_defer(&mut host, 1, &request(name, program), &Peer::Person)
                .unwrap()
                .wait();
            assert_eq!(
                matches!(reply, Reply::Applied { .. }),
                name != "../rota",
                "{reply:?}"
            );
            assert!(host.flush(1).unwrap().jobs.is_empty());
        }
        assert!(copies.ran.lock().unwrap().is_empty());
        for case in ["missing", "failure", "issue", "project", "success"] {
            let name = if case == "missing" { "nobby" } else { "vimes" };
            if case == "failure" {
                host.handle(1, project("invalid")).unwrap();
            }
            let before = host.world().workflows.clone();
            let Answered::Waiting { ticket, then } =
                answer_or_defer(&mut host, 1, &request(name, "octavo"), &Peer::Person).unwrap()
            else {
                panic!("{case}")
            };
            let mut jobs = host.flush(1).unwrap().jobs;
            assert_eq!(jobs.len(), 1, "{case}");
            let finished = jobs.pop().unwrap().run();
            match case {
                "project" => host.handle(2, project("faded")).unwrap(),
                "issue" => host
                    .handle(
                        2,
                        Event::IssueSynced {
                            labels: None,
                            issue: watch_12(),
                            title: "Changed rota".into(),
                            milestone: None,
                            depends_on: vec![],
                            order: 2,
                            from_outside: false,
                            closed: false,
                        },
                    )
                    .unwrap(),
                _ => {}
            }
            let (answered, result) = host.settle(2, finished).unwrap().pop().unwrap();
            assert_eq!(answered, ticket);
            let reply = then(&mut host, 2, result).unwrap().wait();
            if case == "success" {
                assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
                assert_eq!(
                    host.world().workflows[&watch_12()].agents["vimes"],
                    "Read the roster"
                );
            } else {
                assert!(
                    matches!(reply,Reply::Refused{ref why,..} if !why.is_empty()),
                    "{case}: {reply:?}"
                );
                assert_eq!(host.world().workflows, before, "{case}");
                assert!(
                    !host
                        .logged()
                        .iter()
                        .any(|(_, e)| matches!(e, Event::WorkflowSet { .. }))
                );
            }
            if matches!(case, "failure" | "project") {
                host.handle(2, project(&commit)).unwrap();
            }
        }
        let reads = copies.ran.lock().unwrap().len();
        assert!(matches!(
            as_the_daemon(&mut host, &request("vimes", "octavo")),
            Reply::Applied { .. }
        ));
        assert_eq!(copies.ran.lock().unwrap().len(), reads);
    }

    #[test]
    fn settings_json_cli_and_mcp_share_the_daemon_read() {
        use temet_work_core::World;
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut host = Host::new(World::default(), vec![Box::new(Reads(seen.clone()))]);
        let words = ["settings", "global", "--role", "reviewer", "--json"].map(str::to_owned);
        let request = crate::cli::request(&words, None, |_| panic!("no reads")).unwrap();
        let answer = answer_or_defer(&mut host, 1, &request, &Peer::Person).expect("settings");
        assert!(matches!(answer, Answered::Now(_)));
        let Reply::Done { text } = answer.wait() else {
            panic!("expected a JSON read")
        };
        let rows: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
        let row = |key: &str| rows.iter().find(|r| r["key"] == key).unwrap();
        assert_eq!(row("remind_after")["default"], 10);
        assert_eq!(row("remind_after")["value"], 10);
        assert_eq!(row("ci")["value"], true);
        assert_eq!(row("ci")["source"]["level"], "built_in");
        assert_eq!(
            row("machine"),
            &serde_json::json!({"key":"machine","value":null,"default":null,"source":null})
        );
        let call = serde_json::json!({"id":1,"method":"tools/call","params":{"name":"settings","arguments":{"target":"global","role":"reviewer","json":true}}});
        let mut sent = 0;
        let response =
            crate::mcp::handle(&call, crate::mcp::Level::Read, None, None, None, &mut |r| {
                sent += 1;
                assert_eq!(r.command, request.command);
                super::answer(&mut host, 2, r, &Peer::Person)
            })
            .expect("response");
        assert_eq!(sent, 1);
        assert_eq!(response["result"]["content"][0]["text"], text);
        let legacy = crate::cli::request(&words[..4], None, |_| panic!()).unwrap();
        let encoded = serde_json::to_value(&legacy.command).unwrap();
        assert!(!encoded.to_string().contains("\"json\""));
        assert_eq!(
            serde_json::from_value::<temet_work_core::Command>(encoded).unwrap(),
            legacy.command
        );
        let Reply::Done { text: plain } =
            super::answer(&mut host, 3, &legacy, &Peer::Person).unwrap()
        else {
            panic!("expected text")
        };
        assert_eq!(
            plain,
            temet_work_core::text::settings(
                host.world(),
                &temet_work_core::settings::Target::Global,
                Some(temet_work_core::model::Role::Reviewer),
            )
            .unwrap()
        );
        assert!(plain.contains("remind_after") && plain.contains("Local versions"));
        let bad = crate::cli::request(
            &["settings", "unknown", "--json"].map(str::to_owned),
            None,
            |_| panic!(),
        )
        .unwrap();
        assert!(
            matches!(super::answer(&mut host, 4, &bad, &Peer::Person), Ok(Reply::Refused { why, conflict: None }) if why.contains("unknown"))
        );
        assert!(seen.lock().unwrap().is_empty());
    }

    #[cfg(feature = "tracker")]
    #[test]
    fn search_words_reads_the_last_open_listing_and_keeps_code_search_distinct() {
        use temet_work_core::{Command, Event, World, ids::ProjectId};
        use tracker::{FakeTracker, TrackedIssue, Trackers};
        let mut world = World::default();
        let project = ProjectId::new("watch");
        world.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh/watch".into(),
            code_host: None,
            repo: None,
        });
        let mut source = FakeTracker::default();
        source.issues.push((
            "ankh/watch".into(),
            TrackedIssue {
                key: "12".into(),
                title: "Watch lamp".into(),
                body: "Oil from Treacle Mine Road.".into(),
                meta: None,
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
        ));
        let mut part = Trackers::default();
        part.add(Box::new(source));
        let wire = serde_json::json!({"command":"search","project":"watch","words":"LAMP oil"});
        let command: Command = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(&command).unwrap(), wire);
        assert!(command.read_by_a_part() && !command.changes() && !command.reads_code());
        let req: Request =
            serde_json::from_value(serde_json::json!({"by":null,"command":wire})).unwrap();
        assert_eq!(req.command, command);
        let cli = crate::cli::request(
            &["search", "watch", "LAMP", "oil", "--issues"].map(str::to_owned),
            None,
            |_| panic!(),
        )
        .unwrap();
        assert_eq!(cli.command, command);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let make = |world: &World, mut part: Trackers, synced: bool| {
            if synced {
                temet_work_core::host::due_here(&mut part, world, 0);
            }
            Host::new(
                world.clone(),
                vec![Box::new(part), Box::new(Reads(seen.clone()))],
            )
        };
        let mut before = Trackers::default();
        before.add(Box::new(FakeTracker::default()));
        let mut cold = make(&world, before, false);
        assert!(
            matches!(super::answer(&mut cold,1,&req,&Peer::Person),Ok(Reply::Refused { why, conflict: None }) if why.contains("has not synced"))
        );
        let mut host = make(&world, part, true);
        let answer = answer_or_defer(&mut host, 2, &req, &Peer::Person).unwrap();
        assert!(matches!(answer, Answered::Later(_)));
        assert_eq!(
            answer.wait(),
            Reply::Done {
                text: r#"{"numbers":[12]}"#.into()
            }
        );
        let mut blank = wire.clone();
        blank["words"] = " \t".into();
        let blank = Request::new(None, serde_json::from_value(blank).unwrap());
        assert!(
            matches!(super::answer(&mut host,3,&blank,&Peer::Person),Ok(Reply::Refused { why, conflict: None }) if why.contains("word"))
        );
        for (key, val) in [
            ("pattern", serde_json::json!("lamp")),
            ("at", serde_json::json!({"commit":"1234567"})),
            ("hide", serde_json::json!([])),
        ] {
            let mut mixed = wire.clone();
            mixed[key] = val;
            assert!(serde_json::from_value::<Command>(mixed).is_err(), "{key}");
        }
        assert!(seen.lock().unwrap().is_empty());
        let code = serde_json::json!({"command":"search","project":"watch","pattern":"lamp"});
        let req = Request::new(None, serde_json::from_value(code).unwrap());
        assert!(matches!(req.command, Command::Search { .. }));
        assert!(matches!(
            super::answer(&mut host, 4, &req, &Peer::Person),
            Ok(Reply::Done { .. })
        ));
        assert_eq!(seen.lock().unwrap().as_slice(), &[req.command]);
    }

    #[cfg(all(feature = "harness", feature = "codehost"))]
    fn offers_cli_and_mcp_share_the_daemon_read(origin: &Path, code: codehost::CodeHosts) {
        use serde_json::json;
        use temet_work_core::{
            Command, Event,
            ids::{AgentId, GroupId, MachineId, ProjectId},
            model::Role,
        };
        struct Octavo;
        impl harness::Harness for Octavo {
            fn id(&self) -> &'static str {
                "octavo"
            }
            fn program(&self, _: &harness::Brief) -> harness::Program {
                panic!("a read must not start an agent")
            }
            fn takes(&self) -> harness::Takes {
                harness::Takes {
                    models: vec!["hex".into(), "watch-*".into()],
                    ..Default::default()
                }
            }
        }
        let folder = origin.join(".temet/watch");
        std::fs::create_dir_all(&folder).unwrap();
        let flow = "[project]\nagents='./.temet//watch/'\n[[stage]]\nname='implement'\n[[stage]]\nname='review'\nreviewers=['vimes']\narbiter='vetinari'\non_revise='implement'\n";
        std::fs::write(origin.join(temet_work_core::flow::FILE), flow).unwrap();
        for name in ["vimes.md", "carrot.md"] {
            std::fs::write(folder.join(name), "Watch secrets").unwrap();
        }
        git(origin, &["add", "-f", ".temet"]);
        git(origin, &["commit", "-qm", "Share the watch roles"]);
        let mut harnesses = harness::Harnesses::default();
        harnesses.add(Box::new(harness::FakeHarness));
        harnesses.add(Box::new(Octavo));

        let mut world = working();
        let agent = AgentId::new("analyst-1");
        world.apply(&Event::AgentStarted {
            agent: agent.clone(),
            group: GroupId::new("night"),
            role: Role::Analyst,
            issue: None,
            machine: MachineId::new("local"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: Some("fake".into()),
            model: None,
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        });
        world.cases.insert((ProjectId::new("watch"),"12".into()),serde_json::from_value(json!({
            "project":"watch","key":"12","side":"holdout","state":"found","tests":[".temet/watch/vimes.md"]
        })).unwrap());
        let mut host = Host::new(world, vec![Box::new(code), Box::new(harnesses)]);
        let before = host.logged().len();
        let request = crate::cli::request(&["offers", "watch"].map(str::to_owned), None, |_| {
            panic!("no CLI reads")
        })
        .unwrap();
        assert!(!request.command.changes() && request.command.reads_code());
        assert_eq!(
            serde_json::to_value(&request.command).unwrap(),
            json!({"command":"offers","project":"watch"})
        );
        let reply = answer_or_defer(&mut host, 1, &request, &Peer::Person).unwrap();
        assert!(matches!(reply, Answered::Later(_)));
        let Reply::Done { text } = reply.wait() else {
            panic!("expected a report")
        };
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(report["project"], "watch");
        assert!(report["commit"].as_str().is_some_and(|sha| sha.len() >= 40));
        assert_eq!(
            report["agent_files"],
            json!([".temet/watch/carrot.md", ".temet/watch/vimes.md"])
        );
        assert_eq!(
            report["referenced_agent_files"],
            json!([".temet/watch/vetinari.md", ".temet/watch/vimes.md"])
        );
        let runtimes = report["runtimes"].as_array().unwrap();
        assert!(runtimes.contains(&json!({"runtime":"fake","models":[],"efforts":["low","high"]})));
        assert!(
            runtimes.contains(&json!({"runtime":"octavo","models":["hex","watch-*"],"efforts":[]}))
        );
        assert!(!text.contains("Watch secrets"));

        let call = json!({"id":1,"method":"tools/call","params":{"name":"offers","arguments":{"project":"watch"}}});
        let mut sent = false;
        let response =
            crate::mcp::handle(&call, crate::mcp::Level::Read, None, None, None, &mut |r| {
                sent = true;
                assert_eq!(r.command, request.command);
                super::answer(&mut host, 2, r, &Peer::Person)
            })
            .unwrap();
        assert!(sent);
        assert_eq!(response["result"]["content"][0]["text"], text);
        let analyst = Request::new(
            Some(agent),
            Command::Offers {
                project: ProjectId::new("watch"),
                hide: vec![".temet/watch/carrot.md".into()],
            },
        );
        let reply = super::answer(&mut host, 3, &analyst, &Peer::Person).unwrap();
        let Reply::Done { text } = reply else {
            panic!("unexpected reply {reply:?}")
        };
        let visible: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(visible["agent_files"], json!([".temet/watch/carrot.md"]));
        assert_eq!(
            visible["referenced_agent_files"],
            json!([".temet/watch/vetinari.md"])
        );
        let unknown = Request::new(
            None,
            Command::Offers {
                project: ProjectId::new("klatch"),
                hide: Vec::new(),
            },
        );
        let refused = answer_or_defer(&mut host, 4, &unknown, &Peer::Person).unwrap();
        let Answered::Now(reply) = refused else {
            panic!("unknown project must be refused before repository I/O");
        };
        assert!(
            matches!(*reply, Reply::Refused { ref why, .. } if why.contains("klatch")),
            "unexpected unknown-project reply: {reply:?}"
        );
        assert_eq!(host.logged().len(), before);
        assert!(crate::cli::request(&["offers".into()], None, |_| panic!()).is_err());
        assert!(
            crate::cli::request(
                &["offers", "watch", "guild"].map(str::to_owned),
                None,
                |_| panic!()
            )
            .is_err()
        );
    }

    /// A part that answers every code read and keeps each command it was asked.
    struct Reads(std::sync::Arc<std::sync::Mutex<Vec<temet_work_core::Command>>>);

    impl temet_work_core::Part for Reads {
        fn id(&self) -> &'static str {
            "reads"
        }

        fn issue_text(
            &self,
            _: &temet_work_core::World,
            issue: &temet_work_core::ids::IssueId,
        ) -> Option<Result<temet_work_core::IssueText, String>> {
            self.0
                .lock()
                .unwrap()
                .push(temet_work_core::Command::Issue {
                    issue: issue.clone(),
                    json: true,
                });
            Some(Ok(temet_work_core::IssueText {
                meta: None,
                from: "Watch".into(),
                text: "Mend the lamp".into(),
            }))
        }

        fn read(
            &mut self,
            _world: &temet_work_core::World,
            command: &temet_work_core::Command,
        ) -> Option<Result<temet_work_core::Answer, String>> {
            let seen = self.0.clone();
            let command = command.clone();
            if let temet_work_core::Command::Code { query, .. } = &command {
                let missing = query == "missing";
                return Some(Ok(temet_work_core::Answer::Later(Box::new(move || {
                    seen.lock().expect("reads").push(command);
                    if missing {
                        Err("no such function".into())
                    } else {
                        Ok("read".into())
                    }
                }))));
            }
            let text = match &command {
                temet_work_core::Command::List { .. } => r#"{"milestones":[],"issues":[]}"#,
                temet_work_core::Command::Repo { .. } => r#"{"pending":[]}"#,
                _ => "read",
            };
            seen.lock().expect("reads").push(command);
            Some(Ok(temet_work_core::Answer::Now(text.into())))
        }
    }

    #[test]
    fn project_reads_require_person_and_defer_io() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        };
        use temet_work_core::ids::{AgentId, MachineId, ProjectId};
        use temet_work_core::project_reads::{Documents, LocalDocuments};
        use temet_work_core::{Answer, Command, Event, Part, World};
        struct Project {
            snapshots: Arc<AtomicUsize>,
            helpers: Arc<AtomicUsize>,
            hold: Option<mpsc::Receiver<()>>,
            started: mpsc::Sender<()>,
        }
        impl Part for Project {
            fn id(&self) -> &'static str {
                "watch"
            }
            fn read(&mut self, _: &World, cmd: &Command) -> Option<Result<Answer, String>> {
                if let Command::Docs { project } = cmd {
                    let (count, project) = (self.snapshots.clone(), project.clone());
                    return Some(Ok(Answer::Later(Box::new(move || {
                        count.fetch_add(1, Ordering::SeqCst);
                        Documents {
                            project,
                            documents: vec![],
                            errors: vec![],
                        }
                        .encode()
                    }))));
                }
                if matches!(cmd, Command::Show { on: None, .. }) {
                    return Some(Ok(Answer::Now("repository".into())));
                }
                let count = self.helpers.clone();
                let hold = self.hold.take();
                let started = self.started.clone();
                Some(Ok(Answer::Later(Box::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    if let Some(rx) = hold {
                        started.send(()).unwrap();
                        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
                    }
                    Ok("watch".into())
                }))))
            }
            fn local_documents(&self, _: &World, _: &ProjectId) -> Option<LocalDocuments> {
                let count = self.helpers.clone();
                Some(Box::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    Err("quirm: timed out".into())
                }))
            }
        }
        let project = ProjectId::new("watch");
        let mut world = World::default();
        world.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        let snapshots = Arc::new(AtomicUsize::new(0));
        let helpers = Arc::new(AtomicUsize::new(0));
        let (release, hold) = mpsc::channel();
        let (started, waiting) = mpsc::channel();
        let mut host = Host::new(
            world,
            vec![Box::new(Project {
                snapshots: snapshots.clone(),
                helpers: helpers.clone(),
                hold: Some(hold),
                started,
            })],
        );
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("target/tmp/project-peer-{}", std::process::id()));
        let file = dir.join("person-token");
        crate::token::make_person(&file, false).unwrap();
        let token = crate::token::read_as(&file, crate::token::Kind::Person).unwrap();
        let show = |on, at| Command::Show {
            project: project.clone(),
            path: "CLAUDE.md".into(),
            on,
            at,
        };
        let machine = Some(MachineId::new("ankh"));
        let ordinary = carrying(None, show(None, None));
        assert!(matches!(
            super::answer(&mut host, 0, &ordinary, &Peer::NONE),
            Ok(Reply::Done { .. })
        ));
        let invalid = carrying(
            Some(&token),
            show(
                machine.clone(),
                Some(temet_work_core::At::Commit("abc".into())),
            ),
        );
        assert!(matches!(
            super::answer(&mut host, 0, &invalid, &Peer::Person),
            Ok(Reply::Refused { .. })
        ));
        for (index, cmd) in [
            Command::Sessions {
                project: project.clone(),
            },
            show(machine, None),
            Command::Docs {
                project: project.clone(),
            },
        ]
        .into_iter()
        .enumerate()
        {
            for (proof, agent) in [
                (None, false),
                (Some("wrong"), false),
                (Some(token.as_str()), true),
            ] {
                let mut r = carrying(proof, cmd.clone());
                r.by = agent.then(|| AgentId::new("carrot"));
                assert!(matches!(
                    super::answer(&mut host, 0, &r, &peer_of(&r, &file)),
                    Ok(Reply::Refused { .. })
                ));
            }
            let r = carrying(Some(&token), cmd);
            let Answered::Later(run) =
                answer_or_defer(&mut host, 1, &r, &peer_of(&r, &file)).unwrap()
            else {
                panic!("deferred read")
            };
            assert_eq!(helpers.load(Ordering::SeqCst), index);
            assert_eq!(snapshots.load(Ordering::SeqCst), 0);
            let reply = if index == 0 {
                let task = std::thread::spawn(run);
                waiting
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .unwrap();
                assert!(matches!(
                    answer_or_defer(&mut host, 2, &carrying(None, Command::Status), &Peer::NONE),
                    Ok(Answered::Now(_))
                ));
                release.send(()).unwrap();
                task.join().unwrap()
            } else {
                run()
            };
            assert!(matches!(reply,Reply::Done{ref text} if index!=2 || text.contains("quirm")));
        }
        assert_eq!(helpers.load(Ordering::SeqCst), 3);
        assert_eq!(snapshots.load(Ordering::SeqCst), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn project_of_cli_and_mcp_share_the_daemon_read() {
        use temet_work_core::ids::{FolderId, MachineId, ProjectId};
        use temet_work_core::{Command, Event, World};
        let mut world = World::default();
        let machine = MachineId::new("pseudopolis");
        let path = "/srv/ankh-morpork/watch/.claude/worktrees/issue-12";
        world.apply(&Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("watch"),
            machine: machine.clone(),
            path: "/srv/ankh-morpork/watch".into(),
            kind: temet_work_core::model::FolderKind::Main,
        });
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut host = Host::new(world, vec![Box::new(Reads(seen.clone()))]);
        let words = ["project-of", "pseudopolis", path].map(str::to_owned);
        let request =
            crate::cli::request(&words, None, |_| panic!("no local reads")).expect("command");
        assert_eq!(
            request.command,
            Command::ProjectOf {
                machine: machine.clone(),
                path: path.into()
            }
        );
        let answer = answer_or_defer(&mut host, 1, &request, &Peer::Person).expect("answer");
        assert!(matches!(answer, Answered::Now(_)));
        assert_eq!(
            answer.wait(),
            Reply::Done {
                text: "watch\n".into()
            }
        );
        let call = serde_json::json!({"id":1,"method":"tools/call","params":{"name":"project_of","arguments":{"machine":"pseudopolis","path":path}}});
        let mut sent = false;
        let response =
            crate::mcp::handle(&call, crate::mcp::Level::Read, None, None, None, &mut |r| {
                sent = true;
                assert_eq!(r.command, request.command);
                super::answer(&mut host, 2, r, &Peer::Person)
            })
            .expect("response");
        assert!(sent && response.to_string().contains("watch"), "{response}");
        assert!(seen.lock().unwrap().is_empty());
        let move_it = serde_json::json!({"id":1,"method":"tools/call","params":{"name":"resume","arguments":{}}});
        let hidden = crate::mcp::handle(
            &move_it,
            crate::mcp::Level::Read,
            None,
            None,
            None,
            &mut |_| panic!("a tool above the level is never sent"),
        );
        assert!(hidden.unwrap().to_string().contains("read only"));
        let forged = temet_work_core::Request {
            read_only: true,
            ..temet_work_core::Request::new(None, Command::Resume)
        };
        assert_eq!(
            super::answer(&mut host, 2, &forged, &Peer::Person),
            Ok(Reply::Refused {
                conflict: None,
                why: "resume changes work; this request is from a read-only run".into()
            })
        );
        let mut miss = request.clone();
        miss.command = Command::ProjectOf {
            machine,
            path: "/srv/ankh-morpork/watch men".into(),
        };
        assert_eq!(
            super::answer(&mut host, 3, &miss, &Peer::Person),
            Ok(Reply::Done {
                text: "read".into()
            })
        );
        assert_eq!(seen.lock().unwrap().as_slice(), &[miss.command]);
        assert!(crate::cli::request(&words[..2], None, |_| panic!()).is_err());
    }

    #[test]
    fn code_reads_are_deferred() {
        use temet_work_core::ids::ProjectId;
        use temet_work_core::{Command, Event, Request};
        let project = ProjectId::new("watch");
        let mut world = temet_work_core::World::default();
        world.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: temet_work_core::ids::IssueId::new("watch", "12"),
            title: "Lamp".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let pulls = Request::new(
            None,
            Command::Pulls {
                project: project.clone(),
            },
        );
        let mut bare = Host::new(world.clone(), Vec::new());
        let refused = super::answer(&mut bare, 0, &pulls, &Peer::Person).unwrap();
        assert!(matches!(refused, Reply::Refused { why, .. }
            if why.contains("pulls") && why.contains("mirror part")));
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut host = Host::new(world, vec![Box::new(Reads(seen.clone()))]);
        let status = Request::new(None, Command::Status);
        for (n, (query, expected)) in [
            (
                "ring",
                Reply::Done {
                    text: "read".into(),
                },
            ),
            (
                "missing",
                Reply::Refused {
                    conflict: None,
                    why: "no such function".into(),
                },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let request = Request::new(
                None,
                Command::code(project.clone(), query.into(), false, None).unwrap(),
            );
            let Answered::Later(run) =
                answer_or_defer(&mut host, 0, &request, &Peer::Person).unwrap()
            else {
                panic!("expected deferred code")
            };
            assert!(matches!(
                answer_or_defer(&mut host, 0, &status, &Peer::Person).unwrap(),
                Answered::Now(_)
            ));
            assert_eq!(seen.lock().unwrap().len(), n);
            assert_eq!(run(), expected);
            assert_eq!(seen.lock().unwrap().len(), n + 1);
        }
        let parse = |args: &[&str]| {
            crate::cli::request(
                &args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(),
                None,
                |_| panic!(),
            )
            .unwrap()
        };
        let request = parse(&["list", "watch"]);
        let wire = r#"{"by":null,"command":{"command":"list","project":"watch"}}"#;
        assert_eq!(serde_json::to_string(&request).unwrap(), wire);
        let decoded: Request = serde_json::from_str(wire).unwrap();
        assert_eq!(request.command, decoded.command);
        assert!(
            host.world()
                .events(None, &decoded.command)
                .unwrap()
                .is_empty()
        );
        let before = host.world().applied;
        let reply = answer_or_defer(&mut host, 1, &decoded, &Peer::NONE)
            .unwrap()
            .wait();
        assert_eq!(host.world().applied, before);
        assert_eq!(
            serde_json::to_string(&reply).unwrap(),
            r#"{"reply":"done","text":"{\"milestones\":[],\"issues\":[]}"}"#
        );
        assert_eq!(request_line(&decoded, &reply), None);
        let legacy = Request::new(
            None,
            Command::Repo {
                repo: "ankh-morpork/watch".into(),
            },
        );
        assert_eq!(
            answer(&mut host, 2, &legacy, &Peer::NONE).unwrap(),
            Reply::Repo {
                state: serde_json::json!({"pending":[]})
            }
        );
        let detail = parse(&["issue", "watch#12", "--json"]);
        let Reply::Done { text } = answer(&mut host, 3, &detail, &Peer::NONE).unwrap() else {
            panic!("no issue data")
        };
        assert_eq!(
            serde_json::from_str::<temet_work_core::pane::IssueRead>(&text)
                .unwrap()
                .text,
            "Mend the lamp"
        );
        assert_eq!(
            &seen.lock().unwrap()[2..],
            &[request.command.clone(), legacy.command, detail.command]
        );
        let mut missing = Host::new(host.world().clone(), vec![]);
        assert!(
            matches!(answer(&mut missing,4,&request,&Peer::NONE).unwrap(),Reply::Refused {why,..} if why.contains("mirror"))
        );
    }

    #[test]
    fn an_analysts_change_reaches_the_code_host_without_the_hidden_paths_and_a_persons_unchanged() {
        use temet_work_core::ids::{AgentId, GroupId, IssueId, MachineId, ProjectId};
        use temet_work_core::model::Role;
        use temet_work_core::{Command, Event, Request};
        let ankh = ProjectId::new("ankh");
        let issue = IssueId::new("ankh", "1");
        let mut world = temet_work_core::World::default();
        for event in [
            Event::ProjectAdded {
                project: ankh.clone(),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            },
            Event::IssueSynced {
                labels: None,
                issue: issue.clone(),
                title: "Mend the clock".into(),
                milestone: None,
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            Event::AgentStarted {
                agent: AgentId::new("analyst-1"),
                group: GroupId::new("watch"),
                role: Role::Analyst,
                issue: None,
                machine: MachineId::new("local"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: Some("fake".into()),
                model: None,
                session_id: None,
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
            },
        ] {
            world.apply(&event);
        }
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut holdout = temet_work_core::cases::Case::listed(&ankh, "9", None, 9);
        holdout.side = temet_work_core::cases::Side::Holdout;
        world.cases.insert((ankh.clone(), "9".into()), holdout);
        let mut prior = world.snapshot_merge(
            &world.issues[&issue],
            &ankh,
            "57",
            "",
            Some(vec!["watch.rs".into()]),
        );
        prior.issue = IssueId::new("ankh", "9");
        world.apply(&Event::Landed {
            project: ankh.clone(),
            upto: "feed".into(),
            baseline: None,
            commits: vec![],
            history: vec![prior],
        });
        let mut host = Host::new(world, vec![Box::new(Reads(seen.clone()))]);
        for (by, count) in [(Some(AgentId::new("analyst-1")), 0), (None, 1)] {
            let request = Request::new(
                by,
                Command::Merged {
                    project: ankh.clone(),
                    label: None,
                    file: None,
                },
            );
            let Reply::Done { text } = answer(&mut host, 0, &request, &Peer::Person).unwrap()
            else {
                panic!("merge records")
            };
            assert_eq!(
                serde_json::from_str::<Vec<serde_json::Value>>(&text)
                    .unwrap()
                    .len(),
                count
            );
        }
        let change = |by: Option<&str>| {
            Request::new(
                by.map(AgentId::new),
                Command::Change {
                    json: false,
                    issue: issue.clone(),
                    project: None,
                    by_commit: false,
                    hide: vec!["src/lamp.rs".into()],
                },
            )
        };
        for by in [Some("analyst-1"), None] {
            let reply = answer(&mut host, 0, &change(by), &Peer::Person).expect("answered");
            assert_eq!(
                reply,
                Reply::Done {
                    text: "read".into()
                },
                "{by:?}"
            );
        }
        for by in [None, Some("analyst-1")] {
            let request = Request::new(
                by.map(AgentId::new),
                Command::Code {
                    project: ankh.clone(),
                    query: "ring".into(),
                    callers: true,
                    at: None,
                    hide: vec!["src/lamp.rs".into()],
                },
            );
            assert_eq!(
                answer(&mut host, 0, &request, &Peer::Person).unwrap(),
                Reply::Done {
                    text: "read".into()
                }
            );
        }
        let seen = seen.lock().expect("reads");
        let hidden = |c: &Command| match c {
            Command::Change { hide, .. } | Command::Code { hide, .. } => hide.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(seen.len(), 4);
        let analysts = hidden(&seen[0]);
        assert_eq!(hidden(&seen[3]), analysts);
        assert!(hidden(&seen[2]).is_empty());
        assert!(
            analysts.contains(&"crates/core/src/scores.rs".to_string()),
            "{analysts:?}"
        );
        assert!(
            !analysts.contains(&"src/lamp.rs".to_string()),
            "{analysts:?}"
        );
        assert!(
            hidden(&seen[1]).is_empty(),
            "a person's change hides nothing"
        );
    }
}
