//! Plumbing that draws nothing: the daemon's summary and what the window follows, read over one
//! `watch_summary` connection (or `watch`, from a daemon of another build) into an entity, marked
//! stale and reconnected with [`Backoff`] when it fails. Commands go with [`Daemon::send`].

use std::collections::BTreeSet;
use std::fmt;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_channel::{mpsc, oneshot};
use gpui::{
    AppContext, AsyncApp, BackgroundExecutor, Context, Entity, EventEmitter, FutureExt, Task,
    Timeout, WeakEntity,
};
use temet_work_view::command::{
    COMMAND_DEADLINE, FIRST_VIEW_DEADLINE, RECONNECT_FROM, RECONNECT_UP_TO,
};
use temet_work_view::follow::{Change, Followed, Key, Mirror};
use temet_work_view::ids::IssueId;
use temet_work_view::launch::person_token_path;
use temet_work_view::records::Record;
use temet_work_view::{Command, Reply, Request, View};

mod decode;
mod recovery;
mod run;
mod start;
use decode::{Line, Mismatch};
pub use recovery::{Action, Limits, NewerApp, OPEN_DEADLINE, Opening, Place, Recovery, Start};
pub use run::{LATE, Run, STALE, Seen};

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
    /// The user may not open the socket, or the path is no socket.
    NotAllowed {
        /// The system's message.
        why: String,
    },
    /// The daemon knows neither `watch_summary` nor `watch`, or its view lacks what this app
    /// needs: it is older than the app.
    DaemonTooOld,
    /// Neither the daemon's summary nor its whole view is in a form this app can read: the
    /// daemon is newer than the app.
    AppTooOld {
        /// The parser's message.
        why: String,
    },
    /// Another run of the daemon answers than the one the window drew, so nothing was sent.
    OtherRun,
}

impl Problem {
    /// Why connecting to `path` failed.
    fn connecting(path: &Path, error: &io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => Self::NoSocket {
                path: path.to_path_buf(),
            },
            _ => Self::NotAllowed {
                why: error.to_string(),
            },
        }
    }

    /// Whether the daemon answered, though not with a board this app can use.
    pub fn answered(&self) -> bool {
        matches!(
            self,
            Self::Refused { .. } | Self::DaemonTooOld | Self::AppTooOld { .. }
        )
    }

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
            Self::NotAllowed { why } => write!(f, "can't open the socket: {why}"),
            Self::DaemonTooOld => {
                f.write_str("the daemon is too old for this app. Update the daemon")
            }
            Self::AppTooOld { why } => {
                write!(
                    f,
                    "this app is too old for the daemon: {why}. Update the app"
                )
            }
            Self::OtherRun => f.write_str(STALE),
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
    Progress(temet_work_view::follow::CommandProgress),
    /// A fresh summary arrived after the previous watch ended.
    Reconnected,
    /// The app this window opened shows a board.
    Replaced,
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
    /// Where the lines to the daemon on the current connection go; none while it sends its whole
    /// view, when it reads no more lines.
    lines: Option<Lines>,
    /// Issues whose workflow lost a field when this app read it.
    partial: Partial,
    /// The run the board came from.
    run: Option<Run>,
    /// Whether the window only acts on a daemon that names its run.
    strict: bool,
    local: recovery::Local,
    /// The loop that follows the state. Dropping it closes its connection.
    _follows: Task<()>,
}

type Lines = std::sync::mpsc::Sender<String>;

type Partial = Arc<Mutex<BTreeSet<IssueId>>>;

/// What a connection asks the daemon for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Feed {
    /// `watch_summary`, then what the window follows.
    Summary,
    /// `watch`: the whole view on each change.
    Full,
}

/// How one connection ended.
enum Ended {
    /// It failed before a board arrived, or sent a line that is none.
    Failed,
    /// It brought a board and then closed.
    Closed,
    /// The daemon's data has another shape than this app reads from this feed.
    Mismatch(Mismatch),
    /// The entity is gone.
    Released,
}

