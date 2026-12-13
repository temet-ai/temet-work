//! Plumbing that draws nothing: the daemon's summary and what the window follows, read over one
//! `watch_summary` connection into an entity, marked stale and reconnected with [`Backoff`] when
//! it fails. Commands go with [`send`], reads with [`read`].

use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use futures_channel::{mpsc, oneshot};
use gpui::{
    AppContext, BackgroundExecutor, Context, Entity, EventEmitter, FutureExt, Task, Timeout,
};
use temet_work_core::command::{
    COMMAND_DEADLINE, FIRST_VIEW_DEADLINE, RECONNECT_FROM, RECONNECT_UP_TO,
};
use temet_work_core::follow::{Change, Followed, Key, Mirror};
use temet_work_core::ids::IssueId;
use temet_work_core::launch::person_token_path;
use temet_work_core::records::Record;
use temet_work_core::{Command, Reply, Request, View};

/// Why the entity has no view, or why the one it holds is stale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Nothing answers at the socket's path: there is no file there, or there is a socket file
    /// that nothing listens on, as a daemon that stopped leaves behind.
    NoSocket {
        /// The path the ask tried.
        path: PathBuf,
    },
    /// The daemon refused the ask.
    Refused {
        /// The daemon's reason, word for word.
        why: String,
    },
    /// The answer is not a view: a line that is not a reply (a reply of a kind this build does
    /// not know among them), a reply of another kind, a socket that failed or closed before it
    /// sent a line, or no thread to read the socket on.
    Unreadable {
        /// The parser's or the socket's message.
        why: String,
    },
    /// The daemon took the connection and sent no answer in time.
    NoAnswer {
        /// How long the ask waited.
        within: Duration,
    },
    /// The daemon does not know `watch_summary`, the request the app follows the state with. The
    /// app and the daemon ship together, so this daemon is older than the app; the app asks it
    /// nothing more.
    DaemonTooOld,
}

impl Problem {
    /// Why it went wrong, for a person: the daemon's reason word for word when it refused, else
    /// what failed.
    pub fn reason(&self) -> String {
        match self {
            Self::Refused { why } => why.clone(),
            other => other.to_string(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSocket { path } => write!(f, "no socket at {}", path.display()),
            Self::Refused { why } => write!(f, "the daemon refused: {why}"),
            Self::Unreadable { why } => write!(f, "can't read the reply: {why}"),
            Self::NoAnswer { within } if within.subsec_nanos() == 0 => {
                write!(f, "no answer within {} s", within.as_secs())
            }
            Self::NoAnswer { within } => write!(f, "no answer within {} ms", within.as_millis()),
            Self::DaemonTooOld => f.write_str(
                "the daemon is too old for this app: it does not know `watch_summary`. Update the daemon",
            ),
        }
    }
}

/// What the entity says to the window's parts when the daemon sent something that changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonEvent {
    /// The items at these keys changed, in the order the daemon sent them.
    Touched(Vec<Key>),
    /// Records the daemon kept, which another window may have set or removed.
    Records(Vec<Record>),
    /// The issues whose kept workflow or steps changed.
    News(Vec<IssueId>),
    /// A command moved to another progress state.
    Progress(temet_work_core::follow::CommandProgress),
    /// A fresh summary arrived after the previous watch ended.
    Reconnected,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Watch {
    pub reading: bool,
    pub last_read_ms: Option<u64>,
    pub failed_ms: Option<u64>,
}

/// The daemon's state as the app last read it: what its summary and what the window follows
/// say. Observers are notified only when what it holds changes, so a change sent again does not
/// redraw the window.
pub struct Daemon {
    pub watch: Entity<Watch>,
    path: PathBuf,
    mirror: Mirror,
    view: Option<View>,
    problem: Option<Problem>,
    /// What the window follows now, which a new connection asks for again once it is answered.
    wants: BTreeSet<Followed>,
    /// Where the lines to the daemon on the current connection go.
    lines: Option<std::sync::mpsc::Sender<String>>,
    /// The loop that follows the state. Dropping the entity drops it, which closes the
    /// connection.
    _follows: Task<()>,
}

impl EventEmitter<DaemonEvent> for Daemon {}

impl Daemon {
    /// Asks the daemon at the socket this process's environment names, by the core's rule
    /// ([`temet_work_core::socket::path`]).
    pub fn new(cx: &mut Context<Self>) -> Self {
        let var = std::env::var_os;
        let path = temet_work_core::socket::path(
            var("TEMET_WORK_SOCKET"),
            var("XDG_RUNTIME_DIR"),
            var("HOME"),
        );
        Self::at(path, cx)
    }

