//! Plumbing: the daemon's view, read over its socket and kept fresh in an entity the window
//! observes. It draws nothing.
//!
//! The entity follows the view: one connection, one `Request { by: None, command: Watch }`
//! line, and a `Reply` line back within [`VIEW_DEADLINE`] on the executor's clock, then another
//! each time the daemon's state changes, on the same connection. Nothing asks again while
//! nothing changes. A connection that fails, or that the daemon closes, as on a restart, keeps
//! the last view and marks it stale; [`VIEW_PERIOD`] later the entity connects again, and the
//! next view clears the mark. A daemon from before `watch` refuses it as a request it does not
//! know; the entity then asks it for the view once a [`VIEW_PERIOD`] instead
//! (`Request { by: None, command: View }`), as it did before.
//!
//! A command the person gives in the window, such as moving an issue, goes the same way: one
//! `Request { by: None, command }` line, as a person's request, and one `Reply` line back within
//! [`COMMAND_DEADLINE`] ([`send`]): the daemon's text when it did it, or why it was not done. A
//! command waits longer than a view, since a refine that changes a title waits for the tracker.
//!
//! The `Reply` match has no wildcard arm: a reply the core adds stops this file compiling until
//! the app says what it does with it. A reply line of a kind this build's core lacks, as a newer
//! daemon sends, is [`Problem::Unreadable`] with the parser's message.

use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;

use futures_channel::{mpsc, oneshot};
use gpui::{BackgroundExecutor, Context, FutureExt, Task, Timeout};
use temet_work_core::command::{COMMAND_DEADLINE, VIEW_DEADLINE, VIEW_PERIOD};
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
        }
    }
}

/// The daemon's view as the app last read it. Observers are notified only when what it holds
/// changes, so a view sent again unchanged does not redraw the window.
pub struct Daemon {
    path: PathBuf,
    view: Option<View>,
    problem: Option<Problem>,
    /// The loop that follows the view. Dropping the entity drops it, which closes the
    /// connection.
    _follows: Task<()>,
}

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

    /// Follows the view of the daemon at `path`: the first view within [`VIEW_DEADLINE`] on the
    /// executor's clock, then each one the daemon sends, and a new connection [`VIEW_PERIOD`]
    /// after one fails or ends.
    pub fn at(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let socket = path.clone();
        let follows = cx.spawn(async move |this, cx| {
            // A daemon from before `watch`: asked once a period, as before.
            let mut asking = false;
            loop {
                let executor = cx.background_executor().clone();
                if asking {
                    let answer = ask(socket.clone(), &executor).await;
                    if this.update(cx, |d, cx| d.take(answer, cx)).is_err() {
                        return;
                    }
                    executor.timer(VIEW_PERIOD).await;
                    continue;
                }
                let (following, mut views) = match follow(&socket, VIEW_DEADLINE) {
                    Ok(followed) => followed,
                    Err(problem) => {
                        if this.update(cx, |d, cx| d.take(Err(problem), cx)).is_err() {
                            return;
                        }
                        executor.timer(VIEW_PERIOD).await;
                        continue;
                    }
                };
                let first = match next(&mut views)
                    .with_timeout(VIEW_DEADLINE, &executor)
                    .await
                {
                    Err(Timeout) => Err(Problem::NoAnswer {
                        within: VIEW_DEADLINE,
                    }),
                    Ok(None) => Err(Problem::Unreadable {
                        why: "the socket closed without a reply".into(),
                    }),
                    Ok(Some(Err(Problem::Refused { why }))) if unknown_watch(&why) => {
                        asking = true;
                        drop(following);
                        continue;
                    }
                    Ok(Some(answer)) => answer,
                };
                let following_on = first.is_ok();
                if this.update(cx, |d, cx| d.take(first, cx)).is_err() {
                    return;
                }
                if following_on {
                    while let Some(answer) = next(&mut views).await {
                        if this.update(cx, |d, cx| d.take(answer, cx)).is_err() {
                            return;
                        }
                    }
                    // The daemon closed the connection, as on a restart: the view is stale
                    // until a new connection brings one.
                    let gone = Err(Problem::Unreadable {
                        why: "the daemon closed the connection".into(),
                    });
                    if this.update(cx, |d, cx| d.take(gone, cx)).is_err() {
                        return;
                    }
                }
                drop(following);
                executor.timer(VIEW_PERIOD).await;
            }
        });
        Self {
            path,
            view: None,
            problem: None,
            _follows: follows,
        }
    }

    /// The socket's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The last view the daemon sent; `None` before the first.
    pub fn view(&self) -> Option<&View> {
        self.view.as_ref()
    }

    /// Why the last connection or ask failed; `None` since a good view.
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// Whether the view is from before a connection or ask that failed.
    pub fn stale(&self) -> bool {
        self.view.is_some() && self.problem.is_some()
    }

    fn take(&mut self, answer: Result<View, Problem>, cx: &mut Context<Self>) {
        let changed = match answer {
            Ok(view) => {
                let changed = self.problem.is_some() || self.view.as_ref() != Some(&view);
                self.view = Some(view);
                self.problem = None;
                changed
            }
            Err(problem) => {
                let changed = self.problem.as_ref() != Some(&problem);
                self.problem = Some(problem);
                changed
            }
        };
        if changed {
            cx.notify();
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
    let reply = over_socket(path, command, COMMAND_DEADLINE, executor).await?;
    match reply {
        Reply::Done { text } => Ok(text),
        Reply::Refused { why } => Err(Problem::Refused { why }),
        Reply::View { .. } => Err(Problem::Unreadable {
            why: "a view in place of the command's answer".into(),
        }),
    }
}

/// What the follower's reading thread hands over: each view the daemon sends, or why a line
/// was not one.
type Sent = Result<View, Problem>;

/// The connection a follower reads, shut down when it is dropped so its reading thread ends.
struct Following(UnixStream);

impl Drop for Following {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// Whether a refusal says the daemon does not know `watch`, as one from before it says of a
/// request it cannot read.
fn unknown_watch(why: &str) -> bool {
    why.contains("unknown variant `watch`")
}

/// The next of `views`, or `None` once the connection has ended.
async fn next(views: &mut mpsc::UnboundedReceiver<Sent>) -> Option<Sent> {
    std::future::poll_fn(|cx| futures_core::Stream::poll_next(Pin::new(&mut *views), cx)).await
}

/// Connects to the socket at `path`, asks to follow the view, and hands each reply to the
/// returned channel from a thread of its own: the first within `deadline` in real time, the
/// later ones as they come. The channel ends when the connection does.
fn follow(
    path: &Path,
    deadline: Duration,
) -> Result<(Following, mpsc::UnboundedReceiver<Sent>), Problem> {
    let stream = UnixStream::connect(path).map_err(|_| Problem::NoSocket {
        path: path.to_path_buf(),
    })?;
    let mine = stream
        .try_clone()
        .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
    let (sent, views) = mpsc::unbounded();
    std::thread::Builder::new()
        .name("temet-work-follow".into())
        .spawn(move || read_views(&stream, deadline, &sent))
        .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
    Ok((Following(mine), views))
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
        let request = Request::new(None, Command::Watch);
        let line = serde_json::to_string(&request)
            .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
        writeln!(&*stream, "{line}").map_err(failed)
    };
    // A connection that will carry no views is closed once its answer is handed over, so
    // whoever waits for it to end finds the answer there.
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
            // Ended with no view, the connection is closed here too.
            Ok(0) if first => {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            Ok(0) => return,
            Ok(_) => {}
            Err(e) => {
                // A follower that was shut down, or a later read that failed, just ends.
                if first {
                    end(Err(failed(e)));
                }
                return;
            }
        }
        let was_first = std::mem::replace(&mut first, false);
        if was_first {
            // Later views come when the state changes, which may be hours apart.
            let _ = stream.set_read_timeout(None);
        }
        let answer = match serde_json::from_str::<Reply>(&line) {
            Ok(Reply::View { view }) => Ok(view),
            Ok(Reply::Refused { why }) => Err(Problem::Refused { why }),
            Ok(Reply::Done { text }) => Err(Problem::Unreadable {
                why: format!("a done reply in place of a view: {text}"),
            }),
            Err(e) => Err(Problem::Unreadable { why: e.to_string() }),
        };
        // The first answer is not a view: the daemon follows nothing on this connection.
        if was_first && answer.is_err() {
            end(answer);
            return;
        }
        if sent.unbounded_send(answer).is_err() {
            return;
        }
    }
}

