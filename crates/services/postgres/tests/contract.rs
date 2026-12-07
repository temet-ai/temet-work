//! PostgreSQL keeps the store part's contract, as every store does: what it
//! was given, in order; nothing of a failed commit; claims that one daemon
//! wins and another takes over only once they lapse; followers that hear
//! each commit; a done issue's history and notes; and a client's records and
//! texts. Each part is a test of its own on a database of its own, so the
//! five run side by side: run one
//! after another they took 2 s on a busy machine (3 Dec 2026).

use std::sync::Arc;

use postgres::store::PgStore;
use postgres::store::testdb::TestDb;
use sqlx::Connection;
use sqlx::postgres::PgConnection;
use store::Store;
use store::core::Stream;
use store::tests::{Harness, experiments, history, kept, notes, records, shared};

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

    fn write_unread(&mut self, on: &Stream, kind: &str) -> bool {
        let options = self.dbs.last().expect("a database").options();
        let stream = format!("{}:{}", on.kind(), on.key());
        let kind = kind.to_string();
        self.rt
            .block_on(async move {
                let mut conn = PgConnection::connect_with(&options).await?;
                sqlx::query(
                    "WITH s AS (
                         INSERT INTO temet_work.streams (stream, seq) VALUES ($1, 1)
                         ON CONFLICT (stream) DO UPDATE SET seq = temet_work.streams.seq + 1
                         RETURNING seq
                     )
                     INSERT INTO temet_work.events (stream, seq, at, kind, daemon, body)
                     SELECT $1, s.seq, now(), $2, 'a newer build',
                         jsonb_build_object($2::text, jsonb_build_object('lamps', 3))
                     FROM s",
                )
                .bind(stream)
                .bind(kind)
                .execute(&mut conn)
                .await?;
                conn.close().await
            })
            .expect("the event is kept");
        true
    }
}

#[test]
fn postgres_keeps_what_it_was_given_in_order_and_nothing_of_a_failed_commit() {
    assert_eq!(kept(&mut Server::new()), Ok(()));
}

#[test]
fn postgres_gives_a_claim_to_one_daemon_and_tells_followers_of_each_commit() {
    assert_eq!(shared(&mut Server::new()), Ok(()));
}

#[test]
fn postgres_takes_an_older_history_in_whole_and_reads_it_an_issue_at_a_time() {
    assert_eq!(history(&mut Server::new()), Ok(()));
}

#[test]
fn postgres_leaves_a_done_issues_notes_out_of_the_load_and_reads_them_back() {
    assert_eq!(notes(&mut Server::new()), Ok(()));
}

#[test]
fn postgres_keeps_experiments_and_loads_an_experiments_decision_on_a_done_issue() {
    assert_eq!(experiments(&mut Server::new()), Ok(()));
}

#[test]
fn postgres_reads_one_kind_of_records_from_a_prefix_and_keeps_them_and_texts_over_a_restart() {
    assert_eq!(records(&mut Server::new()), Ok(()));
}
