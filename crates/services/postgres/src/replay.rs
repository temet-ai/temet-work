//! A replay's own database on a Postgres server: named for the host, pid and time that
//! made it, held open while the replay runs, and dropped without `FORCE`, so Postgres
//! refuses to drop one any session still uses.

use sqlx::postgres::{PgConnectOptions, PgConnection};
use sqlx::{Connection, Row};

/// How old a replay's database of another host must be before a later replay drops it.
pub const LEFT_BEHIND_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// What every replay database's name starts with.
pub const PREFIX: &str = "temet_work_replay_";

/// A replay database's name, parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    /// The name.
    pub name: String,
    /// The host that made it, as the name keeps it.
    pub host: String,
    /// The replay's pid.
    pub pid: u32,
    /// When it was made, in milliseconds since 1970.
    pub ms: u64,
}

/// `host` as a name keeps it: lower case, each character but a-z and 0-9 made `_`, and
/// at most 20 characters.
pub fn host_part(host: &str) -> String {
    host.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '_'
            }
        })
        .take(20)
        .collect()
}

/// The database name of the replay `pid` on `host`, made at `ms`.
pub fn name(host: &str, pid: u32, ms: u64) -> String {
    format!("{PREFIX}{}_{pid}_{ms}", host_part(host))
}

/// A replay database's name read from the right, or none for any other name.
pub fn parse(name: &str) -> Option<Left> {
    let rest = name.strip_prefix(PREFIX)?;
    let mut parts = rest.rsplitn(3, '_');
    let ms = parts.next()?.parse().ok()?;
    let pid = parts.next()?.parse().ok()?;
    let host = parts.next()?.to_string();
    Some(Left {
        name: name.to_string(),
        host,
        pid,
        ms,
    })
}

fn err(what: &str) -> impl Fn(sqlx::Error) -> String + '_ {
    move |e| format!("the replay's database server: {what}: {e}")
}

/// A statement naming a database, which no parameter can: each name is checked by
/// [`parse`], so it holds only a-z, 0-9 and `_`.
fn named(sql: String) -> sqlx::RawSql {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
}

fn checked(name: &str) -> Result<(), String> {
    let plain = name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if plain && parse(name).is_some() {
        Ok(())
    } else {
        Err(format!("{name} is not a replay database's name"))
    }
}

/// Whether the server's user may make a database.
pub async fn may_create(server: &PgConnectOptions) -> Result<bool, String> {
    let mut conn = PgConnection::connect_with(server)
        .await
        .map_err(err("connecting"))?;
    sqlx::query("SELECT rolcreatedb OR rolsuper FROM pg_roles WHERE rolname = current_user")
        .fetch_one(&mut conn)
        .await
        .map(|r| r.get::<bool, _>(0))
        .map_err(err("reading the user's rights"))
}

/// Makes the database `name`, copied from `template` when one is named.
pub async fn create(
    server: &PgConnectOptions,
    name: &str,
    template: Option<&str>,
) -> Result<(), String> {
    checked(name)?;
    let mut conn = PgConnection::connect_with(server)
        .await
        .map_err(err("connecting"))?;
    let from = template
        .filter(|t| t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(|t| format!(" TEMPLATE {t} STRATEGY FILE_COPY"))
        .unwrap_or_default();
    named(format!("CREATE DATABASE {name}{from}"))
        .execute(&mut conn)
        .await
        .map_err(err("making the replay's database"))?;
    Ok(())
}

/// An open connection to a replay's database, which keeps it from being dropped.
pub struct Hold(PgConnection);

impl Hold {
    /// Closes it.
    pub async fn close(self) {
        let _ = self.0.close().await;
    }
}

/// Opens a connection to the database `name`, held until closed.
pub async fn hold(server: &PgConnectOptions, name: &str) -> Result<Hold, String> {
    checked(name)?;
    PgConnection::connect_with(&server.clone().database(name))
        .await
        .map(Hold)
        .map_err(err("holding the replay's database"))
}

/// Drops the database `name` without `FORCE`: Postgres refuses while a session uses it.
pub async fn drop(server: &PgConnectOptions, name: &str) -> Result<(), String> {
    checked(name)?;
    let mut conn = PgConnection::connect_with(server)
        .await
        .map_err(err("connecting"))?;
    named(format!("DROP DATABASE IF EXISTS {name}"))
        .execute(&mut conn)
        .await
        .map_err(|e| format!("dropping {name}: {e}"))?;
    Ok(())
}

/// Every replay database on the server.
pub async fn left_behind(server: &PgConnectOptions) -> Result<Vec<Left>, String> {
    let mut conn = PgConnection::connect_with(server)
        .await
        .map_err(err("connecting"))?;
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT datname::text FROM pg_database WHERE datname LIKE 'temet\\_work\\_replay\\_%'",
    )
    .fetch_all(&mut conn)
    .await
    .map_err(err("listing replay databases"))?;
    Ok(names.iter().filter_map(|n| parse(n)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_reads_back_from_the_right_and_stays_within_63() {
        let n = name("Sto-Lat.example.com", 4242, 1_796_464_094_719);
        assert_eq!(
            n,
            "temet_work_replay_sto_lat_example_com_4242_1796464094719"
        );
        let left = parse(&n).expect("parsed");
        assert_eq!(
            (left.host.as_str(), left.pid, left.ms),
            ("sto_lat_example_com", 4242, 1_796_464_094_719)
        );
        let long = name(&"a".repeat(80), u32::MAX, u64::MAX);
        assert!(long.len() <= 63, "{} {long}", long.len());
        assert_eq!(parse(&long).map(|l| l.host.len()), Some(20));
        assert_eq!(parse("tw_t_1_2_3"), None);
        assert_eq!(parse("temet_work_replay_x_y_z"), None);
        assert!(checked("temet_work_replay_a_1_2; DROP").is_err());
    }
}
