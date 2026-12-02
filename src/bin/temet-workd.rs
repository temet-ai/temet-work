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
    let mut command: Option<Command> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "migrate" if command.is_none() => command = Some(Command::Migrate),
            "verify" if command.is_none() => command = Some(Command::Verify),
            "import" if command.is_none() => {
                command = Some(Command::Import(
                    args.next()
                        .map(PathBuf::from)
                        .ok_or("import needs the event log to move, as FILE")?,
                ));
            }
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
    if let Some(command) = command {
        return database_command(&command, &parsed, &config_path, &log_path);
    }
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
    // The code-host part keeps its copies of the repositories in the state
    // folder, next to where the log was.
    let parts = temet_work::parts_with(Some(&log_path));
    let keep = runtime.block_on(store_for(&parsed, &config_path))?;
    let (mut host, after) = temet_work::start_after(&keep, &log_path, parts)?;
    // A daemon on a database shares it with any other: it decides only
    // under the claims it takes now, before its configuration's events, so a
    // daemon without the global claim applies none of them. `--once` runs as
    // a lone daemon.
    #[cfg(feature = "store")]
    let shared = if once {
        None
    } else {
        runtime.block_on(share(&keep, host.world(), after))?
    };
    #[cfg(feature = "store")]
    if let Some(s) = &shared {
        host.set_claims(Some(s.claims().clone()));
    }
    #[cfg(not(feature = "store"))]
    let _ = after;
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
        // Asks each part once what is due, runs that work here, and commits
        // every event of the run before it prints.
        let flushed = host.flush(now_ms())?;
        runtime.block_on(keep.commit(vec![flushed.batch]))?;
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
    let mut daemon = Daemon::new(host, keep, now_ms);
    #[cfg(feature = "store")]
    if let Some(shared) = shared {
        daemon.share(shared);
    }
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

/// What `temet-workd` was asked to do to its database instead of running.
enum Command {
    /// Apply the migrations the database lacks.
    Migrate,
    /// Move an event log into an empty database.
    Import(PathBuf),
    /// Compare what the database holds with what its events replay to.
    Verify,
}

/// Runs `command` on the database the machine file names, on a runtime of
/// its own, and prints what it found.
#[cfg(feature = "store-postgres")]
fn database_command(
    command: &Command,
    parsed: &Config,
    config_path: &std::path::Path,
    log_path: &std::path::Path,
) -> Result<(), String> {
    use temet_work::database;
    let options = database::options(parsed, config_path)?;
    let daemon = database::daemon_id(parsed);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the runtime: {e}"))?;
    let _entered = runtime.enter();
    // The catalog the daemon starts with, so an older log's plain model binds
    // as it does at a start.
    let catalog = || temet_work_core::host::catalog(&temet_work::parts_with(Some(log_path)));
    match command {
        Command::Migrate => print!("{}", runtime.block_on(database::migrate(&options))?),
        #[cfg(feature = "store-jsonl")]
        Command::Import(file) => print!(
            "{}",
            runtime.block_on(database::import(&options, file, &daemon, catalog()))?
        ),
        #[cfg(not(feature = "store-jsonl"))]
        Command::Import(_) => {
            return Err(
                "this build cannot read an event log: it was built without the store-jsonl \
                 feature"
                    .into(),
            );
        }
        Command::Verify => {
            let (report, agrees) =
                runtime.block_on(database::verify(&options, &daemon, catalog()))?;
            print!("{report}");
            if !agrees {
                return Err("the database does not hold what its events replay to".into());
            }
        }
    }
    Ok(())
}

#[cfg(not(feature = "store-postgres"))]
fn database_command(
    _: &Command,
    _: &Config,
    _: &std::path::Path,
    _: &std::path::Path,
) -> Result<(), String> {
    Err("this build has no database: it was built without the store-postgres feature".into())
}

/// The store the daemon keeps its state in: the database the machine file
/// names, once it has every migration this build has; refused, naming
/// `[store] database`, when the file names none.
#[cfg(feature = "store-postgres")]
async fn store_for(
    parsed: &Config,
    config_path: &std::path::Path,
) -> Result<temet_work::Keep, String> {
    let options = temet_work::database::options(parsed, config_path)?;
    let daemon = temet_work::database::daemon_id(parsed);
    let store = temet_work::database::open(&options, &daemon).await?;
    Ok(temet_work::Keep::store(std::sync::Arc::new(store)))
}

/// A build without the database keeps nothing between runs.
#[cfg(not(feature = "store-postgres"))]
async fn store_for(_: &Config, _: &std::path::Path) -> Result<temet_work::Keep, String> {
    eprintln!(
        "temet-workd: this build has no database (the store-postgres feature), so it keeps \
         nothing between runs"
    );
    Ok(temet_work::Keep::nothing())
}

/// The claims of a daemon whose store other daemons may share: the global
/// stream and its projects when no daemon holds them, and its share of the
/// open issues no daemon holds ([`temet_work::claimer`]), which it keeps up
/// from then on. None for a store one daemon keeps alone.
#[cfg(feature = "store")]
async fn share(
    keep: &temet_work::Keep,
    world: &temet_work_core::World,
    after: temet_work_core::AfterLoad,
) -> Result<Option<temet_work::shared::Shared>, String> {
    use temet_work::claimer::{Claimer, Wants, boot_ms};
    let Some(store) = keep.handle() else {
        return Ok(None);
    };
    if store.daemon().is_empty() {
        return Ok(None);
    }
    let mut claimer = Claimer::new(store, boot_ms);
    let claims = claimer.turn(&Wants::of(world)).await?;
    if !claims.global {
        let holder = claims
            .others
            .get(&temet_work_core::Stream::Global)
            .map_or("another daemon", String::as_str);
        eprintln!(
            "temet-workd: {holder} holds this store's global claim, so this daemon applies none \
             of its machine file's settings, groups, projects or folders and starts no \
             investigation; it works the projects and issues it holds"
        );
    }
    eprintln!(
        "temet-workd: working as {} on {} project(s) and {} open issue(s) of this store",
        claims.daemon,
        claims.projects.len(),
        claims.issues.len()
    );
    Ok(Some(temet_work::shared::Shared::new(
        claimer, claims, after, world,
    )))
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
