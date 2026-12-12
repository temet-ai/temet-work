//! Each statement: every file under `sql/` is one the store sends, each of the
//! store's methods sends one statement (`pg_stat_statements`), and each frequent
//! read finds its rows through an index.

mod common;

use common::Db;
use postgres::store::sql;
use sqlx::Row;
use store::Store;
use store::block_on;
use store::contract::Cursor;
use store::core::Stream;
use store::core::ids::ProjectId;
use store::tests::{batches, made};

#[test]
fn every_file_under_sql_is_a_statement_the_store_sends() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("sql");
    let mut files: Vec<String> = std::fs::read_dir(folder)
        .expect("the sql folder")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    files.sort();
    let mut named: Vec<String> = sql::ALL.iter().map(|(n, _)| format!("{n}.sql")).collect();
    named.sort();
    assert_eq!(files, named);
}

#[test]
fn each_method_sends_one_statement_and_each_frequent_read_uses_its_index() {
    Db::new().each(&[
        (
            "each method sends one statement and a commit one more to notify",
            each_method_sends_one_statement,
        ),
        (
            "each frequent read uses its index",
            each_frequent_read_uses_its_index,
        ),
    ]);
}

fn each_method_sends_one_statement(db: &Db) {
    let store = db.store("vimes");
    let (made, _) = made(batches());
    block_on(store.load()).expect("a load");
    let sent_n = |what: &str, want: i64, call: &mut dyn FnMut()| {
        db.count_from_now();
        call();
        let n = db.sent();
        assert_eq!(n, want, "{what} sent {n} statements");
    };
    sent_n("a commit of four batches", 2, &mut || {
        block_on(store.commit(made.clone())).expect("a commit");
    });
    let mut objects_only = made[0].clone();
    objects_only.events.clear();
    objects_only.streams.clear();
    sent_n("a commit of objects alone", 1, &mut || {
        block_on(store.commit(vec![objects_only.clone()])).expect("a commit");
    });
    let sent = |what: &str, call: &mut dyn FnMut()| sent_n(what, 1, call);
    sent("a batch of progress notices", &mut || {
        use store::core::follow::{CommandProgress, CommandState};
        block_on(store.notify_progress(vec![
            CommandProgress::pending("vimes-1".into()),
            CommandProgress {
                id: "vimes-1".into(),
                state: CommandState::Done,
            },
        ]))
        .expect("notified");
    });
    sent("a load", &mut || {
        block_on(store.load()).expect("a load");
    });
    sent("a read of events", &mut || {
        block_on(store.events_after(Cursor::default(), vec![], 100)).expect("a read");
    });
    sent("a read of some kinds", &mut || {
        block_on(store.events_after(Cursor::default(), vec!["Told".into()], 100)).expect("a read");
    });
    sent("a claim", &mut || {
        block_on(store.claim(Stream::Project(ProjectId::new("ankh")))).expect("a claim");
    });
    sent("a claim of the next issue", &mut || {
        block_on(store.claim_next(vec![ProjectId::new("ankh")])).expect("a claim");
    });
    sent("a listing of the claims", &mut || {
        block_on(store.claims()).expect("a listing");
    });
    sent("a takeover", &mut || {
        let seen = store::contract::Claim {
            on: Stream::Global,
            epoch: 1,
            until_ms: 0,
        };
        block_on(store.take_over(seen)).expect("a takeover");
    });
    sent("a renewal", &mut || {
        block_on(store.renew()).expect("a renewal");
    });
    sent("a read of one issue", &mut || {
        block_on(store.issue(store::core::ids::IssueId::new("ankh", "12"))).expect("a read");
    });
    sent("an agent's issue", &mut || {
        let issue = block_on(store.agent_issue(store::core::ids::AgentId::new("author-1")))
            .expect("agent lookup");
        assert_eq!(issue, Some(store::core::ids::IssueId::new("ankh", "12")));
    });
    let watch = store::core::ids::IssueId::new("ankh", "12");
    sent("a read of an issue's notes", &mut || {
        block_on(store.notes(watch.clone(), None, None, None)).expect("a read");
    });
    sent("a search of the notes", &mut || {
        block_on(store.search_notes("lamp oil".into(), None, None, None)).expect("a search");
    });
    sent("a read of an issue's timeline", &mut || {
        block_on(store.timeline(watch.clone(), None)).expect("a read");
    });
    sent("a read of an issue's newest activity", &mut || {
        block_on(store.timeline_before(watch.clone(), None, 48)).expect("a read");
    });
    sent("a read of an issue's runs", &mut || {
        block_on(store.runs(watch.clone())).expect("a read");
    });
    sent("a read of an issue's decisions", &mut || {
        block_on(store.decisions(watch.clone(), None)).expect("a read");
    });
    sent("a read of one kind of a project's records", &mut || {
        block_on(store.records(
            ProjectId::new("ankh"),
            "order".into(),
            Some("issues/".into()),
            Some(9),
        ))
        .expect("a read");
    });
    sent("a read of a text", &mut || {
        block_on(store.text(ProjectId::new("ankh"), "step/6/1/gathered".into())).expect("a read");
    });
    sent("a read of a project's eval cases", &mut || {
        block_on(store.cases(ProjectId::new("ankh"))).expect("a read");
    });
    sent("a read of one eval case", &mut || {
        block_on(store.case(ProjectId::new("ankh"), "12".into())).expect("a read");
    });
    sent_n("a prune with nothing to let go", 2, &mut || {
        block_on(store.prune(store::Retention::days(1_800_000_000_000, 30, 30))).expect("a prune");
    });
}

