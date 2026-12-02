//! A test's own database on the test server, and the runtime its store runs on.

#![allow(dead_code)]

use postgres::store::PgStore;
use postgres::store::testdb::TestDb;
use sqlx::Connection;
use sqlx::postgres::{PgConnectOptions, PgConnection};

/// A database of the test's own, dropped with it.
pub struct Db {
    pub rt: tokio::runtime::Runtime,
    db: Option<TestDb>,
}

impl Db {
    pub fn new() -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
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
}

impl Drop for Db {
    fn drop(&mut self) {
        if let Some(db) = self.db.take() {
            let _ = self.rt.block_on(db.drop());
        }
    }
}
