//! Plumbing that draws nothing: what the window says of its connection, as a plain function of
//! the last problem and what the person can do about it.

use std::path::Path;

use gpui::SharedString;

use crate::components::Intent;
use crate::composites::daemon::connection_notice::{Notice, NoticeAction};
use crate::daemon::{Action, Opening, Place, Problem, Recovery, Start};
use crate::install;

/// The failed tries after which a stale board has a notice: a daemon that restarts is back by
/// then.
pub const QUIET_TRIES: u32 = 3;

/// The command that installs the app, from a checkout.
const INSTALL_APP: &str = "scripts/install-app";

fn action(action: Action, text: &'static str) -> NoticeAction {
    NoticeAction {
        action,
        text: text.into(),
        primary: false,
        busy: false,
    }
}

fn retry(r: &Recovery) -> NoticeAction {
    NoticeAction {
        busy: r.retrying,
        ..action(Action::Retry, "Try again")
    }
}

/// Opening the other app, while that is open to the person.
fn open_app(r: &Recovery) -> Option<NoticeAction> {
    let offered = r.place == Place::Local && r.newer_app.is_some() && r.opening != Opening::Beside;
    offered.then(|| NoticeAction {
        busy: r.opening == Opening::Waiting,
        ..action(Action::OpenApp, "Open the installed app")
    })
}

/// Whether the installed app is known to be of the daemon's build.
fn matches(r: &Recovery) -> bool {
    let installed = r.newer_app.as_ref().map(|app| &app.build);
    installed.is_some() && installed == r.daemon_build.as_ref()
}

/// What came of opening the other app.
fn opened_line(r: &Recovery) -> Option<SharedString> {
    match &r.opening {
        Opening::No => None,
        Opening::Waiting => Some("Opening it. This window closes once its board is shown.".into()),
        Opening::Beside => Some(
            "It is open in its own window. This one stays open: close it when you have sent what \
             you typed here."
                .into(),
        ),
        Opening::Failed(why) => Some(format!("The installed app did not open. {why}").into()),
    }
}

/// The notice for a window with no board, or with one that is stale or lacks something; none
/// while the board is whole.
pub fn notice(board: bool, problem: Option<&Problem>, path: &Path, r: &Recovery) -> Option<Notice> {
    let mut notice = match problem {
        Some(problem) => {
            let told = matches!(problem, Problem::DaemonTooOld | Problem::AppTooOld { .. })
                || r.start == Start::Starting
                || r.failure.is_some()
                || r.setup.is_some()
                || r.tries >= QUIET_TRIES;
            if board && !told {
                return None;
            }
            failed(problem, r)
        }
        None if board && r.limits.any() => limited(r),
        None if board => return None,
        None => Notice {
            title: "Waiting for the daemon".into(),
            ..Notice::default()
        },
    };
    if board && problem.is_some() {
        notice
            .lines
            .push("The board below is the last one received.".into());
        if notice.intent == Intent::Danger {
            notice.intent = Intent::Warning;
        }
    }
    notice.details = details(problem, path, r);
    notice.setup = r.setup.clone();
    Some(notice)
}

/// The notice for a daemon that answers and has no projects.
pub fn no_projects(path: &Path) -> Notice {
    Notice {
        title: "The daemon has no projects".into(),
        lines: vec!["Add one to see its issues and agents here.".into()],
        actions: vec![NoticeAction {
            primary: true,
            ..action(Action::AddProject, "Add project")
        }],
        details: vec![("Socket".into(), path.display().to_string().into())],
        ..Notice::default()
    }
}

