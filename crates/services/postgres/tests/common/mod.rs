//! A test's own database on the test server, the runtime its stores run on, and a
//! runner that takes named cases through one database, emptied between them.

#![allow(dead_code)]

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard};

use postgres::store::PgStore;
use postgres::store::testdb::TestDb;
use sqlx::Connection;
use sqlx::postgres::{PgConnectOptions, PgConnection};
use store::core::Stream;

/// A runtime of two workers.
pub fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime")
}

/// Empties every table of the store's schema.
const EMPTY: &str = "DO $$ BEGIN EXECUTE (
    SELECT 'TRUNCATE ' || string_agg(format('%I.%I', schemaname, tablename), ', ')
        || ' RESTART IDENTITY'
    FROM pg_tables WHERE schemaname = 'temet_work'
); END $$";

/// A case of [`Db::each`]: it fails by panicking.
pub type Case = fn(&Db);

/// A database of the test's own, dropped with it.
pub struct Db {
    pub rt: tokio::runtime::Runtime,
    db: Option<TestDb>,
    kept: Mutex<Option<PgConnection>>,
}

impl Db {
    pub fn new() -> Self {
        let rt = runtime();
        let db = rt.block_on(TestDb::new()).unwrap_or_else(|e| panic!("{e}"));
        Self {
            rt,
            db: Some(db),
            kept: Mutex::new(None),
        }
    }

    /// The one connection [`Db::run`], [`Db::expire`] and the statement counts use,
    /// made at first use.
    fn kept(&self) -> MutexGuard<'_, Option<PgConnection>> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if kept.is_none() {
            *kept = Some(self.conn());
        }
        kept
    }

    /// Closes the kept connection, on the runtime that made it.
    fn let_go(&mut self) {
        let kept = self.kept.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(conn) = kept.take() {
            let _ = self.rt.block_on(conn.close());
        }
    }

    pub fn options(&self) -> PgConnectOptions {
        self.db.as_ref().expect("a database").options()
    }

    /// A store on it, for `daemon`.
    pub fn store(&self, daemon: &str) -> PgStore {
        let _on = self.rt.enter();
        PgStore::open_with(&self.options(), daemon).expect("the store opens")
    }

    /// A connection of its own.
    pub fn conn(&self) -> PgConnection {
        self.rt
            .block_on(PgConnection::connect_with(&self.options()))
            .expect("a connection")
    }

    /// Runs `sql` on the kept connection.
    pub fn run(&self, sql: &'static str) {
        let mut kept = self.kept();
        let conn = kept.as_mut().expect("a connection");
        self.rt
            .block_on(sqlx::raw_sql(sql).execute(conn))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    /// Empties every table, as a database fresh from the template has them.
    pub fn empty(&self) {
        self.run(EMPTY);
    }

    /// Ends the claim on `on`, as if its term ran out a second ago.
    pub fn expire(&self, on: &Stream) {
        let mut kept = self.kept();
        let conn = kept.as_mut().expect("a connection");
        self.rt
            .block_on(
                sqlx::query(
                    "UPDATE temet_work.claims SET until = now() - interval '1 second' \
                     WHERE kind = $1 AND key = $2",
                )
                .bind(on.kind())
                .bind(on.key())
                .execute(conn),
            )
            .expect("the claim lapses");
    }

    /// Sets every database's statement counts back to nothing.
    pub fn count_from_now(&self) {
        self.run("SELECT pg_stat_statements_reset()");
    }

    /// How many statements were sent to it since [`Db::count_from_now`].
    pub fn sent(&self) -> i64 {
        let mut kept = self.kept();
        let conn = kept.as_mut().expect("a connection");
        self.rt
            .block_on(
                sqlx::query_scalar(
                    "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements
                     WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
                       AND query NOT LIKE '%pg_stat_statements%'",
                )
                .fetch_one(conn),
            )
            .expect("the statement counts")
    }

    /// Runs each case on this database, emptied before every case but the first and
    /// on a runtime of its own, and fails naming every case that failed.
    pub fn cases<C>(
        &mut self,
        cases: &[(&'static str, C)],
        run: impl Fn(&mut Db, &C) -> Result<(), String>,
    ) {
        let mut failed = Vec::new();
        for (n, (name, case)) in cases.iter().enumerate() {
            if n > 0 {
                self.let_go();
                self.rt = runtime();
                self.empty();
            }
            eprintln!("case: {name}");
            match catch_unwind(AssertUnwindSafe(|| run(self, case))) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => failed.push(format!("{name}: {e}")),
                Err(_) => failed.push(format!("{name}: panicked, as printed above")),
            }
        }
        assert!(
            failed.is_empty(),
            "{} of {} cases failed:\n{}",
            failed.len(),
            cases.len(),
            failed.join("\n")
        );
    }

    /// [`Db::cases`] for cases that fail by panicking.
    pub fn each(&mut self, cases: &[(&'static str, Case)]) {
        self.cases(cases, |db, case| {
            case(db);
            Ok(())
        });
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        self.let_go();
        if let Some(db) = self.db.take() {
            let _ = self.rt.block_on(db.drop());
        }
    }
}
