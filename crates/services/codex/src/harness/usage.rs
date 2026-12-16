//! A Codex session's context and usage, read from its rollout file
//! `sessions/YYYY/MM/DD/rollout-*.jsonl` under the folder `CODEX_HOME` names, else
//! `~/.codex`, found by its first lines (`docs/findings/session-usage.md`).

use std::io::BufRead;
use std::path::{Path, PathBuf};

use ::harness::{Reading, Session};
use serde_json::Value;

/// Where Codex keeps its files: the folder `CODEX_HOME` names, else `.codex` in
/// the home folder.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".codex")))
}

/// The reading of `session`'s rollout under `home`; none when no rollout fits
/// it, or the one that does holds no token count. A session with no folder or
/// start cannot be told from others and is not read.
pub fn read(home: &Path, session: &Session) -> Option<Reading> {
    let file = find(home, session)?;
    let lines = std::io::BufReader::new(std::fs::File::open(file).ok()?).lines();
    last_count(lines.map_while(Result::ok))
}

/// The rollout of `session` under `home`: the one its id names in `folder`,
/// when its id is known, else the earliest that fits its folder, start and
/// task. None when none does.
pub fn find(home: &Path, session: &Session) -> Option<PathBuf> {
    let folder = session.folder.as_ref()?;
    if let Some(id) = &session.session_id {
        return rollout_of(home, folder, id);
    }
    let started = session.started_ms?;
    let mut found: Option<(u64, PathBuf)> = None;
    for file in rollouts(home, started) {
        let Some(began) = fits(&file, folder, started, session.task_sha256.as_deref()) else {
            continue;
        };
        if found.as_ref().is_none_or(|(t, _)| began < *t) {
            found = Some((began, file));
        }
    }
    found.map(|(_, file)| file)
}

/// The session id the rollout `file` was written for: its `session_meta`'s
/// `payload.id`, when that is a UUID.
pub fn session_id(file: &Path) -> Option<String> {
    let first = std::io::BufReader::new(std::fs::File::open(file).ok()?)
        .lines()
        .next()?
        .ok()?;
    let meta: Value = serde_json::from_str(&first).ok()?;
    let id = meta["payload"].get("id").and_then(Value::as_str)?;
    ::harness::is_uuid(id).then(|| id.to_string())
}

/// The rollout of session `id` under `home` that ran in `folder`, whose
/// `session_meta` names that folder and that id. None for an id that is not a UUID.
pub fn rollout_of(home: &Path, folder: &Path, id: &str) -> Option<PathBuf> {
    if !::harness::is_uuid(id) {
        return None;
    }
    let ending = format!("-{id}.jsonl");
    let sessions = home.join("sessions");
    for year in entries(&sessions) {
        for month in entries(&year) {
            for day in entries(&month) {
                for file in entries(&day) {
                    let named = file
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().ends_with(&ending));
                    if named && ran_in(&file, folder) && session_id(&file).as_deref() == Some(id) {
                        return Some(file);
                    }
                }
            }
        }
    }
    None
}

/// Whether the rollout `file`'s `session_meta` names `folder` as its `cwd`.
fn ran_in(file: &Path, folder: &Path) -> bool {
    let first = std::fs::File::open(file)
        .ok()
        .and_then(|f| std::io::BufReader::new(f).lines().next())
        .and_then(Result::ok);
    let Some(meta) = first.and_then(|l| serde_json::from_str::<Value>(&l).ok()) else {
        return false;
    };
    meta["payload"]
        .get("cwd")
        .and_then(Value::as_str)
        .is_some_and(|cwd| Path::new(cwd.trim_end_matches('/')) == folder)
}

/// The rollout files in the day folders from the day before `started_ms`'s UTC
/// date on: the folders are named by the machine's own date, which can be a
/// day behind UTC's.
fn rollouts(home: &Path, started_ms: u64) -> Vec<PathBuf> {
    let from = i64::try_from(started_ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC).date())
        .and_then(|d| d.yesterday().ok())
        .map(|d| format!("{:04}/{:02}/{:02}", d.year(), d.month(), d.day()));
    let Some(from) = from else {
        return Vec::new();
    };
    let sessions = home.join("sessions");
    let mut files = Vec::new();
    for year in entries(&sessions) {
        for month in entries(&year) {
            for day in entries(&month) {
                let Ok(dated) = day.strip_prefix(&sessions) else {
                    continue;
                };
                if dated.to_string_lossy().as_ref() < from.as_str() {
                    continue;
                }
                files.extend(
                    entries(&day)
                        .into_iter()
                        .filter(|f| f.extension().is_some_and(|e| e == "jsonl")),
                );
            }
        }
    }
    files
}

