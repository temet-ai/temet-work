//! Plumbing: a page wired to the daemon it follows, the one way a window reaches a daemon. The
//! app and the driver (`examples/drive.rs`) both open theirs with [`crate::windows::start`].

use std::time::Duration;

use gpui::{AnyWindowHandle, App, AppContext, Context, Entity, WeakEntity, Window};

use crate::components::overlays::stack;
use crate::daemon::{Daemon, DaemonEvent};
use crate::pages::project::Project;
use crate::{install, view_map};

/// The page of `window` on the daemon `follows` makes: it draws what the daemon says, sends it
/// the person's commands for the run the page drew, and moves its times on each minute. The page
/// alone keeps the daemon's entity, so its connection ends with the window.
pub fn page(
    follows: impl FnOnce(&mut Context<Daemon>) -> Daemon,
    first: bool,
    window: AnyWindowHandle,
    cx: &mut App,
) -> (Entity<Project>, WeakEntity<Daemon>) {
    let page = cx.new(|_| Project::blank(None));
    let daemon = cx.new(follows);
    page.update(cx, |page, cx| {
        if first {
            page.show_projects(None);
        } else {
            page.show_agents();
        }
        view_map::sync(page, daemon.read(cx));
        let (sends, seen) = (daemon.clone(), page.seen());
        page.set_sender(move |command, cx| {
            let run = seen.run_for(&command);
            sends.update(cx, |d, cx| d.send(command, run, cx))
        });
        let (reads, seen) = (daemon.clone(), page.seen());
        page.set_reader(move |command, cx| {
            let run = seen.run_for(&command);
            reads.update(cx, |d, cx| d.read(command, run, cx))
        });
        let recovers = daemon.downgrade();
        page.set_on_notice(move |action, cx| {
            recovers.update(cx, |d, cx| d.recover(action, cx)).ok();
        });
        let follows = daemon.downgrade();
        page.set_follow(move |what, on, cx| {
            follows.update(cx, |d, cx| d.follow(what, on, cx)).ok();
        });
    });
    listen(&page, &daemon, first, window, cx);
    tick(&page, &daemon, cx);
    (page, daemon.downgrade())
}

/// Brings `page` up to date with what `daemon` hears.
fn listen(
    page: &Entity<Project>,
    daemon: &Entity<Daemon>,
    first: bool,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    let shown = page.downgrade();
    let mut said = !first;
    cx.observe(daemon, move |daemon, cx| {
        if !said && daemon.read(cx).view().is_some() {
            said = true;
            install::say_board_shown();
        }
        let another = shown.update(cx, |page, cx| {
            let another = view_map::sync(page, daemon.read(cx));
            page.follow_shown(cx);
            page.apply(cx);
            another
        });
        if another.unwrap_or(false) {
            window.update(cx, |_, window, cx| let_go(window, cx)).ok();
        }
    })
    .detach();
    let news = page.downgrade();
    cx.subscribe(daemon, move |_, event: &DaemonEvent, cx| {
        let Some(news) = news.upgrade() else { return };
        match event {
            DaemonEvent::Records(records) => {
                news.update(cx, |page, cx| page.records_news(records, cx));
            }
            DaemonEvent::News(issues) => {
                news.update(cx, |page, cx| page.stages_news(issues, cx));
            }
            DaemonEvent::Progress(progress) => {
                news.update(cx, |page, cx| page.command_progress(progress, cx));
            }
            DaemonEvent::Reconnected => {
                news.update(cx, |page, cx| page.reconnected(cx));
            }
            DaemonEvent::Replaced => {
                if !news.read(cx).unsent() {
                    window
                        .update(cx, |_, window, _| window.remove_window())
                        .ok();
                }
            }
            DaemonEvent::Touched(_) => {}
        }
    })
    .detach();
}

/// Closes the menus open in `window` and ends what a person drags there, so neither sends to
/// another run what was begun on the last one's board.
fn let_go(window: &mut Window, cx: &mut App) {
    stack::close_menus(window, cx);
    if window.is_window_active() {
        cx.stop_active_drag(window);
    }
}

/// Moves the times on `page` on with the clock's minutes.
fn tick(page: &Entity<Project>, daemon: &Entity<Daemon>, cx: &mut App) {
    let (page, daemon) = (page.downgrade(), daemon.downgrade());
    cx.spawn(async move |cx| {
        loop {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let wait = u64::try_from(60_000 - now % 60_000).unwrap_or(60_000);
            cx.background_executor()
                .timer(Duration::from_millis(wait))
                .await;
            let Some(daemon) = daemon.upgrade() else {
                return;
            };
            let synced = page.update(cx, |page, cx| {
                view_map::sync(page, daemon.read(cx));
                page.apply(cx);
            });
            if synced.is_err() {
                return;
            }
        }
    })
    .detach();
}