impl EventEmitter<DaemonEvent> for Daemon {}

impl Daemon {
    /// [`Daemon::at`] for a window in `place`. A `strict` one, for a daemon a person added by
    /// name, sends nothing to a daemon that does not name its run.
    pub fn open(path: PathBuf, place: Place, strict: bool, cx: &mut Context<Self>) -> Self {
        let mut daemon = Self::at(path, cx);
        daemon.local = recovery::Local::new(place);
        daemon.strict = strict;
        daemon
    }

    /// Follows the summary of the daemon at `path`: the first answer within
    /// [`FIRST_VIEW_DEADLINE`] on the executor's clock, then each change the daemon sends, and
    /// a new connection after a [`Backoff`] wait when one fails or ends.
    pub fn at(path: PathBuf, cx: &mut Context<Self>) -> Self {
        let partial = Partial::default();
        Self {
            _follows: Self::watching(path.clone(), partial.clone(), Backoff::new(), cx),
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
            partial,
            run: None,
            strict: false,
            local: recovery::Local::new(Place::Custom),
        }
    }

    /// The loop of connections to `socket`. Each try asks for the summary, and at once for the
    /// whole view when the daemon's summary can't be read.
    fn watching(
        socket: PathBuf,
        partial: Partial,
        mut backoff: Backoff,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                let summary = Limits::default();
                let mut ended =
                    Self::connection(&this, &socket, Feed::Summary, summary, &partial, cx).await;
                if let Ended::Mismatch(first) = ended {
                    let whole = Limits {
                        whole_board: true,
                        older: first.older,
                        ..Limits::default()
                    };
                    ended = Self::connection(&this, &socket, Feed::Full, whole, &partial, cx).await;
                    if let Ended::Mismatch(then) = &ended {
                        let problem = if first.older || then.older {
                            Problem::DaemonTooOld
                        } else {
                            Problem::AppTooOld {
                                why: then.why.clone(),
                            }
                        };
                        let told = this.update(cx, |d, cx| {
                            d.take(Err(problem), false, cx);
                            d.learn_build(cx);
                        });
                        if told.is_err() {
                            return;
                        }
                    }
                }
                match ended {
                    Ended::Released => return,
                    Ended::Closed => backoff.reset(),
                    Ended::Failed | Ended::Mismatch(_) => {}
                }
                executor.timer(backoff.wait()).await;
            }
        })
    }

    /// One connection that asks for `feed`, from its first answer to its end.
    async fn connection(
        this: &WeakEntity<Self>,
        socket: &Path,
        feed: Feed,
        limits: Limits,
        partial: &Partial,
        cx: &mut AsyncApp,
    ) -> Ended {
        let executor = cx.background_executor().clone();
        let fail = |problem: Problem, ended: Ended, cx: &mut AsyncApp| match this
            .update(cx, |d, cx| d.take(Err(problem), false, cx))
        {
            Ok(()) => ended,
            Err(_) => Ended::Released,
        };
        let (following, mut views, lines) =
            match follow(socket, feed, partial.clone(), FIRST_VIEW_DEADLINE) {
                Ok(followed) => followed,
                Err(problem) => return fail(problem, Ended::Failed, cx),
            };
        let mut run = None;
        let opening = async {
            match next(&mut views).await {
                Some(Ok(Heard::Run(named))) => run = Some(named),
                other => return other,
            }
            next(&mut views).await
        };
        let first = match opening.with_timeout(FIRST_VIEW_DEADLINE, &executor).await {
            Err(Timeout) => Err(Trouble::Problem(Problem::NoAnswer {
                within: FIRST_VIEW_DEADLINE,
            })),
            Ok(None) => Err(Trouble::Problem(Problem::Unreadable {
                why: "the socket closed without a reply".into(),
            })),
            Ok(Some(answer)) => answer,
        };
        let first = match first {
            Ok(first) => first,
            Err(Trouble::Mismatch(mismatch)) => return Ended::Mismatch(mismatch),
            Err(Trouble::Problem(problem)) => return fail(problem, Ended::Failed, cx),
        };
        let begun = this.update(cx, |d, cx| {
            d.lines = lines;
            d.local.limits = limits;
            d.run = run;
            d.take(Ok(first), true, cx);
            d.ask_again();
        });
        if begun.is_err() {
            return Ended::Released;
        }
        while let Some(answer) = next(&mut views).await {
            let problem = match answer {
                Err(Trouble::Mismatch(mismatch)) => return Ended::Mismatch(mismatch),
                Err(Trouble::Problem(problem @ Problem::Unreadable { .. })) => {
                    return fail(problem, Ended::Failed, cx);
                }
                Err(Trouble::Problem(problem)) => Err(problem),
                Ok(heard) => Ok(heard),
            };
            if this.update(cx, |d, cx| d.take(problem, false, cx)).is_err() {
                return Ended::Released;
            }
        }
        drop(following);
        let gone = Problem::Unreadable {
            why: "the daemon closed the connection".into(),
        };
        match this.update(cx, |d, cx| d.take(Err(gone), false, cx)) {
            Ok(()) => Ended::Closed,
            Err(_) => Ended::Released,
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

    /// The run the view came from.
    pub fn run(&self) -> Option<&Run> {
        self.run.as_ref()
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
        if changed && self.lines.is_some() {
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

    fn take(&mut self, answer: Result<Heard, Problem>, first: bool, cx: &mut Context<Self>) {
        let reconnected = first && self.view.is_some() && matches!(&answer, Ok(Heard::Changes(..)));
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
            Ok(Heard::Run(_)) => return,
            Ok(Heard::News(issues)) => {
                if !issues.is_empty() {
                    cx.emit(DaemonEvent::News(issues));
                }
                return;
            }
            Ok(Heard::LeftOut(kinds)) => {
                self.left_out(kinds, cx);
                return;
            }
            Ok(Heard::NotFollowed) => {
                self.not_followed(cx);
                return;
            }
            Ok(Heard::Changes(changes, kinds)) => {
                if first {
                    self.mirror = Mirror::default();
                }
                self.local.answered();
                let touched = self.mirror.apply(&changes);
                let changed = self.problem.is_some() || self.view.is_none() || !touched.is_empty();
                if changed {
                    self.view = Some(self.mirror.view());
                }
                self.problem = None;
                self.left_out(kinds, cx);
                (changed, touched)
            }
            Err(problem) => {
                self.local.failed(&problem);
                self.problem = Some(problem);
                (true, Vec::new())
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

impl Daemon {
    /// Sends `command` as a person's request to the run the window has `seen` and to no other,
    /// and gives the daemon's text when it did it, or why it was not done. A workflow this app
    /// read in part is not sent.
    pub fn send(
        &mut self,
        command: Command,
        seen: Option<Run>,
        cx: &mut Context<Self>,
    ) -> Task<Result<String, String>> {
        if let Command::SetWorkflow { issue, .. } = &command
            && self
                .partial
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains(issue)
        {
            return Task::ready(Err(PARTIAL_WORKFLOW.into()));
        }
        let run = match self.may_ask(seen) {
            Ok(run) => run,
            Err(why) => return Task::ready(Err(why.into())),
        };
        let path = self.path.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let token = own_token(&path);
            let answer = send_with(path, command, token, Some(run.clone()), &executor).await;
            Self::settled(&this, &run, answer, cx)
        })
    }

    /// Sends `command`, a read, as [`Daemon::send`] does, and gives the daemon's reply as it
    /// came, or why there is none.
    pub fn read(
        &mut self,
        command: Command,
        seen: Option<Run>,
        cx: &mut Context<Self>,
    ) -> Task<Result<Reply, String>> {
        let run = match self.may_ask(seen) {
            Ok(run) => run,
            Err(why) => return Task::ready(Err(why.into())),
        };
        let (path, partial) = (self.path.clone(), self.partial.clone());
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let token = own_token(&path);
            let reply = over_socket(
                path,
                command,
                token,
                Some(run.clone()),
                partial,
                COMMAND_DEADLINE,
                &executor,
            );
            match Self::settled(&this, &run, reply.await, cx)? {
                Reply::Refused { why, .. } => Err(why),
                reply => Ok(reply),
            }
        })
    }

    /// The run to ask, when the window has `seen` the one it holds now.
    fn may_ask(&self, seen: Option<Run>) -> Result<Run, &'static str> {
        let seen = seen.ok_or(run::NO_BOARD)?;
        if self.run.as_ref() != Some(&seen) {
            return Err(run::STALE);
        }
        self.only_shown().map_or(Ok(seen), Err)
    }

    /// Why the window only shows this daemon's board, when it sends nothing to its run.
    pub fn only_shown(&self) -> Option<&'static str> {
        (self.strict && self.run == Some(Run::Unnamed)).then_some(run::UNNAMED)
    }

    /// `answer` from `run`, told as [`LATE`] when the window holds another run by now, whatever
    /// it says: the command was sent. One that was not sent says so, and the run that answers
    /// there is looked for at once, unless the window looks already.
    fn settled<T>(
        this: &WeakEntity<Self>,
        run: &Run,
        answer: Result<T, Problem>,
        cx: &mut AsyncApp,
    ) -> Result<T, String> {
        let gone = matches!(answer, Err(Problem::OtherRun));
        let held = this.update(cx, |d, cx| {
            let held = d.run.as_ref() == Some(run);
            if gone && held && !d.watch.read(cx).reading {
                d.reconnect(Backoff::new(), cx);
            }
            held
        });
        match answer {
            Err(Problem::OtherRun) => Err(run::STALE.into()),
            _ if !held.unwrap_or(false) => Err(LATE.into()),
            answer => answer.map_err(|problem| problem.reason()),
        }
    }
}

