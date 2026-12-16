//! agy's status line, which keeps one small record of each conversation ([`run`],
//! [`record_file`]) and then runs the person's own status line command.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use ::harness::StatusLine;
use serde_json::Value;

/// The status line command each agent is started with, naming the daemon's own
/// `temet-work` through `TEMET_WORK_BIN` ([`::harness::BIN_VAR`]).
pub const COMMAND: &str = r#""${TEMET_WORK_BIN:-temet-work}" statusline agy"#;

/// The variable set for the person's own command, so a command that runs
/// temet-work's again runs nothing.
pub const NESTED_VAR: &str = "TEMET_WORK_STATUSLINE";

/// How long a conversation's record is kept after it was written.
const KEPT: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 60 * 60);

/// The `statusLine` setting that shows [`COMMAND`]'s line below agy's own.
pub fn settings() -> Value {
    serde_json::json!({"type": "command", "command": COMMAND, "stack_with_default": true})
}

fn is_ours(command: &str) -> bool {
    command.starts_with("temet-work statusline") || command.contains(::harness::BIN_VAR)
}

/// temet-work's state folder, from the environment `get` reads:
/// `$XDG_STATE_HOME/temet-work`, else `~/.local/state/temet-work`.
pub fn state_folder(get: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |k: &str| get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("XDG_STATE_HOME")
        .or_else(|| set("HOME").map(|h| h.join(".local/state")))
        .map(|s| s.join("temet-work"))
}

/// The file the record of the conversation `id` is kept in, under `state`:
/// `sessions/agy-ID.json`. None for an id that is not a UUID.
pub fn record_file(state: &Path, id: &str) -> Option<PathBuf> {
    ::harness::is_uuid(id).then(|| state.join("sessions").join(format!("agy-{id}.json")))
}

/// What is kept of a conversation.
#[derive(Debug, PartialEq, Eq)]
pub struct Record {
    /// The folder it runs in, as agy names it.
    pub folder: PathBuf,
    /// The digest of the launch that opened it ([`::harness::launch_sha256`]); none in a
    /// record that names no launch, which is found for no agent.
    pub launch_sha256: Option<String>,
}

impl Record {
    /// The record in `file`; none when it cannot be read.
    pub fn read(file: &Path) -> Option<Record> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        Some(Record {
            folder: v["folder"].as_str()?.into(),
            launch_sha256: v["launch_sha256"].as_str().map(String::from),
        })
    }

    fn text(&self) -> String {
        serde_json::json!({
            "folder": self.folder.to_string_lossy(),
            "launch_sha256": self.launch_sha256,
        })
        .to_string()
    }
}

/// What [`run`] does outside this process.
pub trait System {
    /// Writes `text` as the whole of `file`.
    fn write(&mut self, file: &Path, text: &str) -> Result<(), String>;
    /// Runs the person's `command` in `dir` with `input` on standard input.
    fn command(&mut self, command: &str, dir: &Path, input: &[u8]) -> StatusLine;
}

/// This machine.
pub struct Machine;

impl System for Machine {
    fn write(&mut self, file: &Path, text: &str) -> Result<(), String> {
        let temp = file.with_extension(format!("json.tmp{}", std::process::id()));
        std::fs::write(&temp, text)
            .and_then(|()| std::fs::rename(&temp, file))
            .map_err(|e| {
                let _ = std::fs::remove_file(&temp);
                format!("cannot write {}: {e}", file.display())
            })
    }

    fn command(&mut self, command: &str, dir: &Path, input: &[u8]) -> StatusLine {
        use std::process::{Command, Stdio};
        let failed = StatusLine {
            output: Vec::new(),
            code: 1,
        };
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
            return failed;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input);
        }
        match child.wait_with_output() {
            Ok(out) => StatusLine {
                output: out.stdout,
                code: out.status.code().unwrap_or(1),
            },
            Err(_) => failed,
        }
    }
}

/// Writes the record of `input`'s conversation under `state` when it has none, and
/// first removes the records unchanged for [`KEPT`]. An input with no conversation
/// yet, or a launch with no `secret`, writes nothing.
fn keep(
    input: &Value,
    state: &Path,
    secret: Option<&str>,
    system: &mut dyn System,
) -> Result<(), String> {
    let text = |key: &str| input.get(key).and_then(Value::as_str);
    let secret = secret.filter(|s| !s.is_empty());
    let (Some(id), Some(folder), Some(secret)) = (text("conversation_id"), text("cwd"), secret)
    else {
        return Ok(());
    };
    let Some(file) = record_file(state, id).filter(|f| !f.exists()) else {
        return Ok(());
    };
    let dir = state.join("sessions");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    remove_old(&dir);
    let record = Record {
        folder: folder.into(),
        launch_sha256: Some(::harness::launch_sha256(secret)),
    };
    system.write(&file, &record.text())
}

fn remove_old(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with("agy-");
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > KEPT);
        if ours && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The person's own status line command, from `settings.json` in agy's `home`.
/// A command of temet-work's is not returned.
fn person_command(home: &Path) -> Option<String> {
    let text = std::fs::read_to_string(home.join("settings.json")).ok()?;
    let settings: Value = serde_json::from_str(&text).ok()?;
    let command = settings.pointer("/statusLine/command")?.as_str()?.trim();
    (!command.is_empty() && !is_ours(command)).then(|| command.to_string())
}

/// Where a status line runs and what it knows of its agent.
#[derive(Clone, Copy)]
pub struct At<'a> {
    /// temet-work's state folder.
    pub state: &'a Path,
    /// agy's own folder.
    pub home: &'a Path,
    /// The secret the agent's launch was given ([`::harness::SECRET_VAR`]).
    pub secret: Option<&'a str>,
    /// Whether [`NESTED_VAR`] is set.
    pub nested: bool,
}

