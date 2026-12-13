//! Claude Code's status line, which keeps the session's cost in a small file
//! ([`run`], [`cost_file`]) and then runs the person's own status line command;
//! [`cost_cents`] gives the kept cost back.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use ::harness::StatusLine;
use serde_json::Value;

/// The status line command each agent is started with, naming the daemon's own
/// `temet-work` through `TEMET_WORK_BIN` ([`::harness::BIN_VAR`]).
pub const COMMAND: &str = r#""${TEMET_WORK_BIN:-temet-work}" statusline claude"#;

/// Whether `command` is a status line command of temet-work's, which the
/// person's own is never taken to be.
pub fn is_ours(command: &str) -> bool {
    command == COMMAND
        || command.starts_with("temet-work statusline")
        || command.contains(::harness::BIN_VAR)
}

/// The variable set for the person's own command, so a command that runs
/// temet-work's again runs nothing.
pub const NESTED_VAR: &str = "TEMET_WORK_STATUSLINE";

/// The settings that make [`COMMAND`] the status line.
pub fn settings() -> Value {
    serde_json::json!({"statusLine": {"type": "command", "command": COMMAND}})
}

/// The value of `--settings` that makes [`COMMAND`] the status line.
pub fn settings_arg() -> String {
    settings().to_string()
}

/// How long a session's cost file is kept after it last changed.
pub const COST_KEPT_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// The file the cost of the session `id` is kept in, under `state`:
/// `sessions/claude-<id>.json`, holding `{"cost_usd": N}`.
pub fn cost_file(state: &Path, id: &str) -> Option<PathBuf> {
    let ok = !id.is_empty()
        && id.len() <= 100
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    ok.then(|| state.join("sessions").join(format!("claude-{id}.json")))
}

/// The cost of the session `id`, in cents, as its status line last kept it.
pub fn cost_cents(state: &Path, id: &str) -> Option<u64> {
    use std::io::Read;
    let path = cost_file(state, id)?;
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(4097)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() > 4096 {
        return None;
    }
    let usd = serde_json::from_str::<Value>(&text).ok()?["cost_usd"].as_f64()?;
    (usd >= 0.0).then(|| (usd * 100.0).round() as u64)
}

/// Keeps the session's cost of `input` in its [`cost_file`] under `state`, replacing it
/// whole; its first write also removes session files unchanged for [`COST_KEPT_MS`].
pub fn keep_cost(input: &Value, state: &Path) -> Result<(), String> {
    let (Some(id), Some(usd)) = (
        input.get("session_id").and_then(Value::as_str),
        input
            .get("cost")
            .and_then(|c| c.get("total_cost_usd"))
            .and_then(Value::as_f64),
    ) else {
        return Ok(());
    };
    let Some(file) = cost_file(state, id) else {
        return Ok(());
    };
    let dir = file.parent().ok_or("the cost file has no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    if !file.exists() {
        remove_old(dir);
    }
    let text = serde_json::json!({ "cost_usd": usd }).to_string();
    let temp = file.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, &file))
        .map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            format!("cannot write {}: {e}", file.display())
        })
}

fn remove_old(dir: &Path) {
    let old = std::time::Duration::from_millis(COST_KEPT_MS);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let ours = name.to_string_lossy().starts_with("claude-");
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > old);
        if ours && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// temet-work's state folder, from the environment `get` reads:
/// `$XDG_STATE_HOME/temet-work`, else `~/.local/state/temet-work`.
pub fn state_folder(get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |k: &str| get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_STATE_HOME")
        .or_else(|| set("HOME").map(|h| h.join(".local").join("state")))
        .map(|s| s.join("temet-work"))
}