    /// Follows the summary of the daemon at `path`: the first answer within
    /// [`FIRST_VIEW_DEADLINE`] on the executor's clock, then each change the daemon sends, and
    /// a new connection after a [`Backoff`] wait when one fails or ends.
    pub fn at(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let socket = path.clone();
        let follows = cx.spawn(async move |this, cx| {
            let mut backoff = Backoff::new();
            loop {
                let executor = cx.background_executor().clone();
                let (following, mut views, lines) = match follow(&socket, FIRST_VIEW_DEADLINE) {
                    Ok(followed) => followed,
                    Err(problem) => {
                        if this
                            .update(cx, |d, cx| d.take(Err(problem), false, cx))
                            .is_err()
                        {
                            return;
                        }
                        executor.timer(backoff.wait()).await;
                        continue;
                    }
                };
                let first = match next(&mut views)
                    .with_timeout(FIRST_VIEW_DEADLINE, &executor)
                    .await
                {
                    Err(Timeout) => Err(Problem::NoAnswer {
                        within: FIRST_VIEW_DEADLINE,
                    }),
                    Ok(None) => Err(Problem::Unreadable {
                        why: "the socket closed without a reply".into(),
                    }),
                    Ok(Some(Err(Problem::Refused { why }))) if unknown_watch(&why) => {
                        drop(following);
                        let _ =
                            this.update(cx, |d, cx| d.take(Err(Problem::DaemonTooOld), false, cx));
                        return;
                    }
                    Ok(Some(answer)) => answer,
                };
                let following_on = first.is_ok();
                if following_on {
                    backoff.reset();
                }
                if this
                    .update(cx, |d, cx| {
                        d.lines = Some(lines);
                        d.take(first, true, cx);
                        d.ask_again();
                    })
                    .is_err()
                {
                    return;
                }
                if following_on {
                    while let Some(answer) = next(&mut views).await {
                        if this.update(cx, |d, cx| d.take(answer, false, cx)).is_err() {
                            return;
                        }
                    }
                    let gone = Err(Problem::Unreadable {
                        why: "the daemon closed the connection".into(),
                    });
                    if this.update(cx, |d, cx| d.take(gone, false, cx)).is_err() {
                        return;
                    }
                }
                drop(following);
                executor.timer(backoff.wait()).await;
            }
        });
        Self {
            path,
            watch: cx.new(|_| Watch {
                reading: true,
                ..Watch::default()
            }),
            mirror: Mirror::default(),
            view: None,
            problem: None,
            wants: BTreeSet::new(),
            lines: None,
            _follows: follows,
        }
    }

    /// The socket's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The state the daemon last sent, as a view of what the window follows; `None` before the
    /// first answer.
    pub fn view(&self) -> Option<&View> {
        self.view.as_ref()
    }

    /// The items the daemon last sent.
    pub fn mirror(&self) -> &Mirror {
        &self.mirror
    }

    /// Why the last connection or ask failed; `None` since a good answer.
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// Whether the view is from before a connection or ask that failed.
    pub fn stale(&self) -> bool {
        self.view.is_some() && self.problem.is_some()
    }

    /// What the window follows now.
    pub fn wants(&self) -> &BTreeSet<Followed> {
        &self.wants
    }

