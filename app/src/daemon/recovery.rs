//! What a person can do from the window when the daemon's board is missing, old or partial: try
//! again now, start the installed service, check the setup, or open an app of the daemon's build.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use gpui::{App, Context, FutureExt, Task};
use temet_work_view::command::{COMMAND_DEADLINE, FIRST_VIEW_DEADLINE};
use temet_work_view::launch::{AGENT_VAR, SECRET_VAR};

use super::start::{self, NotStarted};
use super::{Backoff, Daemon, DaemonEvent, Problem, build_of};
use crate::install::{self, Opened};
use crate::setup::{self, Setup};

/// Whose daemon this window reads, which says whether the window may start programs for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// This user's own daemon at its default socket.
    Local,
    /// A socket the person named.
    Custom,
    /// `TEMET_WORK_DAEMON` names another daemon for the command line.
    Remote,
    /// An agent started this window.
    Agent,
    /// `TEMET_WORK_SANDBOX` is set.
    Sandbox,
}

impl Place {
    /// The place of the socket at `path`, from the environment `var` reads.
    pub fn of(path: &Path, var: impl Fn(&str) -> Option<OsString>) -> Self {
        let set = |name| var(name).is_some_and(|v| !v.is_empty());
        let default = temet_work_view::socket::path(None, var("XDG_RUNTIME_DIR"), var("HOME"));
        if set("TEMET_WORK_SANDBOX") {
            Self::Sandbox
        } else if set(AGENT_VAR) || set(SECRET_VAR) {
            Self::Agent
        } else if set("TEMET_WORK_DAEMON") {
            Self::Remote
        } else if path == default && path.is_absolute() {
            Self::Local
        } else {
            Self::Custom
        }
    }
}

/// What the person asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Connect now, in place of the wait.
    Retry,
    /// Start the installed service.
    Start,
    /// Open the app of the daemon's build.
    OpenApp,
    /// Check the setup, or check it again.
    Setup,
    /// Close the setup.
    CloseSetup,
    /// Open the dialog that adds a project.
    AddProject,
    /// Copy this command.
    Copy(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Start {
    #[default]
    Unavailable,
    Ready,
    Starting,
}

/// What the board lacks because the daemon is of another build than this app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// The kinds of item or news this app does not know.
    pub left_out: BTreeSet<String>,
    /// The daemon sends its whole board on each change, and takes no request to follow.
    pub whole_board: bool,
    /// The whole board comes from a daemon older than this app.
    pub older: bool,
    /// The daemon refused to send something the window asked to follow.
    pub not_followed: bool,
}

impl Limits {
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

/// An installed app of another build than this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewerApp {
    pub path: PathBuf,
    pub build: String,
}

/// Where opening the other app stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Opening {
    #[default]
    No,
    /// It is starting; this window waits for its board.
    Waiting,
    /// It is open, and this window stays because the new one gave no sign of a board.
    Beside,
    Failed(String),
}

/// What the window says and offers beside the problem.
#[derive(Clone, Debug, PartialEq)]
pub struct Recovery {
    pub place: Place,
    pub start: Start,
    /// Why the last start brought no board.
    pub failure: Option<String>,
    /// A person's retry is on its way.
    pub retrying: bool,
    /// Tries that failed since the last board.
    pub tries: u32,
    pub limits: Limits,
    pub daemon_build: Option<String>,
    pub newer_app: Option<NewerApp>,
    pub opening: Opening,
    pub setup: Option<Setup>,
}

impl Default for Recovery {
    fn default() -> Self {
        Local::new(Place::Custom).shown(None)
    }
}

/// Work outside the window, given what it needs and answered later.
type Hand<I, O> = Rc<dyn Fn(I, &mut App) -> Task<O>>;

