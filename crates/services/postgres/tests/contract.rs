//! PostgreSQL keeps the store part's contract, as every store does: what it
//! was given, in order; nothing of a failed commit; claims that one daemon
//! wins and another takes over only once they lapse; and followers that hear
//! each commit.

use std::sync::Arc;

use postgres::store::PgStore;
use postgres::store::testdb::TestDb;
use sqlx::Connection;
use sqlx::postgres::PgConnection;
use store::Store;
use store::core::Stream;
use store::tests::{Harness, check};

struct Server {
    rt: tokio::runtime::Runtime,
    dbs: Vec<TestDb>,
    last: Option<PgStore>,
}

impl Server {
    fn new() -> Self {
        Self {
            rt: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("a runtime"),
            dbs: Vec::new(),
            last: None,
        }
    }

    fn open(&mut self, daemon: &str) -> PgStore {
        let _on = self.rt.enter();
        let db = self.dbs.last().expect("a database");
        PgStore::open_with(&db.options(), daemon).expect("the store opens")
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for db in self.dbs.drain(..) {
            let _ = self.rt.block_on(db.drop());
        }
    }
}

impl Harness for Server {
    fn empty(&mut self) -> Arc<dyn Store> {
        let db = self
            .rt
            .block_on(TestDb::new())
            .unwrap_or_else(|e| panic!("{e}"));
        self.dbs.push(db);
        self.again()
    }

    fn again(&mut self) -> Arc<dyn Store> {
        let store = self.open("vimes");
        self.last = Some(store.clone());
        Arc::new(store)
    }

    fn fail_next(&mut self) {
        self.last.as_ref().expect("a store").fail_next_commit();
    }

    fn second(&mut self) -> Option<Arc<dyn Store>> {
        Some(Arc::new(self.open("carrot")))
    }

    fn expire(&mut self, on: &Stream) {
        let options = self.dbs.last().expect("a database").options();
        let (kind, key) = (on.kind(), on.key());
        self.rt
            .block_on(async move {
                let mut conn = PgConnection::connect_with(&options).await?;
                sqlx::query(
                    "UPDATE temet_work.claims SET until = now() - interval '1 second' \
                     WHERE kind = $1 AND key = $2",
                )
                .bind(kind)
                .bind(key)
                .execute(&mut conn)
                .await?;
                conn.close().await
            })
            .expect("the claim lapses");
    }
}

#[test]
fn postgres_keeps_the_contract() {
    assert_eq!(check(&mut Server::new()), Ok(()));
}
