//! Claude Code's hook that hands an agent the messages told to it before its next
//! model request ([`run`]), and the settings that start it ([`settings`]).

use serde_json::Value;

/// The hook command each agent that hears messages is started with.
pub const COMMAND: &str = r#""${TEMET_WORK_BIN:-temet-work}" hook claude"#;

/// The seconds the hook may run before Claude Code goes on without it.
const TIMEOUT_SECONDS: u32 = 5;

/// The settings that run [`COMMAND`] after every batch of tool calls.
pub fn settings() -> Value {
    serde_json::json!({"hooks": {"PostToolBatch": [
        {"hooks": [{"type": "command", "command": COMMAND, "timeout": TIMEOUT_SECONDS}]}
    ]}})
}

/// What the hook prints for `input`, the hook's JSON from Claude Code: the text `hear`
/// gives, as context for the next request. Nothing for an input that is not a batch of
/// the agent's own, which no message is taken for, and nothing when no message waits.
pub fn run(input: &[u8], hear: &mut dyn FnMut() -> Option<String>) -> String {
    let Ok(input) = serde_json::from_slice::<Value>(input) else {
        return String::new();
    };
    let own_batch = input.get("agent_id").is_none()
        && input.get("hook_event_name").and_then(Value::as_str) == Some("PostToolBatch");
    if !own_batch {
        return String::new();
    }
    match hear() {
        Some(text) if !text.is_empty() => serde_json::json!({"hookSpecificOutput": {
            "hookEventName": "PostToolBatch",
            "additionalContext": text,
        }})
        .to_string(),
        _ => String::new(),
    }
}
