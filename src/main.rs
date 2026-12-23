//! `temet-work`, the command line: sends one command to the daemon and prints
//! its reply. `temet-work help` lists the commands. `temet-work` alone opens the
//! desktop app, where there is a desktop to open it on ([`window`]).

use std::process::ExitCode;

use temet_work::cli;
use temet_work::socket::{self, Reply};

mod schedule_exec;

fn database(args: &[String]) -> ExitCode {
    if matches!(args, [arg] if matches!(arg.as_str(), "help" | "-h" | "--help")) {
        return output(cli::USAGE);
    }
    #[cfg(feature = "store-postgres")]
    match temet_work::database::command(args) {
        Ok(message) => output(&message),
        Err(why) => {
            eprintln!("{why}");
            ExitCode::from(if why.starts_with("usage:") { 2 } else { 1 })
        }
    }
    #[cfg(not(feature = "store-postgres"))]
    {
        eprintln!("this build has no database support. Install a build with store-postgres.");
        ExitCode::from(2)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "schedule-exec") {
        return match schedule_exec::execute(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("schedule-exec: {e}");
                ExitCode::FAILURE
            }
        };
    }
    if cli::refuses_json(&args) {
        eprintln!("{}", cli::json_refused());
        return ExitCode::from(2);
    }
    match args.first().map(String::as_str) {
        None => return window(),
        Some("help" | "-h" | "--help") => return output(cli::USAGE),
        Some("mcp") => return mcp(&args[1..]),
        Some("relay") => return relay(&args[1..]),
        Some("token") => return token(&args[1..]),
        Some("trust-folder") => return trust_folder(&args[1..]),
        Some("signed-in") => return signed_in(&args[1..]),
        Some("corpus-folder") => return corpus_folder(&args[1..]),
        Some("database") => return database(&args[1..]),
        Some("check") => return check(&args[1..]),
        Some("health") => return health(&args[1..]),
        Some("daemon-failed") => return daemon_failed(&args[1..]),
        Some("web-token") => return web_token(&args[1..]),
        Some(which @ ("add" | "new")) => return onboard(which, &args[1..]),
        Some("project") if args.get(1).is_some_and(|a| a == "add") => {
            return onboard("add", &args[2..]);
        }
        Some("step-session") if args.len() == 2 => {
            return match temet_work::step_session(&args[1]) {
                Ok(json) => output(&json),
                Err(why) => {
                    eprintln!("{why}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("project-read") if args.len() == 2 => {
            return match temet_work::project_read(&args[1]) {
                Ok(json) => output(&json),
                Err(why) => {
                    eprintln!("{why}");
                    ExitCode::FAILURE
                }
            };
        }
        Some("agent-usage") => return agent_usage(&args[1..]),
        Some("statusline") => return statusline(&args[1..]),
        Some("hook") => return hook(&args[1..]),
        Some("readiness") if args.len() == 2 => {
            match temet_work::readiness(&args[1]) {
                Ok(()) => println!("ready"),
                Err(why) => println!("wait {why}"),
            }
            return ExitCode::SUCCESS;
        }
        Some("discard-session") if args.len() == 2 => {
            return if temet_work::discard_session(&args[1]).is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
        Some("has-session") => return has_session(&args[1..]),
        Some("ext") => return ext(&args[1..]),
        Some("replay") => return replay(&args[1..]),
        Some("brief") => return brief(&args[1..]),
        Some("--version") => {
            return output(&format!(
                "temet-work {} ({})",
                env!("CARGO_PKG_VERSION"),
                temet_work::BUILD
            ));
        }
        Some("parts") => {
            let parts = temet_work::parts();
            let ids: Vec<String> = parts
                .iter()
                .map(|p| {
                    let services: Vec<String> = p
                        .choices()
                        .into_iter()
                        .next()
                        .map(|c| c.allowed)
                        .unwrap_or_default();
                    if services.is_empty() {
                        p.id().to_string()
                    } else {
                        format!("{} ({})", p.id(), services.join(", "))
                    }
                })
                .collect();
            let ids = if ids.is_empty() {
                "none".to_string()
            } else {
                ids.join(", ")
            };
            return output(&format!(
                "temet-work {} (parts: {ids})",
                env!("CARGO_PKG_VERSION")
            ));
        }
        _ => {}
    }
    let by = std::env::var(cli::AGENT_VAR).ok().filter(|s| !s.is_empty());
    let read = |p: &std::path::Path| {
        if p == std::path::Path::new("-") {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
                .map_err(|e| format!("standard input: {e}"))?;
            return Ok(text);
        }
        std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
    };
    let labels = match temet_work::labels::Ask::parse(&args).transpose() {
        Ok(ask) => ask,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let request = match labels.as_ref().map_or_else(
        || cli::request(&args, by.clone(), read),
        |ask| {
            Ok(temet_work_core::Request::new(
                by.clone().map(temet_work_core::ids::AgentId::new),
                ask.read(),
            ))
        },
    ) {
        Ok(r) => temet_work_core::Request {
            secret: secret(),
            ..r
        },
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let shell = temet_work::token::Shell::here(
        request.by.is_some()
            || matches!(&request.command, temet_work_core::Command::RunNote { .. }),
    );
    let (person, unread) = match temet_work::token::person_for_client(&shell, || {
        let path = temet_work::token::person_path();
        temet_work::token::read_as(&path, temet_work::token::Kind::Person)
    }) {
        Ok(person) => (person, None),
        Err(why) => (None, Some(why)),
    };
    let request = temet_work_core::Request { person, ..request };
    let transport = match socket::from_env() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut send = |r: &temet_work_core::Request| socket::send_request(transport.as_ref(), r);
    let reply = match &labels {
        Some(ask) => ask.run(&request, &mut send, &mut temet_work::labels::pause),
        None => send(&request),
    };
    match reply {
        Ok(Reply::Done { text } | Reply::Applied { text, .. }) => output(text.trim_end()),
        Ok(Reply::Refused { why, conflict }) => {
            eprintln!("refused: {}", socket::refusal_text(&why, conflict.as_ref()));
            if let Some(unread) = unread {
                eprintln!("no person token was sent: {unread}");
            }
            ExitCode::from(1)
        }
        Ok(Reply::StepSession { rows }) => output(&temet_work_core::transcript::display(&rows)),
        Ok(Reply::Workflow { workflows })
            if matches!(
                request.command,
                temet_work_core::Command::PreviewWorkflow { .. }
                    | temet_work_core::Command::ApplyWorkflow { .. }
            ) =>
        {
            output(&cli::workflow_text(&workflows))
        }
        Ok(Reply::View { view }) => match serde_json::to_string_pretty(&view) {
            Ok(json) => output(&json),
            Err(e) => {
                eprintln!("the view cannot be written as JSON: {e}");
                ExitCode::from(2)
            }
        },
        Ok(
            reply @ (Reply::Repo { .. }
            | Reply::Pull { .. }
            | Reply::Write { .. }
            | Reply::Workflow { .. }
            | Reply::Steps { .. }
            | Reply::Runs { .. }
            | Reply::Notes { .. }
            | Reply::Records { .. }
            | Reply::Text { .. }
            | Reply::Leases { .. }
            | Reply::Heard { .. }
            | Reply::Version { .. }
            | Reply::RepositoryChange { .. }
            | Reply::Progress { .. }
            | Reply::Changed { .. }
            | Reply::Health { .. }),
        ) => match serde_json::to_string(&reply) {
            Ok(json) => output(&json),
            Err(e) => {
                eprintln!("the reply cannot be written as JSON: {e}");
                ExitCode::from(2)
            }
        },
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

/// `temet-work health [--wait SECONDS]`: how often this machine's daemon started lately
/// and whether the daemon answers, waiting up to SECONDS for it; exits 1 when it restarts
/// over its budget or does not answer.
fn health(args: &[String]) -> ExitCode {
    let wait_s = match args {
        [] => 0,
        [flag, s] if flag == "--wait" && s.parse::<u64>().is_ok() => s.parse().unwrap_or(0),
        _ => {
            eprintln!("usage: temet-work health [--wait SECONDS]");
            return ExitCode::from(2);
        }
    };
    let transport = match socket::from_env() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(wait_s);
    let ask = |command| {
        let request = temet_work_core::Request::new(None, command);
        loop {
            match socket::send_request(transport.as_ref(), &request) {
                Err(_) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
                answered => return answered,
            }
        }
    };
    let answered = match ask(temet_work_core::Command::Health) {
        Ok(Reply::Health {
            readings,
            problems,
            work,
        }) => Ok(Some((readings, problems, work))),
        Ok(Reply::Refused { .. }) | Ok(_) => match ask(temet_work_core::Command::Status) {
            Ok(Reply::Refused { why, .. }) => Err(format!("it refused: {why}")),
            Ok(_) => Ok(None),
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    };
    let records = temet_work::starts::default_path();
    let restarts = temet_work::starts::read(&records, temet_work::daemon::now_ms());
    let mut lines = Vec::new();
    let mut over = false;
    match &answered {
        Ok(None) => {
            lines.push("ok    temet-workd answers; its build has no health readings".to_string())
        }
        Ok(Some((readings, problems, work))) => {
            lines.push("ok    temet-workd answers".to_string());
            over |= readings.iter().any(|r| r.over);
            lines.push(
                temet_work_core::health::text(readings)
                    .trim_end()
                    .to_string(),
            );
            for (id, item) in work {
                lines.extend(item.lines(id, temet_work::daemon::now_ms()));
            }
            for (key, line) in problems.iter().filter(|(k, _)| {
                k.starts_with(temet_work_core::health::CLIENT_KEY)
                    || k.starts_with(temet_work_core::health::KEY)
            }) {
                over = true;
                lines.push(format!("FAIL  problem {key}: {line}"));
            }
        }
        Err(why) => {
            over = true;
            lines.push(format!("FAIL  temet-workd does not answer: {why}"));
        }
    }
    if let Some(restarts) = restarts {
        over |= restarts.over();
        let mark = if restarts.over() { "FAIL" } else { "ok  " };
        lines.push(format!(
            "{mark}  {} ({})",
            restarts.text(),
            records.display()
        ));
    }
    let code = output(&lines.join("\n"));
    if over { ExitCode::from(1) } else { code }
}

/// `temet-work daemon-failed [--config FILE]`: tells each project's notify webhook that
/// systemd stopped the daemon, with its start records; run by `temet-workd-failed.service`.
fn daemon_failed(args: &[String]) -> ExitCode {
    let path = match args {
        [] => temet_work::config::default_config(),
        [flag, file] if flag == "--config" => std::path::PathBuf::from(file),
        _ => {
            eprintln!("usage: temet-work daemon-failed [--config FILE]");
            return ExitCode::from(2);
        }
    };
    let host = std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "this machine".into());
    let records = temet_work::starts::default_path();
    let restarts = temet_work::starts::read(&records, temet_work::daemon::now_ms());
    let text = temet_work::starts::stopped_text(&host, restarts.as_ref());
    eprintln!("{text}");
    #[cfg(feature = "notify-webhook")]
    {
        let told = std::fs::read_to_string(&path)
            .map_err(|e| format!("{}: {e}", path.display()))
            .and_then(|config| temet_work::starts::tell(&config, &text));
        match told {
            Ok(n) => output(&format!(
                "told {n} notify address{}",
                if n == 1 { "" } else { "es" }
            )),
            Err(why) => {
                eprintln!("could not tell the notify webhooks: {why}");
                ExitCode::from(1)
            }
        }
    }
    #[cfg(not(feature = "notify-webhook"))]
    {
        let _ = path;
        eprintln!("this build has no notify webhooks to tell");
        ExitCode::from(1)
    }
}

/// `temet-work web-token [--new]`: makes the status page's token file and
/// prints its path, never the token.
fn web_token(args: &[String]) -> ExitCode {
    let new = match args {
        [] => false,
        [flag] if flag == "--new" => true,
        _ => {
            eprintln!("usage: temet-work web-token [--new]");
            return ExitCode::from(2);
        }
    };
    let path = temet_work::web::token_path();
    match temet_work::web::make_token(&path, new) {
        Ok(()) => output(&path.display().to_string()),
        Err(e) => {
            eprintln!("refused: {e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work ext install [--config FILE] [--secret NAME=REF]... PATH`: a person's, at a
/// terminal, since it grants what the extension asks for (`temet_work::ext::install`).
#[cfg(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
))]
fn ext_install(args: &[String]) -> ExitCode {
    let wanted = match temet_work::ext::install::wanted(args) {
        Ok(wanted) => wanted,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::from(2);
        }
    };
    let shell = temet_work::token::Shell::here(false);
    if shell.agent || shell.person.as_deref() == Some("") || !shell.terminal {
        eprintln!(
            "refused: ext install asks a person what an extension may have; run it at a terminal"
        );
        return ExitCode::FAILURE;
    }
    let mut ask = |question: &str| {
        use std::io::Write;
        print!("{question}: ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(_) => Ok(line.trim().to_string()),
            Err(e) => Err(format!("standard input: {e}")),
        }
    };
    match temet_work::ext::install::install(wanted, &mut |text| println!("{text}"), &mut ask) {
        Ok(text) => output(&text),
        Err(why) => {
            eprintln!("refused: {why}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(
    feature = "harness-bridge",
    feature = "runner-bridge",
    feature = "tracker-bridge"
)))]
fn ext_install(_: &[String]) -> ExitCode {
    eprintln!("this build has no ext install: it was built without a bridge for any family");
    ExitCode::from(2)
}

/// `temet-work ext test [--project NAME] [--writable KEY] [--secret REF]
/// PROGRAM [ARG...]`: runs the contract checks of the program's family through
/// the bridge, with no daemon (`temet_work::ext::test`).
fn ext(args: &[String]) -> ExitCode {
    if args.first().is_some_and(|a| a == "install") {
        return ext_install(&args[1..]);
    }
    let Some(("test", command)) = args.split_first().map(|(a, rest)| (a.as_str(), rest)) else {
        eprintln!("{}", temet_work::ext::USAGE);
        return ExitCode::from(2);
    };
    if let Some(why) = temet_work::ext::wrong_command_line(command) {
        eprintln!("{why}");
        return ExitCode::from(2);
    }
    match temet_work::ext::test(command) {
        Ok(line) => output(&line),
        Err(line) => {
            eprintln!("{line}");
            ExitCode::FAILURE
        }
    }
}

/// Checks the selected machine file and local readiness without starting agents.
fn check(args: &[String]) -> ExitCode {
    let path = match args {
        [] => temet_work::config::default_config(),
        [flag, file] if flag == "--config" => std::path::PathBuf::from(file),
        _ => {
            eprintln!("usage: temet-work check [--config FILE]");
            return ExitCode::from(2);
        }
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    let configured = temet_work::config::Config::parse(&text)
        .map(|c| c.extensions)
        .unwrap_or_default();
    let started = temet_work::ext::start_from(&configured, &path).and_then(|extensions| {
        let extensions = extensions.read_only();
        let parts = temet_work::parts_with_extensions(None, &extensions)?;
        Ok((extensions, parts))
    });
    let (extensions, parts, error) = match started {
        Ok((e, p)) => (e, p, None),
        Err(why) => (
            temet_work::ext::Extensions::none(),
            temet_work::parts(),
            Some(why),
        ),
    };
    let catalog = temet_work_core::host::catalog(&parts);
    let world = temet_work_core::World {
        small_models: temet_work_core::host::small_models(&parts, &catalog),
        catalog,
        worktrees: Some(temet_work::config::default_worktrees()),
        ..temet_work_core::World::default()
    };
    let local = temet_work::check::Local { extensions };
    let report = temet_work::check::check(
        &path,
        &text,
        &world,
        &local,
        &|brief| temet_work::agent_program_with(&local.extensions, brief),
        error,
    );
    print!("{}: {}", path.display(), report.text);
    ExitCode::from(report.exit_code())
}

/// `temet-work add <folder or repository>` and `temet-work new <repository>`:
/// a project's two files from what the repository says and what a person
/// answers, at a terminal or as flags (`temet_work::onboard`).
fn onboard(which: &str, args: &[String]) -> ExitCode {
    use std::io::IsTerminal;
    let mut path = temet_work::config::default_config();
    let mut own_file = false;
    let mut asks = false;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--ask" {
            asks = true;
        } else if arg == "--config" {
            match it.next() {
                Some(file) => {
                    path = std::path::PathBuf::from(file);
                    own_file = true;
                }
                None => {
                    eprintln!("--config needs a file");
                    return ExitCode::from(2);
                }
            }
        } else {
            rest.push(arg.clone());
        }
    }
    let (answers, print) = match temet_work::onboard::answers(&rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!(
                "{e}
usage: temet-work {which} [folder or repository] [--flag value]... [--ask] [--print]"
            );
            return ExitCode::from(2);
        }
    };
    if asks && !std::io::stdin().is_terminal() {
        eprintln!("--ask asks at a terminal, and there is none: give the answers as flags");
        return ExitCode::from(2);
    }
    if which == "add" && !print && !own_file && !asks {
        let command = temet_work_core::Command::AddProject {
            answers: answers.clone(),
            print,
        };
        if let Some(done) = through_the_daemon(command) {
            return done;
        }
    }
    let machine = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    let mut terminal = temet_work::onboard::Terminal;
    let ask: Option<&mut dyn temet_work::onboard::Ask> = asks.then_some(&mut terminal);
    let host = temet_work::onboard::Cli;
    let done = if which == "add" {
        temet_work::onboard::add(answers, &path, &machine, &host, ask, print)
    } else {
        temet_work::onboard::new(answers, &path, &machine, &host, ask, print)
    };
    match done {
        Ok(added) => output(&temet_work::onboard::printed(&added, print)),
        Err(e) => {
            eprintln!("refused: {e}");
            ExitCode::from(1)
        }
    }
}

/// Sends `command` as the person to the daemon and says how it ends; none when no daemon
/// answers, so the caller does what it does without one.
fn through_the_daemon(command: temet_work_core::Command) -> Option<ExitCode> {
    let transport = socket::from_env().ok()?;
    let shell = temet_work::token::Shell::here(false);
    let person = temet_work::token::person_for_client(&shell, || {
        let path = temet_work::token::person_path();
        temet_work::token::read_as(&path, temet_work::token::Kind::Person)
    })
    .ok()
    .flatten();
    let request = temet_work_core::Request {
        person,
        ..temet_work_core::Request::new(None, command)
    };
    match socket::send_request(transport.as_ref(), &request) {
        Ok(Reply::Done { text }) => Some(output(text.trim_end())),
        Ok(Reply::Refused { why, .. }) => {
            eprintln!("refused: {why}");
            Some(ExitCode::from(1))
        }
        Ok(_) | Err(_) => None,
    }
}

/// Writes a command's output and a newline to standard output, and says how the
/// command ends. A reader that stopped reading, as `head` does, has what it
/// wanted, so a broken pipe is a quiet success.
fn output(text: &str) -> ExitCode {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    match writeln!(out, "{text}").and_then(|()| out.flush()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            eprintln!("standard output: {e}");
            ExitCode::from(2)
        }
        _ => ExitCode::SUCCESS,
    }
}

/// The desktop app's program, installed beside this one.
const APP: &str = "temet-work-app";

/// The variable that names the app's program instead: for a build kept elsewhere, and
/// for a test that must not open a window.
const APP_VAR: &str = "TEMET_WORK_APP";

/// `temet-work` alone: opens the desktop app in a process group of its own, and lists
/// the commands instead for an agent (`TEMET_WORK_AGENT`), a session with no display
/// or over SSH on macOS, or a machine without the app.
fn window() -> ExitCode {
    let set = |var: &str| std::env::var_os(var).is_some_and(|v| !v.is_empty());
    let desktop = if cfg!(target_os = "macos") {
        !set("SSH_CONNECTION")
    } else {
        set("WAYLAND_DISPLAY") || set("DISPLAY")
    };
    if set(cli::AGENT_VAR) || !desktop {
        return output(cli::USAGE);
    }
    let program = std::env::var_os(APP_VAR)
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|dir| dir.join(APP)))
                .filter(|p| p.is_file())
        })
        .unwrap_or_else(|| APP.into());
    let opened = std::os::unix::process::CommandExt::process_group(
        std::process::Command::new(&program)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
        0,
    )
    .spawn();
    match opened {
        Ok(_) => output("opening the temet-work window; temet-work help lists the commands"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => output(cli::USAGE),
        Err(e) => {
            eprintln!(
                "cannot open the temet-work window, {}: {e}",
                program.display()
            );
            ExitCode::FAILURE
        }
    }
}

/// The secret this process was started with, when the daemon started it as an agent.
fn secret() -> Option<String> {
    std::env::var(cli::SECRET_VAR)
        .ok()
        .filter(|s| !s.is_empty())
}

/// `temet-work relay` (hidden): the far end of an SSH transport. Copies one
/// request line from standard input to this machine's daemon and the reply line
/// back to standard output, when the caller names the running daemon's build.
fn relay(args: &[String]) -> ExitCode {
    let (mut path, mut caller) = (None, socket::Caller::default());
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match (flag.as_str(), args.next()) {
            ("--socket", Some(value)) => path = Some(std::path::PathBuf::from(value)),
            ("--build", Some(value)) => caller.build = Some(value),
            ("--host", Some(value)) => caller.host = Some(value),
            _ => {
                eprintln!("temet-work relay [--build BUILD] [--host HOST] [--socket PATH]");
                return ExitCode::from(2);
            }
        }
    }
    let path = path.unwrap_or_else(socket::path);
    let (input, out) = (std::io::stdin().lock(), std::io::stdout().lock());
    match socket::relay(&path, caller, input, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            let no_daemon = e.starts_with("no temet-work daemon answers");
            ExitCode::from(if no_daemon {
                socket::RELAY_NO_DAEMON as u8
            } else {
                1
            })
        }
    }
}

