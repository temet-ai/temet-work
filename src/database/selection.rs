use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use postgres::store::{PgConnectOptions, PgStore};
use store::Store;

use crate::token::{self, Wrote};

const USAGE: &str =
    "usage: temet-work database start [--port 5432] [--name temet-work-pg] | use URL | status";
const PROVISION: &str = include_str!("provision.sh");

/// Runs a local database command without contacting the daemon.
pub fn command(args: &[String]) -> Result<String, String> {
    let path = super::selection_path();
    match args {
        [start, flags @ ..] if start == "start" => {
            let (name, port) = settings(flags)?;
            provision(&path, name, port, Command::new("bash"), probe)
        }
        [select, url] if select == "use" => select_database(&path, url, true, probe),
        [status] if status == "status" => {
            if !path.exists() {
                return Err(format!(
                    "No database is selected in {}. Run temet-work database start or \
                     temet-work database use URL.",
                    path.display()
                ));
            }
            let url = super::address(&format!("file:{}", path.display()))?;
            check(&url, probe)
        }
        _ => Err(USAGE.into()),
    }
}

fn settings(flags: &[String]) -> Result<(&str, u16), String> {
    let mut name = None;
    let mut port = None;
    for pair in flags.chunks(2) {
        match pair {
            [key, value]
                if key == "--name"
                    && name.is_none()
                    && value.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && value
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)) =>
            {
                name = Some(value.as_str());
            }
            [key, value]
                if key == "--port"
                    && port.is_none()
                    && value.bytes().all(|b| b.is_ascii_digit()) =>
            {
                port = Some(value.parse::<u16>().ok().filter(|p| *p != 0).ok_or(USAGE)?);
            }
            _ => return Err(USAGE.into()),
        }
    }
    Ok((name.unwrap_or("temet-work-pg"), port.unwrap_or(5432)))
}

fn provision(
    path: &Path,
    name: &str,
    port: u16,
    mut bash: Command,
    ping: impl FnOnce(&PgConnectOptions) -> bool,
) -> Result<String, String> {
    let mut child = bash
        .args(["-s", "--", name, &port.to_string()])
        .env_remove("BASH_ENV")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "Cannot start Bash. Install Bash and check PATH.")?;
    let sent = child
        .stdin
        .take()
        .expect("piped")
        .write_all(PROVISION.as_bytes());
    let result = child
        .wait_with_output()
        .map_err(|_| "Cannot read the PostgreSQL setup result.")?;
    if !result.status.success() || sent.is_err() {
        let error = String::from_utf8_lossy(&result.stderr);
        return Err(error
            .lines()
            .find_map(|line| line.strip_prefix("database: "))
            .unwrap_or("PostgreSQL setup failed. Check Bash, Docker or Podman and OpenSSL.")
            .to_string());
    }
    let file = path
        .with_file_name("postgres")
        .join(name)
        .join("temet_work");
    let password = super::address(&format!("file:{}", file.display()))?;
    let url = format!("postgres://temet_work:{password}@127.0.0.1:{port}/temet_work");
    select_database(path, &url, false, ping)
}

fn select_database(
    path: &Path,
    url: &str,
    replace: bool,
    ping: impl FnOnce(&PgConnectOptions) -> bool,
) -> Result<String, String> {
    let status = check(url, ping)?;
    if token::stage(path, format!("{url}\n").as_bytes())?.place(replace)? == Wrote::There {
        Ok(format!(
            "{status}. Kept the selection in {}. Run temet-work database status to check it.",
            path.display()
        ))
    } else {
        Ok(format!(
            "{status}. Saved the selection in {}.",
            path.display()
        ))
    }
}

fn check(url: &str, ping: impl FnOnce(&PgConnectOptions) -> bool) -> Result<String, String> {
    if !(url.starts_with("postgres://") || url.starts_with("postgresql://"))
        || url.contains(char::is_whitespace)
    {
        return Err("Give a PostgreSQL URL with the database name.".into());
    }
    let options = postgres::store::options(url).map_err(|e| e.to_string())?;
    let database = options
        .get_database()
        .unwrap_or_else(|| options.get_username());
    let host = options
        .get_socket()
        .and_then(|p| p.to_str())
        .unwrap_or_else(|| options.get_host());
    let endpoint = format!("{database} at {host}:{}", options.get_port());
    if ping(&options) {
        Ok(format!("{endpoint} answers"))
    } else {
        Err(format!(
            "{endpoint} did not answer. Check the address, credentials and server."
        ))
    }
}

fn probe(options: &PgConnectOptions) -> bool {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    runtime.block_on(async {
        let Ok(store) = PgStore::open_with(options, "database") else {
            return false;
        };
        matches!(
            tokio::time::timeout(Duration::from_secs(5), store.ping()).await,
            Ok(Ok(()))
        )
    })
}

#[cfg(test)]
mod tests;