/// One ask: a `View` request to the socket at `path` and the view it answers, or
/// [`Problem::NoAnswer`] once [`VIEW_DEADLINE`] has passed on `executor`'s clock.
///
/// A socket read blocks, so it runs on a thread of its own, raced against a timer on the
/// executor. The timer decides the deadline, so under gpui's test executor the fake clock does.
/// The read's own timeout is the same deadline in real time: it gives the same answer and ends
/// the thread, which under a fake clock is all it does.
async fn ask(path: PathBuf, executor: &BackgroundExecutor) -> Result<View, Problem> {
    match over_socket(path, Command::View, VIEW_DEADLINE, executor).await? {
        Reply::View { view } => Ok(view),
        Reply::Refused { why } => Err(Problem::Refused { why }),
        Reply::Done { text } => Err(Problem::Unreadable {
            why: format!("a done reply in place of a view: {text}"),
        }),
    }
}

/// One request: `command` as a person's to the socket at `path`, and the reply line read, or
/// [`Problem::NoAnswer`] once `deadline` has passed on `executor`'s clock.
async fn over_socket(
    path: PathBuf,
    command: Command,
    deadline: Duration,
    executor: &BackgroundExecutor,
) -> Result<Reply, Problem> {
    let (answer, answered) = oneshot::channel();
    let reader = std::thread::Builder::new()
        .name("temet-work-socket".into())
        .spawn(move || read(&path, &command, deadline, answer));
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
fn read(
    path: &Path,
    command: &Command,
    deadline: Duration,
    answer: oneshot::Sender<Result<Reply, Problem>>,
) {
    match UnixStream::connect(path) {
        Ok(stream) => {
            let _ = answer.send(exchange(&stream, command, deadline));
            drop(stream);
        }
        Err(_) => {
            let _ = answer.send(Err(Problem::NoSocket {
                path: path.to_path_buf(),
            }));
        }
    }
}

/// Writes `command` to `stream` as a person's request and reads the reply, waiting at most
/// `deadline` on each write and read.
fn exchange(stream: &UnixStream, command: &Command, deadline: Duration) -> Result<Reply, Problem> {
    let failed = |e: io::Error| match e.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
            Problem::NoAnswer { within: deadline }
        }
        _ => Problem::Unreadable { why: e.to_string() },
    };
    stream.set_write_timeout(Some(deadline)).map_err(failed)?;
    stream.set_read_timeout(Some(deadline)).map_err(failed)?;
    let request = Request::new(None, command.clone());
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