    /// Asks the daemon to send `what` too (`on`), or no more of it, as soon as the connection
    /// is answered and on each new one. Asking for what is followed already asks nothing.
    pub fn follow(&mut self, what: Followed, on: bool, cx: &mut Context<Self>) {
        let changed = if on {
            self.wants.insert(what.clone())
        } else {
            self.wants.remove(&what)
        };
        if changed {
            self.say(&what, on);
            self.watch.update(cx, |watch, cx| {
                watch.reading = true;
                cx.notify();
            });
        }
    }

    fn say(&self, what: &Followed, on: bool) {
        let command = if on {
            Command::Follow { what: what.clone() }
        } else {
            Command::Unfollow { what: what.clone() }
        };
        if let (Some(lines), Ok(line)) = (
            &self.lines,
            serde_json::to_string(&Request::new(None, command)),
        ) {
            let _ = lines.send(line);
        }
    }

    fn ask_again(&self) {
        for what in &self.wants {
            self.say(what, true);
        }
    }

    fn take(&mut self, answer: Sent, first: bool, cx: &mut Context<Self>) {
        let reconnected = first && self.view.is_some() && matches!(&answer, Ok(Heard::Changes(_)));
        let (changed, touched) = match answer {
            Ok(Heard::Records(records)) => {
                if !records.is_empty() {
                    cx.emit(DaemonEvent::Records(records));
                }
                return;
            }
            Ok(Heard::Progress(progress)) => {
                cx.emit(DaemonEvent::Progress(progress));
                return;
            }
            Ok(Heard::News(issues)) => {
                if !issues.is_empty() {
                    cx.emit(DaemonEvent::News(issues));
                }
                return;
            }
            Ok(Heard::Changes(changes)) => {
                if first {
                    self.mirror = Mirror::default();
                }
                let touched = self.mirror.apply(&changes);
                let changed = self.problem.is_some() || self.view.is_none() || !touched.is_empty();
                if changed {
                    self.view = Some(self.mirror.view());
                }
                self.problem = None;
                (changed, touched)
            }
            Err(problem) => {
                let changed = self.problem.as_ref() != Some(&problem);
                self.problem = Some(problem);
                (changed, Vec::new())
            }
        };
        let now = crate::components::motion::clock::epoch_ms(cx);
        self.watch.update(cx, |watch, cx| {
            watch.reading = false;
            if self.problem.is_some() {
                watch.failed_ms = Some(now);
            } else {
                watch.failed_ms = None;
                watch.last_read_ms = Some(now);
            }
            cx.notify();
        });
        if !touched.is_empty() {
            cx.emit(DaemonEvent::Touched(touched));
        }
        if changed {
            cx.notify();
        }
        if reconnected {
            cx.emit(DaemonEvent::Reconnected);
        }
    }
}

/// Sends `command` to the daemon at `path` as a person's request, and gives the daemon's text
/// when it did it, or why it was not done: its refusal, no socket, or no answer once
/// [`COMMAND_DEADLINE`] has passed on `executor`'s clock.
pub async fn send(
    path: PathBuf,
    command: Command,
    executor: &BackgroundExecutor,
) -> Result<String, Problem> {
    let person = person_token(&person_token_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    ));
    send_with(path, command, person, executor).await
}

/// Sends `command`, a read, to the daemon at `path` as a person's request, and gives the
/// daemon's reply as it came, or why there is none: its refusal, no socket, or no answer once
/// [`COMMAND_DEADLINE`] has passed on `executor`'s clock.
pub async fn read(
    path: PathBuf,
    command: Command,
    executor: &BackgroundExecutor,
) -> Result<Reply, Problem> {
    let person = person_token(&person_token_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    ));
    match over_socket(path, command, person, COMMAND_DEADLINE, executor).await? {
        Reply::Refused { why, .. } => Err(Problem::Refused { why }),
        reply => Ok(reply),
    }
}

