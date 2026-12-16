//! Databases of their own for this crate's tests and measurements, on the test
//! server at `TEMET_WORK_TEST_DATABASE`, each copied from a template made once from
//! the migrations. A test that cannot reach the server fails.

use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{ConnectOptions, Connection};

use super::migrate;

/// The variable that names the test server.
pub const VAR: &str = "TEMET_WORK_TEST_DATABASE";

/// How old a test's database must be before a later run drops it as left
/// behind, in seconds.
const LEFT_BEHIND_SECS: u64 = 600;

/// Waits for the server to finish closing the test's last connection.
pub async fn wait_for_disconnect(server: &PgConnectOptions, name: &str) -> Result<(), String> {
    crate::replay::wait_for_disconnect(server, name).await
}

/// A database of a test's own, dropped by [`TestDb::drop`].
pub struct TestDb {
    admin: PgConnectOptions,
    name: String,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn err(what: &str) -> impl Fn(sqlx::Error) -> String + '_ {
    move |e| format!("the test server ({VAR}): {what}: {e}")
}

/// A statement naming a database, which no parameter can: every name here is
/// made by this module from digits and a hex digest.
fn named(sql: String) -> sqlx::RawSql {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
}

/// The test server's address.
pub fn admin() -> Result<PgConnectOptions, String> {
    let url = std::env::var(VAR).map_err(|_| {
        format!("{VAR} is not set: run scripts/test-postgres up, and run the tests through cargo")
    })?;
    PgConnectOptions::from_str(&url)
        .map(|o| o.disable_statement_logging())
        .map_err(|e| format!("{VAR}: {e}"))
}

/// The template's name: from the migrations' digest, so a change to them makes
/// a new one.
pub fn template() -> String {
    format!("tw_tpl_{}", &migrate::digest()[..16])
}

/// The template's name, once the server has it, for a test that copies it itself.
pub async fn made_template() -> Result<String, String> {
    let admin = admin()?;
    let mut conn = PgConnection::connect_with(&admin)
        .await
        .map_err(err("connecting"))?;
    template_on(&mut conn, &admin).await
}

/// [`made_template`] on `conn`, one process at a time.
async fn template_on(conn: &mut PgConnection, admin: &PgConnectOptions) -> Result<String, String> {
    let tpl = template();
    sqlx::query("SELECT pg_advisory_lock(hashtext('temet_work_test_template'))")
        .execute(&mut *conn)
        .await
        .map_err(err("waiting for the template"))?;
    let made = make_template(conn, admin, &tpl).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock(hashtext('temet_work_test_template'))")
        .execute(&mut *conn)
        .await;
    made.map(|()| tpl)
}

impl TestDb {
    /// A new database copied from the template, making the template first
    /// when this is the first test since the migrations changed.
    pub async fn new() -> Result<Self, String> {
        let admin = admin()?;
        let mut conn = PgConnection::connect_with(&admin)
            .await
            .map_err(err("connecting"))?;
        let tpl = template_on(&mut conn, &admin).await?;
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let name = format!(
            "tw_t_{}_{}_{}",
            now_secs(),
            std::process::id(),
            COUNT.fetch_add(1, Ordering::SeqCst)
        );
        named(format!(
            "CREATE DATABASE {name} TEMPLATE {tpl} STRATEGY FILE_COPY"
        ))
        .execute(&mut conn)
        .await
        .map_err(err("copying the template"))?;
        Ok(Self { admin, name })
    }

    /// Its address.
    pub fn options(&self) -> PgConnectOptions {
        self.admin.clone().database(&self.name)
    }

    /// Its address, for a daemon a test starts: the test server's, naming
    /// this database.
    pub fn url(&self) -> Result<String, String> {
        let server = std::env::var(VAR).map_err(|_| format!("{VAR} is not set"))?;
        let base = server.split('?').next().unwrap_or(&server);
        let (at, _) = base
            .rsplit_once('/')
            .filter(|(at, _)| at.contains("://"))
            .ok_or_else(|| format!("{VAR} names no database"))?;
        Ok(format!("{at}/{}", self.name))
    }