/// Makes the TCP token, person token or TLS certificate and key.
/// Replaces existing files only with `--new`.
fn token(args: &[String]) -> ExitCode {
    let (mut person, mut tls, mut new) = (false, false, false);
    for flag in args {
        match flag.as_str() {
            "--person" if !person && !tls => person = true,
            "--tls" if !tls && !person => tls = true,
            "--new" if !new => new = true,
            _ => {
                eprintln!("usage: temet-work token [--person | --tls] [--new]");
                return ExitCode::from(2);
            }
        }
    }
    let made = if tls {
        temet_work::tls::make(&temet_work::token::path(), new)
    } else if person {
        temet_work::token::make_person(&temet_work::token::person_path(), new)
    } else {
        temet_work::token::make(&temet_work::token::path(), new)
    };
    match made {
        Ok(said) => output(&said),
        Err(e) => {
            eprintln!("refused: {e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work trust-folder RUNTIME PATH` (hidden): marks PATH trusted for the runtime
/// in its user files on this machine. Exits 0 when the folder is trusted or already
/// was, else 1 with the reason on one line of standard error.
fn trust_folder(args: &[String]) -> ExitCode {
    let [runtime, path] = args else {
        eprintln!("temet-work trust-folder RUNTIME PATH");
        return ExitCode::from(2);
    };
    match temet_work::trust_folder(runtime, std::path::Path::new(path)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work corpus-folder RUNTIME DEST` (hidden): builds the config folder DEST for
/// a session that runs a corpus variant and checks that it is signed in. Exits 0 when
/// it is, else 1 with the reason on one line of standard error.
fn corpus_folder(args: &[String]) -> ExitCode {
    let [runtime, dest] = args else {
        eprintln!("temet-work corpus-folder RUNTIME DEST");
        return ExitCode::from(2);
    };
    match temet_work::build_variant(runtime, std::path::Path::new(dest)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work signed-in RUNTIME` (hidden): prints whether the account whose config
/// folder the runtime's variable names here is signed in, as `{"signed_in":true}` or
/// `{"signed_in":false,"why":"..."}`. Exits 0 when it could ask, else 1 with why.
fn signed_in(args: &[String]) -> ExitCode {
    let [runtime] = args else {
        eprintln!("temet-work signed-in RUNTIME");
        return ExitCode::from(2);
    };
    match temet_work::signed_in(runtime).and_then(|s| {
        serde_json::to_string(&s).map_err(|e| format!("cannot print the answer: {e}"))
    }) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work has-session RUNTIME FOLDER ID [--too-large TOKENS]` (hidden): exits 0 when the
/// runtime can resume its session `ID` in `FOLDER` on this machine, and 1 with the reason on
/// standard error when not.
fn has_session(args: &[String]) -> ExitCode {
    let (named, too_large) = match args {
        [named @ .., flag, tokens] if flag == "--too-large" => (named, tokens.parse().ok()),
        named => (named, None),
    };
    let ([runtime, folder, id], true) = (named, args.len() == 3 || too_large.is_some()) else {
        eprintln!("temet-work has-session RUNTIME FOLDER ID [--too-large TOKENS]");
        return ExitCode::from(2);
    };
    match temet_work::has_session(runtime, std::path::Path::new(folder), id, too_large) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work agent-usage RUNTIME [--folder PATH] [--started MS] [--task-sha256 HEX]
/// [--launch-sha256 HEX] [--session-id ID]` (hidden): prints an agent's latest reading as one
/// line of JSON, or nothing. Exits 2 on bad arguments, 1 for a runtime this build lacks.
fn agent_usage(args: &[String]) -> ExitCode {
    const USAGE: &str = "temet-work agent-usage RUNTIME [--folder PATH] [--started MS] \
                         [--task-sha256 HEX] [--launch-sha256 HEX] [--session-id ID] [--opened] \
                         [--since MS]";
    let Some((runtime, mut rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut session = temet_work::AgentSession::default();
    let mut opened = false;
    let mut since = 0;
    while !rest.is_empty() {
        if rest[0] == "--opened" {
            opened = true;
            rest = &rest[1..];
            continue;
        }
        let [flag, value, more @ ..] = rest else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        };
        match flag.as_str() {
            "--folder" => session.folder = Some(value.into()),
            "--since" => match value.parse() {
                Ok(ms) => since = ms,
                Err(_) => {
                    eprintln!("--since takes milliseconds since 1970");
                    return ExitCode::from(2);
                }
            },
            "--started" => match value.parse() {
                Ok(ms) => session.started_ms = Some(ms),
                Err(_) => {
                    eprintln!("--started takes milliseconds since 1970, not {value}");
                    return ExitCode::from(2);
                }
            },
            "--task-sha256" => session.task_sha256 = Some(value.clone()),
            "--launch-sha256" => session.launch_sha256 = Some(value.clone()),
            "--session-id" => session.session_id = Some(value.clone()),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
        rest = more;
    }
    if !rest.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }
    match temet_work::agent_usage(runtime, &session, opened.then_some(since)) {
        Ok(Some(line)) => output(&line),
        Ok(None) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work statusline RUNTIME` (hidden): the status line command each agent of the
/// runtime starts with. It keeps what it reads later from standard input, then runs the
/// person's own status line command, if any, with the same input.
fn statusline(args: &[String]) -> ExitCode {
    use std::io::{Read, Write};
    let [runtime] = args else {
        eprintln!("temet-work statusline RUNTIME");
        return ExitCode::from(2);
    };
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_err() {
        return ExitCode::from(1);
    }
    match temet_work::status_line(runtime, &input) {
        Ok(line) => {
            let _ = std::io::stdout().write_all(&line.output);
            ExitCode::from(u8::try_from(line.code).unwrap_or(1))
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work hook RUNTIME` (hidden): the hook command each agent of an issue's team starts
/// with. It prints the messages told to the agent, as its runtime wants them, and exits 0
/// whatever happens, so the agent's work goes on.
fn hook(args: &[String]) -> ExitCode {
    use std::io::Read;
    if let [runtime, mode] = args
        && mode == "pre-tool"
    {
        let mut input = Vec::new();
        let _ = std::io::stdin().take(1 << 22).read_to_end(&mut input);
        let rules = std::env::var_os("TEMET_WORK_RULES")
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        let result = temet_work::pre_tool(runtime, &input, &rules, &mut std::io::stdout(), || {
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            std::thread::spawn(move || {
                let report = socket::from_env().ok().is_some_and(|transport| {
                    temet_work::report_refusal(
                        transport.as_ref(),
                        std::env::var(cli::AGENT_VAR).ok(),
                        secret(),
                    )
                });
                let _ = tx.send(report);
            });
            rx.recv_timeout(std::time::Duration::from_secs(2))
                .unwrap_or(false)
        });
        if let Err(why) = result {
            eprintln!("temet-work hook: {why}");
        }
        return ExitCode::SUCCESS;
    }
    let [runtime] = args else {
        eprintln!("temet-work hook RUNTIME");
        return ExitCode::SUCCESS;
    };
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_err() {
        return ExitCode::SUCCESS;
    }
    let by = std::env::var(cli::AGENT_VAR).ok().filter(|b| !b.is_empty());
    let transport = match socket::from_env() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("temet-work hook: {e}");
            return ExitCode::SUCCESS;
        }
    };
    if by.is_none() {
        return ExitCode::SUCCESS;
    }
    let mut out = std::io::stdout();
    if let Err(e) = temet_work::hook(
        runtime,
        &input,
        by.as_deref(),
        secret(),
        transport.as_ref(),
        &mut out,
    ) {
        eprintln!("temet-work hook: {e}");
    }
    ExitCode::SUCCESS
}

/// Serves MCP on standard input and output until the client closes it.
fn mcp(args: &[String]) -> ExitCode {
    use std::io::{BufRead, Write};
    let level = match args {
        [] => temet_work::mcp::Level::Read,
        [flag, level] if flag == "--allow" && level == "read" => temet_work::mcp::Level::Read,
        [flag, level] if flag == "--allow" && level == "act" => temet_work::mcp::Level::Act,
        _ => {
            eprintln!("temet-work mcp [--allow read|act]");
            return ExitCode::from(2);
        }
    };
    let by = std::env::var(cli::AGENT_VAR).ok();
    let secret = secret();
    let person = temet_work::token::person_for_mcp(&temet_work::token::Shell::here(false));
    let transport = match socket::from_env() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut send = |r: &temet_work_core::Request| socket::send_request(transport.as_ref(), r);
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if let Some(answer) = temet_work::mcp::handle(
            &msg,
            level,
            by.as_deref(),
            secret.as_deref(),
            person.as_deref(),
            &mut send,
        ) && writeln!(out, "{answer}")
            .and_then(|()| out.flush())
            .is_err()
        {
            break;
        }
    }
    ExitCode::SUCCESS
}

/// `temet-work brief print|check`: what each stage of a workflow tells a session, and the
/// conflicts between the stages ([`temet_work::briefs`]).
fn brief(args: &[String]) -> ExitCode {
    struct Live(Box<dyn socket::Transport>);
    impl temet_work::briefs::Daemon for Live {
        fn ask(&self, command: temet_work_core::Command) -> Result<String, String> {
            let mut request = temet_work_core::Request {
                secret: secret(),
                ..temet_work_core::Request::new(
                    std::env::var(cli::AGENT_VAR)
                        .ok()
                        .map(temet_work_core::ids::AgentId::new),
                    command,
                )
            };
            if request.command.person_only() {
                let shell = temet_work::token::Shell::here(request.by.is_some());
                request.person = temet_work::token::person_for_client(&shell, || {
                    temet_work::token::read_as(
                        &temet_work::token::person_path(),
                        temet_work::token::Kind::Person,
                    )
                })?;
            }
            match socket::send_request(self.0.as_ref(), &request)? {
                Reply::Done { text } => Ok(text),
                Reply::Refused { why, .. } => Err(format!("refused: {why}")),
                other => Err(format!("the daemon answered {other:?}")),
            }
        }
    }
    let transport = match socket::from_env() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let root = match std::env::current_dir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("the current folder: {e}");
            return ExitCode::from(2);
        }
    };
    match temet_work::briefs::run(
        args,
        &Live(transport),
        &root,
        &temet_work::briefs::config_dir(),
        &temet_work::briefs::Temet,
    ) {
        Ok(text) => output(text.trim_end()),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}

/// `temet-work replay`: a replay of a stage on eval cases ([`temet_work::replay`]).
fn replay(args: &[String]) -> ExitCode {
    #[cfg(all(
        feature = "store-postgres",
        feature = "store-jsonl",
        feature = "runner",
        feature = "harness"
    ))]
    {
        temet_work::replay::live::main(args)
    }
    #[cfg(not(all(
        feature = "store-postgres",
        feature = "store-jsonl",
        feature = "runner",
        feature = "harness"
    )))]
    {
        let _ = args;
        eprintln!("this build has no replay: it was built without a database, runners or runtimes");
        ExitCode::from(2)
    }
}
