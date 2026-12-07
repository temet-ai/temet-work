//! Claude Code's status line, which keeps an account's usage windows in a small
//! file ([`run`], [`readings_file`]) and then runs the person's own status line
//! command; [`read`] gives the kept windows back.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use ::harness::{RawReading, StatusLine};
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

/// Where the readings are said to come from.
pub const SOURCE: &str = "statusline";

/// The windows Claude Code reports, with their length in minutes.
const WINDOWS: [(&str, u32); 2] = [("five_hour", 300), ("seven_day", 10_080)];

/// The settings that make [`COMMAND`] the status line.
pub fn settings() -> Value {
    serde_json::json!({"statusLine": {"type": "command", "command": COMMAND}})
}

/// The value of `--settings` that makes [`COMMAND`] the status line.
pub fn settings_arg() -> String {
    settings().to_string()
}

/// The file the windows of the Claude home `claude_dir` are kept in, under
/// `state`: `limits/claude-<16 hex digits of the home's SHA-256>.json`.
pub fn readings_file(state: &Path, claude_dir: &Path) -> PathBuf {
    state.join("limits").join(format!(
        "claude-{}.json",
        ::harness::short_digest(&claude_dir.to_string_lossy())
    ))
}

/// The windows in `input`, as `(minutes, percent, reset in seconds)`; `None`
/// when it has no `rate_limits`, as before the session's first response.
pub fn windows(input: &Value) -> Option<Vec<(u32, f64, i64)>> {
    let limits = input.get("rate_limits")?.as_object()?;
    Some(
        WINDOWS
            .iter()
            .filter_map(|(name, mins)| {
                let w = limits.get(*name)?;
                Some((
                    *mins,
                    w.get("used_percentage")?.as_f64()?,
                    w.get("resets_at")?.as_i64()?,
                ))
            })
            .collect(),
    )
}

/// The readings to keep for `windows` at `now_ms`: each confirmed now, and
/// first seen when `old` first held the same figures, else now.
pub fn update(
    old: &[RawReading],
    windows: &[(u32, f64, i64)],
    identity: Option<&str>,
    now_ms: u64,
) -> Vec<RawReading> {
    windows
        .iter()
        .map(|&(mins, used, resets)| {
            let seen_ms = old
                .iter()
                .find(|r| {
                    r.window_mins == mins
                        && r.used_percent == used
                        && r.resets_at_s == resets
                        && r.identity.as_deref() == identity
                })
                .map_or(now_ms, |r| r.seen_ms);
            RawReading {
                window_mins: mins,
                used_percent: used,
                resets_at_s: resets,
                seen_ms,
                confirmed_ms: now_ms,
                source: SOURCE.into(),
                identity: identity.map(String::from),
            }
        })
        .collect()
}