/// What the window does outside itself, which a test replaces.
#[derive(Clone)]
struct Hands {
    start: Hand<PathBuf, Result<(), NotStarted>>,
    /// Waits for the start records to name a failure since a moment.
    failure: Hand<SystemTime, String>,
    setup: Hand<PathBuf, Setup>,
    build: Hand<PathBuf, Option<String>>,
    find_app: Hand<String, Option<NewerApp>>,
    open: Hand<PathBuf, Result<Opened, String>>,
}

impl Hands {
    fn real() -> Self {
        fn off<T: Send + 'static>(
            cx: &mut App,
            work: impl FnOnce() -> T + Send + 'static,
        ) -> Task<T> {
            cx.background_executor().spawn(async move { work() })
        }
        Self {
            start: Rc::new(|socket, cx| off(cx, move || start::service(&socket))),
            failure: Rc::new(start::failure_since),
            setup: Rc::new(|socket, cx| off(cx, move || setup::check(&socket))),
            build: Rc::new(|socket, cx| off(cx, move || build_of(&socket, COMMAND_DEADLINE))),
            find_app: Rc::new(|daemon, cx| off(cx, move || install::app_of_build(&daemon))),
            open: Rc::new(install::open),
        }
    }
}

/// The window's side of the recovery.
pub(super) struct Local {
    place: Place,
    /// Whether the service may be installed here.
    service: bool,
    hands: Hands,
    starting: Option<Task<()>>,
    failure: Option<String>,
    retrying: bool,
    tries: u32,
    pub(super) limits: Limits,
    asked_build: bool,
    daemon_build: Option<String>,
    newer_app: Option<NewerApp>,
    opening: Opening,
    opened: Option<Task<()>>,
    setup: Option<Setup>,
    checking: Option<Task<()>>,
}

impl Local {
    pub(super) fn new(place: Place) -> Self {
        Self {
            place,
            service: cfg!(target_os = "linux"),
            hands: Hands::real(),
            starting: None,
            failure: None,
            retrying: false,
            tries: 0,
            limits: Limits::default(),
            asked_build: false,
            daemon_build: None,
            newer_app: None,
            opening: Opening::No,
            opened: None,
            setup: None,
            checking: None,
        }
    }

    /// A board or a change of it came.
    pub(super) fn answered(&mut self) {
        self.starting = None;
        self.failure = None;
        self.retrying = false;
        if self.tries > 0 {
            self.tries = 0;
            self.setup = None;
            self.checking = None;
        }
    }

    /// A connection failed or ended with `problem`.
    pub(super) fn failed(&mut self, problem: &Problem) {
        self.retrying = false;
        self.tries = self.tries.saturating_add(1);
        match problem {
            Problem::NoSocket { .. } | Problem::Unreadable { .. } => {
                self.asked_build = false;
                self.daemon_build = None;
            }
            _ => {
                self.starting = None;
                self.failure = None;
            }
        }
    }

    fn shown(&self, problem: Option<&Problem>) -> Recovery {
        let start = if self.starting.is_some() {
            Start::Starting
        } else if self.service
            && self.place == Place::Local
            && matches!(problem, Some(Problem::NoSocket { .. }))
        {
            Start::Ready
        } else {
            Start::Unavailable
        };
        Recovery {
            place: self.place,
            start,
            failure: self.failure.clone(),
            retrying: self.retrying,
            tries: self.tries,
            limits: self.limits.clone(),
            daemon_build: self.daemon_build.clone(),
            newer_app: self.newer_app.clone(),
            opening: self.opening.clone(),
            setup: self.setup.clone(),
        }
    }
}

impl Daemon {
    /// What the person can do now.
    pub fn recovery(&self) -> Recovery {
        self.local.shown(self.problem.as_ref())
    }

