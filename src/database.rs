//! PostgreSQL selection, setup and daemon operations.

mod selection;
pub use selection::command;

use std::path::Path;

use postgres::store::{PgConnectOptions, PgStore, migrate};
use store::Store;

use crate::Catalog;
use crate::config::Config;

/// The configuration error when there is no database selection.
pub fn missing(config_path: &Path) -> String {
    format!(
        "{} has no [store] database, and the daemon keeps its state in PostgreSQL: for the \
         default machine file run temet-work database start or temet-work database use URL, or \
         add [store] database = \"file:PATH\" (or \"env:NAME\"), naming the file only you may \
         read (or the environment variable) that holds the database's address, postgres://...; \
         docs/configuration.md says how to move an event log into it",
        config_path.display()
    )
}

/// The database's address, from the reference `[store] database` holds: the value of
/// the variable `env:NAME` names, or the text of the owner-only file `file:PATH`
/// names. The error never holds the address.
pub fn address(reference: &str) -> Result<String, String> {
    let found = if let Some(name) = reference.strip_prefix("env:") {
        std::env::var(name)
            .map_err(|_| format!("[store] database names the variable {name}, which is not set"))?
    } else if let Some(path) = reference.strip_prefix("file:") {
        let path = Path::new(path);
        let meta = std::fs::metadata(path).map_err(|e| {
            format!(
                "[store] database names {}, which cannot be read: {}",
                path.display(),
                e.kind()
            )
        })?;
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                return Err(format!(
                    "{} holds the database's password and can be read or changed by others than \
                     its user (mode {mode:04o}): chmod 600 {}",
                    path.display(),
                    path.display()
                ));
            }
        }
        std::fs::read_to_string(path).map_err(|e| {
            format!(
                "[store] database names {}, which cannot be read: {}",
                path.display(),
                e.kind()
            )
        })?
    } else {
        return Err("[store] database takes env:NAME or file:PATH".into());
    };
    let found = found.trim();
    if found.is_empty() {
        return Err(format!("{reference} holds no address"));
    }
    Ok(found.to_string())
}

/// The address file beside the default machine file.
fn selection_path() -> std::path::PathBuf {
    crate::config::default_config().with_file_name("database")
}

/// The default selection when the daemon uses its standard machine file.
pub fn fallback(config_path: &Path) -> Option<String> {
    let path = selection_path();
    (config_path == crate::config::default_config() && path.exists())
        .then(|| format!("file:{}", path.display()))
}

/// The connection options for the configured store or the default selection.
pub fn options(config: &Config, config_path: &Path) -> Result<PgConnectOptions, String> {
    let reference = config
        .store_database
        .clone()
        .or_else(|| fallback(config_path))
        .ok_or_else(|| missing(config_path))?;
    postgres::store::options(&address(&reference)?).map_err(|e| e.to_string())
}

/// Checks the selected database and its migration ledger without changing them.
pub fn ready(config: &Config, path: &Path) -> Result<(), crate::check::DatabaseError> {
    use crate::check::DatabaseError;
    let options = options(config, path).map_err(|_| DatabaseError::Configuration)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| DatabaseError::Unavailable)?;
    let result = rt
        .block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(10), migrate::ready(&options)).await
        })
        .map_err(|_| DatabaseError::Unavailable)?;
    result.map_err(|error| {
        if let Some(missing) = error.0.strip_prefix("the database lacks the migration ")
            && let Some(file) = migrate::MIGRATIONS
                .iter()
                .find(|m| missing.starts_with(m.file))
        {
            DatabaseError::Missing(file.file)
        } else if error.0.starts_with("migration ") {
            DatabaseError::Incompatible
        } else {
            DatabaseError::Unavailable
        }
    })
}

/// The file beside the daemon's `log` that holds this machine's name.
pub fn machine_file(log: &Path) -> std::path::PathBuf {
    log.with_file_name("machine")
}

/// This machine's name in the database, which the daemon's claims, its events and the
/// machine's folders and agents carry: what the file beside `log` holds, else the
/// machine file's `daemon_host`, else the host's name.
pub fn daemon_id(config: &Config, log: &Path) -> String {
    std::fs::read_to_string(machine_file(log))
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .or_else(|| config.daemon_host.clone())
        .unwrap_or_else(|| {
            rustix::system::uname()
                .nodename()
                .to_string_lossy()
                .into_owned()
        })
}