/// The folder the login lives in, where the person's own command is looked for, from the
/// environment `get` reads: `CLAUDE_SECURESTORAGE_CONFIG_DIR` when set, else
/// `CLAUDE_CONFIG_DIR`, else `.claude` in the home folder.
pub fn status_folder(get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let home = || get("HOME").map(|h| PathBuf::from(h).join(".claude"));
    match get("CLAUDE_SECURESTORAGE_CONFIG_DIR") {
        Some(v) if v.is_empty() => home(),
        Some(v) => Some(PathBuf::from(v)),
        None => get("CLAUDE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(home),
    }
}

/// The person's own status line command and the folder it runs in, from the
/// project's `.claude/settings.local.json`, its `.claude/settings.json`, then
/// `settings.json` in `claude_dir`. A command of temet-work's is not returned.
pub fn person_command(input: &Value, claude_dir: &Path) -> Option<(String, PathBuf)> {
    let project = input
        .pointer("/workspace/project_dir")
        .or_else(|| input.get("cwd"))
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let mut files = Vec::new();
    if let Some(p) = &project {
        files.push(p.join(".claude/settings.local.json"));
        files.push(p.join(".claude/settings.json"));
    }
    files.push(claude_dir.join("settings.json"));
    let command = files.iter().find_map(|f| {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok()?;
        let c = v
            .pointer("/statusLine/command")?
            .as_str()?
            .trim()
            .to_string();
        (!c.is_empty()).then_some(c)
    })?;
    if is_ours(&command) {
        return None;
    }
    let dir = project
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("."));
    Some((command, dir))
}

