//! A test's own database on the test server, the runtime its stores run on, and a
//! runner that takes named cases through one database, emptied between them.

#![allow(dead_code)]

use std::panic::{AssertUnwindSafe, catch_unwind};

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
}

impl Db {
    pub fn new() -> Self {
        let rt = runtime();
        let db = rt.block_on(TestDb::new()).unwrap_or_else(|e| panic!("{e}"));
        Self { rt, db: Some(db) }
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

    /// Runs `sql` on a connection of its own.
    pub fn run(&self, sql: &'static str) {
        let mut conn = self.conn();
        self.rt
            .block_on(sqlx::raw_sql(sql).execute(&mut conn))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        let _ = self.rt.block_on(conn.close());
    }

    /// Empties every table, as a database fresh from the template has them.
    pub fn empty(&self) {
        self.run(EMPTY);
    }

    /// Ends the claim on `on`, as if its term ran out a second ago.
    pub fn expire(&self, on: &Stream) {
        let mut conn = self.conn();
        self.rt
            .block_on(
                sqlx::query(
                    "UPDATE temet_work.claims SET until = now() - interval '1 second' \
                     WHERE kind = $1 AND key = $2",
                )
                .bind(on.kind())
                .bind(on.key())
                .execute(&mut conn),
            )
            .expect("the claim lapses");
        let _ = self.rt.block_on(conn.close());
    }

    /// Sets every database's statement counts back to nothing.
    pub fn count_from_now(&self) {
        self.run("SELECT pg_stat_statements_reset()");
    }

    /// How many statements were sent to it since [`Db::count_from_now`].
    pub fn sent(&self) -> i64 {
        let db = self.db.as_ref().expect("a database");
        self.rt
            .block_on(db.calls_like("%"))
            .unwrap_or_else(|e| panic!("{e}"))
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
                self.rt = runtime();
                self.empty();
            }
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
        if let Some(db) = self.db.take() {
            let _ = self.rt.block_on(db.drop());
        }
    }
}
