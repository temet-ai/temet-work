//! Plumbing: the page wired to the daemon, as the window and the driver (`examples/drive.rs`)
//! both open it.

use gpui::{App, AppContext, Entity};

use crate::daemon::{self, Daemon};
use crate::pages::project::Project;
use crate::{install, view_map};

/// A page that draws what the daemon this process's environment names says, sends it the person's
/// commands and moves its times on each minute.
pub fn page(cx: &mut App) -> (Entity<Project>, Entity<Daemon>) {
    let page = cx.new(|_| Project::blank(None));
    page.update(cx, |page, _| page.show_projects(None));
    let daemon = cx.new(Daemon::new);
    page.update(cx, |page, cx| view_map::sync(page, daemon.read(cx)));
    let (sends, reads) = (daemon.clone(), daemon.clone());
    let recovers = daemon.downgrade();
    page.update(cx, |page, _| {
        page.set_sender(move |command, cx| sends.read(cx).send(command, cx));
        page.set_reader(move |command, cx| reads.read(cx).read(command, cx));
        page.set_on_notice(move |action, cx| {
            recovers.update(cx, |d, cx| d.recover(action, cx)).ok();
        });
    });
    let followed = daemon.downgrade();
    page.update(cx, |page, _| {
        page.set_follow(move |what, on, cx| {
            if let Some(daemon) = followed.upgrade() {
                daemon.update(cx, |d, cx| d.follow(what, on, cx));
            }
        })
    });
    let shown = page.clone();
    let mut said = false;
    cx.observe(&daemon, move |daemon, cx| {
        if !said && daemon.read(cx).view().is_some() {
            said = true;
            install::say_board_shown();
        }
        shown.update(cx, |page, cx| {
            view_map::sync(page, daemon.read(cx));
            page.follow_shown(cx);
            page.apply(cx);
        });
    })
    .detach();
    let news = page.clone();
    cx.subscribe(
        &daemon,
        move |_, event: &daemon::DaemonEvent, cx| match event {
            daemon::DaemonEvent::Records(records) => {
                news.update(cx, |page, cx| page.records_news(records, cx));
            }
            daemon::DaemonEvent::News(issues) => {
                news.update(cx, |page, cx| page.stages_news(issues, cx));
            }
            daemon::DaemonEvent::Progress(progress) => {
                news.update(cx, |page, cx| page.command_progress(progress, cx));
            }
            daemon::DaemonEvent::Reconnected => {
                news.update(cx, |page, cx| page.reconcile_label_write(cx));
            }
            daemon::DaemonEvent::Replaced => {
                if !news.read(cx).unsent() {
                    cx.quit();
                }
            }
            daemon::DaemonEvent::Touched(_) => {}
        },
    )
    .detach();
    let ticking = page.downgrade();
    let clock = daemon.clone();
    cx.spawn(async move |cx| {
        loop {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let wait = u64::try_from(60_000 - now % 60_000).unwrap_or(60_000);
            cx.background_executor()
                .timer(std::time::Duration::from_millis(wait))
                .await;
            let synced = ticking.update(cx, |page, cx| {
                view_map::sync(page, clock.read(cx));
                page.apply(cx);
            });
            if synced.is_err() {
                return;
            }
        }
    })
    .detach();
    (page, daemon)
}
