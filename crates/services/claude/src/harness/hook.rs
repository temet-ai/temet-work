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

pub(super) fn pre_tool(input: &[u8], rules: &[u8]) -> String {
    let deny = |why: &str| {
        serde_json::json!({"hookSpecificOutput":{
            "hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":why
        }})
        .to_string()
    };
    let Ok(rules) = serde_json::from_slice::<Vec<::harness::session::Refusal>>(rules) else {
        return deny("Cannot read the session rules file. Restore it before continuing.");
    };
    let Ok(call) = serde_json::from_slice::<Value>(input) else {
        return deny("Cannot read the tool call.");
    };
    if call["hook_event_name"] != "PreToolUse" {
        return String::new();
    }
    let Some(tool) = call["tool_name"].as_str() else {
        return deny("Missing tool name.");
    };
    let data = &call["tool_input"];
    let text = if tool == "Bash" {
        data["command"].as_str().unwrap_or_default().to_string()
    } else {
        data.to_string()
    };
    for rule in rules {
        match rule.matches(tool, &text) {
            Ok(true) => return deny(&rule.why),
            Err(_) => return deny("Invalid session rules file. Restore it before continuing."),
            _ => {}
        }
    }
    String::new()
}

#[test]
fn pre_tool_applies_the_first_matching_rule() {
    let rules = br#"[{"tool":"Bash","match":"^sleep +[0-9]+","why":"Read the check result"},{"tool":"Bash","match":"gh pr","why":"Use the tracker"},{"tool":"Write","match":"rota","why":"Read only"}]"#;
    let polling = br#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"sleep 30 && gh pr view"}}"#;
    let write = br#"{"hook_event_name":"PreToolUse","tool_name":"Write","tool_input":{"file_path":"rota"}}"#;
    for (call, why) in [
        (polling.as_slice(), "Read the check result"),
        (write.as_slice(), "Read only"),
    ] {
        assert_eq!(pre_tool(call,rules),serde_json::json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":why}}).to_string());
        assert!(pre_tool(call, b"[]").is_empty());
        assert!(pre_tool(call, b"").contains("rules file"));
    }
    assert!(pre_tool(br#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"pwd"}}"#,rules).is_empty());
}