/// Why a workflow this app read in part is not sent back.
const PARTIAL_WORKFLOW: &str = "This app is older than the daemon and can't read every setting of \
     this workflow. Saving it here would remove them. Nothing was sent. Update this app first.";

/// The token of the person who runs this app, for the daemon at `socket`.
fn own_token(socket: &Path) -> Option<String> {
    let file = person_token_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    );
    same_owner(&file, socket)
        .then(|| person_token(&file))
        .flatten()
}

/// Whether one user owns both files, so a token stays with the user whose token it is.
fn same_owner(token: &Path, socket: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let owner = |path: &Path| std::fs::metadata(path).map(|meta| meta.uid()).ok();
    owner(token).is_some_and(|user| owner(socket) == Some(user))
}

/// Sends `command` to the daemon at `path` with `person` as its person token, only to the run
/// `run` when given, and gives the daemon's text, or why it was not done: its refusal, another
/// run, no socket, or no answer once [`COMMAND_DEADLINE`] has passed on `executor`'s clock.
pub async fn send_with(
    path: PathBuf,
    command: Command,
    person: Option<String>,
    run: Option<Run>,
    executor: &BackgroundExecutor,
) -> Result<String, Problem> {
    let editor = matches!(
        &command,
        Command::Set { .. } | Command::Unset { .. } | Command::SetWorkflow { .. }
    );
    let partial = Partial::default();
    let reply = over_socket(
        path,
        command,
        person,
        run,
        partial,
        COMMAND_DEADLINE,
        executor,
    )
    .await?;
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
type Sent = Result<Heard, Trouble>;

/// Why a line brought nothing.
enum Trouble {
    Problem(Problem),
    Mismatch(Mismatch),
}

impl From<Problem> for Trouble {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
    }
}

