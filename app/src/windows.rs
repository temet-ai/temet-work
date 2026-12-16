//! The app's windows: one for each daemon a person opened, each with a connection and a page of
//! its own. A daemon with no window is not connected to. It draws nothing itself.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext, Context, Entity, Global, SharedString, TitlebarOptions,
    WeakEntity, WindowBounds, WindowOptions,
};
use gpui_component::Root;

use crate::composites::daemon::daemons_dialog::{DaemonEntry, DaemonsDraft, DaemonsEvent};
use crate::daemon::{Daemon, NewerApp, Place};
use crate::daemons::{self, Added, DEFAULT};
use crate::pages::project::Project;
use crate::{install, live};

/// The windows' app id, which the compositor shows as their class.
pub const APP_ID: &str = "temet-work";

/// How long after a change of the installed executable the window reads its build: an install
/// writes the file in steps, and the changes of one install count as one.
const SETTLE: Duration = Duration::from_millis(500);

/// Where the app finds its daemons.
pub struct Ground {
    /// The list of the daemons a person added; none where nothing is kept.
    pub file: Option<PathBuf>,
    /// The socket of this user's own daemon.
    pub usual: PathBuf,
    /// The socket the app was started for.
    pub started: PathBuf,
    /// Whose daemon listens at a socket.
    pub place: Rc<dyn Fn(&Path) -> Place>,
}

impl Ground {
    /// From the environment `var` reads, the sockets by the core's rule
    /// ([`temet_work_view::socket::path`]).
    pub fn of(var: impl Fn(&str) -> Option<OsString> + 'static) -> Self {
        let at = |named| temet_work_view::socket::path(named, var("XDG_RUNTIME_DIR"), var("HOME"));
        Self {
            file: daemons::file(&var),
            usual: at(None),
            started: at(var("TEMET_WORK_SOCKET")),
            place: Rc::new(move |path| Place::of(path, &var)),
        }
    }
}

/// A daemon a window may follow.
#[derive(Clone)]
struct Seat {
    name: SharedString,
    socket: PathBuf,
    /// A person added it by name.
    added: bool,
}

/// A window on the screen and the daemon it follows.
struct Open {
    socket: PathBuf,
    window: AnyWindowHandle,
    page: WeakEntity<Project>,
}

struct Windows {
    ground: Ground,
    open: Vec<Open>,
}

impl Global for Windows {}

impl Windows {
    fn added(&self) -> Result<Vec<Added>, String> {
        self.ground
            .file
            .as_deref()
            .map_or(Ok(Vec::new()), daemons::list)
    }

    /// The daemons there are to open, this user's own first.
    fn seats(&self) -> Result<Vec<Seat>, String> {
        let (usual, started) = (&self.ground.usual, &self.ground.started);
        let mut seats = vec![Seat {
            name: DEFAULT.into(),
            socket: usual.clone(),
            added: false,
        }];
        seats.extend(
            self.added()?
                .into_iter()
                .filter(|a| !daemons::same(&a.socket, usual))
                .map(|a| Seat {
                    name: a.name.into(),
                    socket: a.socket,
                    added: true,
                }),
        );
        if !seats
            .iter()
            .any(|seat| daemons::same(&seat.socket, started))
        {
            seats.insert(
                1,
                Seat {
                    name: started.display().to_string().into(),
                    socket: started.clone(),
                    added: false,
                },
            );
        }
        Ok(seats)
    }

    fn file(&self) -> Result<&Path, String> {
        let none = || "Nothing is kept here, so a daemon can't be added.".to_string();
        self.ground.file.as_deref().ok_or_else(none)
    }
}

/// The window the app started with and the daemon it follows.
pub struct First {
    pub window: AnyWindowHandle,
    pub daemon: WeakEntity<Daemon>,
}

/// Opens the window the app starts with, at `bounds` when given, and quits once the last window
/// has closed.
pub fn start(ground: Ground, bounds: Option<WindowBounds>, cx: &mut App) -> Result<First, String> {
    let started = ground.started.clone();
    let windows = Windows {
        ground,
        open: Vec::new(),
    };
    let seat = windows
        .seats()
        .unwrap_or_default()
        .into_iter()
        .find(|seat| daemons::same(&seat.socket, &started))
        .unwrap_or_else(|| Seat {
            name: started.display().to_string().into(),
            socket: started.clone(),
            added: false,
        });
    let seat = Seat {
        socket: started,
        ..seat
    };
    cx.set_global(windows);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    open(seat, true, bounds, cx)
}

/// Goes to the window of the daemon at `socket`, or opens one on its Agents page.
fn go_to(socket: &Path, cx: &mut App) -> Result<(), String> {
    let window = cx
        .global::<Windows>()
        .open
        .iter()
        .find(|open| daemons::same(&open.socket, socket))
        .map(|open| open.window);
    if let Some(window) = window
        && window
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return Ok(());
    }
    let seats = cx.global::<Windows>().seats()?;
    let seat = seats
        .into_iter()
        .find(|seat| seat.socket == socket)
        .ok_or("It is no longer on the list.")?;
    open(seat, false, None, cx).map(drop)
}

