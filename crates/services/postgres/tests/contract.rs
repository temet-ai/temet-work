//! PostgreSQL keeps the store part's contract: commits, claims, followers, a done
//! issue's history and notes, experiments, and a client's records, texts and eval
//! cases, each case on one database emptied before it.

mod common;

use std::sync::Arc;

use common::Db;
use postgres::store::PgStore;
use store::Store;
use store::core::Stream;
use store::tests::{
    Harness, cases, experiments, history, kept, notes, pruned, records, runs, shared,
};

struct Server<'a> {
    db: &'a Db,
    last: Option<PgStore>,
}

impl Harness for Server<'_> {
    fn empty(&mut self) -> Arc<dyn Store> {
        self.again()
    }

    fn again(&mut self) -> Arc<dyn Store> {
        let store = self.db.store("vimes");
        self.last = Some(store.clone());
        Arc::new(store)
    }

    fn fail_next(&mut self) {
        self.last.as_ref().expect("a store").fail_next_commit();
    }

    fn second(&mut self) -> Option<Arc<dyn Store>> {
        Some(Arc::new(self.db.store("carrot")))
    }

    fn expire(&mut self, on: &Stream) {
        self.db.expire(on);
    }

    fn write_unread(&mut self, on: &Stream, kind: &str) -> bool {
        let stream = format!("{}:{}", on.kind(), on.key());
        let mut conn = self.db.conn();
        self.db
            .rt
            .block_on(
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
                .execute(&mut conn),
            )
            .expect("the event is kept");
        true
    }
}

type Case = fn(&mut dyn Harness) -> Result<(), String>;

#[test]
fn postgres_keeps_the_store_contract() {
    let list: &[(&str, Case)] = &[
        (
            "keeps what it was given in order and nothing of a failed commit",
            kept,
        ),
        (
            "gives a claim to one daemon and tells followers of each commit",
            shared,
        ),
        (
            "takes an older history in whole and reads it an issue at a time",
            history,
        ),
        (
            "leaves a done issue's notes out of the load and reads them back",
            notes,
        ),
        (
            "keeps experiments and loads an experiment's decision on a done issue",
            experiments,
        ),
        (
            "reads one kind of records from a prefix and keeps them and texts over a restart",
            records,
        ),
        (
            "takes a schedule's oldest run away with its log and report in one commit",
            pruned,
        ),
        (
            "keeps eval cases with their diffs and texts apart from the load",
            cases,
        ),
    ];
    Db::new().cases(list, |db, case| case(&mut Server { db, last: None }));
}

#[test]
fn postgres_reads_an_issues_runs() {
    let list: &[(&str, Case)] = &[(
        "reads the rows of an issue's runs and none of its other state changes",
        runs,
    )];
    Db::new().cases(list, |db, case| case(&mut Server { db, last: None }));
}