/// What the follower's reading thread heard.
enum Heard {
    /// Which run answers, the first thing heard on a connection.
    Run(Run),
    /// Changes to the board, and the kinds of item left out of them.
    Changes(Vec<Change>, BTreeSet<String>),
    /// Records the daemon kept.
    Records(Vec<Record>),
    /// The issues whose workflow or steps changed.
    News(Vec<IssueId>),
    Progress(temet_work_view::follow::CommandProgress),
    /// News of kinds this app can't read.
    LeftOut(BTreeSet<String>),
    /// The daemon does not know something the window asked to follow.
    NotFollowed,
}

/// The connection a follower reads, shut down when it is dropped so its reading thread ends.
struct Following(UnixStream);

impl Drop for Following {
    fn drop(&mut self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

/// Whether a refusal says the daemon does not know the request `feed` sends, as one from before
/// it says of a request it cannot read.
fn unknown_watch(why: &str, feed: Feed) -> bool {
    why.contains(match feed {
        Feed::Summary => "unknown variant `watch_summary`",
        Feed::Full => "unknown variant `watch`",
    })
}

/// The waits between tries to connect: [`RECONNECT_FROM`], then twice as long after each try
/// that brings no view, up to [`RECONNECT_UP_TO`]; a view starts them over.
#[derive(Debug)]
pub struct Backoff {
    next: Duration,
    up_to: Duration,
}

impl Backoff {
    /// A backoff whose next wait is [`RECONNECT_FROM`].
    pub fn new() -> Self {
        Self {
            next: RECONNECT_FROM,
            up_to: RECONNECT_UP_TO,
        }
    }

    /// A backoff that waits [`RECONNECT_FROM`] each time, for a daemon that is starting.
    pub fn steady() -> Self {
        Self {
            next: RECONNECT_FROM,
            up_to: RECONNECT_FROM,
        }
    }

    /// The wait before the next try; the one after is twice as long, up to the limit.
    pub fn wait(&mut self) -> Duration {
        let wait = self.next;
        self.next = (self.next * 2).min(self.up_to);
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

/// Connects to the socket at `path`, asks for `feed`, and hands each reply to the returned
/// channel from a thread of its own: the first within `deadline`, the later ones as they come.
/// Lines sent to the returned sender, which only the summary has, are written by another thread.
fn follow(
    path: &Path,
    feed: Feed,
    partial: Partial,
    deadline: Duration,
) -> Result<(Following, mpsc::UnboundedReceiver<Sent>, Option<Lines>), Problem> {
    let unreadable = |e: io::Error| Problem::Unreadable { why: e.to_string() };
    let stream = UnixStream::connect(path).map_err(|e| Problem::connecting(path, &e))?;
    let following = Following(stream.try_clone().map_err(unreadable)?);
    let writing = stream.try_clone().map_err(unreadable)?;
    let (sent, views) = mpsc::unbounded();
    std::thread::Builder::new()
        .name("temet-work-follow".into())
        .spawn(move || read_views(&stream, feed, &partial, deadline, &sent))
        .map_err(unreadable)?;
    if feed == Feed::Full {
        return Ok((following, views, None));
    }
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
        .map_err(unreadable)?;
    Ok((following, views, Some(lines)))
}

/// The follower's reading thread: sends the request of `feed`, then reads reply lines until the
/// connection ends, waiting at most `deadline` for the first.
fn read_views(
    stream: &UnixStream,
    feed: Feed,
    partial: &Partial,
    deadline: Duration,
    sent: &mpsc::UnboundedSender<Sent>,
) {
    let failed = |e: io::Error| match e.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
            Problem::NoAnswer { within: deadline }
        }
        _ => Problem::Unreadable { why: e.to_string() },
    };
    let mut reader = BufReader::new(stream);
    let ask = |reader: &mut BufReader<&UnixStream>| -> Result<Run, Problem> {
        stream.set_write_timeout(Some(deadline)).map_err(failed)?;
        stream.set_read_timeout(Some(deadline)).map_err(failed)?;
        let run = run::ask(reader, failed)?;
        let command = match feed {
            Feed::Summary => Command::WatchSummary,
            Feed::Full => Command::Watch,
        };
        let line = serde_json::to_string(&Request::new(None, command))
            .map_err(|e| Problem::Unreadable { why: e.to_string() })?;
        writeln!(&*stream, "{line}").map_err(failed)?;
        Ok(run)
    };
    let end = |answer: Sent| {
        let _ = sent.unbounded_send(answer);
        let _ = stream.shutdown(Shutdown::Both);
    };
    match ask(&mut reader) {
        Ok(run) => {
            let _ = sent.unbounded_send(Ok(Heard::Run(run)));
        }
        Err(problem) => {
            end(Err(problem.into()));
            return;
        }
    }
    let mut first = true;
    let mut board = Mirror::default();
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
                    end(Err(failed(e).into()));
                }
                return;
            }
        }
        let was_first = std::mem::replace(&mut first, false);
        if was_first {
            let _ = stream.set_read_timeout(None);
        }
        let answer = match decode::line(&line, feed == Feed::Full) {
            Line::Reply(reply, left_out) => {
                note_partial(partial, &line, &reply);
                match heard(*reply, left_out, feed, was_first, &mut board) {
                    Some(answer) => answer,
                    None => continue,
                }
            }
            Line::Other { kind, mismatch } => {
                let news = !matches!(kind.as_str(), "changed" | "view" | "refused");
                if news && !was_first {
                    Ok(Heard::LeftOut([kind].into()))
                } else {
                    Err(Trouble::Mismatch(mismatch))
                }
            }
            Line::Garbage(why) => Err(Problem::Unreadable { why }.into()),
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

/// What `reply`, a line of `feed`, says to the window; `None` for news the window reads itself.
/// `board` is the whole view as it was last sent.
fn heard(
    reply: Reply,
    left_out: BTreeSet<String>,
    feed: Feed,
    first: bool,
    board: &mut Mirror,
) -> Option<Sent> {
    Some(match reply {
        Reply::View { view } if feed == Feed::Full => {
            let now = Mirror::of(&view, 0);
            let changes = board.diff(&now);
            *board = now;
            Ok(Heard::Changes(changes, left_out))
        }
        Reply::Changed { changes, .. } if feed == Feed::Summary || !first => {
            Ok(Heard::Changes(changes, left_out))
        }
        Reply::RepositoryChange { .. } if !first => return None,
        Reply::Progress { progress } if !first => Ok(Heard::Progress(progress)),
        Reply::Records { records, .. } if !first => Ok(Heard::Records(records)),
        Reply::Workflow { workflows } if !first => Ok(Heard::News(
            workflows.into_iter().map(|w| w.issue).collect(),
        )),
        Reply::Steps { steps } if !first => {
            let mut issues: Vec<IssueId> = Vec::new();
            for step in steps {
                if !issues.contains(&step.issue) {
                    issues.push(step.issue);
                }
            }
            Ok(Heard::News(issues))
        }
        Reply::Notes { .. }
        | Reply::Runs { .. }
        | Reply::Text { .. }
        | Reply::Leases { .. }
        | Reply::Heard { .. }
        | Reply::Health { .. }
            if !first =>
        {
            return None;
        }
        Reply::Refused { why, .. } if first && unknown_watch(&why, feed) => {
            Err(Trouble::Mismatch(Mismatch { older: true, why }))
        }
        Reply::Refused { why, .. } if !first && why.contains("unknown variant") => {
            Ok(Heard::NotFollowed)
        }
        Reply::Refused { why, .. } => Err(Problem::Refused { why }.into()),
        Reply::Done { text } => Err(Problem::Unreadable {
            why: format!("a done reply in place of the summary: {text}"),
        }
        .into()),
        Reply::View { .. }
        | Reply::Changed { .. }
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
        | Reply::Health { .. } => Err(Problem::Unreadable {
            why: "a view, a repository's state, a write, a workflow, steps, notes, runs or \
                  leases in place of the summary's changes"
                .into(),
        }
        .into()),
    })
}

/// Keeps which issues' workflows in `reply`, read from `line`, lost a field.
fn note_partial(partial: &Partial, line: &str, reply: &Reply) {
    for (issue, lost) in decode::workflows(line, reply) {
        let mut partial = partial.lock().unwrap_or_else(|e| e.into_inner());
        if lost {
            partial.insert(issue);
        } else {
            partial.remove(&issue);
        }
    }
}

/// One request: `command` as a person's to the socket at `path`, and the reply line read, or
/// [`Problem::NoAnswer`] once `deadline` has passed on `executor`'s clock. With `run`, the
/// connection is asked its run first, and another one is sent nothing more.
async fn over_socket(
    path: PathBuf,
    command: Command,
    person: Option<String>,
    run: Option<Run>,
    partial: Partial,
    deadline: Duration,
    executor: &BackgroundExecutor,
) -> Result<Reply, Problem> {
    let (answer, answered) = oneshot::channel();
    let reader = std::thread::Builder::new()
        .name("temet-work-socket".into())
        .spawn(move || {
            ask_once(
                &path,
                &command,
                person.as_deref(),
                run.as_ref(),
                &partial,
                deadline,
                answer,
            )
        });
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
    run: Option<&Run>,
    partial: &Partial,
    deadline: Duration,
    answer: oneshot::Sender<Result<Reply, Problem>>,
) {
    match UnixStream::connect(path) {
        Ok(stream) => {
            let request = Request {
                person: person.map(String::from),
                ..Request::new(None, command.clone())
            };
            let reply = serde_json::to_string(&request)
                .map_err(|e| Problem::Unreadable { why: e.to_string() })
                .and_then(|line| exchange(&stream, &line, run, partial, deadline));
            let _ = answer.send(reply);
            drop(stream);
        }
        Err(e) => {
            let _ = answer.send(Err(Problem::connecting(path, &e)));
        }
    }
}

/// Writes the request `line` to `stream`, once the daemon has said it is `run` when given, and
/// reads the reply, waiting at most `deadline` on each write and read.
fn exchange(
    stream: &UnixStream,
    line: &str,
    run: Option<&Run>,
    partial: &Partial,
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
    let mut reader = BufReader::new(stream);
    if let Some(run) = run
        && run::ask(&mut reader, failed)? != *run
    {
        return Err(Problem::OtherRun);
    }
    writeln!(&*stream, "{line}").map_err(failed)?;
    let mut text = String::new();
    let read = reader.read_line(&mut text).map_err(failed)?;
    if read == 0 {
        return Err(Problem::Unreadable {
            why: "the socket closed without a reply".into(),
        });
    }
    match decode::line(&text, false) {
        Line::Reply(reply, _) => {
            note_partial(partial, &text, &reply);
            Ok(*reply)
        }
        Line::Other { mismatch, .. } => Err(Problem::Unreadable { why: mismatch.why }),
        Line::Garbage(why) => Err(Problem::Unreadable { why }),
    }
}

/// Asks the daemon at `path` for its build, waiting at most `deadline`.
fn build_of(path: &Path, deadline: Duration) -> Option<String> {
    let stream = UnixStream::connect(path).ok()?;
    match exchange(
        &stream,
        r#"{"ask":"build"}"#,
        None,
        &Partial::default(),
        deadline,
    ) {
        Ok(Reply::Done { text }) => Some(text).filter(|t| !t.is_empty()),
        _ => None,
    }
}