/// Opens a window that follows `seat`: the one the app starts with when `first`.
fn open(
    seat: Seat,
    first: bool,
    bounds: Option<WindowBounds>,
    cx: &mut App,
) -> Result<First, String> {
    let title: SharedString = if seat.name == DEFAULT {
        APP_ID.into()
    } else {
        format!("{} \u{b7} {APP_ID}", seat.name).into()
    };
    let options = WindowOptions {
        app_id: Some(APP_ID.into()),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..Default::default()
        }),
        window_bounds: bounds,
        ..Default::default()
    };
    let socket = seat.socket.clone();
    let mut shown = None;
    let window = cx
        .open_window(options, |window, cx| {
            let (page, daemon) = follow(seat, first, window.window_handle(), cx);
            shown = Some((page.downgrade(), daemon));
            cx.new(|cx| Root::new(page, window, cx))
        })
        .map_err(|why| format!("The window did not open: {why}"))?;
    let (page, daemon) = shown.ok_or("The window has no page.")?;
    let window = window.into();
    let windows = cx.global_mut::<Windows>();
    windows
        .open
        .retain(|open| !daemons::same(&open.socket, &socket));
    windows.open.push(Open {
        socket,
        window,
        page,
    });
    Ok(First { window, daemon })
}

/// The page of a window that follows `seat`, with the daemon's name and the dialog that lists the
/// others.
fn follow(
    seat: Seat,
    first: bool,
    window: AnyWindowHandle,
    cx: &mut App,
) -> (Entity<Project>, WeakEntity<Daemon>) {
    let place = (cx.global::<Windows>().ground.place.clone())(&seat.socket);
    let Seat {
        name,
        socket,
        added,
    } = seat;
    let here = socket.clone();
    let follows = move |cx: &mut Context<Daemon>| Daemon::open(socket, place, added, cx);
    let (page, daemon) = live::page(follows, first, window, cx);
    page.update(cx, |page, cx| {
        let this = cx.entity().downgrade();
        page.set_daemon_name(name, move |event, cx| on_daemons(event, &this, &here, cx));
    });
    (page, daemon)
}

/// Tells `daemon` when another build of the app is installed where this one was started from.
pub fn watch_install(daemon: &WeakEntity<Daemon>, cx: &mut App) {
    let Some(exe) = install::started_from() else {
        return;
    };
    let mut watch = match install::watch_file(&exe) {
        Ok(watch) => watch,
        Err(why) => {
            eprintln!("can't watch the installed build: {why}");
            return;
        }
    };
    let shown = daemon.clone();
    cx.spawn(async move |cx| {
        loop {
            let changed = std::future::poll_fn(|task| {
                futures_core::Stream::poll_next(std::pin::Pin::new(&mut watch.changes), task)
            })
            .await;
            if changed.is_none() {
                return;
            }
            cx.background_executor().timer(SETTLE).await;
            while watch.changes.try_recv().is_ok() {}
            let path = exe.clone();
            let installed = cx
                .background_executor()
                .spawn(async move { install::installed_build(&path) })
                .await;
            let app = installed
                .filter(|b| b != install::BUILD)
                .map(|build| NewerApp {
                    path: exe.clone(),
                    build,
                });
            if shown.update(cx, |d, cx| d.set_newer_app(app, cx)).is_err() {
                return;
            }
        }
    })
    .detach();
}

/// The daemons as the dialog of the window that follows `here` lists them.
fn entries(
    here: &Path,
    name: Option<&SharedString>,
    windows: &Windows,
) -> Result<Vec<DaemonEntry>, String> {
    let entry = |seat: Seat| DaemonEntry {
        here: daemons::same(&seat.socket, here),
        open: windows
            .open
            .iter()
            .any(|open| daemons::same(&open.socket, &seat.socket) && open.page.upgrade().is_some()),
        name: seat.name,
        socket: seat.socket,
        added: seat.added,
    };
    let mut entries: Vec<DaemonEntry> = windows.seats()?.into_iter().map(entry).collect();
    if !entries.iter().any(|entry| entry.here) {
        entries.push(entry(Seat {
            name: name.cloned().unwrap_or_default(),
            socket: here.into(),
            added: false,
        }));
    }
    Ok(entries)
}

/// Does what a person did in the DaemonsDialog of `page`, whose window follows `here`.
fn on_daemons(event: DaemonsEvent, page: &WeakEntity<Project>, here: &Path, cx: &mut App) {
    let windows = cx.global::<Windows>();
    let (done, keep_typed) = match &event {
        DaemonsEvent::Open(socket) => (go_to(socket, cx), true),
        DaemonsEvent::Add { name, socket } => {
            let usual = Added {
                name: DEFAULT.into(),
                socket: windows.ground.usual.clone(),
            };
            let added = windows
                .file()
                .and_then(|file| daemons::add(file, name, socket, &[usual]));
            let failed = added.is_err();
            (added, failed)
        }
        DaemonsEvent::Remove(name) => {
            let removed = windows.file().and_then(|file| daemons::remove(file, name));
            (removed, true)
        }
        DaemonsEvent::List
        | DaemonsEvent::Name(_)
        | DaemonsEvent::Socket(_)
        | DaemonsEvent::Close => (Ok(()), true),
    };
    let opened = matches!(event, DaemonsEvent::Open(_)) && done.is_ok();
    let Some(page) = page.upgrade() else { return };
    let name = page.read(cx).daemon_name().cloned();
    let listed = entries(here, name.as_ref(), cx.global::<Windows>());
    page.update(cx, |page: &mut Project, cx: &mut Context<Project>| {
        let typed = page.daemons().cloned().unwrap_or_default();
        let draft = (!opened).then(|| DaemonsDraft {
            problem: done
                .err()
                .or_else(|| listed.as_ref().err().cloned())
                .map(Into::into),
            entries: listed.unwrap_or(typed.entries),
            name: if keep_typed { typed.name } else { "".into() },
            socket: if keep_typed { typed.socket } else { "".into() },
        });
        page.set_daemons(draft);
        cx.notify();
    });
}