/// [`send`], with `person` as the request's person token.
pub async fn send_with(
    path: PathBuf,
    command: Command,
    person: Option<String>,
    executor: &BackgroundExecutor,
) -> Result<String, Problem> {
    let editor = matches!(
        &command,
        Command::Set { .. } | Command::Unset { .. } | Command::SetWorkflow { .. }
    );
    let reply = over_socket(path, command, person, COMMAND_DEADLINE, executor).await?;
    match reply {
        Reply::Applied { .. } if editor => {
            serde_json::to_string(&reply).map_err(|e| Problem::Unreadable { why: e.to_string() })
        }
        Reply::Done { text } | Reply::Applied { text, .. } => Ok(text),
        Reply::Refused { why, conflict } => Err(Problem::Refused {
            why: conflict.map_or(why, |conflict| {
                format!("the record changed (current version {})", conflict.current)
            }),
        }),
        Reply::Records { .. } | Reply::Repo { .. } | Reply::Write { .. } => {
            serde_json::to_string(&reply).map_err(|e| Problem::Unreadable { why: e.to_string() })
        }
        Reply::View { .. }
        | Reply::Pull { .. }
        | Reply::Workflow { .. }
        | Reply::Steps { .. }
        | Reply::StepSession { .. }
        | Reply::Notes { .. }
        | Reply::Runs { .. }
        | Reply::Text { .. }
        | Reply::Leases { .. }
        | Reply::Heard { .. }
        | Reply::Changed { .. }
        | Reply::RepositoryChange { .. }
        | Reply::Progress { .. }
        | Reply::Version { .. }
        | Reply::Health { .. } => Err(Problem::Unreadable {
            why: "data in place of the command's answer".into(),
        }),
    }
}

