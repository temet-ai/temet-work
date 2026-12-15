//! A database of a test's own for each `temet-workd` the test starts, copied from the
//! migrated template on the test server and dropped when the test ends; the machine
//! file names it through `TEMET_WORK_TEST_STORE`, which [`Database::on`] sets.

#![allow(dead_code)]

use std::path::Path;

use postgres::store::testdb::TestDb;

/// The variable the machine file names for the database's address.
pub const VAR: &str = "TEMET_WORK_TEST_STORE";

/// A test's database, dropped with it.
pub struct Database {
    rt: tokio::runtime::Runtime,
    db: Option<TestDb>,
    url: String,
}

impl Database {
    /// A new database with every migration.
    pub fn new() -> Self {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let db = rt.block_on(TestDb::new()).unwrap_or_else(|e| panic!("{e}"));
        let url = db.url().unwrap_or_else(|e| panic!("{e}"));
        Self {
            rt,
            db: Some(db),
            url,
        }
    }

    /// Its address.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn claim_global(&self, daemon: &str) {
        use store::Store;
        self.rt.block_on(async {
            let store = postgres::store::PgStore::open(&self.url, daemon).expect("open");
            store
                .claim(temet_work_core::Stream::Global)
                .await
                .expect("claim")
                .expect("global is free");
        });
    }

    /// Takes its migrations off the ledger, as a database never migrated.
    pub fn forget_migrations(&self) {
        let db = self.db.as_ref().expect("a database");
        self.rt
            .block_on(db.forget_migrations())
            .unwrap_or_else(|e| panic!("{e}"));
    }

    /// How many events of a kind matching `kind` it keeps (`%` for all).
    pub fn events_of(&self, kind: &str) -> i64 {
        let db = self.db.as_ref().expect("a database");
        self.rt
            .block_on(db.events_of(kind))
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// How many times a statement whose text holds `pattern` ran on it.
    pub fn calls_like(&self, pattern: &str) -> i64 {
        let db = self.db.as_ref().expect("a database");
        self.rt
            .block_on(db.calls_like(pattern))
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// `command` reaching this database through [`VAR`].
    pub fn on<'a>(&self, command: &'a mut std::process::Command) -> &'a mut std::process::Command {
        command.env(VAR, &self.url)
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Some(db) = self.db.take() {
            let _ = self.rt.block_on(db.drop());
        }
    }
}

/// A database address no daemon can reach, for a start that must stop
/// before it opens its database: had it tried, it would stop saying so.
pub const NOWHERE: &str = "postgres://temet@db.invalid/none";

/// `temet-workd` with `args`, on the machine file `config` (its database,
/// at `url`, named at the end) and the state folder `dir`, in the sandbox.
pub fn workd(url: &str, dir: &Path, config: &str, args: &[&str]) -> std::process::Output {
    std::fs::create_dir_all(dir).expect("a folder");
    let file = dir.join("config.toml");
    std::fs::write(&file, with_store(config)).expect("a config");
    std::process::Command::new(env!("CARGO_BIN_EXE_temet-workd"))
        .args(args)
        .arg("--config")
        .arg(&file)
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .env(VAR, url)
        .env("TEMET_WORK_SANDBOX", "1")
        .output()
        .expect("runs")
}

impl Database {
    /// [`workd`] on this database.
    pub fn workd(&self, dir: &Path, config: &str, args: &[&str]) -> std::process::Output {
        workd(&self.url, dir, config, args)
    }

    /// Moves the event log at `log` in, as `temet-workd import` does and
    /// through the same function, in this process; it must succeed.
    pub fn import(&self, log: &Path) {
        let options: postgres::store::PgConnectOptions =
            self.url.parse().unwrap_or_else(|e| panic!("{e}"));
        let _on = self.rt.enter();
        self.rt
            .block_on(temet_work::database::import(
                &options,
                log,
                "test",
                Default::default(),
            ))
            .unwrap_or_else(|e| panic!("{e}"));
    }

    /// One round of a daemon on this database in the test's process, as `temet-workd
    /// --once` runs it, on the machine file `config` in `dir`, held when `hold`: what
    /// `status` prints after it, or why the start was refused.
    pub fn round_here(&self, dir: &Path, config: &str, hold: bool) -> Result<String, String> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let _in = runtime.enter();
        std::fs::create_dir_all(dir).expect("a folder");
        let log = dir.join("events.jsonl");
        let file = dir.join("config.toml");
        let text = with_store(config);
        std::fs::write(&file, &text).expect("a config");
        let options: postgres::store::PgConnectOptions =
            self.url.parse().map_err(|e| format!("{e}"))?;
        let config = temet_work::config::Config::parse(&text)?;
        let daemon = temet_work::database::daemon_id(&config, &log);
        let store = runtime.block_on(temet_work::database::open(&options, &daemon))?;
        let keep = temet_work::Keep::store(std::sync::Arc::new(store));
        let parts = temet_work::parts_with(Some(&log));
        let starting = temet_work::starting(&keep, &log, parts, &file, Some(&text))?;
        let now = temet_work::daemon::now_ms();
        let (mut host, _) = starting.begin(true, hold, &file, now)?;
        temet_work::round(&mut host, &keep, now)
    }

    /// The world a daemon starts from on it, with every done issue's plan and
    /// rounds read back.
    pub fn world(&self) -> temet_work_core::World {
        let store = {
            let _on = self.rt.enter();
            postgres::store::PgStore::open(&self.url, "test").expect("the store opens")
        };
        let all = self
            .rt
            .block_on(store::contract::whole(&store))
            .unwrap_or_else(|e| panic!("{e}"));
        temet_work_core::World::from_loaded(all, Default::default())
    }
}

/// A folder of the test's own under the target folder, emptied first.
pub fn dir(name: &str) -> std::path::PathBuf {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

/// `config` with its database named at the end, after any table it ends in.
pub fn with_store(config: &str) -> String {
    format!("{config}\n[store]\ndatabase = \"env:{VAR}\"\n")
}
