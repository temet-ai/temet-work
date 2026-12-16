//! A Claude Code session's context and usage, read from its transcript
//! `projects/<folder>/<session id>.jsonl` under the folder `CLAUDE_CONFIG_DIR`
//! names, else `~/.claude` (`docs/findings/session-usage.md`).

use std::collections::BTreeSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};

use ::harness::Reading;
use serde_json::Value;

/// Each Claude model's context window in tokens, by the name a transcript's
/// `message.model` gives it. A model not listed has no window.
pub const WINDOWS: [(&str, u64); 4] = [
    ("claude-fable-5-2", 1_000_000),
    ("claude-opus-5-5", 1_000_000),
    ("claude-sonnet-5-5", 1_000_000),
    ("claude-haiku-5-5", 1_000_000),
];

/// The model name Claude Code writes on lines it made itself, such as an API
/// error, with no model call behind them.
const SYNTHETIC: &str = "<synthetic>";

/// Where Claude Code keeps its user files: the folder `CLAUDE_CONFIG_DIR` names,
/// else `.claude` in the home folder.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))
}

/// The folder under `home` that holds the transcripts of sessions run in `folder`:
/// `projects/` and the folder's path with every character but an ASCII letter or
/// digit written as `-` (`/srv/watch` is `projects/-srv-watch`).
pub fn project_dir(home: &Path, folder: &Path) -> PathBuf {
    let name: String = folder
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    home.join("projects").join(name)
}

/// The transcript of session `id` under `home`: `projects/*/<id>.jsonl`, the
/// one changed last when several folders hold one. None for an id that is not
/// a UUID's letters, so it can name no other file.
pub fn transcript(home: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    let name = format!("{id}.jsonl");
    std::fs::read_dir(home.join("projects"))
        .ok()?
        .filter_map(Result::ok)
        .map(|folder| folder.path().join(&name))
        .filter_map(|file| {
            let changed = std::fs::metadata(&file).and_then(|m| m.modified()).ok()?;
            Some((changed, file))
        })
        .max()
        .map(|(_, file)| file)
}

/// The reading of the transcript `file`; none when it cannot be read or holds
/// no model call's usage.
pub fn read_file(file: &Path) -> Option<Reading> {
    let lines = std::io::BufReader::new(std::fs::File::open(file).ok()?).lines();
    read(lines.map_while(Result::ok))
}

/// The reading of a transcript's lines; none when no line holds a model call's
/// usage. A line that is not JSON, as a last line still being written, is
/// skipped.
pub fn read(lines: impl IntoIterator<Item = impl AsRef<str>>) -> Option<Reading> {
    let now_ms = u64::try_from(jiff::Timestamp::now().as_millisecond()).ok()?;
    let forked = ::harness::forked_ms();
    at(lines, now_ms, ::harness::review_started_ms(), forked)
}