/// What the status line command does for `input`: keeps the conversation's record, then
/// runs the person's own command, even when the record cannot be written. A nested one
/// does neither.
pub fn run(input: &[u8], at: &At, system: &mut dyn System) -> StatusLine {
    if at.nested {
        return StatusLine::default();
    }
    let Ok(parsed) = serde_json::from_slice::<Value>(input) else {
        return StatusLine::default();
    };
    if let Err(e) = keep(&parsed, at.state, at.secret, system) {
        eprintln!("temet-work statusline: {e}");
    }
    let Some(command) = person_command(at.home) else {
        return StatusLine::default();
    };
    let dir = parsed
        .get("cwd")
        .and_then(Value::as_str)
        .map(Path::new)
        .filter(|d| d.is_dir())
        .unwrap_or(Path::new("."));
    system.command(&command, dir, input)
}

#[cfg(test)]
mod tests {
    use super::super::{Agy, scratch};
    use super::*;
    use ::harness::{Harness as _, Session, launch_sha256, task_sha256};

    const ID: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

    /// Counts what it is asked to do; its writes fail while `full`.
    #[derive(Default)]
    struct Counted {
        full: bool,
        writes: usize,
        commands: Vec<(String, PathBuf, Vec<u8>)>,
    }

    impl System for Counted {
        fn write(&mut self, file: &Path, text: &str) -> Result<(), String> {
            self.writes += 1;
            if self.full {
                return Err("the disk is full".into());
            }
            Machine.write(file, text)
        }

        fn command(&mut self, command: &str, dir: &Path, input: &[u8]) -> StatusLine {
            self.commands
                .push((command.into(), dir.into(), input.into()));
            StatusLine {
                output: b"Vimes on the night watch\n".to_vec(),
                code: 3,
            }
        }
    }

    #[test]
    fn three_lines_of_a_conversation_write_one_record_and_run_the_persons_command_each_time() {
        let dir = scratch("statusline");
        let (home, state, watch) = (dir.join("home"), dir.join("state"), dir.join("watch"));
        let sessions = state.join("sessions");
        for d in [&home, &sessions, &watch] {
            std::fs::create_dir_all(d).expect("dirs");
        }
        let old = std::time::SystemTime::now() - KEPT - std::time::Duration::from_secs(86_400);
        for name in ["agy-old.json", "claude-old.json"] {
            let file = std::fs::File::create(sessions.join(name)).expect("old file");
            file.set_modified(old).expect("its time");
        }
        std::fs::write(sessions.join("agy-new.json"), "").expect("new file");
        let says = |command: &str| {
            let line = serde_json::json!({"statusLine": {"type": "command", "command": command}});
            std::fs::write(home.join("settings.json"), line.to_string()).expect("settings");
        };
        let at = At {
            state: &state,
            home: &home,
            secret: Some("octarine"),
            nested: false,
        };
        let input = serde_json::json!({
            "cwd": watch, "conversation_id": ID, "email": "vimes@example.com",
        })
        .to_string()
        .into_bytes();

        says("night-watch --line");
        let mut system = Counted {
            full: true,
            ..Default::default()
        };
        let line = run(&input, &at, &mut system);
        assert_eq!((system.writes, line.code), (1, 3), "a write that fails");
        for secret in [None, Some("")] {
            let mut system = Counted::default();
            let line = run(&input, &At { secret, ..at }, &mut system);
            assert_eq!((system.writes, line.code), (0, 3), "{secret:?}");
        }
        let mut system = Counted::default();
        for _ in 0..3 {
            let line = run(&input, &at, &mut system);
            assert_eq!(line.output, b"Vimes on the night watch\n");
            assert_eq!(line.code, 3);
        }
        assert_eq!(system.writes, 1);
        let ran = ("night-watch --line".to_string(), watch.clone(), input);
        assert_eq!(system.commands, vec![ran.clone(); 3]);
        let kept = std::fs::read_to_string(record_file(&state, ID).unwrap()).expect("the record");
        assert_eq!(
            serde_json::from_str::<Value>(&kept).expect("json"),
            serde_json::json!({"folder": watch, "launch_sha256": launch_sha256("octarine")})
        );
        let left = |name: &str| sessions.join(name).exists();
        assert!(!left("agy-old.json") && left("agy-new.json") && left("claude-old.json"));

        let nested = At { nested: true, ..at };
        assert_eq!(run(&ran.2, &nested, &mut system), StatusLine::default());
        for ours in [COMMAND, "temet-work statusline agy", " "] {
            says(ours);
            let line = run(&ran.2, &at, &mut system);
            assert_eq!(line, StatusLine::default(), "{ours}");
        }
        assert_eq!((system.writes, system.commands.len()), (1, 3));

        let unknown = Session {
            folder: Some(watch.clone()),
            started_ms: Some(5),
            task_sha256: Some(task_sha256("Mend the clock")),
            launch_sha256: Some(launch_sha256("octarine")),
            session_id: None,
        };
        let read = Agy.usage_program(&unknown).expect("read until it is found");
        let launch = launch_sha256("octarine");
        assert_eq!(
            read.argv[..4],
            ["temet-work", "agent-usage", "agy", "--folder"]
        );
        assert_eq!(read.argv[4], watch.to_string_lossy());
        assert_eq!(read.argv[5..], ["--launch-sha256", &launch]);
        let mut unread = [(); 3].map(|()| unknown.clone());
        unread[0].session_id = Some(ID.into());
        unread[1].folder = None;
        unread[2].launch_sha256 = None;
        for session in unread {
            assert_eq!(Agy.usage_program(&session), None, "{session:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