/// The person token in the file at `file`, the daemon's person-token file: none when it is
/// missing, empty, or open to others than its user, as the daemon would refuse it then too.
pub fn person_token(file: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(file).ok()?;
    if meta.mode() & 0o077 != 0 {
        return None;
    }
    let text = std::fs::read_to_string(file).ok()?;
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

/// What the follower's reading thread hands over: each change the daemon sends, or why a line
/// was not one.
type Sent = Result<Heard, Problem>;

/// What the follower's reading thread heard: changes to the summary, records the daemon kept, or
/// the issues whose workflow or steps changed.
enum Heard {
    Changes(Vec<Change>),
    Records(Vec<Record>),
    News(Vec<IssueId>),
    Progress(temet_work_core::follow::CommandProgress),
}

/// The connection a follower reads, shut down when it is dropped so its reading thread ends.
struct Following(UnixStream);

impl Drop for Following {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// Whether a refusal says the daemon does not know `watch_summary`, as one from before it says
/// of a request it cannot read.
fn unknown_watch(why: &str) -> bool {
    why.contains("unknown variant `watch_summary`")
}

/// The waits between tries to connect: [`RECONNECT_FROM`], then twice as long after each try
/// that brings no view, up to [`RECONNECT_UP_TO`]; a view starts them over.
#[derive(Debug)]
pub struct Backoff {
    next: Duration,
}

impl Backoff {
    /// A backoff whose next wait is [`RECONNECT_FROM`].
    pub fn new() -> Self {
        Self {
            next: RECONNECT_FROM,
        }
    }

    /// The wait before the next try; the one after is twice as long, up to the limit.
    pub fn wait(&mut self) -> Duration {
        let wait = self.next;
        self.next = (self.next * 2).min(RECONNECT_UP_TO);
        wait
    }

    /// Starts the waits over, as a view arriving does.
    pub fn reset(&mut self) {
        self.next = RECONNECT_FROM;
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

/// The next of `views`, or `None` once the connection has ended.
async fn next(views: &mut mpsc::UnboundedReceiver<Sent>) -> Option<Sent> {
    std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut *views), cx)).await
}

/// Connects to the socket at `path`, asks to follow the summary, and hands each reply to the
/// returned channel from a thread of its own: the first within `deadline`, the later ones as
/// they come. Lines sent to the returned sender are written by a thread of its own.
fn follow(
    path: &Path,
    deadline: Duration,
) -> Result<
    (
        Following,
        mpsc::UnboundedReceiver<Sent>,
        std::sync::mpsc::Sender<String>,
    ),
    Problem,
> {
    let stream = UnixStream::connect(path).map_err(|_| Problem::NoSocket {
        path: path.to_path_buf(),
    })?;
    let mine = stream
        .try_clone()
        .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
    let writing = stream
        .try_clone()
        .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
    let (sent, views) = mpsc::unbounded();
    std::thread::Builder::new()
        .name("temet-work-follow".into())
        .spawn(move || read_views(&stream, deadline, &sent))
        .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
    let (lines, to_write) = std::sync::mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("temet-work-follow-lines".into())
        .spawn(move || {
            for line in to_write {
                if writeln!(&writing, "{line}").is_err() {
                    return;
                }
            }
        })
        .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
    Ok((Following(mine), views, lines))
}

/// The follower's reading thread: sends the `watch` request, then reads reply lines until the
/// connection ends, waiting at most `deadline` for the first.
fn read_views(stream: &UnixStream, deadline: Duration, sent: &mpsc::UnboundedSender<Sent>) {
    let failed = |e: io::Error| match e.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
            Problem::NoAnswer { within: deadline }
        }
        _ => Problem::Unreadable { why: e.to_string() },
    };
    let ask = || -> Result<(), Problem> {
        stream.set_write_timeout(Some(deadline)).map_err(failed)?;
        stream.set_read_timeout(Some(deadline)).map_err(failed)?;
        let request = Request::new(None, Command::WatchSummary);
        let line = serde_json::to_string(&request)
            .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
        writeln!(&*stream, "{line}").map_err(failed)
    };
    let end = |answer: Sent| {
        let _ = sent.unbounded_send(answer);
        let _ = stream.shutdown(Shutdown::Both);
    };
    if let Err(problem) = ask() {
        end(Err(problem));
        return;
    }
    let mut reader = BufReader::new(stream);
    let mut first = true;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) if first => {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            Ok(0) => return,
            Ok(_) => {}
            Err(e) => {
                if first {
                    end(Err(failed(e)));
                }
                return;
            }
        }
        let was_first = std::mem::replace(&mut first, false);
        if was_first {
            let _ = stream.set_read_timeout(None);
        }
        let answer = match serde_json::from_str::<Reply>(&line) {
            Ok(Reply::Changed { changes, .. }) => Ok(Heard::Changes(changes)),
            Ok(Reply::RepositoryChange { .. }) if !was_first => continue,
            Ok(Reply::Progress { progress }) if !was_first => Ok(Heard::Progress(progress)),
            Ok(Reply::Records { records, .. }) if !was_first => Ok(Heard::Records(records)),
            Ok(Reply::Workflow { workflows }) if !was_first => Ok(Heard::News(
                workflows.into_iter().map(|w| w.issue).collect(),
            )),
            Ok(Reply::Steps { steps }) if !was_first => {
                let mut issues: Vec<IssueId> = Vec::new();
                for step in steps {
                    if !issues.contains(&step.issue) {
                        issues.push(step.issue);
                    }
                }
                Ok(Heard::News(issues))
            }
            Ok(
                Reply::Notes { .. }
                | Reply::Runs { .. }
                | Reply::Records { .. }
                | Reply::Text { .. }
                | Reply::Leases { .. }
                | Reply::Heard { .. }
                | Reply::Health { .. },
            ) if !was_first => continue,
            Ok(Reply::Refused { why, .. }) => Err(Problem::Refused { why }),
            Ok(Reply::Done { text }) => Err(Problem::Unreadable {
                why: format!("a done reply in place of the summary: {text}"),
            }),
            Ok(
                Reply::View { .. }
                | Reply::Version { .. }
                | Reply::Applied { .. }
                | Reply::RepositoryChange { .. }
                | Reply::Progress { .. }
                | Reply::Repo { .. }
                | Reply::Pull { .. }
                | Reply::Write { .. }
                | Reply::Workflow { .. }
                | Reply::Steps { .. }
                | Reply::StepSession { .. }
                | Reply::Notes { .. }
                | Reply::Runs { .. }
                | Reply::Records { .. }
                | Reply::Text { .. }
                | Reply::Leases { .. }
                | Reply::Heard { .. }
                | Reply::Health { .. },
            ) => Err(Problem::Unreadable {
                why: "a view, a repository's state, a write, a workflow, steps, notes, runs or \
                      leases in place of the summary's changes"
                    .into(),
            }),
            Err(e) => Err(Problem::Unreadable { why: e.to_string() }),
        };
        if was_first && answer.is_err() {
            end(answer);
            return;
        }
        if sent.unbounded_send(answer).is_err() {
            return;
        }
    }
}