fn each_frequent_read_uses_its_index(db: &Db) {
    let mut conn = db.conn();
    for (what, statement, index) in [
        ("events_after", sql::EVENTS_AFTER, "events_by_xid"),
        (
            "events_after_kinds",
            sql::EVENTS_AFTER_KINDS,
            "events_by_kind",
        ),
        ("claim_next", sql::CLAIM_NEXT, "issues_by_stage"),
        ("notes", sql::NOTES, "notes_in_order"),
        ("search_notes", sql::SEARCH_NOTES, "notes_by_words"),
        ("timeline", sql::TIMELINE, "events_stream_seq_key"),
        (
            "timeline_before",
            sql::TIMELINE_BEFORE,
            "events_stream_seq_key",
        ),
        ("runs", sql::RUNS, "events_stream_seq_key"),
        ("decisions", sql::DECISIONS, "decisions_by_issue"),
        ("records", sql::RECORDS, "records_newest"),
        ("records from a prefix", sql::RECORDS, "records_pkey"),
        ("text", sql::TEXT, "texts_pkey"),
        ("cases", sql::CASES, "cases_pkey"),
        ("case", sql::CASE, "cases_pkey"),
        (
            "prune_agent_changes",
            sql::PRUNE_AGENT_CHANGES,
            "using events_by_",
        ),
    ] {
        let prefix = what == "records from a prefix";
        let (before, after) = if prefix {
            (
                "BEGIN; DROP INDEX temet_work.records_newest; ",
                "; ROLLBACK",
            )
        } else {
            ("", "")
        };
        let plan: Vec<String> = db
            .rt
            .block_on(async {
                sqlx::raw_sql("SET enable_seqscan = off")
                    .execute(&mut conn)
                    .await?;
                // mike-keep: rust-sql-from-string EXPLAIN takes no bind parameters, and every part is a compile-time constant (the crate's own sql::* statements and the two literals above), no input
                let rows = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                    "{before}EXPLAIN (GENERIC_PLAN) {statement}{after}"
                )))
                .fetch_all(&mut conn)
                .await?;
                rows.iter()
                    .map(|r| r.try_get::<String, _>(0))
                    .collect::<Result<Vec<String>, sqlx::Error>>()
            })
            .unwrap_or_else(|e: sqlx::Error| panic!("{what}: {e}"));
        let plan = plan.join("\n");
        assert!(plan.contains(index), "{what} does not use {index}:\n{plan}");
        if prefix {
            assert!(
                plan.lines()
                    .any(|l| l.contains("Index Cond") && l.contains("key >=")),
                "{what} reads no range of keys from {index}:\n{plan}"
            );
        }
        assert!(
            !plan.contains("Seq Scan on events"),
            "{what} scans the events:\n{plan}"
        );
    }
}
