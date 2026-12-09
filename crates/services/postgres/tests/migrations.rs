//! The migrations: every file is embedded in order with its recorded digest, every
//! role and the database bound how long a transaction may last, the reader reads only
//! its schema, and a migration gives up on a lock another holds.

mod common;

use std::time::{Duration, Instant};

use common::Db;
use postgres::store::migrate::{
    LOCK_WAIT, MIGRATIONS, Migration, TABLE_WAIT, checksum, migrate_waiting, migrate_with, ready,
    ready_with,
};
use postgres::store::testdb::{admin, template};
use sqlx::Connection;
use sqlx::postgres::PgConnection;

fn folder() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

#[test]
fn every_migration_is_embedded_in_order_with_its_recorded_digest() {
    let mut files: Vec<String> = std::fs::read_dir(folder())
        .expect("the migrations folder")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|n| n.ends_with(".sql"))
        .collect();
    files.sort();
    let embedded: Vec<&str> = MIGRATIONS.iter().map(|m| m.file).collect();
    assert_eq!(files, embedded, "the folder and the embedded list differ");
    let recorded: Vec<(String, String)> = std::fs::read_to_string(folder().join("CHECKSUMS"))
        .expect("CHECKSUMS")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let (file, sum) = l.split_once(' ').expect("a file and its digest");
            (file.to_string(), sum.to_string())
        })
        .collect();
    let now: Vec<(String, String)> = MIGRATIONS
        .iter()
        .map(|m| {
            let text = std::fs::read(folder().join(m.file)).expect("the file");
            assert_eq!(
                checksum(&text),
                m.checksum(),
                "{} is not what was embedded",
                m.file
            );
            (m.file.to_string(), m.checksum())
        })
        .collect();
    assert_eq!(
        now, recorded,
        "a migration's digest differs from CHECKSUMS: a merged migration is never edited, so write a new one"
    );
    for pair in MIGRATIONS.windows(2) {
        assert!(
            pair[0].version() < pair[1].version(),
            "{} is out of order",
            pair[1].file
        );
    }
}

#[test]
fn every_role_and_the_database_bound_a_transaction_and_the_reader_reads_only_the_read_schema() {
    let db = Db::new();
    let settings: Vec<(String, Vec<String>)> = db
        .rt
        .block_on(async {
            let mut conn = PgConnection::connect_with(&admin().expect("the test server")).await?;
            sqlx::query_as(
                "SELECT coalesce(r.rolname, 'database ' || d.datname), s.setconfig
                 FROM pg_db_role_setting s
                 LEFT JOIN pg_roles r ON r.oid = s.setrole
                 LEFT JOIN pg_database d ON d.oid = s.setdatabase
                 WHERE r.rolname IN ('temet_work', 'temet_work_read') OR d.datname = $1
                 ORDER BY 1",
            )
            .bind(template())
            .fetch_all(&mut conn)
            .await
        })
        .expect("the settings");
    for who in [
        "temet_work".to_string(),
        "temet_work_read".to_string(),
        format!("database {}", template()),
    ] {
        assert!(
            settings
                .iter()
                .any(|(w, s)| *w == who && s.iter().any(|c| c.starts_with("transaction_timeout="))),
            "{who} has no transaction_timeout: {settings:?}"
        );
    }

    let mut conn = db.conn();
    let try_as_reader = |conn: &mut sqlx::PgConnection, sql: &str| -> Result<(), String> {
        db.rt.block_on(async {
            sqlx::raw_sql("RESET ROLE")
                .execute(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;
            sqlx::raw_sql("SET ROLE temet_work_read")
                .execute(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;
            // mike-keep: rust-sql-from-string every statement here is a literal in this test, formatted only with a fixed view name
            let out = sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_string()))
                .execute(&mut *conn)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string());
            sqlx::raw_sql("RESET ROLE")
                .execute(&mut *conn)
                .await
                .map_err(|e| e.to_string())?;
            out
        })
    };
    for view in ["issues", "notes", "decisions", "events"] {
        try_as_reader(
            &mut conn,
            &format!("SELECT * FROM temet_work_read.{view} LIMIT 1"),
        )
        .unwrap_or_else(|e| panic!("the reader cannot read {view}: {e}"));
    }
    for (what, sql) in [
        (
            "read the notes table",
            "SELECT * FROM temet_work.notes LIMIT 1",
        ),
        (
            "read the events table",
            "SELECT * FROM temet_work.events LIMIT 1",
        ),
        ("read the claims", "SELECT * FROM temet_work.claims LIMIT 1"),
        (
            "write through a view",
            "UPDATE temet_work_read.notes SET kind = 'finding'",
        ),
        ("write a table", "DELETE FROM temet_work.notes"),
    ] {
        let err = try_as_reader(&mut conn, sql).expect_err(what);
        assert!(err.contains("permission denied"), "{what}: {err}");
    }
}