/// The title, the lines and the actions for `problem`, the action to take first.
fn failed(problem: &Problem, r: &Recovery) -> Notice {
    let local = r.place == Place::Local;
    let check = (local && r.setup.is_none()).then(|| action(Action::Setup, "Check setup"));
    let (title, lines, mut actions): (&str, Vec<String>, Vec<NoticeAction>) = match problem {
        _ if r.start == Start::Starting => (
            "Starting the daemon",
            vec!["The board opens when it answers.".into()],
            vec![NoticeAction {
                busy: true,
                ..action(Action::Start, "Start daemon")
            }],
        ),
        _ if let Some(why) = &r.failure => {
            let again = match r.start {
                Start::Ready => action(Action::Start, "Start daemon"),
                _ => retry(r),
            };
            (
                "The daemon did not start",
                vec![why.clone()],
                check.into_iter().chain([again]).collect(),
            )
        }
        Problem::NoSocket { .. } if r.start == Start::Ready => (
            "The daemon is not running",
            vec![
                "Once started it can put agents on waiting issues, unless you left it held.".into(),
            ],
            [action(Action::Start, "Start daemon"), retry(r)]
                .into_iter()
                .chain(check)
                .collect(),
        ),
        Problem::NoSocket { .. } => (
            "The daemon is not running",
            vec![
                match r.place {
                    Place::Local if r.setup.is_some() => {
                        "Setup has the command that starts it here."
                    }
                    Place::Local => "Check setup gives the command that starts it here.",
                    Place::Custom => {
                        "This window reads the socket it was given. It connects when that daemon \
                         is started."
                    }
                    Place::Remote => {
                        "TEMET_WORK_DAEMON names another daemon for the command line. This window \
                         reads the socket on this machine only."
                    }
                    Place::Agent => "An agent opened this window, so it starts no daemon.",
                    Place::Sandbox => "This window runs in the sandbox, so it starts no daemon.",
                }
                .into(),
            ],
            check.into_iter().chain([retry(r)]).collect(),
        ),
        Problem::NotAllowed { why } => (
            "The daemon’s socket can’t be opened",
            vec![why.clone()],
            vec![retry(r)],
        ),
        Problem::Refused { why } => (
            "The daemon refused this window",
            vec![why.clone()],
            vec![retry(r)],
        ),
        Problem::NoAnswer { within } => (
            "The daemon does not answer",
            vec![format!(
                "It took the connection and sent no board within {} s.",
                within.as_secs()
            )],
            [retry(r)].into_iter().chain(check).collect(),
        ),
        Problem::Unreadable { .. } | Problem::OtherRun => (
            "The connection to the daemon was lost",
            vec!["It may be restarting. The window keeps trying.".into()],
            [retry(r)].into_iter().chain(check).collect(),
        ),
        Problem::DaemonTooOld => (
            "The daemon is too old for this app",
            vec![
                "Update temet-work and restart the daemon. The window connects when it is back."
                    .into(),
            ],
            [retry(r)].into_iter().chain(check).collect(),
        ),
        Problem::AppTooOld { .. } => {
            let open = open_app(r);
            let line = match (&open, &r.opening) {
                (Some(_), _) if matches(r) => "The installed app matches the daemon.",
                (Some(_), _) => "A different version of this app is installed.",
                (None, Opening::Beside) => "The daemon sends a board this app can’t read.",
                (None, _) => {
                    "Run scripts/install-app in a checkout of temet-work, then try again to open \
                     the new app from here."
                }
            };
            let copy = (open.is_none() && r.opening == Opening::No)
                .then(|| action(Action::Copy(INSTALL_APP.into()), "Copy install command"));
            (
                "This app is too old for the daemon",
                vec![line.into()],
                open.into_iter().chain([retry(r)]).chain(copy).collect(),
            )
        }
    };
    if let Some(first) = actions.first_mut() {
        first.primary = true;
    }
    let mut lines: Vec<SharedString> = lines.into_iter().map(Into::into).collect();
    if matches!(problem, Problem::AppTooOld { .. }) {
        lines.extend(opened_line(r));
    }
    Notice {
        intent: if r.start == Start::Starting {
            Intent::Primary
        } else {
            Intent::Danger
        },
        title: title.into(),
        lines,
        actions,
        ..Notice::default()
    }
}

/// What a board from a daemon of another build lacks.
fn limited(r: &Recovery) -> Notice {
    let older = r.limits.older || r.limits.not_followed;
    let mut lines: Vec<SharedString> = Vec::new();
    if !r.limits.left_out.is_empty() {
        lines.push(format!("Not shown here: {}.", kinds(r)).into());
    }
    if r.limits.whole_board || r.limits.not_followed {
        lines.push(
            if older {
                "Some details and stage settings are missing until the daemon is updated."
            } else {
                "Some details and stage settings are missing until this app is updated."
            }
            .into(),
        );
    }
    lines.extend(opened_line(r));
    let mut actions: Vec<NoticeAction> = open_app(r).into_iter().collect();
    if let Some(open) = actions.first_mut() {
        open.primary = true;
        if matches(r) {
            lines.push("The installed app matches the daemon.".into());
        }
    } else if !older && r.opening == Opening::No {
        lines
            .push("Run scripts/install-app in a checkout of temet-work to update this app.".into());
        actions.push(action(
            Action::Copy(INSTALL_APP.into()),
            "Copy install command",
        ));
    }
    Notice {
        intent: Intent::Primary,
        title: if older {
            "The daemon is older than this app"
        } else {
            "The daemon is newer than this app"
        }
        .into(),
        lines,
        actions,
        ..Notice::default()
    }
}