/// The entries of the folder `dir`, sorted; none when it cannot be read.
pub(super) fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| r.filter_map(Result::ok).map(|e| e.path()).collect())
        .unwrap_or_default();
    all.sort();
    all
}

/// When the session in `file` began, in milliseconds since the Unix epoch, when it
/// is the agent's: it ran in `folder`, began at or after `started_ms`, is no
/// subagent's, and its first user message has the digest `task` when one is given.
fn fits(file: &Path, folder: &Path, started_ms: u64, task: Option<&str>) -> Option<u64> {
    let mut lines = std::io::BufReader::new(std::fs::File::open(file).ok()?)
        .lines()
        .map_while(Result::ok);
    let meta: Value = serde_json::from_str(&lines.next()?).ok()?;
    if meta.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    let payload = &meta["payload"];
    let cwd = payload.get("cwd").and_then(Value::as_str)?;
    if Path::new(cwd.trim_end_matches('/')) != folder {
        return None;
    }
    if payload
        .get("source")
        .is_some_and(|s| s.get("subagent").is_some())
    {
        return None;
    }
    let began = payload
        .get("timestamp")
        .and_then(Value::as_str)?
        .parse::<jiff::Timestamp>()
        .ok()?
        .as_millisecond();
    let began = u64::try_from(began).ok()?;
    if began < started_ms {
        return None;
    }
    if let Some(task) = task {
        let first = lines.find_map(|l| first_prompt(&l))?;
        if ::harness::task_sha256(&first) != task {
            return None;
        }
    }
    Some(began)
}

