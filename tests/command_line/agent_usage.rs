//! `temet-work agent-usage RUNTIME ...`, the command the daemon runs on each live
//! agent's machine to read its session, run here as the built binary on a
//! made-up Claude Code transcript in a scratch folder.

#![cfg(feature = "harness-claude")]

use crate::each;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

/// Sam Vimes's session: one model call written on two lines with the same
/// usage, then a second call.
const TRANSCRIPT: &str = r#"{"type":"user","message":{"role":"user","content":"Find the clock."}}
{"type":"assistant","message":{"id":"msg_01","model":"claude-opus-5-5","usage":{"input_tokens":3,"cache_creation_input_tokens":4000,"cache_read_input_tokens":12000,"output_tokens":100}}}
{"type":"assistant","message":{"id":"msg_01","model":"claude-opus-5-5","usage":{"input_tokens":3,"cache_creation_input_tokens":4000,"cache_read_input_tokens":12000,"output_tokens":100}}}
{"type":"assistant","message":{"id":"msg_02","model":"claude-opus-5-5","usage":{"input_tokens":5,"cache_creation_input_tokens":300,"cache_read_input_tokens":16103,"output_tokens":42}}}
"#;

/// A fresh scratch folder under the build folder, with Claude Code's user files
/// in `config/`, holding the transcript.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/tw-test")
        .join(format!("agent-usage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let project = dir.join("config/projects/-srv-pseudopolis-yard-watch");
    std::fs::create_dir_all(&project).expect("scratch folder");
    std::fs::create_dir_all(dir.join("home")).expect("home");
    std::fs::write(project.join(format!("{SESSION}.jsonl")), TRANSCRIPT).expect("transcript");
    dir
}

fn usage(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_temet-work"))
        .arg("agent-usage")
        .args(args)
        .env("HOME", dir.join("home"))
        .env("CLAUDE_CONFIG_DIR", dir.join("config"))
        .output()
        .expect("runs")
}

fn a_claude_session_is_read_from_its_transcript_and_printed_as_one_json_line() {
    let dir = scratch("claude");
    let out = usage(
        &dir,
        &[
            "claude",
            "--folder",
            "/srv/pseudopolis-yard/watch",
            "--started",
            "1795000000000",
            "--session-id",
            SESSION,
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).expect("utf-8");
    assert_eq!(text.lines().count(), 1, "{text}");
    let reading: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert_eq!(
        reading,
        serde_json::json!({
            "context_tokens": 16_450,
            "context_window": 1_000_000,
            "total_tokens": 16_103 + 16_450,
        })
    );
    let _ = std::fs::remove_dir_all(&dir);
}

fn a_session_with_no_transcript_prints_nothing_and_a_runtime_the_build_lacks_fails() {
    let dir = scratch("none");
    let out = usage(
        &dir,
        &[
            "claude",
            "--session-id",
            "00000000-0000-4000-8000-000000000000",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let out = usage(&dir, &["the-luggage"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no runtime \"the-luggage\""),
        "{out:?}"
    );
    let out = usage(&dir, &["claude", "--started", "dawn"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(all(feature = "harness-agy", feature = "runner"))]
fn an_agy_session_is_kept_by_its_status_line_found_and_accepted_for_a_resume() {
    let dir = scratch("agy");
    let agy = dir.join("home/.gemini/antigravity-cli");
    let watch = dir.join("watch");
    std::fs::create_dir_all(agy.join("conversations")).expect("agy's folder");
    std::fs::create_dir_all(&watch).expect("work folder");
    std::fs::write(
        agy.join("settings.json"),
        r#"{"statusLine":{"type":"command","command":"echo Vimes on the night watch"}}"#,
    )
    .expect("settings");
    let input = dir.join("input.json");
    let folder = watch.to_str().expect("utf-8");
    let run = |args: &[&str], secret: &str| {
        Command::new(env!("CARGO_BIN_EXE_temet-work"))
            .args(args)
            .env("HOME", dir.join("home"))
            .env("XDG_STATE_HOME", dir.join("state"))
            .env("TEMET_WORK_AGENT_TOKEN", secret)
            .env_remove("TEMET_WORK_STATUSLINE")
            .stdin(std::fs::File::open(&input).expect("input"))
            .output()
            .expect("runs")
    };
    const LATER: &str = "2c5f39cb-3ab2-42e3-994a-1127e4ddb538";
    for (id, secret) in [(LATER, "the later launch"), (SESSION, "the first launch")] {
        let line = serde_json::json!({"cwd": watch, "conversation_id": id});
        std::fs::write(&input, line.to_string()).expect("input");
        let shown = run(&["statusline", "agy"], secret);
        assert_eq!(shown.stdout, b"Vimes on the night watch\n", "{shown:?}");
    }
    for (secret, id) in [
        ("the first launch", Some(SESSION)),
        ("the later launch", Some(LATER)),
        ("a launch with no conversation", None),
    ] {
        let launch = runner::digest(secret).0;
        let args = ["agent-usage", "agy", "--folder", folder, "--launch-sha256"];
        let found = run(&[&args[..], &[&launch]].concat(), "");
        assert!(found.status.success(), "{found:?}");
        let line = id.map(|id| serde_json::json!({"session_id": id}).to_string() + "\n");
        let found = String::from_utf8(found.stdout).expect("utf-8");
        assert_eq!(found, line.unwrap_or_default(), "{secret}");
    }
    let check = || {
        run(&["has-session", "agy", folder, SESSION], "")
            .status
            .code()
    };
    assert_eq!(check(), Some(1), "agy holds no such conversation");
    std::fs::write(agy.join(format!("conversations/{SESSION}.db")), "").expect("conversation");
    assert_eq!(check(), Some(0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn agent_usage_prints_what_a_sessions_transcript_holds() {
    each::cases!(
        a_claude_session_is_read_from_its_transcript_and_printed_as_one_json_line,
        a_session_with_no_transcript_prints_nothing_and_a_runtime_the_build_lacks_fails,
    );
    #[cfg(all(feature = "harness-agy", feature = "runner"))]
    each::cases!(an_agy_session_is_kept_by_its_status_line_found_and_accepted_for_a_resume);
}
