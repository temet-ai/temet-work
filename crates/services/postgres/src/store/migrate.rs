//! The migrations, embedded in the binary, and [`migrate`], the one command that
//! applies them. Each file runs in a transaction of its own with short lock and
//! transaction timeouts, unless its first line is `-- no-transaction`.

use sha2::{Digest, Sha256};
use sqlx::Connection;
use sqlx::postgres::{PgConnectOptions, PgConnection};

/// One migration: its file's name, which starts with the time it was written
/// (`YYYYMMDDHHMMSS_`), and its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Migration {
    /// The file's name, `20261202180000_initial.sql`.
    pub file: &'static str,
    /// Its SQL.
    pub sql: &'static str,
}

impl Migration {
    /// Its version: the time its name starts with.
    pub fn version(&self) -> &'static str {
        self.file.split('_').next().unwrap_or(self.file)
    }

    /// The SHA-256 digest of its text, in hex.
    pub fn checksum(&self) -> String {
        checksum(self.sql.as_bytes())
    }

    /// Whether it runs outside a transaction.
    pub fn no_transaction(&self) -> bool {
        self.sql.starts_with("-- no-transaction")
    }
}

/// The SHA-256 digest of `bytes`, in hex.
pub fn checksum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Every migration this build has, oldest first.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        file: "20261202180000_initial.sql",
        sql: include_str!("../../migrations/20261202180000_initial.sql"),
    },
    Migration {
        file: "20261202200000_read_schema.sql",
        sql: include_str!("../../migrations/20261202200000_read_schema.sql"),
    },
    Migration {
        file: "20261203120000_limit_facts.sql",
        sql: include_str!("../../migrations/20261203120000_limit_facts.sql"),
    },
    Migration {
        file: "20261203140000_usage_facts.sql",
        sql: include_str!("../../migrations/20261203140000_usage_facts.sql"),
    },
    Migration {
        file: "20261203180000_account_facts.sql",
        sql: include_str!("../../migrations/20261203180000_account_facts.sql"),
    },
    Migration {
        file: "20261203200000_issue_workflows.sql",
        sql: include_str!("../../migrations/20261203200000_issue_workflows.sql"),
    },
    Migration {
        file: "20261203210000_issue_steps.sql",
        sql: include_str!("../../migrations/20261203210000_issue_steps.sql"),
    },
    Migration {
        file: "20261204010000_client_records.sql",
        sql: include_str!("../../migrations/20261204010000_client_records.sql"),
    },
    Migration {
        file: "20261204020000_client_leases.sql",
        sql: include_str!("../../migrations/20261204020000_client_leases.sql"),
    },
    Migration {
        file: "20261205120000_variant_facts.sql",
        sql: include_str!("../../migrations/20261205120000_variant_facts.sql"),
    },
    Migration {
        file: "20261206120000_experiments.sql",
        sql: include_str!("../../migrations/20261206120000_experiments.sql"),
    },
    Migration {
        file: "20261207120000_eval_cases.sql",
        sql: include_str!("../../migrations/20261207120000_eval_cases.sql"),
    },
    Migration {
        file: "20261207130000_offering_facts.sql",
        sql: include_str!("../../migrations/20261207130000_offering_facts.sql"),
    },
    Migration {
        file: "20261210120000_milestone_run_facts.sql",
        sql: include_str!("../../migrations/20261210120000_milestone_run_facts.sql"),
    },
    Migration {
        file: "20261210140000_question_decisions.sql",
        sql: include_str!("../../migrations/20261210140000_question_decisions.sql"),
    },
    Migration {
        file: "20261211180000_launch_safety_facts.sql",
        sql: include_str!("../../migrations/20261211180000_launch_safety_facts.sql"),
    },
    Migration {
        file: "20261212120000_launch_safety_boundary.sql",
        sql: include_str!("../../migrations/20261212120000_launch_safety_boundary.sql"),
    },
    Migration {
        file: "20261212150000_record_revision_facts.sql",
        sql: include_str!("../../migrations/20261212150000_record_revision_facts.sql"),
    },
    Migration {
        file: "20261212170000_repository_feed.sql",
        sql: include_str!("../../migrations/20261212170000_repository_feed.sql"),
    },
    Migration {
        file: "20261212170001_repository_change_ids.sql",
        sql: include_str!("../../migrations/20261212170001_repository_change_ids.sql"),
    },
    Migration {
        file: "20261212170002_repository_change_history.sql",
        sql: include_str!("../../migrations/20261212170002_repository_change_history.sql"),
    },
    Migration {
        file: "20261212235500_write_acceptance.sql",
        sql: include_str!("../../migrations/20261212235500_write_acceptance.sql"),
    },
    Migration {
        file: "20261212235600_schedule_facts.sql",
        sql: include_str!("../../migrations/20261212235600_schedule_facts.sql"),
    },
    Migration {
        file: "20261213081500_merge_and_slot_facts.sql",
        sql: include_str!("../../migrations/20261213081500_merge_and_slot_facts.sql"),
    },
    Migration {
        file: "20261213090000_summary_facts.sql",
        sql: include_str!("../../migrations/20261213090000_summary_facts.sql"),
    },
    Migration {
        file: "20261213110000_schedule_runs.sql",
        sql: include_str!("../../migrations/20261213110000_schedule_runs.sql"),
    },
    Migration {
        file: "20261214160000_notices.sql",
        sql: include_str!("../../migrations/20261214160000_notices.sql"),
    },
    Migration {
        file: "20261214180000_schedule_reports.sql",
        sql: include_str!("../../migrations/20261214180000_schedule_reports.sql"),
    },
    Migration {
        file: "20261215120000_machine_listings.sql",
        sql: include_str!("../../migrations/20261215120000_machine_listings.sql"),
    },
    Migration {
        file: "20261220170000_project_pauses.sql",
        sql: include_str!("../../migrations/20261220170000_project_pauses.sql"),
    },
];