/// The text of a user message on a rollout line, when the line is one.
fn first_prompt(line: &str) -> Option<String> {
    if !line.contains("UserMessage") && !line.contains("user_message") {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    user_message(&v)
}

fn user_message(v: &Value) -> Option<String> {
    if v.get("type").and_then(Value::as_str) != Some("event_msg") {
        return None;
    }
    let payload = &v["payload"];
    match payload.get("type").and_then(Value::as_str)? {
        "item_completed" if payload["item"]["type"] == "UserMessage" => Some(
            payload["item"]["content"]
                .as_array()?
                .iter()
                .filter_map(|c| c.get("text").and_then(Value::as_str))
                .collect(),
        ),
        "user_message" => payload
            .get("message")
            .and_then(Value::as_str)
            .map(String::from),
        _ => None,
    }
}

/// The reading of a rollout's lines: the last token count with a non-null
/// `info`; none when there is none.
pub fn last_count(lines: impl IntoIterator<Item = impl AsRef<str>>) -> Option<Reading> {
    let now_ms = u64::try_from(jiff::Timestamp::now().as_millisecond()).ok()?;
    at(lines, now_ms, ::harness::review_started_ms())
}

fn at(
    lines: impl IntoIterator<Item = impl AsRef<str>>,
    now_ms: u64,
    started_ms: Option<u64>,
) -> Option<Reading> {
    let mut requests = Some(::harness::SessionRequests::new(now_ms));
    let mut output = 0;
    let mut last = None;
    for line in lines {
        let line = line.as_ref();
        if !line.contains("token_count") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("event_msg")
            || v["payload"]["type"] != "token_count"
        {
            continue;
        }
        let info = &v["payload"]["info"];
        let (Some(context), Some(total)) = (
            info["last_token_usage"]["total_tokens"].as_u64(),
            info["total_token_usage"]["total_tokens"].as_u64(),
        ) else {
            continue;
        };
        if let Some(next) = info["total_token_usage"]["output_tokens"].as_u64() {
            if next > output
                && let Some(count) = &mut requests
            {
                count.observe_since(
                    v["timestamp"]
                        .as_str()
                        .and_then(|s| s.parse::<jiff::Timestamp>().ok())
                        .and_then(|t| u64::try_from(t.as_millisecond()).ok()),
                    started_ms,
                );
            }
            output = next;
        } else {
            requests = None;
        }
        last = Some(Reading {
            requests,
            context_tokens: context,
            context_window: info["model_context_window"].as_u64(),
            total_tokens: total,
            cost_cents: None,
        });
    }
    last
}

pub(super) fn project_sessions(
    home: &Path,
    roots: &::harness::history::Roots,
) -> Result<::harness::history::History, String> {
    ::harness::history::scan(&home.join("sessions"), 3, "rollout-", |session, v| {
        let p = &v["payload"];
        if v["type"] == "session_meta" {
            let (Some(cwd), Some(id)) = (p["cwd"].as_str(), p["id"].as_str()) else {
                return false;
            };
            if !p["source"]["subagent"].is_null()
                || !roots.matches(cwd)
                || (!session.row.session_id.is_empty() && session.row.session_id != id)
            {
                return false;
            }
            session.row.folder = cwd.into();
            session.row.session_id = id.into();
        }
        if session.row.session_id.is_empty() {
            return true;
        }
        if let Some(text) = user_message(v) {
            session.prompt(&text);
        }
        if let Some(time) = v["timestamp"]
            .as_str()
            .or_else(|| p["timestamp"].as_str())
            .and_then(|s| s.parse::<jiff::Timestamp>().ok())
        {
            session.latest = session.latest.max(Some(time.as_millisecond()));
        }
        if let Some(cost) = p["cost_cents"].as_u64() {
            session.row.cost_cents = Some(cost);
        }
        session.links(&p.to_string());
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-30 05:29:02 UTC, in milliseconds.
    const STARTED: u64 = 1_796_016_542_000;

    const FOLDER: &str = "/srv/pseudopolis-yard/readers/watch";

    fn meta(timestamp: &str, source: &str) -> String {
        format!(
            r#"{{"timestamp":"{timestamp}","type":"session_meta","payload":{{"id":"01a22aed","timestamp":"{timestamp}","cwd":"{FOLDER}","cli_version":"0.172.0","source":{source}}}}}"#
        )
    }

    fn prompt(text: &str) -> String {
        format!(
            r#"{{"type":"event_msg","payload":{{"type":"item_completed","item":{{"type":"UserMessage","id":"u1","content":[{{"type":"text","text":"{text}"}}]}}}}}}"#
        )
    }

    fn count(last: u64, window: u64, total: u64) -> String {
        format!(
            r#"{{"type":"event_msg","payload":{{"type":"token_count","info":{{"last_token_usage":{{"input_tokens":{last},"total_tokens":{last}}},"total_token_usage":{{"total_tokens":{total}}},"model_context_window":{window}}},"rate_limits":null}}}}"#
        )
    }

    const NO_INFO: &str =
        r#"{"type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":null}}"#;

    fn home(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("codex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sessions/2026/11/30")).expect("folder");
        dir
    }

    fn write(home: &Path, name: &str, lines: &[String]) {
        std::fs::write(
            home.join("sessions/2026/11/30").join(name),
            lines.join("\n") + "\n",
        )
        .expect("write");
    }

    #[test]
    fn project_sessions_read_codex_fixture() {
        let dir = home("project");
        let meta = meta("2026-11-30T05:29:02Z", r#""cli""#);
        let url = "https://example.com/ankh/watch/pull/12";
        let event = format!(
            r#"{{"timestamp":"2026-11-30T05:29:03Z","type":"event_msg","payload":{{"type":"user_message","message":"Read {url}"}}}}"#
        );
        write(
            &dir,
            "rollout-watch.jsonl",
            &[
                meta.clone(),
                prompt("Find the lamp"),
                event.clone(),
                event.clone(),
                "{".into(),
            ],
        );
        write(
            &dir,
            "rollout-other.jsonl",
            &[
                meta.replace(FOLDER, &format!("{FOLDER}men"))
                    .replace("01a22aed", "02"),
                event.clone(),
            ],
        );
        write(
            &dir,
            "rollout-child.jsonl",
            &[
                meta.replace(r#""cli""#, r#"{"subagent":{}}"#)
                    .replace("01a22aed", "03"),
                event.clone(),
            ],
        );
        let roots = ::harness::history::Roots::new(&[FOLDER.into()].into());
        let rows = project_sessions(&dir, &roots).unwrap().sessions;
        assert_eq!(rows.len(), 1);
        let s = &rows[0];
        assert_eq!(s.session_id, "01a22aed");
        assert_eq!(s.folder, FOLDER);
        assert_eq!(s.first_prompt, "Find the lamp");
        assert_eq!(s.pull_requests, [url]);
        assert_eq!(s.last_active_ms, STARTED as i64 + 1000);
        assert_eq!(s.cost_cents, None);
        assert_eq!(first_prompt(&event), Some(format!("Read {url}")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn session(task: Option<&str>) -> Session {
        Session {
            folder: Some(FOLDER.into()),
            started_ms: Some(STARTED),
            task_sha256: task.map(::harness::task_sha256),
            launch_sha256: None,
            session_id: None,
        }
    }

    #[test]
    fn of_two_rollouts_in_one_folder_that_differ_only_by_task_the_agents_is_read() {
        let home = home("two");
        let at = "2026-11-30T05:29:05.000Z";
        write(
            &home,
            "rollout-2026-11-30T07-29-05-a.jsonl",
            &[
                meta(at, r#""cli""#),
                prompt("Refine watch#12: who stole the clock?"),
                count(9_000, 258_400, 9_000),
            ],
        );
        write(
            &home,
            "rollout-2026-11-30T07-29-05-b.jsonl",
            &[
                meta(at, r#""cli""#),
                prompt("Review watch#14: the bells."),
                count(21_000, 258_400, 30_000),
                NO_INFO.into(),
                count(34_173, 258_400, 57_033),
                NO_INFO.into(),
            ],
        );
        write(
            &home,
            "rollout-2026-11-30T07-29-09-c.jsonl",
            &[
                meta(
                    "2026-11-30T05:29:09.000Z",
                    r#"{"subagent":{"other":"guardian"}}"#,
                ),
                prompt("Review watch#14: the bells."),
                count(1, 1, 1),
            ],
        );
        assert_eq!(
            read(&home, &session(Some("Review watch#14: the bells."))),
            Some(Reading {
                requests: None,
                context_tokens: 34_173,
                context_window: Some(258_400),
                total_tokens: 57_033,
                cost_cents: None,
            })
        );
        assert_eq!(
            read(
                &home,
                &session(Some("Refine watch#12: who stole the clock?"))
            )
            .map(|r| r.total_tokens),
            Some(9_000)
        );
        let later = Session {
            started_ms: Some(STARTED + 60_000),
            ..session(Some("Review watch#14: the bells."))
        };
        assert_eq!(read(&home, &later), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_rollout_whose_token_counts_all_have_no_info_gives_nothing() {
        let now = "2026-12-10T11:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond() as u64;
        let line = |when: &str, out: u64, total: u64| {
            serde_json::json!({
                "timestamp":when, "type":"event_msg",
                "payload":{"type":"token_count","info":{
                    "last_token_usage":{"total_tokens":120},
                    "total_token_usage":{"total_tokens":total,"output_tokens":out}
                }}
            })
            .to_string()
        };
        let old = line("2026-12-10T10:00:00Z", 3, 100);
        let current = line("2026-12-10T10:00:00.001Z", 4, 140);
        let changed = line("2026-12-10T10:30:00Z", 4, 180);
        let reset = line("2026-12-10T10:40:00Z", 0, 42);
        let latest = line("2026-12-10T11:00:00Z", 2, 133);
        let future = line("2026-12-10T11:00:01Z", 3, 202);
        let calls = |lines: &[&str]| at(lines, now, Some(now)).unwrap().requests.unwrap();
        assert_eq!(calls(&[&reset]).hour, Some(0));
        let r = calls(&[
            &old, &current, &current, NO_INFO, &changed, &reset, &latest, &future,
        ]);
        assert_eq!(r.step, Some(1));
        assert_eq!((r.total, r.hour, r.at_ms), (4, Some(2), now));
        let no_time = line("", 4, 140);
        assert_eq!(calls(&[&no_time]).hour, None);
        assert_eq!(calls(&[&no_time, &latest]).step, None);
        let home = home("null");
        write(
            &home,
            "rollout-2026-11-30T07-29-05-a.jsonl",
            &[
                meta("2026-11-30T05:29:05.000Z", r#""cli""#),
                prompt("Light the lamps."),
                NO_INFO.into(),
                NO_INFO.into(),
            ],
        );
        assert_eq!(read(&home, &session(Some("Light the lamps."))), None);
        let elsewhere = Session {
            folder: Some("/srv/unseen".into()),
            ..session(None)
        };
        assert_eq!(read(&home, &elsewhere), None);
        let _ = std::fs::remove_dir_all(&home);
    }
}