fn at(
    lines: impl IntoIterator<Item = impl AsRef<str>>,
    now_ms: u64,
    started_ms: Option<u64>,
    forked_ms: Option<u64>,
) -> Option<Reading> {
    let mut requests = Some(::harness::SessionRequests::new(now_ms));
    let mut ids = BTreeSet::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut total: u64 = 0;
    let mut last: Option<(u64, Option<String>)> = None;
    for line in lines {
        let line = line.as_ref();
        if !line.contains("\"assistant\"") || !line.contains("\"usage\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if v.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let message = &v["message"];
        let model = message.get("model").and_then(Value::as_str);
        let Some(usage) = message.get("usage").filter(|u| u.is_object()) else {
            continue;
        };
        if model == Some(SYNTHETIC) {
            continue;
        }
        let written_ms = v["timestamp"]
            .as_str()
            .and_then(|s| s.parse::<jiff::Timestamp>().ok())
            .and_then(|t| u64::try_from(t.as_millisecond()).ok());
        let copied = forked_ms.is_some_and(|start| written_ms.is_some_and(|at| at < start));
        if v["isApiErrorMessage"] != true
            && !copied
            && let Some(count) = &mut requests
        {
            match v["requestId"].as_str().filter(|id| !id.is_empty()) {
                Some(id) if ids.insert(id.to_owned()) => {
                    count.observe_since(written_ms, started_ms);
                }
                Some(_) => {}
                None => requests = None,
            }
        }
        let tokens: u64 = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .filter_map(|k| usage.get(*k).and_then(Value::as_u64))
        .sum();
        let first = match message.get("id").and_then(Value::as_str) {
            Some(id) => seen.insert(id.to_string()),
            None => true,
        };
        if first && !copied {
            total = total.saturating_add(tokens);
        }
        last = Some((tokens, model.map(String::from)));
    }
    let (context_tokens, model) = last?;
    Some(Reading {
        requests,
        context_tokens,
        context_window: model.and_then(|m| window(&m)),
        total_tokens: total,
        cost_cents: None,
    })
}

/// The context window of `model` from [`WINDOWS`].
fn window(model: &str) -> Option<u64> {
    WINDOWS.iter().find(|(m, _)| *m == model).map(|(_, w)| *w)
}

/// Files opened in a transcript since `since_ms`; none on a file read failure.
pub fn opened_file(file: &Path, since_ms: u64) -> Option<Vec<String>> {
    let lines = std::io::BufReader::new(std::fs::File::open(file).ok()?).lines();
    opened(lines, since_ms)
}

fn opened(
    lines: impl IntoIterator<Item = std::io::Result<String>>,
    since_ms: u64,
) -> Option<Vec<String>> {
    let mut paths = Vec::new();
    let mut seen = BTreeSet::new();
    for line in lines {
        let line = line.ok()?;
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v["type"].as_str() != Some("assistant") {
            continue;
        }
        let at = v["timestamp"]
            .as_str()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            .and_then(|t| u64::try_from(t.as_millisecond()).ok());
        if at.is_none_or(|at| at < since_ms) {
            continue;
        }
        let Some(content) = v["message"]["content"].as_array() else {
            continue;
        };
        for block in content {
            if block["type"].as_str() != Some("tool_use") {
                continue;
            }
            let found = match block["name"].as_str() {
                Some("Read") => block["input"]["file_path"]
                    .as_str()
                    .map(str::to_string)
                    .into_iter()
                    .collect(),
                Some("Bash") => block["input"]["command"]
                    .as_str()
                    .map(show_paths)
                    .unwrap_or_default(),
                _ => Vec::new(),
            };
            for path in found {
                let path: String = path.chars().take(200).collect();
                if paths.len() < 100 && !path.is_empty() && seen.insert(path.clone()) {
                    paths.push(path);
                }
            }
        }
    }
    Some(paths)
}

fn show_paths(command: &str) -> Vec<String> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut escaped = false;
    for c in command.chars().chain(['\n']) {
        if escaped {
            if c != '\n' {
                word.push(c);
            }
            escaped = false;
        } else if c == '\\' && quote != Some('\'') {
            escaped = true;
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_some() {
            word.push(c);
        } else if matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')') {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            if matches!(c, '\n' | ';' | '|' | '&' | '(' | ')') && !words.is_empty() {
                commands.push(std::mem::take(&mut words));
            }
        } else {
            word.push(c);
        }
    }
    commands
        .into_iter()
        .filter_map(|words| {
            let [program, show, project, path, ..] = words.as_slice() else {
                return None;
            };
            if Path::new(program).file_name()?.to_str()? != "temet-work"
                || show != "show"
                || project.starts_with('-')
                || path.starts_with('-')
            {
                return None;
            }
            Some(format!("{project}:{path}"))
        })
        .collect()
}