/// Runs `command` with `sh -c` in `dir`, with `input` on standard input and
/// [`NESTED_VAR`] set, and gives back its standard output and exit code. One
/// that cannot be started gives nothing and exit code 1.
pub fn run_command(command: &str, dir: &Path, input: &[u8]) -> StatusLine {
    use std::process::{Command, Stdio};
    let child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(dir)
        .env(NESTED_VAR, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn();
    let Ok(mut child) = child else {
        return StatusLine {
            output: Vec::new(),
            code: 1,
        };
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    match child.wait_with_output() {
        Ok(out) => StatusLine {
            output: out.stdout,
            code: out.status.code().unwrap_or(1),
        },
        Err(_) => StatusLine {
            output: Vec::new(),
            code: 1,
        },
    }
}

/// What the status line command does for `input`: keeps the session's cost under `state`,
/// then runs the person's own command from `claude_dir`, even when the cost cannot be
/// written. With [`NESTED_VAR`] set it does neither.
pub fn run(input: &[u8], state: &Path, claude_dir: &Path, nested: bool) -> StatusLine {
    if nested {
        return StatusLine::default();
    }
    let Ok(parsed) = serde_json::from_slice::<Value>(input) else {
        return StatusLine::default();
    };
    if let Err(e) = keep_cost(&parsed, state) {
        eprintln!("temet-work statusline: {e}");
    }
    match person_command(&parsed, claude_dir) {
        Some((command, dir)) => run_command(&command, &dir, input),
        None => StatusLine::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: &str = include_str!("../../tests/fixtures/statusline-both.json");
    const WEEK: &str = include_str!("../../tests/fixtures/statusline-seven-day-only.json");

    fn temp(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tw-test")
            .join(format!("statusline-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test dir");
        dir
    }

    fn json(text: &str) -> Value {
        serde_json::from_str(text).expect("json")
    }

    /// The fixture's input with its project folder set to `project`.
    fn input_in(text: &str, project: &Path) -> Vec<u8> {
        let mut v = json(text);
        v["workspace"]["project_dir"] = Value::String(project.to_string_lossy().into_owned());
        v["cwd"] = v["workspace"]["project_dir"].clone();
        serde_json::to_vec(&v).expect("json")
    }

    #[test]
    fn the_persons_command_runs_with_the_input_and_its_output_and_code_pass_through() {
        let dir = temp("person");
        let (home, project, state) = (dir.join("home"), dir.join("watch"), dir.join("state"));
        std::fs::create_dir_all(project.join(".claude")).expect("dirs");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::write(
            home.join("settings.json"),
            r#"{"statusLine":{"type":"command","command":"cat > seen.json; echo Vimes on the night watch; exit 3"}}"#,
        )
        .expect("settings");
        let input = input_in(BOTH, &project);
        let out = run(&input, &state, &home, false);
        assert_eq!(out.output, b"Vimes on the night watch\n");
        assert_eq!(out.code, 3);
        assert_eq!(
            std::fs::read(project.join("seen.json")).expect("its input"),
            input,
            "it ran in the project with the same input"
        );
        let id = json(BOTH)["session_id"]
            .as_str()
            .expect("an id")
            .to_string();
        assert_eq!(cost_cents(&state, &id), Some(1), "its cost is kept");
        std::fs::write(
            project.join(".claude/settings.local.json"),
            r#"{"statusLine":{"type":"command","command":"echo Carrot"}}"#,
        )
        .expect("local settings");
        let out = run(&input, &state, &home, false);
        assert_eq!((out.output.as_slice(), out.code), (&b"Carrot\n"[..], 0));
        let nested = run(&input, &state, &home, true);
        assert_eq!(nested, StatusLine::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn our_own_command_is_not_run_and_none_found_prints_nothing() {
        let dir = temp("own");
        let (home, project, state) = (dir.join("home"), dir.join("watch"), dir.join("state"));
        std::fs::create_dir_all(&project).expect("project");
        std::fs::create_dir_all(&home).expect("home");
        let input = input_in(WEEK, &project);
        let none = run(&input, &state, &home, false);
        assert_eq!(none, StatusLine::default());
        for ours in [COMMAND, "temet-work statusline claude"] {
            std::fs::write(home.join("settings.json"), settings_with(ours)).expect("settings");
            assert_eq!(person_command(&json(WEEK), &home), None, "{ours}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A settings file whose status line runs `command`.
    fn settings_with(command: &str) -> String {
        serde_json::json!({"statusLine": {"type": "command", "command": command}}).to_string()
    }

    #[test]
    fn the_command_runs_the_temet_work_the_daemon_names_whatever_path_the_shell_has() {
        let dir = temp("bin");
        let bin = dir.join("daemon-temet-work");
        std::fs::write(&bin, "#!/bin/sh\necho \"daemon's build: $*\"\n").expect("bin");
        let old = dir.join("old");
        std::fs::create_dir_all(&old).expect("old");
        std::fs::write(old.join("temet-work"), "#!/bin/sh\nexit 2\n").expect("old bin");
        for f in [&bin, &old.join("temet-work")] {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
        let run = |with_bin: bool| {
            let mut c = std::process::Command::new("sh");
            c.arg("-c")
                .arg(COMMAND)
                .env("PATH", format!("{}:/bin:/usr/bin", old.display()));
            if with_bin {
                c.env(::harness::BIN_VAR, &bin);
            } else {
                c.env_remove(::harness::BIN_VAR);
            }
            c.output().expect("ran")
        };
        let named = run(true);
        assert_eq!(
            String::from_utf8_lossy(&named.stdout),
            "daemon's build: statusline claude\n"
        );
        assert_eq!(run(false).status.code(), Some(2));
        assert!(
            settings_arg().contains("TEMET_WORK_BIN"),
            "{}",
            settings_arg()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_status_line_keeps_the_sessions_cost_and_usage_reads_it() {
        let dir = temp("cost");
        let state = dir.join("state");
        let input = json(BOTH);
        keep_cost(&input, &state).expect("kept");
        let id = input["session_id"].as_str().expect("an id");
        assert_eq!(cost_cents(&state, id), Some(1));
        let file = cost_file(&state, id).expect("a file");
        assert!(file.ends_with(format!("sessions/claude-{id}.json")));
        let mut dearer = input.clone();
        dearer["cost"]["total_cost_usd"] = serde_json::json!(2.5);
        keep_cost(&dearer, &state).expect("kept");
        assert_eq!(cost_cents(&state, id), Some(250));
        keep_cost(&serde_json::json!({"session_id": id}), &state).expect("no cost");
        assert_eq!(
            cost_cents(&state, id),
            Some(250),
            "an input with no cost changes nothing"
        );
        assert_eq!(cost_file(&state, "../x"), None);
        assert_eq!(
            state_folder(|k| (k == "XDG_STATE_HOME").then(|| "/s".to_string())),
            Some(PathBuf::from("/s/temet-work"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