    /// Does what the person asked for, when it is open to them now.
    pub fn recover(&mut self, action: Action, cx: &mut Context<Self>) {
        let now = self.recovery();
        let local = now.place == Place::Local;
        match action {
            Action::Retry if now.start != Start::Starting => {
                self.local.failure = None;
                self.local.retrying = true;
                self.local.asked_build = false;
                self.reconnect(Backoff::new(), cx);
            }
            Action::Start if now.start == Start::Ready => self.start(cx),
            Action::Setup if local && self.local.checking.is_none() => self.check_setup(cx),
            Action::CloseSetup => {
                self.local.setup = None;
                self.local.checking = None;
            }
            Action::OpenApp if local && now.opening != Opening::Waiting => {
                let Some(app) = now.newer_app else { return };
                self.open_app(app.path, cx);
            }
            Action::AddProject
            | Action::Copy(_)
            | Action::Retry
            | Action::Start
            | Action::Setup
            | Action::OpenApp => {
                return;
            }
        }
        cx.notify();
    }

    /// Replaces the loop of connections with one that connects now. The board stays.
    pub(super) fn reconnect(&mut self, backoff: Backoff, cx: &mut Context<Self>) {
        self.lines = None;
        self._follows = Self::watching(self.path.clone(), self.partial.clone(), backoff, cx);
        self.watch.update(cx, |watch, cx| {
            watch.reading = true;
            cx.notify();
        });
    }

    /// Starts the service and waits, at most [`FIRST_VIEW_DEADLINE`], for a board or a reason.
    fn start(&mut self, cx: &mut Context<Self>) {
        let since = SystemTime::now();
        let hands = self.local.hands.clone();
        let started = (hands.start)(self.path.clone(), cx);
        self.local.failure = None;
        self.local.starting = Some(cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let attempt = async {
                match started.await {
                    Ok(()) => {}
                    Err(NotStarted::Because(why)) => return Some(why),
                    Err(NotStarted::NotInstalled) => return None,
                }
                let told = this.update(cx, |d, cx| {
                    d.reconnect(Backoff::steady(), cx);
                    (hands.failure)(since, cx)
                });
                match told {
                    Ok(failure) => Some(failure.await),
                    Err(_) => None,
                }
            };
            let why = attempt
                .with_timeout(FIRST_VIEW_DEADLINE, &executor)
                .await
                .unwrap_or_else(|_| {
                    Some(format!(
                        "The service started and sent no board within {} s.",
                        FIRST_VIEW_DEADLINE.as_secs()
                    ))
                });
            let _ = this.update(cx, |d, cx| {
                d.local.starting = None;
                if why.is_none() {
                    d.local.service = false;
                    d.check_setup(cx);
                }
                d.local.failure = why;
                d.reconnect(Backoff::new(), cx);
                cx.notify();
            });
        }));
    }

    fn check_setup(&mut self, cx: &mut Context<Self>) {
        let steps = self.local.setup.take().map(|s| s.steps).unwrap_or_default();
        self.local.setup = Some(Setup {
            checking: true,
            service: self.local.service,
            steps,
        });
        let checked = (self.local.hands.setup.clone())(self.path.clone(), cx);
        self.local.checking = Some(cx.spawn(async move |this, cx| {
            let setup = checked.await;
            let _ = this.update(cx, |d, cx| {
                d.local.service = setup.service;
                d.local.setup = Some(setup);
                d.local.checking = None;
                cx.notify();
            });
        }));
    }

    /// Takes the app installed where this window was started from, when it is of another build.
    pub fn set_newer_app(&mut self, app: Option<NewerApp>, cx: &mut Context<Self>) {
        if self.local.newer_app != app {
            self.local.newer_app = app;
            self.local.opening = Opening::No;
            cx.notify();
        }
    }

    /// Opens the app at `path`, and says [`DaemonEvent::Replaced`] once it shows a board.
    fn open_app(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let opened = (self.local.hands.open.clone())(path, cx);
        self.local.opening = Opening::Waiting;
        self.local.opened = Some(cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let _ = this.update(cx, |d, cx| {
                d.local.opening = match opened {
                    Ok(Opened::Board) => {
                        cx.emit(DaemonEvent::Replaced);
                        Opening::Beside
                    }
                    Ok(Opened::NoWord) => Opening::Beside,
                    Err(why) => Opening::Failed(why),
                };
                cx.notify();
            });
        }));
    }

    /// Notes kinds of item or news this app does not know, and asks the daemon for its build.
    pub(super) fn left_out(&mut self, kinds: BTreeSet<String>, cx: &mut Context<Self>) {
        let held = self.local.limits.left_out.len();
        self.local.limits.left_out.extend(kinds);
        if self.local.limits.left_out.len() != held {
            cx.notify();
        }
        if self.local.limits.any() {
            self.learn_build(cx);
        }
    }

    /// Notes that the daemon does not know something the window asked to follow.
    pub(super) fn not_followed(&mut self, cx: &mut Context<Self>) {
        self.local.limits.not_followed = true;
        self.watch.update(cx, |watch, cx| {
            watch.reading = false;
            cx.notify();
        });
        self.learn_build(cx);
        cx.notify();
    }

    /// Asks the daemon for its build once, then looks for an installed app of that build.
    pub(super) fn learn_build(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.local.asked_build, true) {
            return;
        }
        let hands = self.local.hands.clone();
        let asked = (hands.build)(self.path.clone(), cx);
        cx.spawn(async move |this, cx| {
            let Some(build) = asked.await else { return };
            let found = this.update(cx, |d, cx| {
                d.local.daemon_build = Some(build.clone());
                cx.notify();
                let look = d.local.place == Place::Local && d.local.newer_app.is_none();
                (look && build != install::BUILD).then(|| (hands.find_app)(build, cx))
            });
            let Ok(Some(found)) = found else { return };
            if let Some(app) = found.await {
                let _ = this.update(cx, |d, cx| d.set_newer_app(Some(app), cx));
            }
        })
        .detach();
    }
}