pub(super) fn project_sessions(
    home: &Path,
    roots: &::harness::history::Roots,
    state: Option<&Path>,
) -> Result<::harness::history::History, String> {
    let mut history = ::harness::history::scan(&home.join("projects"), 1, "", |session, v| {
        if v["isSidechain"] == true
            || v["isMeta"] == true
            || v["isCompactSummary"] == true
            || v["isReplay"] == true
        {
            return true;
        }
        if let Some(id) = v["sessionId"].as_str() {
            if !session.row.session_id.is_empty() && session.row.session_id != id {
                return false;
            }
            session.row.session_id = id.into();
        }
        if session.row.folder.is_empty()
            && let Some(cwd) = v["cwd"].as_str()
        {
            if !roots.matches(cwd) {
                return false;
            }
            session.row.folder = cwd.into();
        }
        if let Some(time) = v["timestamp"]
            .as_str()
            .and_then(|s| s.parse::<jiff::Timestamp>().ok())
        {
            session.latest = session.latest.max(Some(time.as_millisecond()));
        }
        if let Some(usd) = v["total_cost_usd"]
            .as_f64()
            .or_else(|| v["totalCostUSD"].as_f64())
            .filter(|n| *n >= 0.0)
        {
            session.row.cost_cents = Some((usd * 100.0).round() as u64);
        }
        let content = &v["message"]["content"];
        let blocks = content.as_array().into_iter().flatten();
        if v["type"] == "user"
            && v["toolUseResult"].is_null()
            && v["sourceToolAssistantUUID"].is_null()
            && !blocks.clone().any(|b| b["type"] == "tool_result")
        {
            let mut text = content.as_str().unwrap_or_default().to_owned();
            for block in blocks.filter(|b| b["type"] == "text") {
                text.push_str(block["text"].as_str().unwrap_or_default());
            }
            if ![
                "<system-reminder>",
                "<local-command-",
                "<command-name>",
                "<task-notification>",
            ]
            .iter()
            .any(|s| text.trim_start().starts_with(s))
            {
                session.prompt(&text);
            }
        }
        session.links(&content.to_string());
        true
    })?;
    if let Some(state) = state {
        for row in &mut history.sessions {
            row.cost_cents = row
                .cost_cents
                .or_else(|| super::statusline::cost_cents(state, &row.session_id));
        }
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up transcript: Sam Vimes asks, one model call answers in two
    /// lines that repeat its usage, a second call follows, and a synthetic
    /// line with no call behind it comes last.
    const TRANSCRIPT: &str = r#"{"type":"user","message":{"role":"user","content":"Find out who stole the Patrician's clock."},"sessionId":"1b4e28ba-2fa1-41d2-883f-0016d3cca427"}
{"type":"assistant","message":{"id":"msg_01vimes","model":"claude-opus-5-5","role":"assistant","content":[{"type":"text","text":"Asking Nobby first."}],"usage":{"input_tokens":3,"cache_creation_input_tokens":4000,"cache_read_input_tokens":12000,"output_tokens":100}}}
{"type":"assistant","message":{"id":"msg_01vimes","model":"claude-opus-5-5","role":"assistant","content":[{"type":"tool_use","name":"Bash","input":{"command":"ls"}}],"usage":{"input_tokens":3,"cache_creation_input_tokens":4000,"cache_read_input_tokens":12000,"output_tokens":100}}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"clock.rs"}]}}
{"type":"assistant","message":{"id":"msg_02vimes","model":"claude-opus-5-5","role":"assistant","content":[{"type":"text","text":"It was Nobby."}],"usage":{"input_tokens":5,"cache_creation_input_tokens":300,"cache_read_input_tokens":16103,"output_tokens":42}}}
{"type":"assistant","message":{"id":"msg_03","model":"<synthetic>","role":"assistant","content":[{"type":"text","text":"API Error"}],"usage":{"input_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":0}}}
{"type":"cost-state","sessionId":"1b4e28ba-2fa1-41d2-883f-0016d3cca427","totalCostUSD":0.5}
{"type":"assistant","message":{"id":"msg_04vi"#;

    #[test]
    fn project_sessions_read_claude_fixture() {
        let dir = super::super::tests::temp_home("project");
        let folder = project_dir(&dir, Path::new("/srv/watch"));
        std::fs::create_dir_all(&folder).unwrap();
        let lines = r#"{"type":"user","isSidechain":true,"message":{"content":"Side"}}
{"type":"user","isMeta":true,"message":{"content":"Meta"}}
{"type":"user","message":{"content":[{"type":"tool_result","text":"Result"}]}}
{"type":"user","cwd":"/srv/watch/yard","sessionId":"abc","message":{"content":[{"type":"text","text":"Find the lamp"}]}}
{"timestamp":"2026-11-30T05:29:02Z","type":"assistant","message":{"content":"https://example.com/ankh/watch/pull/7"}}
{"timestamp":"2026-11-30T05:29:01Z","type":"user","message":{"content":"Later"}}
{"#;
        std::fs::write(folder.join("abc.jsonl"), lines).unwrap();
        std::fs::write(
            folder.join("bad.jsonl"),
            lines.replace("/watch/", "/watchmen/").replace("abc", "bad"),
        )
        .unwrap();
        super::super::statusline::keep_cost(
            &serde_json::json!({"session_id":"abc","cost":{"total_cost_usd":1.23}}),
            &dir,
        )
        .unwrap();
        let roots = ::harness::history::Roots::new(&["/srv/watch".into()].into());
        let rows = project_sessions(&dir, &roots, Some(&dir)).unwrap().sessions;
        assert_eq!(rows.len(), 1);
        let s = &rows[0];
        assert_eq!(s.session_id, "abc");
        assert_eq!(s.folder, "/srv/watch/yard");
        assert_eq!(s.first_prompt, "Find the lamp");
        assert_eq!(s.last_active_ms, 1_796_016_542_000);
        assert_eq!(s.cost_cents, Some(123));
        assert_eq!(s.pull_requests, ["https://example.com/ankh/watch/pull/7"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn opened_files_filter_the_round_deduplicate_and_cap_paths() {
        let line = |time: &str, tool: &str, input: Value| {
            serde_json::json!({
                "type": "assistant", "timestamp": time,
                "message": { "content": [{"type":"tool_use", "name":tool, "input":input}] }
            })
            .to_string()
        };
        let since = "2026-12-10T10:00:00Z"
            .parse::<jiff::Timestamp>()
            .expect("time")
            .as_millisecond() as u64;
        let mut lines = vec![
            line(
                "2026-12-10T09:59:59Z",
                "Read",
                serde_json::json!({"file_path":"old.rs"}),
            ),
            line(
                "2026-12-10T12:00:00+02:00",
                "Read",
                serde_json::json!({"file_path":"src/watch.rs"}),
            ),
            line(
                "2026-12-10T10:00:01.001Z",
                "Bash",
                serde_json::json!({"command":"temet-work show watch 'src/night watch.rs' --at 57 && temet-work show guild src/bell.rs | head -20"}),
            ),
            line(
                "2026-12-10T10:00:02Z",
                "Read",
                serde_json::json!({"file_path":"src/watch.rs"}),
            ),
            line(
                "2026-12-10T10:00:03Z",
                "Bash",
                serde_json::json!({"command":"echo 'temet-work show watch fake.rs'; temet-work show guild src/bell.rs"}),
            ),
        ];
        let read = |lines: &[String]| opened(lines.iter().cloned().map(Ok), since).expect("read");
        assert_eq!(
            read(&lines),
            [
                "src/watch.rs",
                "watch:src/night watch.rs",
                "guild:src/bell.rs"
            ]
        );
        for n in 0..110 {
            lines.push(line(
                "2026-12-10T10:00:04Z",
                "Read",
                serde_json::json!({"file_path":format!("src/watch_{n}.rs")}),
            ));
        }
        lines.push("{unfinished".into());
        let found = read(&lines);
        assert_eq!(found.len(), 100);
        assert_eq!(found[99], "src/watch_96.rs");
        assert_eq!(opened([Err(std::io::Error::other("unread"))], since), None);
        assert_eq!(opened(std::iter::empty(), since), Some(Vec::new()));
    }

    #[test]
    fn a_calls_usage_repeated_on_two_lines_is_counted_once() {
        let now = "2026-12-10T11:00:00Z"
            .parse::<jiff::Timestamp>()
            .unwrap()
            .as_millisecond() as u64;
        let line = |id: &str, when: &str, model: &str, error: bool| {
            serde_json::json!({
                "timestamp":when,"type":"assistant","requestId":id,"isApiErrorMessage":error,
                "message":{"id":id,"model":model,"usage":{"output_tokens":1}}
            })
            .to_string()
        };
        let end = "2026-12-10T11:00:00Z";
        let old = line("one", "2026-12-10T10:00:00Z", "watch", false);
        let repeat = line("one", end, "watch", false);
        let last = line("two", end, "watch", false);
        let failed = line("three", end, "watch", true);
        let synthetic = line("four", end, SYNTHETIC, false);
        let calls = |lines: &[&str]| at(lines, now, Some(now), None).unwrap().requests.unwrap();
        let r = calls(&[&old, &repeat, &failed, &synthetic, &last, &last]);
        assert_eq!(r.step, Some(1));
        assert_eq!((r.total, r.hour, r.at_ms), (2, Some(1), now));
        assert_eq!(calls(&[&failed]).total, 0);
        let missing = line("five", "", "watch", false);
        assert_eq!(calls(&[&missing]).hour, None);
        assert_eq!(calls(&[&missing, &last]).step, None);
        let forked = at([&old, &last], now, None, Some(now)).unwrap();
        assert_eq!(
            (forked.total_tokens, forked.requests.unwrap().total),
            (1, 1)
        );
        let copied = at([&old], now, None, Some(now)).unwrap();
        assert_eq!((copied.total_tokens, copied.context_tokens), (0, 1));
        let reading = read(TRANSCRIPT.lines()).expect("a reading");
        assert_eq!(
            reading,
            Reading {
                requests: None,
                context_tokens: 16_450,
                context_window: Some(1_000_000),
                total_tokens: 16_103 + 16_450,
                cost_cents: None,
            }
        );
    }

    #[test]
    fn a_transcript_with_no_calls_usage_gives_nothing() {
        let only_prompts = r#"{"type":"user","message":{"role":"user","content":"Light the lamps."}}
{"type":"assistant","message":{"id":"msg_01","model":"claude-opus-5-5","role":"assistant","content":[]}}
{"type":"summary","summary":"Lamps"}"#;
        assert_eq!(read(only_prompts.lines()), None);
        assert_eq!(read(std::iter::empty::<&str>()), None);
    }

    #[test]
    fn a_model_not_in_the_table_has_no_window() {
        let line = r#"{"type":"assistant","message":{"id":"m","model":"claude-luggage-1","usage":{"input_tokens":7,"output_tokens":3}}}"#;
        let reading = read([line]).expect("a reading");
        assert_eq!(reading.context_tokens, 10);
        assert_eq!(reading.context_window, None);
    }

    #[test]
    fn the_transcript_is_found_by_its_session_id_under_projects() {
        let home = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("claude-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let id = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";
        let folder = home.join("projects/-srv-pseudopolis-yard-watch");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join(format!("{id}.jsonl")), TRANSCRIPT).expect("write");
        let file = transcript(&home, id).expect("found");
        assert_eq!(read_file(&file).map(|r| r.context_tokens), Some(16_450));
        assert_eq!(transcript(&home, "../../etc/passwd"), None);
        assert_eq!(transcript(&home, "0000"), None);
        let _ = std::fs::remove_dir_all(&home);
    }
}