const WAITS: Migration = Migration {
    file: "20991231000000_waits.sql",
    sql: "ALTER TABLE temet_work.issues ADD COLUMN waited int",
};

const WITH_WAITS: &[Migration] = &[MIGRATIONS[0], MIGRATIONS[1], WAITS];

#[test]
fn a_database_missing_a_migration_is_refused_by_name_and_migrated_once_no_lock_holds_it_back() {
    let db = Db::new();
    db.rt
        .block_on(ready(&db.options()))
        .expect("a database with every migration is ready");
    let err = db
        .rt
        .block_on(ready_with(&db.options(), WITH_WAITS))
        .expect_err("a database without the newer migration is refused")
        .to_string();
    assert!(err.contains(WAITS.file), "{err}");
    assert!(err.contains("temet-workd migrate"), "{err}");

    let mut holder = db.conn();
    db.rt
        .block_on(
            sqlx::raw_sql("SELECT pg_advisory_lock(hashtext('temet_work_migrations'))")
                .execute(&mut holder),
        )
        .expect("another process holds the migrations lock");
    let started = Instant::now();
    let err = db
        .rt
        .block_on(migrate_waiting(
            &db.options(),
            WITH_WAITS,
            Duration::ZERO,
            TABLE_WAIT,
        ))
        .expect_err("it gave up")
        .to_string();
    let took = started.elapsed();
    assert!(err.contains("held the migrations lock"), "{err}");
    assert!(took < Duration::from_secs(3), "it gave up after {took:?}");
    let _ = db.rt.block_on(holder.close());

    let mut reader = db.conn();
    db.rt
        .block_on(
            sqlx::raw_sql("BEGIN; SELECT count(*) FROM temet_work.issues").execute(&mut reader),
        )
        .expect("a reader holds the table");
    assert_eq!(
        TABLE_WAIT,
        Duration::from_secs(1),
        "a migration waits a second for a table"
    );
    let table_wait = Duration::from_millis(100);
    let started = Instant::now();
    let failed = db.rt.block_on(migrate_waiting(
        &db.options(),
        WITH_WAITS,
        LOCK_WAIT,
        table_wait,
    ));
    let took = started.elapsed();
    let err = failed
        .expect_err("the migration waited for the reader")
        .to_string();
    assert!(err.contains("lock timeout"), "{err}");
    assert!(
        took >= table_wait && took < Duration::from_secs(3),
        "it gave up after {took:?}"
    );
    db.rt
        .block_on(sqlx::raw_sql("ROLLBACK").execute(&mut reader))
        .expect("the reader lets go");
    let _ = db.rt.block_on(reader.close());

    let applied = db
        .rt
        .block_on(migrate_with(&db.options(), WITH_WAITS))
        .expect("it applies once no lock holds it back");
    assert_eq!(applied, [WAITS.file]);
    db.rt
        .block_on(ready_with(&db.options(), WITH_WAITS))
        .expect("ready once migrated");
}
