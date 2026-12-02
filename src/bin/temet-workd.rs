//! `temet-workd`, the daemon: it reads the configuration, and again each time
//! it is saved, rebuilds its state from the event log, and runs the event loop
//! (`temet_work::daemon`): it
//! answers commands on its socket as they come, takes in what the parts see as
//! they see it, and runs their work away from the loop.
//!
//! ```text
//! temet-workd [--config FILE] [--log FILE] [--hold] [--once]
//! temet-workd --version | --build
//! ```
//!
//! `--version` prints the version and the build id, `--build` the id alone: the
//! commit it was built from, which the socket answers with and a relay to
//! another machine passes on.
//!
//! `--hold` starts the daemon held, as `temet-work hold` holds it: the hold is
//! logged before the configuration's events and the first round, so the daemon
//! comes back without starting anything. A log that is held already stays so.
//!
//! With `listen = "HOST:PORT"` in the machine file it listens on that address
//! too, for clients that present the token in `temet-work token`'s file; it
//! does not start when the address cannot be bound or the token file is missing
//! or open to others. Without `listen` it opens no TCP port. A change to
//! `listen` applies at the next start.
//!
//! Started by a service manager that holds the socket (systemd's socket activation,
//! `LISTEN_FDS`), it answers on that socket instead of binding its own; a client that
//! connects while no daemon runs then starts one (docs/configuration.md).
//!
//! With `web = "ADDRESS:PORT"` in the machine file it also serves the read-only
//! status page there (`temet_work::web`), and does not start without the page's
//! token file; the address is read at start only.
//!
//! `--once` asks each part once what is due, runs that work to its end, and
//! prints the state as text; it does not watch the configuration. The configuration
//! defaults to `$XDG_CONFIG_HOME/temet-work/config.toml` and the log to
//! `$XDG_STATE_HOME/temet-work/events.jsonl`.

use std::path::PathBuf;
use std::process::ExitCode;

use temet_work::config::{self, Config};
use temet_work::daemon::{Daemon, now_ms};
use temet_work::socket;
use temet_work_core::Event;

/// `$var/rest`, or `$HOME/fallback/rest` when the variable is unset.
fn xdg(var: &str, fallback: &str, rest: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(fallback)))
        .unwrap_or_default()
        .join("temet-work")
        .join(rest)
}

