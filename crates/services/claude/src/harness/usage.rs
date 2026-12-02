//! A Claude Code session's context and usage, read from its transcript:
//! `projects/<folder>/<session id>.jsonl` under the folder `CLAUDE_CONFIG_DIR`
//! names, else `~/.claude`. Each agent is started with `--session-id`, so its
//! id names its transcript. The fields are those of Claude Code 2.1.333
//! (`docs/findings/session-usage.md`):
//!
//! - Each `assistant` line carries its model call's `message.id`,
//!   `message.model` and `message.usage`. One call's usage is repeated on each
//!   line the call wrote, so it is counted once per id.
//! - The context is the last call's `input_tokens`,
//!   `cache_creation_input_tokens`, `cache_read_input_tokens` and
//!   `output_tokens`: what it took in and gave out, the context the next call
//!   starts from. Usage is the same sum over every call.
//! - The window comes from [`WINDOWS`], by the model the last call names.
//!
//! The `cost-state` lines that hold `totalCostUSD` are written when a session
//! exits, so for a running agent they are stale or missing, and no cost is
//! read from them.

use std::collections::BTreeSet;
use std::io::BufRead;
use std::path::{Path, PathBuf};

use ::harness::Reading;
use serde_json::Value;

/// Each Claude model's context window in tokens, by the name a transcript's
/// `message.model` gives it. Source: Anthropic's model overview and context
/// windows pages (<https://platform.claude.com/docs/en/models/overview>,
/// <https://platform.claude.com/docs/en/build-with-claude/context-windows>),
/// read on 1 December 2026: each of these has a 1M-token window by default. A
/// model not listed has no window, and its context is shown without a gauge.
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

/// The folder under `home` that holds the transcripts of sessions run in
/// `folder`: `projects/` and the folder's path with every character but an
/// ASCII letter or digit written as `-`, as Claude Code names it
/// (`/srv/watch` is `projects/-srv-watch`).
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
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut total: u64 = 0;
    let mut last: Option<(u64, Option<String>)> = None;
    for line in lines {
        let line = line.as_ref();
        // Most lines are not a model call's; they are not parsed.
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
        let tokens: u64 = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .filter_map(|k| usage.get(*k).and_then(Value::as_u64))
        .sum();
        // A line with no id is a call of its own.
        let first = match message.get("id").and_then(Value::as_str) {
            Some(id) => seen.insert(id.to_string()),
            None => true,
        };
        if first {
            total = total.saturating_add(tokens);
        }
        last = Some((tokens, model.map(String::from)));
    }
    let (context_tokens, model) = last?;
    Some(Reading {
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
    fn a_calls_usage_repeated_on_two_lines_is_counted_once() {
        let reading = read(TRANSCRIPT.lines()).expect("a reading");
        assert_eq!(
            reading,
            Reading {
                // The last real call: 5 + 300 + 16103 + 42.
                context_tokens: 16_450,
                context_window: Some(1_000_000),
                // 16103 once for msg_01vimes, then 16450 for msg_02vimes.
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
