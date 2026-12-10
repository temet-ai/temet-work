//! `temet-work`, the command line: sends one command to the daemon and prints
//! its reply. `temet-work help` lists the commands. `temet-work` alone opens the
//! desktop app, where there is a desktop to open it on ([`window`]).

use std::process::ExitCode;

use temet_work::cli;
use temet_work::socket::{self, Reply};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The commands answered here take no `--json`; `cli::request` refuses it for
    // the rest.
    if let Some("help" | "-h" | "--help" | "mcp" | "parts" | "--version") =
        args.first().map(String::as_str)
        && args.iter().any(|a| a == cli::JSON)
    {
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
        Some("check") => return check(&args[1..]),
        Some("web-token") => return web_token(&args[1..]),
        Some(which @ ("add" | "new")) => return onboard(which, &args[1..]),
        Some("agent-usage") => return agent_usage(&args[1..]),
        Some("account-limits") => return account_limits(&args[1..]),
        Some("statusline") => return statusline(&args[1..]),
        Some("has-session") => return has_session(&args[1..]),
        Some("ext") => return ext(&args[1..]),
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
                    // A part lists the services that serve it: `harness (claude, codex)`.
                    // Its one choice is between them, by a setting that may have
                    // another name (`runtime` picks the harness).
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
    let by = std::env::var(cli::AGENT_VAR).ok();
    // `-` is standard input, so an agent can send a plan without writing a file.
    let read = |p: &std::path::Path| {
        if p == std::path::Path::new("-") {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
                .map_err(|e| format!("standard input: {e}"))?;
            return Ok(text);
        }
        std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
    };
    let request = match cli::request_in_session(
        &args,
        by,
        std::env::var("CLAUDE_CODE_SESSION_ID").ok(),
        read,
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
    // The person token, from this shell and never from another process; why
    // the file could not be read is said only when the daemon refuses.
    let shell = temet_work::token::Shell::here(request.by.is_some());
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
    match socket::send_request(transport.as_ref(), &request) {
        Ok(Reply::Done { text }) => output(text.trim_end()),
        Ok(Reply::Refused { why }) => {
            eprintln!("refused: {why}");
            if let Some(unread) = unread {
                eprintln!("no person token was sent: {unread}");
            }
            ExitCode::from(1)
        }
        Ok(Reply::View { view }) => match serde_json::to_string_pretty(&view) {
            Ok(json) => output(&json),
            Err(e) => {
                eprintln!("the view cannot be written as JSON: {e}");
                ExitCode::from(2)
            }
        },
        // No command line sends these; a reply that holds one is shown whole.
        Ok(
            reply @ (Reply::Repo { .. }
            | Reply::Write { .. }
            | Reply::Workflow { .. }
            | Reply::Steps { .. }
            | Reply::Notes { .. }
            | Reply::Records { .. }
            | Reply::Text { .. }
            | Reply::Leases { .. }),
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

/// `temet-work check [--config FILE]`: reads the machine file (this machine's
/// by default) and each project's own file, starts nothing, and prints what
/// would run; exits 1 when it names a value that is not true of this machine
/// (`temet_work::check`).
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

/// `temet-work ext test [--project NAME] [--writable KEY] [--secret REF]
/// PROGRAM [ARG...]`: runs the contract checks of the program's family through
/// the bridge, with no daemon (`temet_work::ext::test`).
fn ext(args: &[String]) -> ExitCode {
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
    // The file's extensions are started, as the daemon starts them, so their
    // ids are runtimes and runners here too; one that is refused is said as
    // the daemon would say it.
    let configured = temet_work::config::Config::parse(&text)
        .map(|c| c.extensions)
        .unwrap_or_default();
    let extensions = temet_work::ext::start(&configured);
    let parts = extensions.as_ref().map_or_else(
        |_| Ok(temet_work::parts()),
        |e| temet_work::parts_with_extensions(None, e),
    );
    let (extensions, parts) = match (extensions, parts) {
        (Ok(e), Ok(p)) => (e, p),
        (Err(why), _) | (_, Err(why)) => {
            println!("{}: Not true of this machine:\n  - {why}", path.display());
            return ExitCode::from(1);
        }
    };
    let world = temet_work_core::World {
        catalog: temet_work_core::host::catalog(&parts),
        worktrees: Some(temet_work::config::default_worktrees()),
        ..temet_work_core::World::default()
    };
    let report = temet_work::check::check(
        &text,
        &world,
        &temet_work::check::Local,
        &|brief| temet_work::agent_program_with(&extensions, brief),
        &|runtime, os| temet_work::sandbox_programs_with(&extensions, runtime, os),
    );
    print!("{}: {}", path.display(), report.text);
    if report.untrue.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `temet-work add <folder or repository>` and `temet-work new <repository>`:
/// a project's two files from what the repository says and what a person
/// answers, at a terminal or as flags (`temet_work::onboard`).
fn onboard(which: &str, args: &[String]) -> ExitCode {
    use std::io::IsTerminal;
    // `--config FILE`: another machine file than this machine's.
    let mut path = temet_work::config::default_config();
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--config" {
            match it.next() {
                Some(file) => path = std::path::PathBuf::from(file),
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
usage: temet-work {which} <folder or repository> [--flag value]... [--print]"
            );
            return ExitCode::from(2);
        }
    };
    let machine = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    let mut terminal = temet_work::onboard::Terminal;
    let ask: Option<&mut dyn temet_work::onboard::Ask> =
        std::io::stdin().is_terminal().then_some(&mut terminal);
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

/// `temet-work` alone: opens the desktop app when a person runs it at a desktop, and
/// lists the commands otherwise, as `help` does. An agent (`TEMET_WORK_AGENT`), a
/// session with no display (`WAYLAND_DISPLAY` and `DISPLAY` unset, or SSH on macOS) and
/// a machine without the app get the list. The app is `TEMET_WORK_APP`, or
/// `temet-work-app` beside this program, or on `PATH`. It runs in a process group of
/// its own, so closing the terminal leaves the window open; opening it starts the
/// daemon too, where systemd holds its socket.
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

/// `temet-work token [--person] [--new]`: makes the token a TCP client presents,
/// or with `--person` the person token (`temet_work::token`), and prints its
/// file's path, never the token. Refuses, exiting 1, to replace a file already
/// there without `--new`.
fn token(args: &[String]) -> ExitCode {
    let (mut person, mut new) = (false, false);
    for flag in args {
        match flag.as_str() {
            "--person" if !person => person = true,
            "--new" if !new => new = true,
            _ => {
                eprintln!("usage: temet-work token [--person] [--new]");
                return ExitCode::from(2);
            }
        }
    }
    let made = if person {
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

/// `temet-work trust-folder RUNTIME PATH` (hidden): marks PATH trusted for the
/// runtime in its user files on this machine, as the daemon does before an agent
/// starts in a folder on its own machine. The daemon runs it on the machine a
/// folder on another machine is on. Exits 0 when the folder is trusted or
/// already was, else 1 with the reason on one line of standard error.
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

/// `temet-work corpus-folder RUNTIME DEST` (hidden): builds the config folder DEST
/// for a session that runs a corpus variant, from the variant's pieces in
/// `TEMET_WORK_VARIANT` and the login folder in `TEMET_WORK_CORPUS_BASE`, then
/// checks that the folder is signed in. The daemon runs it on the agent's machine
/// as the first program of its start. Exits 0 when the folder is built and signed
/// in, else 1 with the reason on one line of standard error.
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

/// `temet-work signed-in RUNTIME` (hidden): asks the runtime whether the account
/// whose config folder its variable names here (`CLAUDE_CONFIG_DIR`,
/// `CODEX_HOME`) is signed in, and prints the answer as one line of JSON,
/// `{"signed_in":true}` or `{"signed_in":false,"why":"..."}`. Exits 0 when it
/// could ask, else 1 with why on standard error. The daemon runs it on an
/// account's machine every ten minutes and lists an account that is not
/// signed in under Problems.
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

/// `temet-work has-session RUNTIME FOLDER ID` (hidden): exits 0 when the
/// runtime can resume its session `ID` in `FOLDER` on this machine, and 1 with
/// the reason on standard error when not. The daemon runs it on an agent's
/// machine before it resumes a lost agent's session there.
fn has_session(args: &[String]) -> ExitCode {
    let [runtime, folder, id] = args else {
        eprintln!("temet-work has-session RUNTIME FOLDER ID");
        return ExitCode::from(2);
    };
    match temet_work::has_session(runtime, std::path::Path::new(folder), id) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work agent-usage RUNTIME [--folder PATH] [--started MS]
/// [--task-sha256 HEX] [--session-id ID]` (hidden): prints the latest reading of
/// an agent's session from the runtime's own files on this machine, as one line
/// of JSON, or nothing when they say nothing about it, and exits 0. The daemon
/// runs it on each live agent's machine once a minute. Exits 2 on arguments it
/// cannot read, and 1 with the reason on one line of standard error for a
/// runtime this build lacks.
fn agent_usage(args: &[String]) -> ExitCode {
    const USAGE: &str = "temet-work agent-usage RUNTIME [--folder PATH] [--started MS] \
                         [--task-sha256 HEX] [--session-id ID]";
    let Some((runtime, mut rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut session = temet_work::AgentSession::default();
    while let [flag, value, more @ ..] = rest {
        match flag.as_str() {
            "--folder" => session.folder = Some(value.into()),
            "--started" => match value.parse() {
                Ok(ms) => session.started_ms = Some(ms),
                Err(_) => {
                    eprintln!("--started takes milliseconds since 1970, not {value}");
                    return ExitCode::from(2);
                }
            },
            "--task-sha256" => session.task_sha256 = Some(value.clone()),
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
    match temet_work::agent_usage(runtime, &session) {
        Ok(Some(line)) => output(&line),
        Ok(None) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work account-limits RUNTIME` (hidden): prints the usage windows the
/// runtime last reported for the account signed in on this machine, one JSON
/// line each, and exits 0; nothing when it reported none. The daemon runs it
/// on each account's machine once a minute while an agent of the account runs.
/// Exits 2 on arguments it cannot read, and 1 with the reason on one line of
/// standard error when the read fails.
fn account_limits(args: &[String]) -> ExitCode {
    let [runtime] = args else {
        eprintln!("temet-work account-limits RUNTIME");
        return ExitCode::from(2);
    };
    match temet_work::account_limits(runtime) {
        Ok(lines) if lines.is_empty() => ExitCode::SUCCESS,
        Ok(lines) => output(&lines.join("\n")),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(1)
        }
    }
}

/// `temet-work statusline RUNTIME` (hidden): the status line command each agent
/// of the runtime starts with. It reads the runtime's input on standard input,
/// keeps the usage windows in it, runs the person's own status line command
/// with the same input, and writes that command's output and exits with its
/// code; with no command of the person's, it writes nothing and exits 0.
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
    // The variable alone: the server reads no file, since its client may be an
    // agent's.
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