/// One request: `command` as a person's to the socket at `path`, and the reply line read, or
/// [`Problem::NoAnswer`] once `deadline` has passed on `executor`'s clock.
async fn over_socket(
    path: PathBuf,
    command: Command,
    person: Option<String>,
    deadline: Duration,
    executor: &BackgroundExecutor,
) -> Result<Reply, Problem> {
    let (answer, answered) = oneshot::channel();
    let reader = std::thread::Builder::new()
        .name("temet-work-socket".into())
        .spawn(move || ask_once(&path, &command, person.as_deref(), deadline, answer));
    if let Err(e) = reader {
        return Err(Problem::Unreadable { why: e.to_string() });
    }
    match answered.with_timeout(deadline, executor).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(oneshot::Canceled)) => Err(Problem::Unreadable {
            why: "the thread reading the socket stopped without an answer".into(),
        }),
        Err(Timeout) => Err(Problem::NoAnswer { within: deadline }),
    }
}

/// The reading thread: connects to the socket at `path`, hands the answer over, and only then
/// closes the connection, so whoever waits for the connection to end (the app's tests do) finds
/// the answer already handed over.
fn ask_once(
    path: &Path,
    command: &Command,
    person: Option<&str>,
    deadline: Duration,
    answer: oneshot::Sender<Result<Reply, Problem>>,
) {
    match UnixStream::connect(path) {
        Ok(stream) => {
            let _ = answer.send(exchange(&stream, command, person, deadline));
            drop(stream);
        }
        Err(_) => {
            let _ = answer.send(Err(Problem::NoSocket {
                path: path.to_path_buf(),
            }));
        }
    }
}

/// Writes `command` to `stream` as a person's request, carrying `person` as its person token,
/// and reads the reply, waiting at most `deadline` on each write and read.
fn exchange(
    stream: &UnixStream,
    command: &Command,
    person: Option<&str>,
    deadline: Duration,
) -> Result<Reply, Problem> {
    let failed = |e: io::Error| match e.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
            Problem::NoAnswer { within: deadline }
        }
        _ => Problem::Unreadable { why: e.to_string() },
    };
    stream.set_write_timeout(Some(deadline)).map_err(failed)?;
    stream.set_read_timeout(Some(deadline)).map_err(failed)?;
    let request = Request {
        person: person.map(String::from),
        ..Request::new(None, command.clone())
    };
    let line =
        serde_json::to_string(&request).map_err(|e| Problem::Unreadable { why: e.to_string() })?;
    writeln!(&*stream, "{line}").map_err(failed)?;
    let mut reply = String::new();
    let read = BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(failed)?;
    if read == 0 {
        return Err(Problem::Unreadable {
            why: "the socket closed without a reply".into(),
        });
    }
    serde_json::from_str(&reply).map_err(|e| Problem::Unreadable { why: e.to_string() })
}
