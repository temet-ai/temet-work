//! Opens temet-work's window on the Project page, drawn from the daemon's view. `--sample` or
//! `TEMET_WORK_SAMPLE=1` opens it on made-up sample data with no daemon, and `--theme light` or
//! `TEMET_WORK_THEME=light` picks the light theme.

use gpui::{AppContext, TitlebarOptions, WindowOptions};
use gpui_component::Root;
use temet_work_app::assets::{self, Assets};
use temet_work_app::daemon::{self, Daemon};
use temet_work_app::pages::project::Project;
use temet_work_app::{install, launch, sample, theme, view_map};

/// The window's app id, which the compositor shows as its class.
const APP_ID: &str = "temet-work";

/// The theme named by `--theme NAME` or `TEMET_WORK_THEME`, else the dark one.
fn theme_name(args: &[String], env: Option<String>) -> String {
    args.iter()
        .position(|a| a == "--theme")
        .and_then(|i| args.get(i + 1).cloned())
        .or(env)
        .unwrap_or_else(|| "dark".into())
}

/// Whether `--sample` or `TEMET_WORK_SAMPLE=1` asks for the sample data.
fn sample_mode(args: &[String], env: Option<String>) -> bool {
    args.iter().any(|a| a == "--sample") || env.is_some_and(|v| v == "1")
}

/// What `--version`, `--build` or `--desktop-entry` prints, when one of them is the first
/// argument; the app then exits without opening a window.
fn answer(args: &[String]) -> Option<String> {
    match args.first().map(String::as_str) {
        Some("--version") => Some(install::version_line()),
        Some("--build") => Some(install::BUILD.to_string()),
        Some("--desktop-entry") => install::started_from().map(|exe| install::desktop_entry(&exe)),
        _ => None,
    }
}

/// How long after a change of the installed executable the window reads its build: an install
/// writes the file in steps, and the changes of one install count as one.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(500);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(text) = answer(&args) {
        print!("{}", text.trim_end_matches('\n'));
        println!();
        return;
    }
    if let Some(code) = launch::with_text_rendering() {
        std::process::exit(code);
    }
    let name = theme_name(&args, std::env::var("TEMET_WORK_THEME").ok());
    let sample = sample_mode(&args, std::env::var("TEMET_WORK_SAMPLE").ok());
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            if let Err(why) = cx.text_system().add_fonts(assets::faces()) {
                eprintln!("could not load the window's faces: {why}");
            }
            if let Err(why) = theme::apply(cx, &name) {
                eprintln!("{why}");
                let _ = theme::apply(cx, "dark");
            }
            eprintln!(
                "faces in force: text {}, code {}",
                theme::text::family(cx),
                theme::text::code_family(cx)
            );
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let options = WindowOptions {
                app_id: Some(APP_ID.into()),
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_ID.into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let opened = cx.open_window(options, |window, cx| {
                let page = if sample {
                    cx.new(|_| Project::new(sample::project_view(), sample::selected()))
                } else {
                    let page = cx.new(|_| Project::blank(None));
                    page.update(cx, |page, _| page.show_projects(None));
                    let daemon = cx.new(Daemon::new);
                    page.update(cx, |page, cx| view_map::sync(page, daemon.read(cx)));
                    let socket = daemon.read(cx).path().to_path_buf();
                    let reads = socket.clone();
                    page.update(cx, |page, _| {
                        page.set_sender(move |command, cx| {
                            let path = socket.clone();
                            let executor = cx.background_executor().clone();
                            cx.spawn(async move |_| {
                                daemon::send(path, command, &executor)
                                    .await
                                    .map_err(|problem| problem.reason())
                            })
                        });
                        page.set_reader(move |command, cx| {
                            let path = reads.clone();
                            let executor = cx.background_executor().clone();
                            cx.spawn(async move |_| {
                                daemon::read(path, command, &executor)
                                    .await
                                    .map_err(|problem| problem.reason())
                            })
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
                    let reader = daemon.clone();
                    cx.observe(&daemon, move |daemon, cx| {
                        let _ = &reader;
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
                    if let Some(exe) = install::started_from() {
                        match install::watch_installed(&exe) {
                            Ok(mut watch) => {
                                let shown = page.downgrade();
                                cx.spawn(async move |cx| {
                                    loop {
                                        let changed = std::future::poll_fn(|task| {
                                            futures_core::Stream::poll_next(
                                                std::pin::Pin::new(&mut watch.changes),
                                                task,
                                            )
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
                                        let update =
                                            installed.filter(|b| b != install::BUILD).map(|b| {
                                                install::newer_build_notice(&b, install::BUILD)
                                            });
                                        if shown
                                            .update(cx, |page, cx| {
                                                if page.newer_build() != update.as_ref() {
                                                    page.set_newer_build(update.clone());
                                                    cx.notify();
                                                }
                                            })
                                            .is_err()
                                        {
                                            return;
                                        }
                                    }
                                })
                                .detach();
                            }
                            Err(why) => eprintln!("can't watch the installed build: {why}"),
                        }
                    }
                    page
                };
                cx.new(|cx| Root::new(page, window, cx))
            });
            if let Err(why) = opened {
                eprintln!("could not open the window: {why}");
                cx.quit();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::{sample_mode, theme_name};

    #[test]
    fn the_sample_is_asked_for_by_flag_or_by_the_environment() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(sample_mode(&args(&["--sample"]), None));
        assert!(sample_mode(&args(&[]), Some("1".into())));
        assert!(!sample_mode(&args(&[]), Some("0".into())));
        assert!(!sample_mode(&args(&["--theme", "light"]), None));
    }

    #[test]
    fn the_argument_wins_over_the_environment_and_dark_is_the_default() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            theme_name(&args(&["--theme", "light"]), Some("dark".into())),
            "light"
        );
        assert_eq!(theme_name(&args(&[]), Some("light".into())), "light");
        assert_eq!(theme_name(&args(&[]), None), "dark");
        assert_eq!(theme_name(&args(&["--theme"]), None), "dark");
    }
}