/// [`daemon_id`], written beside `log` the first time, so a `daemon_host` that changes
/// later leaves the machine's folders and agents its own.
pub fn keep_daemon_id(config: &Config, log: &Path) -> Result<String, String> {
    let name = daemon_id(config, log);
    if name == temet_work_core::world::LOCAL {
        return Err(format!(
            "this machine cannot be called {name}, which a machine file uses for the machine \
             it is on: set daemon_host to another name"
        ));
    }
    let file = machine_file(log);
    if !file.exists() {
        std::fs::write(&file, format!("{name}\n"))
            .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    }
    Ok(name)
}

/// The store for `daemon`, once the migrations the database lacks are applied.
/// Called on the daemon's runtime.
pub async fn open(options: &PgConnectOptions, daemon: &str) -> Result<PgStore, String> {
    let applied = migrate::migrate(options)
        .await
        .map_err(|e| format!("the database's migrations could not be applied: {e}"))?;
    if !applied.is_empty() {
        eprintln!("temet-workd: applied the migrations {}", applied.join(", "));
    }
    PgStore::open_with(options, daemon).map_err(|e| e.to_string())
}

/// `temet-workd migrate`: applies the migrations the database lacks, and says
/// which.
pub async fn migrate(options: &PgConnectOptions) -> Result<String, String> {
    let applied = migrate::migrate(options).await.map_err(|e| e.to_string())?;
    Ok(if applied.is_empty() {
        "the database has every migration this build has\n".into()
    } else {
        format!("applied {}\n", applied.join(", "))
    })
}

/// `temet-workd import FILE`: moves the event log at `file` into the database, which
/// must hold no event yet, in one transaction, and says what it holds. Stop the
/// daemon that writes the log first.
#[cfg(feature = "store-jsonl")]
pub async fn import(
    options: &PgConnectOptions,
    file: &Path,
    daemon: &str,
    catalog: Catalog,
) -> Result<String, String> {
    let store = open(options, daemon).await?;
    let entries = jsonl::store::Log::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let events: Vec<(u64, temet_work_core::Event)> =
        entries.into_iter().map(|e| (e.at_ms, e.event)).collect();
    let (batches, world) = store::history::import_batches(&events, catalog);
    store.import(batches).await.map_err(|e| e.to_string())?;
    let open = world
        .issues
        .values()
        .filter(|i| i.stage != temet_work_core::model::Stage::Done)
        .count();
    Ok(format!(
        "imported {} events from {}: {} issues, {} of them open, {} agents and {} projects; \
         run temet-workd verify to check them\n",
        events.len(),
        file.display(),
        world.issues.len(),
        open,
        world.agents.len(),
        world.projects.len()
    ))
}

/// `temet-workd verify`: replays every event the database keeps and compares
/// what they replay to with the objects it holds. Gives the report, and
/// whether they agree.
pub async fn verify(
    options: &PgConnectOptions,
    daemon: &str,
    catalog: Catalog,
) -> Result<(String, bool), String> {
    let store = open(options, daemon).await?;
    let found = store::history::verify(&store, catalog)
        .await
        .map_err(|e| e.to_string())?;
    let mut out = format!(
        "replayed {} events against {} objects\n",
        found.events, found.objects
    );
    if !found.retained.is_empty() {
        out.push_str(&format!(
            "{} objects differ because retention let go of the events behind them, as it \
             should: {}\n",
            found.retained.len(),
            found.retained.join(", ")
        ));
    }
    if !found.pruned.is_empty() {
        out.push_str(&format!(
            "{} done issues lack events: {}\nTheir agents show that retention deleted some. \
             Whether it deleted all of them is not known.\n",
            found.pruned.len(),
            found.pruned.join(", ")
        ));
    }
    if !found.behind.is_empty() {
        out.push_str(&format!(
            "{} objects are behind: {}\nThe daemon with the global claim last wrote them, and \
             only other daemons have committed since. It corrects them at its next commit or \
             start.\n",
            found.behind.len(),
            found.behind.join(", ")
        ));
    }
    if !found.missing.is_empty() {
        out.push_str(&format!(
            "{} streams do not hold the events they number: {}\n",
            found.missing.len(),
            found.missing.join(", ")
        ));
    }
    if found.agrees() {
        out.push_str("the database holds what its events replay to\n");
    } else if !found.differs.is_empty() {
        out.push_str(&format!(
            "{} objects differ from what the events replay to: {}\n",
            found.differs.len(),
            found.differs.join(", ")
        ));
    }
    Ok((out, found.agrees()))
}