    /// Takes every applied migration off its ledger, as a database that was
    /// never migrated holds them, for a test of a daemon that refuses one.
    pub async fn forget_migrations(&self) -> Result<(), String> {
        let mut conn = PgConnection::connect_with(&self.options())
            .await
            .map_err(err("connecting"))?;
        sqlx::raw_sql("DELETE FROM public.temet_work_migrations")
            .execute(&mut conn)
            .await
            .map_err(err("emptying the ledger"))?;
        Ok(())
    }

    /// How many events of a kind matching `kind` (a `LIKE` pattern, so `%`
    /// counts every event) it keeps.
    pub async fn events_of(&self, kind: &str) -> Result<i64, String> {
        let mut conn = PgConnection::connect_with(&self.options())
            .await
            .map_err(err("connecting"))?;
        sqlx::query_scalar("SELECT count(*) FROM temet_work.events WHERE kind LIKE $1")
            .bind(kind)
            .fetch_one(&mut conn)
            .await
            .map_err(err("counting events"))
    }

    /// How many times a statement whose text holds `pattern` (a `LIKE`
    /// pattern) was run on it, as `pg_stat_statements` counts.
    pub async fn calls_like(&self, pattern: &str) -> Result<i64, String> {
        let mut conn = PgConnection::connect_with(&self.options())
            .await
            .map_err(err("connecting"))?;
        sqlx::query_scalar(
            "SELECT coalesce(sum(calls), 0)::bigint FROM pg_stat_statements
             WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())
               AND query LIKE $1 AND query NOT LIKE '%pg_stat_statements%'",
        )
        .bind(pattern)
        .fetch_one(&mut conn)
        .await
        .map_err(err("counting statements"))
    }

    /// Its name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Drops it, ending any connection still on it and waiting for the server to close
    /// each one first.
    pub async fn drop(self) -> Result<(), String> {
        let mut conn = PgConnection::connect_with(&self.admin)
            .await
            .map_err(err("connecting"))?;
        sqlx::query("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = $1")
            .bind(&self.name)
            .execute(&mut conn)
            .await
            .map_err(err("ending a test's connections"))?;
        let _ = wait_for_disconnect(&self.admin, &self.name).await;
        named(format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        ))
        .execute(&mut conn)
        .await
        .map_err(err("dropping a test's database"))?;
        Ok(())
    }
}

async fn make_template(
    conn: &mut PgConnection,
    admin: &PgConnectOptions,
    tpl: &str,
) -> Result<(), String> {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT datname FROM pg_database WHERE datname LIKE 'tw\\_t\\_%'")
            .fetch_all(&mut *conn)
            .await
            .map_err(err("listing databases"))?;
    for name in names {
        let made: u64 = name
            .split('_')
            .nth(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(u64::MAX);
        if made.saturating_add(LEFT_BEHIND_SECS) < now_secs() {
            let _ = named(format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
                .execute(&mut *conn)
                .await;
        }
    }
    let there: Option<String> =
        sqlx::query_scalar("SELECT datname::text FROM pg_database WHERE datname = $1")
            .bind(tpl)
            .fetch_optional(&mut *conn)
            .await
            .map_err(err("finding the template"))?;
    if there.is_some() {
        return Ok(());
    }
    let building = format!("{tpl}_building");
    named(format!("DROP DATABASE IF EXISTS {building} WITH (FORCE)"))
        .execute(&mut *conn)
        .await
        .map_err(err("dropping a half-made template"))?;
    named(format!("CREATE DATABASE {building}"))
        .execute(&mut *conn)
        .await
        .map_err(err("making the template"))?;
    let at = admin.clone().database(&building);
    migrate::migrate(&at)
        .await
        .map_err(|e| format!("the test server ({VAR}): migrating the template: {e}"))?;
    {
        let mut t = PgConnection::connect_with(&at)
            .await
            .map_err(err("connecting to the template"))?;
        sqlx::query("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
            .execute(&mut t)
            .await
            .map_err(err("adding pg_stat_statements"))?;
        t.close().await.map_err(err("leaving the template"))?;
    }
    named(format!("ALTER DATABASE {building} RENAME TO {tpl}"))
        .execute(&mut *conn)
        .await
        .map_err(err("naming the template"))?;
    Ok(())
}