/// The digest of every migration together: a database made from them is the
/// same wherever their digests are.
pub fn digest() -> String {
    let all: String = MIGRATIONS
        .iter()
        .map(|m| format!("{} {}\n", m.file, m.checksum()))
        .collect();
    checksum(all.as_bytes())
}

/// The migrations of `embedded` a database that has applied `applied` (version and checksum)
/// still lacks, oldest first. It refuses one where an applied migration changed or the newest
/// applied sorts after one it lacks, and accepts one migrated by a newer build.
pub fn pending<'a>(
    applied: &[(String, String)],
    embedded: &'a [Migration],
) -> Result<Vec<&'a Migration>, String> {
    for (version, sum) in applied {
        if let Some(m) = embedded.iter().find(|m| m.version() == version)
            && m.checksum() != *sum
        {
            return Err(format!(
                "migration {} was changed after it was applied: a merged migration is never edited",
                m.file
            ));
        }
    }
    let newest = applied.iter().map(|(v, _)| v.as_str()).max();
    let lacking: Vec<&Migration> = embedded
        .iter()
        .filter(|m| !applied.iter().any(|(v, _)| v == m.version()))
        .collect();
    if let Some(newest) = newest
        && let Some(early) = lacking.iter().find(|m| m.version() < newest)
    {
        return Err(format!(
            "migration {} sorts before {newest}, the newest this database has applied: rename it with a later time",
            early.file
        ));
    }
    Ok(lacking)
}

/// Why migrating failed.
#[derive(Debug)]
pub struct MigrateError(pub String);

impl std::fmt::Display for MigrateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for MigrateError {}

fn failed(what: &str) -> impl Fn(sqlx::Error) -> MigrateError + '_ {
    move |e| MigrateError(format!("{what}: {e}"))
}

/// Applies the migrations the database at `options` lacks, oldest first, and
/// gives the files it applied.
pub async fn migrate(options: &PgConnectOptions) -> Result<Vec<&'static str>, MigrateError> {
    migrate_with(options, MIGRATIONS).await
}

/// Refuses the database at `options` when it lacks a migration of `list`,
/// naming the first and saying how to apply it.
pub async fn ready_with(
    options: &PgConnectOptions,
    list: &'static [Migration],
) -> Result<(), MigrateError> {
    let done = applied(options).await?;
    let lacking = pending(&done, list).map_err(MigrateError)?;
    match lacking.first() {
        None => Ok(()),
        Some(m) => Err(MigrateError(format!(
            "the database lacks the migration {} ({} of this build's {} not applied): run \
             temet-workd migrate with the same --config first",
            m.file,
            lacking.len(),
            list.len()
        ))),
    }
}

/// [`ready_with`] this build's migrations.
pub async fn ready(options: &PgConnectOptions) -> Result<(), MigrateError> {
    ready_with(options, MIGRATIONS).await
}

/// The ledger of applied migrations, made when it is not there.
const LEDGER: &str = "CREATE TABLE IF NOT EXISTS public.temet_work_migrations (
    version text PRIMARY KEY,
    file text NOT NULL,
    checksum text NOT NULL,
    applied_at timestamptz NOT NULL DEFAULT now()
)";

/// The applied migrations of the database at `options`, as version and
/// checksum; none when it was never migrated.
pub async fn applied(options: &PgConnectOptions) -> Result<Vec<(String, String)>, MigrateError> {
    let mut conn = PgConnection::connect_with(options)
        .await
        .map_err(failed("connecting"))?;
    let there: Option<String> =
        sqlx::query_scalar("SELECT to_regclass('public.temet_work_migrations')::text")
            .fetch_one(&mut conn)
            .await
            .map_err(failed("reading the ledger"))?;
    if there.is_none() {
        return Ok(Vec::new());
    }
    sqlx::query_as("SELECT version, checksum FROM public.temet_work_migrations ORDER BY version")
        .fetch_all(&mut conn)
        .await
        .map_err(failed("reading the ledger"))
}