/// The notice that another build is installed where this window was started from; none while
/// `shown` offers it already.
pub fn newer_build(shown: Option<&Notice>, r: &Recovery) -> Option<Notice> {
    let app = r.newer_app.as_ref()?;
    let offered = shown.is_some_and(|n| n.actions.iter().any(|a| a.action == Action::OpenApp));
    if offered || (r.limits.any() && r.opening != Opening::No) {
        return None;
    }
    let mut lines: Vec<SharedString> = opened_line(r).into_iter().collect();
    let mut actions: Vec<NoticeAction> = open_app(r).into_iter().collect();
    for open in &mut actions {
        open.primary = true;
    }
    if r.place != Place::Local {
        lines.push("Close this window and open temet-work again to use it.".into());
    }
    Some(Notice {
        intent: Intent::Primary,
        title: "A different version of this app is installed".into(),
        lines,
        actions,
        details: vec![
            ("Installed".into(), short(&app.build)),
            ("Running".into(), short(install::BUILD)),
        ],
        ..Notice::default()
    })
}

fn kinds(r: &Recovery) -> String {
    let names: Vec<&str> = r.limits.left_out.iter().map(String::as_str).collect();
    names.join(", ")
}

/// A build id cut to twelve characters of its commit, with its `-dirty` mark.
fn short(build: &str) -> SharedString {
    let (commit, dirty) = build
        .strip_suffix("-dirty")
        .map_or((build, ""), |commit| (commit, "-dirty"));
    let commit: String = commit.chars().take(12).collect();
    format!("{commit}{dirty}").into()
}

