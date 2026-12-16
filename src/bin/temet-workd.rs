//! `temet-workd [--config FILE] [--database REF] [--log FILE] [--hold] [--once]`, the
//! daemon; a database given by `--database` or `TEMET_WORK_DATABASE` needs no file.
//! `--version` prints the version and build id, `--build` the build id alone.

use std::path::PathBuf;
use std::process::ExitCode;

use temet_work::config::{self, Config};
use temet_work::daemon::{Daemon, MachineFiles as _, now_ms};
use temet_work::socket;
use temet_work_core::starts::Mark;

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
    let passed = socket::passed()?;
    let mut args = std::env::args().skip(1);
    let mut config_path = config::default_config();
    let mut log_path = xdg("XDG_STATE_HOME", ".local/state", "events.jsonl");
    let mut once = false;
    let mut hold = false;
    let mut database: Option<String> = None;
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
            "--database" => {
                database = Some(
                    args.next()
                        .ok_or("--database needs env:NAME or file:PATH")?,
                );
            }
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
    if command.is_none() && !once {
        let records = temet_work::starts::beside(&log_path);
        let started = Mark::Started {
            at_ms: now_ms(),
            build: temet_work::BUILD.to_string(),
        };
        if let Err(e) = temet_work::starts::append(&records, &started) {
            eprintln!(
                "temet-workd: cannot write its start to {}: {e}",
                records.display()
            );
        }
        let _ = START_RECORDS.set(records);
    }
    config::set_machine_file(config_path.clone());
    let reference = database.or_else(|| {
        std::env::var_os("TEMET_WORK_DATABASE")
            .filter(|v| !v.is_empty())
            .map(|_| "env:TEMET_WORK_DATABASE".to_string())
    });
    #[cfg(feature = "store-postgres")]
    let without_config =
        || reference.is_some() || temet_work::database::fallback(&config_path).is_some();
    #[cfg(not(feature = "store-postgres"))]
    let without_config = || reference.is_some();
    let text = match std::fs::read_to_string(&config_path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && without_config() => None,
        Err(e) => {
            return Err(format!(
                "cannot read the configuration at {}: {e}. docs/configuration.md has an \
                 example. Use temet-work database start for the default setup, or --database file:PATH for an \
                 existing database without one.",
                config_path.display()
            ));
        }
    };
    let mut parsed = match &text {
        Some(text) => Config::parse(text).map_err(|e| format!("{}: {e}", config_path.display()))?,
        None => Config::default(),
    };
    if reference.is_some() {
        parsed.store_database = reference;
    }
    if let Some(command) = command {
        return database_command(&command, &parsed, &config_path, &log_path);
    }
    let extensions = temet_work::ext::start(&parsed.extensions)
        .map_err(|e| format!("{}: {e}", config_path.display()))?;
    let untrue = if temet_work::check::checks_here() {
        temet_work::check::untrue(&parsed, &temet_work::check::Local::default(), &|brief| {
            temet_work::agent_program_with(&extensions, brief)
        })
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
    let tcp = match &parsed.listen {
        Some(listen) if !once => {
            let tcp = socket::listen_tcp(
                listen.address,
                &temet_work::token::path(),
                listen.tls.clone(),
            )?;
            let address = tcp.listener.local_addr().map_err(|e| e.to_string())?;
            let token = tcp.token.display();
            match &tcp.tls {
                Some((_, pin)) => eprintln!(
                    "temet-workd: listening on tcps://{address} over TLS, certificate fingerprint {pin}, for clients holding the token in {token}"
                ),
                None => eprintln!(
                    "temet-workd: listening on tcp://{address} as well, for clients holding the token in {token}. The traffic is not encrypted"
                ),
            }
            Some(tcp)
        }
        _ => None,
    };
    let web = match parsed.web.filter(|_| !once) {
        Some(at) => {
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
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("temet-workd")
        .build()
        .map_err(|e| format!("cannot start the runtime: {e}"))?;
    let entered = runtime.enter();
    let configured_socket = socket::path();
    let local_socket = (!once)
        .then(|| {
            let startup = std::env::current_dir()
                .map_err(|e| format!("cannot find the daemon's startup directory: {e}"))?;
            socket::daemon_path(&configured_socket, &startup, passed.as_ref())
        })
        .transpose()?;
    let parts =
        temet_work::parts_with_listener(Some(&log_path), &extensions, local_socket.as_deref())
            .map_err(|e| format!("{}: {e}", config_path.display()))?;
    let (keep, machine) = runtime.block_on(store_for(&parsed, &config_path, &log_path))?;
    #[allow(unused_mut)]
    let mut starting = temet_work::starting_as(
        machine.map(temet_work_core::ids::MachineId::new),
        &keep,
        &log_path,
        parts,
        &config_path,
        text.as_deref(),
    )?;
    let text = match starting.written().map(str::to_string) {
        Some(written) => {
            if !once {
                temet_work::daemon::DiskFiles.write(&config_path, &written)?;
                eprintln!(
                    "temet-workd: no machine file, so it started on its database and wrote {}",
                    config_path.display()
                );
            }
            written
        }
        None => text.unwrap_or_default(),
    };
    #[cfg(feature = "store")]
    let shared = if once {
        None
    } else {
        runtime.block_on(starting.share(&keep))?
    };
    let (mut host, replaced) = starting.begin(once, hold, &config_path, now_ms())?;
    if !replaced.is_empty() {
        eprintln!(
            "temet-workd: no longer read, replaced by the groups' agents in {}: {}",
            config_path.display(),
            replaced.join("; ")
        );
    }
    if once {
        print!("{}", temet_work::round(&mut host, &keep, now_ms())?);
        return Ok(());
    }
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
    let socket_path = local_socket.expect("the daemon has a listener pathname");
    let run = socket::fresh_run()?;
    let listener = match passed {
        Some(listener) => {
            if socket_path == configured_socket {
                eprintln!(
                    "temet-workd: listening at {}, the service manager's socket",
                    socket_path.display()
                );
            } else {
                eprintln!(
                    "temet-workd: listening on the service manager's socket at {}, but temet-work looks for it at {}",
                    socket_path.display(),
                    configured_socket.display()
                );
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
    daemon.health().set_budgets(parsed.health.clone());
    if let Some(restarts) = START_RECORDS
        .get()
        .and_then(|records| temet_work::starts::read(records, now_ms()))
    {
        daemon.health().set_restarts(restarts);
    }
    #[cfg(feature = "store")]
    if let Some(shared) = shared {
        daemon.share(shared);
    }
    if let Err(e) = daemon.watch_config(config_path.clone(), text) {
        eprintln!(
            "temet-workd: cannot watch {}: {e}; a change to it is not applied until the \
             daemon starts again",
            config_path.display()
        );
    }
    if let Some((web, token, at)) = web {
        let mut serving = temet_work::web::Serving::new(token);
        serving.health = Some(daemon.store_check());
        temet_work::web::serve(web, serving, daemon.public_views())
            .map_err(|e| format!("the web page cannot start: {e}"))?;
        eprintln!("temet-workd: the status page is at http://{at}/");
    }
    daemon.take_requests(socket::listen_on_both(
        listener,
        tcp,
        daemon.views(),
        &person,
        Some(&run),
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
    let daemon = database::daemon_id(parsed, log_path);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the runtime: {e}"))?;
    let _entered = runtime.enter();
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

/// The store the daemon keeps its state in and this machine's name there: the database
/// the machine file names, once it has every migration this build has; refused, naming
/// `[store] database`, when the file names none.
#[cfg(feature = "store-postgres")]
async fn store_for(
    parsed: &Config,
    config_path: &std::path::Path,
    log_path: &std::path::Path,
) -> Result<(temet_work::Keep, Option<String>), String> {
    let options = temet_work::database::options(parsed, config_path)?;
    let daemon = temet_work::database::keep_daemon_id(parsed, log_path)?;
    let store = temet_work::database::open(&options, &daemon).await?;
    let keep = temet_work::Keep::store(std::sync::Arc::new(store));
    Ok((keep, Some(daemon)))
}

/// A build without the database keeps nothing between runs.
#[cfg(not(feature = "store-postgres"))]
async fn store_for(
    _: &Config,
    _: &std::path::Path,
    _: &std::path::Path,
) -> Result<(temet_work::Keep, Option<String>), String> {
    eprintln!(
        "temet-workd: this build has no database (the store-postgres feature), so it keeps \
         nothing between runs"
    );
    Ok((temet_work::Keep::nothing(), None))
}

/// The start records this run writes to, once it is a daemon's run.
static START_RECORDS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("temet-workd: {e}");
            if let Some(records) = START_RECORDS.get() {
                let failed = Mark::Failed {
                    at_ms: now_ms(),
                    why: e,
                };
                let _ = temet_work::starts::append(records, &failed);
            }
            ExitCode::FAILURE
        }
    }
}