/// How long a migrate waits for another process's migrations lock before it gives up.
pub const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// How long a migration waits for a lock on a table before it gives up.
pub const TABLE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Applies the migrations of `list` the database lacks: [`migrate`] with
/// another list, for tests.
pub async fn migrate_with(
    options: &PgConnectOptions,
    list: &'static [Migration],
) -> Result<Vec<&'static str>, MigrateError> {
    migrate_waiting(options, list, LOCK_WAIT, TABLE_WAIT).await
}

/// [`migrate_with`], giving up when another process holds the migrations lock for `wait`
/// or a migration waits on a table's lock for `table_wait`.
pub async fn migrate_waiting(
    options: &PgConnectOptions,
    list: &'static [Migration],
    wait: std::time::Duration,
    table_wait: std::time::Duration,
) -> Result<Vec<&'static str>, MigrateError> {
    let mut conn = PgConnection::connect_with(options)
        .await
        .map_err(failed("connecting"))?;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let took: bool =
            sqlx::query_scalar("SELECT pg_try_advisory_lock(hashtext('temet_work_migrations'))")
                .fetch_one(&mut conn)
                .await
                .map_err(failed("taking the migrations lock"))?;
        if took {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(MigrateError(format!(
                "another process has held the migrations lock for {} s; it may be stuck \
                 applying one: see pg_locks for the advisory lock and stop that session",
                wait.as_secs()
            )));
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let result = apply(&mut conn, list, table_wait).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock(hashtext('temet_work_migrations'))")
        .execute(&mut conn)
        .await;
    result
}

async fn apply(
    conn: &mut PgConnection,
    list: &'static [Migration],
    table_wait: std::time::Duration,
) -> Result<Vec<&'static str>, MigrateError> {
    sqlx::query(LEDGER)
        .execute(&mut *conn)
        .await
        .map_err(failed("making the ledger"))?;
    let lock_timeout = format!("{}ms", table_wait.as_millis());
    let applied: Vec<(String, String)> = sqlx::query_as(
        "SELECT version, checksum FROM public.temet_work_migrations ORDER BY version",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(failed("reading the ledger"))?;
    let mut done = Vec::new();
    for m in pending(&applied, list).map_err(MigrateError)? {
        let what = format!("migration {}", m.file);
        let record = sqlx::query(
            "INSERT INTO public.temet_work_migrations (version, file, checksum) VALUES ($1, $2, $3)",
        )
        .bind(m.version())
        .bind(m.file)
        .bind(m.checksum());
        sqlx::query("SELECT set_config('lock_timeout', $1, false)")
            .bind(&lock_timeout)
            .execute(&mut *conn)
            .await
            .map_err(failed(&what))?;
        if m.no_transaction() {
            sqlx::raw_sql("SET transaction_timeout = 0; SET statement_timeout = '60s'")
                .execute(&mut *conn)
                .await
                .map_err(failed(&what))?;
            sqlx::raw_sql(m.sql)
                .execute(&mut *conn)
                .await
                .map_err(failed(&what))?;
            record.execute(&mut *conn).await.map_err(failed(&what))?;
        } else {
            sqlx::raw_sql("SET transaction_timeout = '5s'; SET statement_timeout = 0")
                .execute(&mut *conn)
                .await
                .map_err(failed(&what))?;
            let mut tx = conn.begin().await.map_err(failed(&what))?;
            sqlx::raw_sql(m.sql)
                .execute(&mut *tx)
                .await
                .map_err(failed(&what))?;
            record.execute(&mut *tx).await.map_err(failed(&what))?;
            tx.commit().await.map_err(failed(&what))?;
        }
        done.push(m.file);
    }
    sqlx::raw_sql("RESET lock_timeout; RESET transaction_timeout; RESET statement_timeout")
        .execute(&mut *conn)
        .await
        .map_err(failed("resetting the timeouts"))?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Migration = Migration {
        file: "20261202180000_a.sql",
        sql: "SELECT 1",
    };
    const B: Migration = Migration {
        file: "20261203090000_b.sql",
        sql: "SELECT 2",
    };

    fn had(m: &Migration) -> (String, String) {
        (m.version().to_string(), m.checksum())
    }

    #[test]
    fn a_database_lacks_what_it_has_not_applied() {
        assert_eq!(pending(&[], &[A, B]).unwrap(), [&A, &B]);
        assert_eq!(pending(&[had(&A)], &[A, B]).unwrap(), [&B]);
        assert!(pending(&[had(&A), had(&B)], &[A, B]).unwrap().is_empty());
    }

    #[test]
    fn a_newer_builds_migrations_are_left_alone() {
        assert!(pending(&[had(&A), had(&B)], &[A]).unwrap().is_empty());
    }

    #[test]
    fn a_migration_merged_out_of_order_is_refused() {
        let err = pending(&[had(&B)], &[A, B]).unwrap_err();
        assert!(
            err.contains("20261202180000_a.sql sorts before 20261203090000"),
            "{err}"
        );
    }

    #[test]
    fn a_migration_changed_after_it_was_applied_is_refused() {
        let edited = (A.version().to_string(), checksum(b"SELECT 3"));
        let err = pending(&[edited], &[A, B]).unwrap_err();
        assert!(err.contains("was changed after it was applied"), "{err}");
    }
}