/// The readings kept in `file`; none when it is missing or unreadable.
pub fn read(file: &Path) -> Vec<RawReading> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Keeps the windows of `input` in `file`, replacing it whole (a temporary
/// file, then a rename). An input without `rate_limits` changes nothing.
pub fn keep(input: &Value, file: &Path, identity: Option<&str>, now_ms: u64) -> Result<(), String> {
    let Some(windows) = windows(input) else {
        return Ok(());
    };
    let readings = update(&read(file), &windows, identity, now_ms);
    let dir = file.parent().ok_or("the readings file has no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let text = serde_json::to_string(&readings).map_err(|e| e.to_string())?;
    let temp = file.with_extension(format!("json.tmp{}", std::process::id()));
    std::fs::write(&temp, text)
        .and_then(|()| std::fs::rename(&temp, file))
        .map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            format!("cannot write {}: {e}", file.display())
        })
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
    let text = std::fs::read_to_string(cost_file(state, id)?).ok()?;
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

/// The Claude user file that names the login, from the environment `get`
/// reads: `.claude.json` in the folder `CLAUDE_CONFIG_DIR` names, where Claude
/// Code keeps it when that is set, else in the home folder.
pub fn claude_json(get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    get("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .or_else(|| get("HOME"))
        .map(|d| PathBuf::from(d).join(".claude.json"))
}

/// The folder the login lives in, which keys the readings file, from the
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

/// A digest of the login in the Claude user file `claude_json`
/// (`oauthAccount.accountUuid`), never the login itself; none when it names
/// none.
pub fn identity(claude_json: &Path) -> Option<String> {
    let text = std::fs::read_to_string(claude_json).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let id = v.get("oauthAccount")?.get("accountUuid")?.as_str()?;
    Some(::harness::short_digest(id))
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

/// What the status line command does for `input`: keeps its windows in the file of
/// `claude_dir` under `state` with the login in `claude_json`, then runs the person's own
/// command, even when that file cannot be written. With [`NESTED_VAR`] set it does neither.
pub fn run(
    input: &[u8],
    state: &Path,
    claude_dir: &Path,
    claude_json: &Path,
    nested: bool,
    now_ms: u64,
) -> StatusLine {
    if nested {
        return StatusLine::default();
    }
    let Ok(parsed) = serde_json::from_slice::<Value>(input) else {
        return StatusLine::default();
    };
    if let Err(e) = keep(
        &parsed,
        &readings_file(state, claude_dir),
        identity(claude_json).as_deref(),
        now_ms,
    ) {
        eprintln!("temet-work statusline: {e}");
    }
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
    const NONE: &str = include_str!("../../tests/fixtures/statusline-no-rate-limits.json");
    /// 3 December 2026 at 12:00 UTC, in milliseconds since 1970.
    const NOW: u64 = 1_796_299_200_000;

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
    fn a_recorded_input_gives_each_window_it_has_and_none_before_the_first_response() {
        assert_eq!(
            windows(&json(BOTH)),
            Some(vec![
                (300, 42.0, 1_796_290_800),
                (10_080, 63.0, 1_796_612_400)
            ])
        );
        assert_eq!(
            windows(&json(WEEK)),
            Some(vec![(10_080, 63.0, 1_796_612_400)]),
            "a missing window gives no reading"
        );
        assert_eq!(windows(&json(NONE)), None);
    }

    #[test]
    fn a_second_run_with_the_same_figures_keeps_seen_and_moves_confirmed() {
        let dir = temp("seen");
        let file = readings_file(&dir, Path::new("/home/vimes/.claude"));
        keep(&json(BOTH), &file, Some("a1b2c3d4e5f60718"), NOW).expect("kept");
        keep(&json(BOTH), &file, Some("a1b2c3d4e5f60718"), NOW + 60_000).expect("kept");
        let kept = read(&file);
        assert_eq!(kept.len(), 2);
        assert!(
            kept.iter()
                .all(|r| r.seen_ms == NOW && r.confirmed_ms == NOW + 60_000)
        );
        assert_eq!(kept[0].identity.as_deref(), Some("a1b2c3d4e5f60718"));
        let week = BOTH.replace("\"used_percentage\": 63", "\"used_percentage\": 64");
        keep(&json(&week), &file, Some("a1b2c3d4e5f60718"), NOW + 120_000).expect("kept");
        let seen = |file: &Path| read(file).iter().map(|r| r.seen_ms).collect::<Vec<_>>();
        assert_eq!(seen(&file), [NOW, NOW + 120_000]);
        keep(&json(&week), &file, Some("ffffeeeeddddcccc"), NOW + 180_000).expect("kept");
        assert_eq!(seen(&file), [NOW + 180_000, NOW + 180_000]);
        let kept = read(&file);
        keep(&json(NONE), &file, None, NOW + 240_000).expect("kept");
        assert_eq!(read(&file), kept);
        let _ = std::fs::remove_dir_all(&dir);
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
        std::fs::write(
            home.join(".claude.json"),
            r#"{"oauthAccount":{"accountUuid":"00000000-0000-4000-8000-00000000cafe"}}"#,
        )
        .expect("user file");
        let input = input_in(BOTH, &project);
        let out = run(
            &input,
            &state,
            &home,
            &home.join(".claude.json"),
            false,
            NOW,
        );
        assert_eq!(out.output, b"Vimes on the night watch\n");
        assert_eq!(out.code, 3);
        assert_eq!(
            std::fs::read(project.join("seen.json")).expect("its input"),
            input,
            "it ran in the project with the same input"
        );
        let kept = read(&readings_file(&state, &home));
        assert_eq!(kept.len(), 2);
        assert_eq!(
            kept[0].identity,
            Some(::harness::short_digest(
                "00000000-0000-4000-8000-00000000cafe"
            ))
        );
        std::fs::write(
            project.join(".claude/settings.local.json"),
            r#"{"statusLine":{"type":"command","command":"echo Carrot"}}"#,
        )
        .expect("local settings");
        let out = run(
            &input,
            &state,
            &home,
            &home.join(".claude.json"),
            false,
            NOW,
        );
        assert_eq!((out.output.as_slice(), out.code), (&b"Carrot\n"[..], 0));
        let nested = run(&input, &state, &home, &home.join(".claude.json"), true, NOW);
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
        let none = run(
            &input,
            &state,
            &home,
            &home.join(".claude.json"),
            false,
            NOW,
        );
        assert_eq!(none, StatusLine::default());
        assert_eq!(read(&readings_file(&state, &home)).len(), 1, "still kept");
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
    fn the_login_is_read_from_the_config_folder_when_one_is_named() {
        let env = |config: Option<&'static str>| {
            move |k: &str| match k {
                "CLAUDE_CONFIG_DIR" => config.map(String::from),
                "HOME" => Some("/home/vimes".to_string()),
                _ => None,
            }
        };
        assert_eq!(
            claude_json(env(Some("/home/vimes/.claude-watch"))),
            Some(PathBuf::from("/home/vimes/.claude-watch/.claude.json"))
        );
        assert_eq!(
            claude_json(env(Some(""))),
            Some(PathBuf::from("/home/vimes/.claude.json")),
            "an empty variable names no folder"
        );
        assert_eq!(
            claude_json(env(None)),
            Some(PathBuf::from("/home/vimes/.claude.json"))
        );
        let dir = temp("login");
        for (name, id) in [
            ("a", "00000000-0000-4000-8000-0000000000aa"),
            ("b", "00000000-0000-4000-8000-0000000000bb"),
        ] {
            std::fs::create_dir_all(dir.join(name)).expect("home");
            std::fs::write(
                dir.join(name).join(".claude.json"),
                serde_json::json!({"oauthAccount": {"accountUuid": id}}).to_string(),
            )
            .expect("user file");
        }
        let second = dir.join("b").to_string_lossy().into_owned();
        let in_b = claude_json(|k: &str| match k {
            "CLAUDE_CONFIG_DIR" => Some(second.clone()),
            _ => Some(dir.join("a").to_string_lossy().into_owned()),
        })
        .expect("a file");
        assert_eq!(
            identity(&in_b),
            Some(::harness::short_digest(
                "00000000-0000-4000-8000-0000000000bb"
            ))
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