fn run() -> Result<(), String> {
    // First, before any thread starts: it takes the service manager's variables out of
    // the environment.
    let passed = socket::passed()?;
    let mut args = std::env::args().skip(1);
    let mut config_path = xdg("XDG_CONFIG_HOME", ".config", "config.toml");
    let mut log_path = xdg("XDG_STATE_HOME", ".local/state", "events.jsonl");
    let mut once = false;
    let mut hold = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                config_path = args
                    .next()
                    .map(PathBuf::from)
                    .ok_or("--config needs a file")?
            }
            "--log" => log_path = args.next().map(PathBuf::from).ok_or("--log needs a file")?,
            "--once" => once = true,
            "--hold" => hold = true,
            "--version" => {
                println!(
                    "temet-workd {} ({})",
                    env!("CARGO_PKG_VERSION"),
                    temet_work::BUILD
                );
                return Ok(());
            }
            "--build" => {
                println!("{}", temet_work::BUILD);
                return Ok(());
            }
            other => {
                return Err(format!(
                    "unknown argument {other}; see temet-workd --help in docs/configuration.md"
                ));
            }
        }
    }
    config::set_machine_file(config_path.clone());
    let text = std::fs::read_to_string(&config_path).map_err(|e| {
        format!(
            "cannot read the configuration at {}: {e}. docs/configuration.md has an example.",
            config_path.display()
        )
    })?;
    // A file that does not parse, or is in the shape before #271, stops the
    // start before the log is opened; so does a value that is not true of this
    // machine: a checkout missing or of another repository, or an agent whose
    // runtime's program does not run here (`temet-work check` names the same).
    // The whole check against the world is [`config::prepare`]'s, once the log
    // is replayed.
    let parsed = Config::parse(&text).map_err(|e| format!("{}: {e}", config_path.display()))?;
    let untrue = if temet_work::check::checks_here() {
        temet_work::check::untrue(
            &parsed,
            &temet_work::check::Local,
            &temet_work::agent_program,
        )
    } else {
        Vec::new()
    };
    if !untrue.is_empty() {
        return Err(format!(
            "{}: not true of this machine:\n- {}",
            config_path.display(),
            untrue.join("\n- ")
        ));
    }
    // Bound before the log is opened, so a listener that cannot start stops
    // the daemon before anything is logged.
    let tcp = match parsed.listen {
        Some(address) if !once => {
            let tcp = socket::listen_tcp(address, &temet_work::token::path())?;
            eprintln!(
                "temet-workd: listening on tcp://{address} as well, for clients holding the token in {}; the traffic is not encrypted",
                tcp.token.display()
            );
            Some(tcp)
        }
        _ => None,
    };
    // The status page starts only with its own token, readable by this user
    // alone, and on an address it can bind; else the daemon does not start.
    // With no `web` it opens no port.
    let web = match parsed.web.filter(|_| !once) {
        Some(at) => {
            // Read here only to refuse to start without it: the page reads
            // it again for each request.
            let token = temet_work::web::token_path();
            temet_work::web::read_token(&token)?;
            let listener = std::net::TcpListener::bind(at)
                .map_err(|e| format!("the web page cannot listen at {at}: {e}"))?;
            Some((listener, token, at))
        }
        None => None,
    };
    if let Some(dir) = log_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // The runtime comes first: the parts' services are made in it, so their
    // calls and webhook channels run on it, with the network and timers it
    // drives. `--once` runs its work in place, in it too.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("temet-workd")
        .build()
        .map_err(|e| format!("cannot start the runtime: {e}"))?;
    let entered = runtime.enter();
    let host = temet_work::start(
        &log_path,
        // The code-host part keeps its copies of the repositories next to the log.
        temet_work::parts_with(Some(&log_path)),
    )?;
    // The daemon's work waits for the log to be synced and runs away from the
    // loop, the work the startup events lead to as well; `--once` runs it in
    // place, to its end.
    let mut host = if once { host } else { host.defer() };
    if host.world().log.is_none() {
        // A new log: its id labels the terminals its agents run in.
        let id = format!("{:x}{:x}", now_ms(), std::process::id());
        host.handle(now_ms(), Event::LogStarted { id })?;
    }
    // A file this build cannot run with (a setting that names a runtime or
    // runner it lacks, or a world left unable to start) stops the start before
    // anything is logged; on a reload it changes nothing ([`config::prepare`]).
    let prepared = config::prepare(host.world(), &config_path, &text)?;
    // Before the configuration's events, since each of those places work.
    if hold && !host.world().held {
        host.handle(now_ms(), Event::Held)?;
    }
    prepared.apply(&mut host, &config_path, now_ms())?;
    // Named once, at start: the groups' agents replace them, and they are no
    // longer read.
    let replaced = config::replaced(host.world());
    if !replaced.is_empty() {
        eprintln!(
            "temet-workd: no longer read, replaced by the groups' agents in {}: {}",
            config_path.display(),
            replaced.join("; ")
        );
    }
    if once {
        // Asks each part once what is due, runs that work here, and syncs the log.
        host.flush(now_ms())?;
        print!(
            "{}",
            temet_work_core::text::text(host.world(), host.problems())
        );
        return Ok(());
    }
    // The person token: made when missing, never replaced, and read again for
    // each request that carries one, so a file fixed or made anew counts at
    // once. Made before the socket answers, so a client that reaches the
    // daemon finds it. One that cannot be used refuses the person's commands,
    // not the start.
    let person = temet_work::token::person_path();
    match temet_work::token::ensure(&person) {
        Ok(true) => eprintln!(
            "temet-workd: made the person token in {}; a command that changes something and \
             names no agent needs it",
            person.display()
        ),
        Ok(false) => {}
        Err(why) => {
            eprintln!("temet-workd: person-token: {why}");
            host.set_problem(temet_work::daemon::PERSON_TOKEN_PROBLEM, Some(why));
        }
    }
    let socket_path = socket::path();
    let listener = match passed {
        // The service manager's socket: it stays where the manager put it, and whatever
        // connected before this daemon started is answered now.
        Some(listener) => {
            let at = listener
                .local_addr()
                .ok()
                .and_then(|a| a.as_pathname().map(std::path::Path::to_path_buf));
            match at {
                Some(at) if at == socket_path => eprintln!(
                    "temet-workd: listening at {}, the service manager's socket",
                    at.display()
                ),
                at => eprintln!(
                    "temet-workd: listening on the service manager's socket at {}, but temet-work looks for it at {}",
                    at.map_or_else(|| "no path".into(), |a| a.display().to_string()),
                    socket_path.display()
                ),
            }
            listener
        }
        None => {
            let listener = socket::bind(&socket_path)?;
            eprintln!("temet-workd: listening at {}", socket_path.display());
            listener
        }
    };
    drop(entered);
    let mut daemon = Daemon::new(host, now_ms);
    // The file is read again each time it is saved, and what changed applied.
    if let Err(e) = daemon.watch_config(config_path.clone(), text) {
        eprintln!(
            "temet-workd: cannot watch {}: {e}; a change to it is not applied until the \
             daemon starts again",
            config_path.display()
        );
    }
    if let Some((web, token, at)) = web {
        temet_work::web::serve(
            web,
            temet_work::web::Serving::new(token),
            daemon.public_views(),
        )
        .map_err(|e| format!("the web page cannot start: {e}"))?;
        eprintln!("temet-workd: the status page is at http://{at}/");
    }
    daemon.take_requests(socket::listen_on_both(
        listener,
        tcp,
        daemon.views(),
        &person,
    ));
    runtime.block_on(daemon.run())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("temet-workd: {e}");
            ExitCode::FAILURE
        }
    }
}