/// What a person tells someone who helps them, a label and its value each.
fn details(
    problem: Option<&Problem>,
    path: &Path,
    r: &Recovery,
) -> Vec<(SharedString, SharedString)> {
    let mut all: Vec<(SharedString, SharedString)> = vec![
        ("Socket".into(), path.display().to_string().into()),
        (
            "This app".into(),
            format!("{} ({})", install::VERSION, short(install::BUILD)).into(),
        ),
    ];
    if let Some(build) = &r.daemon_build {
        all.push(("Daemon".into(), short(build)));
    }
    if !r.limits.left_out.is_empty() {
        all.push(("Not shown".into(), kinds(r).into()));
    }
    if let Some(problem) = problem {
        all.push(("Problem".into(), problem.to_string().into()));
        if r.tries > 0 {
            all.push(("Tries".into(), r.tries.to_string().into()));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::{Limits, NewerApp};
    use std::time::Duration;

    fn local(start: Start) -> Recovery {
        Recovery {
            place: Place::Local,
            start,
            ..Recovery::default()
        }
    }

    #[test]
    fn each_failure_has_one_action_to_take_first_and_the_facts_in_its_details() {
        let path = Path::new("/run/watch/daemon.sock");
        let none = Problem::NoSocket { path: path.into() };
        let old = Problem::AppTooOld {
            why: "missing variant".into(),
        };
        let why = || "the clacks are down".to_string();
        let parade = || {
            Some(NewerApp {
                path: "/home/vimes/.local/bin/temet-work-app".into(),
                build: "parade".into(),
            })
        };
        let failed = Recovery {
            failure: Some(why()),
            ..local(Start::Ready)
        };
        for (name, problem, recovery, title, first) in [
            (
                "stopped",
                &none,
                local(Start::Ready),
                "The daemon is not running",
                Action::Start,
            ),
            (
                "starting",
                &none,
                local(Start::Starting),
                "Starting the daemon",
                Action::Start,
            ),
            (
                "no service to start",
                &none,
                local(Start::Unavailable),
                "The daemon is not running",
                Action::Setup,
            ),
            (
                "a socket of the person's",
                &none,
                Recovery::default(),
                "The daemon is not running",
                Action::Retry,
            ),
            (
                "failed start",
                &none,
                failed.clone(),
                "The daemon did not start",
                Action::Setup,
            ),
            (
                "failed start with the setup open",
                &none,
                Recovery {
                    setup: Some(Default::default()),
                    ..failed
                },
                "The daemon did not start",
                Action::Start,
            ),
            (
                "not allowed",
                &Problem::NotAllowed { why: why() },
                local(Start::Unavailable),
                "The daemon’s socket can’t be opened",
                Action::Retry,
            ),
            (
                "refused",
                &Problem::Refused { why: why() },
                local(Start::Unavailable),
                "The daemon refused this window",
                Action::Retry,
            ),
            (
                "silent",
                &Problem::NoAnswer {
                    within: Duration::from_secs(60),
                },
                local(Start::Unavailable),
                "The daemon does not answer",
                Action::Retry,
            ),
            (
                "closed",
                &Problem::Unreadable { why: why() },
                local(Start::Unavailable),
                "The connection to the daemon was lost",
                Action::Retry,
            ),
            (
                "old daemon",
                &Problem::DaemonTooOld,
                local(Start::Unavailable),
                "The daemon is too old for this app",
                Action::Retry,
            ),
            (
                "old app",
                &old,
                local(Start::Unavailable),
                "This app is too old for the daemon",
                Action::Retry,
            ),
            (
                "old app with a new one installed",
                &old,
                Recovery {
                    newer_app: parade(),
                    ..local(Start::Unavailable)
                },
                "This app is too old for the daemon",
                Action::OpenApp,
            ),
            (
                "the same, in a window an agent opened",
                &old,
                Recovery {
                    newer_app: parade(),
                    ..Recovery::default()
                },
                "This app is too old for the daemon",
                Action::Retry,
            ),
        ] {
            let n = notice(false, Some(problem), path, &recovery).expect(name);
            assert_eq!(n.title.as_ref(), title, "{name}");
            let primary: Vec<_> = n.actions.iter().filter(|a| a.primary).collect();
            assert_eq!(primary.len(), 1, "{name}");
            assert_eq!(n.actions[0], *primary[0], "{name}");
            assert_eq!(primary[0].action, first, "{name}");
            assert!(!n.lines.is_empty(), "{name}");
            let detail = |label: &str| {
                let found = n.details.iter().find(|(l, _)| l.as_ref() == label);
                found.map(|(_, value)| value.to_string())
            };
            assert_eq!(detail("Socket"), Some(path.display().to_string()), "{name}");
            assert_eq!(detail("Problem"), Some(problem.to_string()), "{name}");

            let repairs = [Action::Start, Action::Setup, Action::OpenApp];
            let matched = Recovery {
                daemon_build: Some("parade".into()),
                ..recovery.clone()
            };
            let said = |r: &Recovery| {
                notice(false, Some(problem), path, r).expect(name).lines[0].to_string()
            };
            if first == Action::OpenApp {
                assert_eq!(
                    said(&recovery),
                    "A different version of this app is installed."
                );
                assert_eq!(said(&matched), "The installed app matches the daemon.");
            }
            if recovery.place != Place::Local {
                assert!(
                    n.actions.iter().all(|a| !repairs.contains(&a.action)),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn a_whole_board_has_no_notice_and_a_stale_one_gets_it_after_a_few_tries() {
        let path = Path::new("/run/watch/daemon.sock");
        let lost = Problem::Unreadable { why: "eof".into() };
        let tried = |tries| Recovery {
            tries,
            ..local(Start::Unavailable)
        };
        assert_eq!(notice(true, None, path, &local(Start::Unavailable)), None);
        assert_eq!(
            notice(true, Some(&lost), path, &tried(QUIET_TRIES - 1)),
            None
        );
        let stale = notice(true, Some(&lost), path, &tried(QUIET_TRIES)).expect("a notice");
        assert_eq!(stale.intent, Intent::Warning);
        assert_eq!(
            stale.lines.last().map(|l| l.as_ref()),
            Some("The board below is the last one received.")
        );

        let mut partial = local(Start::Unavailable);
        partial.limits = Limits {
            left_out: ["semaphore".to_string()].into(),
            ..Limits::default()
        };
        let n = notice(true, None, path, &partial).expect("a notice");
        assert_eq!(n.title.as_ref(), "The daemon is newer than this app");
        assert_eq!(n.lines[0].as_ref(), "Not shown here: semaphore.");
        partial.newer_app = Some(NewerApp {
            path: "/home/vimes/.local/bin/temet-work-app".into(),
            build: "0123456789abcdef-dirty".into(),
        });
        let n = notice(true, None, path, &partial).expect("a notice");
        assert_eq!(n.actions[0].action, Action::OpenApp);
        assert_eq!(newer_build(Some(&n), &partial), None, "offered once");
        partial.limits = Limits::default();
        let newer = newer_build(None, &partial).expect("a notice");
        assert_eq!(newer.actions[0].action, Action::OpenApp);
        assert_eq!(newer.details[0].1.as_ref(), "0123456789ab-dirty");
    }
}
