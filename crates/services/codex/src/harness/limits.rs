//! A Codex account's usage windows, asked of Codex's app server: `codex
//! app-server` is started with its standard input and output piped, sent
//! `initialize`, `initialized`, `account/rateLimits/read` and `account/read`
//! (with `refreshToken: false`), and stopped once both answers are in, or after
//! [`DEADLINE`]. The rate limits answer holds `rateLimits.primary` and
//! `.secondary`, each with `usedPercent`, `windowDurationMins` and `resetsAt`
//! (seconds since 1970), either of which may be null. The account answer gives
//! the login's email, recorded only as a digest. The fields are those of Codex
//! 0.172.0.

use std::io::{BufRead, BufReader, Write as _};
use std::process::{Command, Stdio};
use std::time::Duration;

use ::harness::RawReading;
use serde_json::Value;

/// How long the app server may take to answer before it is stopped and the
/// read fails.
pub const DEADLINE: Duration = Duration::from_secs(10);

/// Where the readings are said to come from.
pub const SOURCE: &str = "app-server";

/// The id of the rate limits request.
const RATE_LIMITS: u64 = 2;
/// The id of the account request.
const ACCOUNT: u64 = 3;

/// The requests sent to the app server, one JSON line each.
pub fn requests() -> Vec<String> {
    [
        serde_json::json!({"id": 1, "method": "initialize",
            "params": {"clientInfo": {"name": "temet-work", "version": env!("CARGO_PKG_VERSION")}}}),
        serde_json::json!({"method": "initialized"}),
        serde_json::json!({"id": RATE_LIMITS, "method": "account/rateLimits/read"}),
        serde_json::json!({"id": ACCOUNT, "method": "account/read",
            "params": {"refreshToken": false}}),
    ]
    .iter()
    .map(Value::to_string)
    .collect()
}

/// The windows in the app server's answers `lines`, read at `now_ms`; `None`
/// until the rate limits answer is among them. A null window, or one without
/// its reset or its length, gives none.
pub fn from_app_server(
    lines: impl IntoIterator<Item = impl AsRef<str>>,
    now_ms: u64,
) -> Option<Vec<RawReading>> {
    let (mut limits, mut email) = (None, None);
    for line in lines {
        let Ok(v) = serde_json::from_str::<Value>(line.as_ref()) else {
            continue;
        };
        match v.get("id").and_then(Value::as_u64) {
            Some(RATE_LIMITS) => limits = v.pointer("/result/rateLimits").cloned(),
            Some(ACCOUNT) => {
                email = v
                    .pointer("/result/account/email")
                    .and_then(Value::as_str)
                    .map(String::from);
            }
            _ => {}
        }
    }
    let limits = limits?;
    let identity = email.as_deref().map(::harness::short_digest);
    Some(
        ["primary", "secondary"]
            .iter()
            .filter_map(|name| {
                let w = limits.get(*name)?;
                Some(RawReading {
                    window_mins: u32::try_from(w.get("windowDurationMins")?.as_u64()?).ok()?,
                    used_percent: w.get("usedPercent")?.as_f64()?,
                    resets_at_s: w.get("resetsAt")?.as_i64()?,
                    seen_ms: now_ms,
                    confirmed_ms: now_ms,
                    source: SOURCE.into(),
                    identity: identity.clone(),
                })
            })
            .collect(),
    )
}

/// Asks `codex app-server` on this machine for the account's windows at
/// `now_ms`. Fails when it cannot be started, ends before it answers, or does
/// not answer within [`DEADLINE`]; it is stopped in each case.
pub fn read(now_ms: u64) -> Result<Vec<RawReading>, String> {
    let child = Command::new("codex")
        .arg("app-server")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start codex app-server: {e}"))?;
    // Stopped on every way out of this function, an early one too.
    let mut child = Stopped(child);
    let mut stdin = child
        .0
        .stdin
        .take()
        .ok_or("codex app-server has no input")?;
    let stdout = child
        .0
        .stdout
        .take()
        .ok_or("codex app-server has no output")?;
    let (tx, rx) = std::sync::mpsc::channel();
    // The answers are read on a thread of their own, so the deadline holds
    // however the server stalls.
    std::thread::spawn(move || {
        let mut lines = Vec::new();
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            lines.push(line);
            let answered = |id: u64| {
                lines.iter().any(|l| {
                    serde_json::from_str::<Value>(l)
                        .is_ok_and(|v| v.get("id").and_then(Value::as_u64) == Some(id))
                })
            };
            if answered(RATE_LIMITS) && answered(ACCOUNT) {
                break;
            }
        }
        let _ = tx.send(lines);
    });
    let sent = requests()
        .iter()
        .try_for_each(|r| writeln!(stdin, "{r}"))
        .map_err(|e| format!("cannot write to codex app-server: {e}"));
    let lines = sent.and_then(|()| {
        rx.recv_timeout(DEADLINE).map_err(|_| {
            format!(
                "codex app-server gave no answer within {} s",
                DEADLINE.as_secs()
            )
        })
    });
    drop(stdin);
    drop(child);
    from_app_server(lines?, now_ms).ok_or_else(|| "codex app-server gave no rate limits".into())
}

/// A child that is killed and waited for when it is dropped.
struct Stopped(std::process::Child);

impl Drop for Stopped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: &str = include_str!("../../tests/fixtures/app-server.jsonl");
    const ONE: &str = include_str!("../../tests/fixtures/app-server-secondary-null.jsonl");
    /// 3 December 2026 at 12:00 UTC, in milliseconds since 1970.
    const NOW: u64 = 1_796_299_200_000;

    #[test]
    fn a_recorded_answer_gives_each_window_with_the_logins_digest() {
        let read = from_app_server(BOTH.lines(), NOW).expect("rate limits");
        let windows: Vec<(u32, f64, i64)> = read
            .iter()
            .map(|r| (r.window_mins, r.used_percent, r.resets_at_s))
            .collect();
        assert_eq!(
            windows,
            [(300, 17.0, 1_796_290_800), (10_080, 0.0, 1_796_826_433)]
        );
        let digest = ::harness::short_digest("sam.vimes@example.com");
        assert!(
            read.iter()
                .all(|r| r.identity.as_deref() == Some(digest.as_str())
                    && r.seen_ms == NOW
                    && r.confirmed_ms == NOW
                    && r.source == SOURCE)
        );
    }

    #[test]
    fn a_null_window_gives_no_reading() {
        let read = from_app_server(ONE.lines(), NOW).expect("rate limits");
        assert_eq!(
            read.iter().map(|r| r.window_mins).collect::<Vec<_>>(),
            [10_080]
        );
    }

    #[test]
    fn no_rate_limits_answer_gives_none() {
        let without: Vec<&str> = BOTH
            .lines()
            .filter(|l| !l.starts_with("{\"id\":2"))
            .collect();
        assert_eq!(from_app_server(without, NOW), None);
    }
}