/// How long the window waits for an app it opened to show a board.
pub const OPEN_DEADLINE: Duration = FIRST_VIEW_DEADLINE;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::Heard;
    use gpui::{AppContext, Entity, TestAppContext};
    use std::cell::RefCell;

    const BOARD: &str = "/run/watch/temet-work/daemon.sock";

    fn none() -> Problem {
        Problem::NoSocket { path: BOARD.into() }
    }

    /// What a test's window did outside itself, in order, and what each does next.
    #[derive(Clone, Default)]
    struct Did {
        calls: Rc<RefCell<Vec<&'static str>>>,
        start: Rc<RefCell<Option<NotStarted>>>,
        reason: Rc<RefCell<Option<String>>>,
        opened: Rc<RefCell<Option<Result<Opened, String>>>>,
    }

    impl Did {
        fn hands(&self) -> Hands {
            let did = |what: &'static str| {
                let calls = self.calls.clone();
                move || calls.borrow_mut().push(what)
            };
            let (start, setup, build, find, open) = (
                did("start"),
                did("setup"),
                did("build"),
                did("find app"),
                did("open"),
            );
            let (refused, reason, opened) =
                (self.start.clone(), self.reason.clone(), self.opened.clone());
            Hands {
                start: Rc::new(move |socket, _| {
                    assert_eq!(socket, Path::new(BOARD));
                    start();
                    Task::ready(refused.borrow().clone().map_or(Ok(()), Err))
                }),
                failure: Rc::new(move |_, cx| match reason.borrow().clone() {
                    Some(why) => Task::ready(why),
                    None => cx.background_executor().spawn(std::future::pending()),
                }),
                setup: Rc::new(move |_, _| {
                    setup();
                    Task::ready(Setup::default())
                }),
                build: Rc::new(move |_, _| {
                    build();
                    Task::ready(Some("parade".into()))
                }),
                find_app: Rc::new(move |build, _| {
                    find();
                    Task::ready(Some(NewerApp {
                        path: "/home/vimes/.local/bin/temet-work-app".into(),
                        build,
                    }))
                }),
                open: Rc::new(move |_, _| {
                    open();
                    Task::ready(opened.borrow().clone().expect("an answer"))
                }),
            }
        }

        fn took(&self) -> Vec<&'static str> {
            std::mem::take(&mut *self.calls.borrow_mut())
        }
    }

    /// A window in `place` whose loop of connections is still, and what it does.
    fn window(cx: &mut TestAppContext, place: Place) -> (Entity<Daemon>, Did) {
        let did = Did::default();
        let hands = did.hands();
        let daemon = cx.new(|cx| {
            let mut d = Daemon::at(BOARD.into(), cx);
            d.local = Local {
                service: true,
                hands,
                ..Local::new(place)
            };
            d._follows = Task::ready(());
            d
        });
        (daemon, did)
    }

    fn fail(cx: &mut TestAppContext, daemon: &Entity<Daemon>, problem: Problem) {
        daemon.update(cx, |d, cx| d.take(Err(problem), false, cx));
        cx.run_until_parked();
    }

    fn press(cx: &mut TestAppContext, daemon: &Entity<Daemon>, action: Action) -> Recovery {
        daemon.update(cx, |d, cx| d.recover(action, cx));
        cx.run_until_parked();
        daemon.read_with(cx, |d, _| d.recovery())
    }

    #[test]
    fn only_the_persons_own_default_daemon_is_local() {
        let path = Path::new("/run/watch/temet-work/daemon.sock");
        let of = |path: &Path, key: &str, value: &str| {
            Place::of(path, |name| match name {
                "XDG_RUNTIME_DIR" => Some("/run/watch".into()),
                _ => (name == key).then(|| value.into()),
            })
        };
        for (key, value, want) in [
            ("", "", Place::Local),
            ("TEMET_WORK_SANDBOX", "1", Place::Sandbox),
            ("TEMET_WORK_SANDBOX", "", Place::Local),
            (AGENT_VAR, "author-2", Place::Agent),
            (SECRET_VAR, "made-up-secret", Place::Agent),
            (SECRET_VAR, "", Place::Local),
            ("TEMET_WORK_DAEMON", "ssh://watch.invalid", Place::Remote),
        ] {
            assert_eq!(of(path, key, value), want, "{key}={value}");
        }
        assert_eq!(of(Path::new("/run/clacks.sock"), "", ""), Place::Custom);
    }

    #[gpui::test]
    fn a_click_starts_the_service_once_and_a_board_or_a_reason_ends_the_wait(
        cx: &mut TestAppContext,
    ) {
        let (daemon, did) = window(cx, Place::Local);
        fail(cx, &daemon, none());
        let shown = daemon.read_with(cx, |d, _| d.recovery());
        assert_eq!(shown.start, Start::Ready);
        assert!(did.took().is_empty(), "nothing starts without a click");

        *did.start.borrow_mut() = Some(NotStarted::Because("the unit is masked".into()));
        let shown = press(cx, &daemon, Action::Start);
        assert_eq!(shown.failure.as_deref(), Some("the unit is masked"));
        assert_eq!(did.took(), ["start"]);

        *did.start.borrow_mut() = Some(NotStarted::NotInstalled);
        let shown = press(cx, &daemon, Action::Start);
        assert_eq!(did.took(), ["start", "setup"], "setup has the command");
        assert_eq!((shown.start, shown.failure), (Start::Unavailable, None));
        assert!(shown.setup.is_some());
        daemon.update(cx, |d, _| {
            d.local.service = true;
            d._follows = Task::ready(());
        });
        fail(cx, &daemon, none());

        *did.start.borrow_mut() = None;
        *did.reason.borrow_mut() = Some("no database answers".into());
        let shown = press(cx, &daemon, Action::Start);
        assert_eq!(shown.failure.as_deref(), Some("no database answers"));

        *did.reason.borrow_mut() = None;
        did.took();
        press(cx, &daemon, Action::Start);
        press(cx, &daemon, Action::Start);
        let shown = press(cx, &daemon, Action::Retry);
        assert_eq!(shown.start, Start::Starting);
        assert_eq!(did.took(), ["start"], "once while it starts");
        cx.executor().advance_clock(FIRST_VIEW_DEADLINE);
        cx.run_until_parked();
        let shown = daemon.read_with(cx, |d, _| d.recovery());
        assert!(shown.failure.expect("a reason").contains("60 s"));

        daemon.update(cx, |d, _| d._follows = Task::ready(()));
        fail(cx, &daemon, none());
        press(cx, &daemon, Action::Start);
        daemon.update(cx, |d, cx| {
            d._follows = Task::ready(());
            d.take(Ok(Heard::Changes(Vec::new(), BTreeSet::new())), true, cx);
        });
        cx.executor().advance_clock(FIRST_VIEW_DEADLINE * 2);
        cx.run_until_parked();
        let shown = daemon.read_with(cx, |d, _| d.recovery());
        assert_eq!((shown.start, shown.failure), (Start::Unavailable, None));
        assert_eq!(shown.tries, 0);
    }

    #[gpui::test]
    fn a_window_that_is_not_the_persons_own_starts_no_program(cx: &mut TestAppContext) {
        for place in [Place::Custom, Place::Remote, Place::Agent, Place::Sandbox] {
            let (daemon, did) = window(cx, place);
            fail(cx, &daemon, none());
            let app = NewerApp {
                path: "/home/vimes/temet-work-app".into(),
                build: "parade".into(),
            };
            daemon.update(cx, |d, cx| d.set_newer_app(Some(app), cx));
            for action in [Action::Start, Action::Setup, Action::OpenApp] {
                let shown = press(cx, &daemon, action);
                assert_eq!(shown.start, Start::Unavailable, "{place:?}");
            }
            assert!(did.took().is_empty(), "{place:?}");
        }
        let (daemon, did) = window(cx, Place::Local);
        fail(cx, &daemon, Problem::DaemonTooOld);
        let shown = press(cx, &daemon, Action::Start);
        assert_eq!(shown.start, Start::Unavailable, "a daemon that answers");
        assert!(press(cx, &daemon, Action::Setup).setup.is_some());
        assert_eq!(did.took(), ["setup"]);
        assert_eq!(press(cx, &daemon, Action::CloseSetup).setup, None);
    }

    #[gpui::test]
    fn the_app_of_the_daemons_build_is_found_once_and_replaces_the_window_once_its_board_shows(
        cx: &mut TestAppContext,
    ) {
        let (daemon, did) = window(cx, Place::Local);
        let replaced = Rc::new(RefCell::new(0));
        let count = replaced.clone();
        cx.update(|cx| {
            cx.subscribe(&daemon, move |_, event: &DaemonEvent, _| {
                *count.borrow_mut() += usize::from(*event == DaemonEvent::Replaced);
            })
            .detach()
        });
        let board = |kinds: &[&str]| {
            let kinds = kinds.iter().map(|k| k.to_string()).collect();
            Ok(Heard::Changes(Vec::new(), kinds))
        };
        daemon.update(cx, |d, cx| d.take(board(&[]), true, cx));
        cx.run_until_parked();
        assert!(did.took().is_empty(), "a whole board asks nothing");

        for _ in 0..3 {
            daemon.update(cx, |d, cx| d.take(board(&["semaphore"]), false, cx));
            cx.run_until_parked();
        }
        assert_eq!(did.took(), ["build", "find app"], "once on a connection");
        for (answer, opening, replaces) in [
            (
                Err("It closed.".to_string()),
                Opening::Failed("It closed.".into()),
                0,
            ),
            (Ok(Opened::NoWord), Opening::Beside, 0),
            (Ok(Opened::Board), Opening::Beside, 1),
        ] {
            *did.opened.borrow_mut() = Some(answer);
            let shown = press(cx, &daemon, Action::OpenApp);
            assert_eq!(shown.opening, opening);
            assert_eq!(*replaced.borrow(), replaces, "{opening:?}");
            assert_eq!(did.took(), ["open"]);
        }
    }
}
