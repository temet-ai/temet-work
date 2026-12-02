//! The tmux commands a runner needs, on one tmux server, through a [`Shell`].
//! Every call is `tmux -L SOCKET -f /dev/null ...`: a server of temet-work's
//! own, which keeps a person's own sessions out of every list and stop, and
//! never reads the person's `~/.tmux.conf`, whose options would change what a
//! pane does when its program ends and what its screen shows. Each tmux call
//! runs with its environment cleared ([`crate::shell::KEPT`]), so the server's
//! environment never holds the daemon's tokens.
//!
//! A program and its environment reach a pane through a script file, never
//! through tmux's command line ([`Server::start`]). Nothing here names a runner
//! type: another runner that reaches a shell some other way uses the same
//! calls.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::screen::{Classified, classify};
use crate::shell::{Call, Ran, Shell, ShellError};

/// The session option that holds a session's labels, as JSON.
pub const LABELS: &str = "@temet-work-labels";

/// The session option that holds how many turns a session has finished.
pub const TURNS: &str = "@temet-work-turns";

/// How long one tmux call may take.
pub const TMUX_LIMIT: Duration = Duration::from_secs(10);

/// How long a send waits between pasting its text and pressing Enter, so a
/// program reading a paste has taken it in before the key comes.
pub const PASTE_SETTLE: Duration = Duration::from_millis(200);

/// The size of a new session's window: wide enough that an agent's status
/// line is not cut.
const SIZE: (&str, &str) = ("200", "50");

/// The format of one listed pane: its session, whether its program ended,
/// and the session's turns and labels. The labels go last, as JSON may hold
/// spaces.
const LISTED: &str = "#{session_name} #{pane_dead} #{@temet-work-turns} #{@temet-work-labels}";

/// Why a tmux call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerError {
    /// tmux is not on the `PATH`.
    NoTmux,
    /// No server runs on the socket: it starts with the first session.
    NoServer,
    /// No such session.
    NoSession,
    /// A session already has that name.
    Taken,
    /// Anything else, in a line.
    Failed(String),
}

impl std::fmt::Display for ServerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoTmux => f.write_str("tmux is not on PATH"),
            Self::NoServer => f.write_str("no tmux server is running"),
            Self::NoSession => f.write_str("no such tmux session"),
            Self::Taken => f.write_str("a tmux session already has that name"),
            Self::Failed(e) => f.write_str(e),
        }
    }
}

/// A session as the server lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// Its name.
    pub name: String,
    /// Whether its program has ended and its pane stays, as with
    /// `remain-on-exit` on.
    pub dead: bool,
    /// The turns it has finished, from [`TURNS`].
    pub turns: Option<u64>,
    /// Its labels, from [`LABELS`]; empty for a session temet-work did not
    /// start.
    pub labels: BTreeMap<String, String>,
}

/// One tmux server, reached through a shell.
#[derive(Clone)]
pub struct Server {
    shell: Arc<dyn Shell>,
    socket: String,
    scripts: PathBuf,
}

/// `text` in single quotes, for `sh`.
pub fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The script a pane runs: it removes itself, exports each variable and
/// `exec`s the program with each argument as given. A variable whose name `sh`
/// would not take is left out.
pub fn script(argv: &[String], env: &[(String, String)]) -> String {
    let mut s = String::from("rm -f -- \"$0\"\n");
    for (k, v) in env {
        let name_ok = !k.is_empty()
            && !k.starts_with(|c: char| c.is_ascii_digit())
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if name_ok {
            s.push_str(&format!("export {k}={}\n", quoted(v)));
        }
    }
    let words: Vec<String> = argv.iter().map(|a| quoted(a)).collect();
    s.push_str(&format!("exec {}\n", words.join(" ")));
    s
}

fn target(name: &str) -> String {
    format!("={name}:")
}

impl Server {
    /// The server on `socket` (`tmux -L SOCKET`), writing start scripts to
    /// `scripts`.
    pub fn new(shell: Arc<dyn Shell>, socket: impl Into<String>, scripts: PathBuf) -> Self {
        Self {
            shell,
            socket: socket.into(),
            scripts,
        }
    }

    /// The socket's name.
    pub fn socket(&self) -> &str {
        &self.socket
    }

    /// The folder start scripts are written to.
    pub fn scripts(&self) -> &Path {
        &self.scripts
    }

    fn tmux(&self, args: &[&str], stdin: Option<&str>) -> Result<Ran, ServerError> {
        let mut argv: Vec<String> = ["tmux", "-L", &self.socket, "-f", "/dev/null"]
            .iter()
            .map(|a| a.to_string())
            .collect();
        argv.extend(args.iter().map(|a| a.to_string()));
        let call = Call {
            argv,
            env: Vec::new(),
            stdin: stdin.map(String::from),
            clear_env: true,
        };
        let ran = self.shell.run(&call, TMUX_LIMIT).map_err(|e| match e {
            ShellError::NotFound(_) => ServerError::NoTmux,
            ShellError::TimedOut => ServerError::Failed(format!(
                "tmux did not answer within {} s",
                TMUX_LIMIT.as_secs()
            )),
            ShellError::Other(e) => ServerError::Failed(e),
        })?;
        if ran.ok() {
            return Ok(ran);
        }
        let said = ran.first_error().to_string();
        let lower = said.to_lowercase();
        Err(
            if lower.contains("no server running") || lower.contains("error connecting to") {
                ServerError::NoServer
            } else if lower.contains("can't find") || lower.contains("no such session") {
                ServerError::NoSession
            } else if lower.contains("duplicate session") {
                ServerError::Taken
            } else if said.is_empty() {
                ServerError::Failed(format!("tmux exited {:?}", ran.code))
            } else {
                ServerError::Failed(format!("tmux: {said}"))
            },
        )
    }

    /// tmux's version, as `tmux -V` prints it: whether tmux is here.
    pub fn version(&self) -> Result<String, ServerError> {
        self.tmux(&["-V"], None)
            .map(|r| r.stdout.trim().to_string())
    }

    /// Where the start script of session `name` is written.
    pub fn script_path(&self, name: &str) -> PathBuf {
        self.scripts.join(format!("{name}.sh"))
    }

    fn write_script(&self, name: &str, text: &str) -> Result<PathBuf, ServerError> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
        let failed = |e: std::io::Error| {
            ServerError::Failed(format!(
                "cannot write the start script in {}: {e}",
                self.scripts.display()
            ))
        };
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.scripts)
            .map_err(failed)?;
        // The folder must be a folder of this user's: a symlink is refused, and
        // only the folder's owner can set its mode, so a folder another user
        // made in a shared place fails here and no script is written in it.
        let real = std::fs::symlink_metadata(&self.scripts).map_err(failed)?;
        if !real.file_type().is_dir() {
            return Err(failed(std::io::Error::other("it is not a folder")));
        }
        std::fs::set_permissions(&self.scripts, std::fs::Permissions::from_mode(0o700))
            .map_err(failed)?;
        // A script of this name is another start's, whose pane may not have read
        // it yet: the name is taken, and that script is left as it is.
        let path = self.script_path(name);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => ServerError::Taken,
                _ => failed(e),
            })?;
        file.write_all(text.as_bytes()).map_err(failed)?;
        Ok(path)
    }

    /// Starts `argv` with `env` added in a new detached session `name`, in
    /// `cwd`, labelled with `labels`. The program and its environment go in a
    /// script file of mode 0600 that the pane's `sh` removes as it reads it,
    /// so no tmux command line holds them. The labels and the turn count are
    /// set in the same tmux call that makes the session. A start that fails
    /// removes its script, which is its own: a name whose script is already
    /// there is [`ServerError::Taken`] before anything is written.
    pub fn start(
        &self,
        name: &str,
        cwd: &Path,
        argv: &[String],
        env: &[(String, String)],
        labels: &BTreeMap<String, String>,
    ) -> Result<(), ServerError> {
        if argv.is_empty() {
            return Err(ServerError::Failed("no program to start".into()));
        }
        let path = self.write_script(name, &script(argv, env))?;
        let labels = serde_json::to_string(labels).unwrap_or_default();
        let (t, cwd, path_text) = (
            target(name),
            cwd.to_string_lossy().into_owned(),
            path.to_string_lossy().into_owned(),
        );
        let result = self.tmux(
            &[
                "new-session",
                "-d",
                "-s",
                name,
                "-x",
                SIZE.0,
                "-y",
                SIZE.1,
                "-c",
                &cwd,
                "sh",
                &path_text,
                ";",
                "set-option",
                "-t",
                &t,
                LABELS,
                &labels,
                ";",
                "set-option",
                "-t",
                &t,
                TURNS,
                "0",
            ],
            None,
        );
        if result.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        result.map(|_| ())
    }

    /// Types `text` into session `name` as one paste, then presses Enter. The
    /// paste is bracketed (`paste-buffer -p`) when the program asked for it,
    /// so a program that does takes several lines as one message.
    pub fn send(&self, name: &str, text: &str) -> Result<(), ServerError> {
        let t = target(name);
        self.tmux(
            &[
                "load-buffer",
                "-b",
                name,
                "-",
                ";",
                "paste-buffer",
                "-b",
                name,
                "-d",
                "-p",
                "-t",
                &t,
            ],
            Some(text),
        )?;
        std::thread::sleep(PASTE_SETTLE);
        self.send_keys(name, &["Enter"])
    }

    /// Presses `keys` in session `name`, by tmux's key names (`Enter`, `Escape`).
    pub fn send_keys(&self, name: &str, keys: &[&str]) -> Result<(), ServerError> {
        let t = target(name);
        let mut args = vec!["send-keys", "-t", &t];
        args.extend_from_slice(keys);
        self.tmux(&args, None).map(|_| ())
    }

    /// The visible screen of session `name`.
    pub fn screen(&self, name: &str) -> Result<String, ServerError> {
        self.tmux(&["capture-pane", "-p", "-t", &target(name)], None)
            .map(|r| r.stdout)
    }

    /// What the screen of session `name` shows ([`classify`]).
    pub fn status(&self, name: &str) -> Result<Classified, ServerError> {
        self.screen(name).map(|s| classify(&s))
    }

    /// Ends session `name` and its program, and removes its start script if
    /// its pane never read it.
    pub fn stop(&self, name: &str) -> Result<(), ServerError> {
        let result = self
            .tmux(&["kill-session", "-t", &target(name)], None)
            .map(|_| ());
        let _ = std::fs::remove_file(self.script_path(name));
        result
    }

    /// Runs `argv` with `env` added to the daemon's environment, to its end,
    /// with no tmux and no terminal, giving it up to `limit`.
    pub fn exec(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
    ) -> Result<Ran, ShellError> {
        self.shell.run(
            &Call {
                argv: argv.to_vec(),
                env: env.to_vec(),
                stdin: None,
                clear_env: false,
            },
            limit,
        )
    }

    /// Every session on the server; none when no server runs.
    pub fn list(&self) -> Result<Vec<Session>, ServerError> {
        let ran = match self.tmux(&["list-panes", "-a", "-F", LISTED], None) {
            Ok(ran) => ran,
            Err(ServerError::NoServer) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut seen = BTreeSet::new();
        let mut sessions = Vec::new();
        for line in ran.stdout.lines() {
            let mut parts = line.splitn(4, ' ');
            let (Some(name), Some(dead)) = (parts.next(), parts.next()) else {
                continue;
            };
            if !seen.insert(name.to_string()) {
                continue;
            }
            let turns = parts.next().and_then(|t| t.parse().ok());
            let labels = parts
                .next()
                .and_then(|l| serde_json::from_str(l).ok())
                .unwrap_or_default();
            sessions.push(Session {
                name: name.to_string(),
                dead: dead == "1",
                turns,
                labels,
            });
        }
        Ok(sessions)
    }

    /// Stores `turns` as the turns session `name` has finished.
    pub fn set_turns(&self, name: &str, turns: u64) -> Result<(), ServerError> {
        self.tmux(
            &["set-option", "-t", &target(name), TURNS, &turns.to_string()],
            None,
        )
        .map(|_| ())
    }

    /// Removes each start script whose session `keep` does not name, as one
    /// left by a daemon that ended between writing it and its pane reading it.
    /// `keep` is asked for each script as it is found, so a caller can name a
    /// session whose start began after its list of sessions was read.
    pub fn sweep(&self, keep: impl Fn(&str) -> bool) {
        let Ok(entries) = std::fs::read_dir(&self.scripts) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
            let is_script = path.extension().is_some_and(|e| e == "sh");
            if is_script && stem.is_some_and(|s| !keep(&s)) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emulated::Emulated;

    fn folder(name: &str) -> PathBuf {
        // mike-keep: rust-temp-dir a test's scripts folder; Server::write_script refuses one that is a symlink or whose mode it cannot set, which a folder another user made is
        let dir = std::env::temp_dir().join(format!("tmux-server-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_script_run_by_sh_execs_the_exact_arguments_with_its_environment_and_removes_itself() {
        let dir = folder("script");
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("s.sh");
        let argv: Vec<String> = [
            "sh",
            "-c",
            "printf '%s|' \"$WATCH\" \"$1\" \"$2\"",
            "sh",
            "it's \"quoted\" $HOME",
            "two\nlines",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        let env = vec![
            ("WATCH".to_string(), "Sam's night".to_string()),
            ("BAD NAME".to_string(), "x".to_string()),
        ];
        std::fs::write(&path, script(&argv, &env)).expect("write");
        let out = std::process::Command::new("sh")
            .arg(&path)
            .output()
            .expect("sh");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "Sam's night|it's \"quoted\" $HOME|two\nlines|"
        );
        assert!(!path.exists(), "the script removes itself");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(not(feature = "runner"))]
    #[test]
    fn the_shared_module_does_all_six_without_the_runner() {
        let tmux = Emulated::default();
        let server = Server::new(Arc::new(tmux.clone()), "temet-work", folder("six"));
        let labels = BTreeMap::from([("agent".to_string(), "author-1".to_string())]);
        server
            .start(
                "author-1-1",
                Path::new("/srv/watch"),
                &["cat".into()],
                &[],
                &labels,
            )
            .expect("start");
        assert_eq!(tmux.labels("author-1-1"), Some(labels));
        server.send("author-1-1", "Sam Vimes").expect("send");
        assert!(
            server
                .screen("author-1-1")
                .expect("screen")
                .contains("Sam Vimes")
        );
        tmux.set_screen("author-1-1", "❯ \n");
        assert_eq!(server.status("author-1-1"), Ok(Classified::Idle));
        server.stop("author-1-1").expect("stop");
        assert!(tmux.sessions().is_empty());
        let run = |p: &str| server.exec(&[p.to_string()], &[], Duration::from_secs(1));
        assert!(run("true").expect("true").ok());
        assert!(!run("false").expect("false").ok());
    }

    #[test]
    fn every_tmux_call_names_the_socket_and_no_config_file() {
        let tmux = Emulated::default();
        let server = Server::new(Arc::new(tmux.clone()), "temet-work-x", folder("flags"));
        server
            .start(
                "a-1",
                Path::new("/srv"),
                &["cat".into()],
                &[],
                &BTreeMap::new(),
            )
            .expect("start");
        server.send("a-1", "hi").expect("send");
        server.screen("a-1").expect("screen");
        server.list().expect("list");
        server.set_turns("a-1", 2).expect("turns");
        server.stop("a-1").expect("stop");
        let calls = tmux.calls();
        assert!(calls.len() >= 6, "{calls:?}");
        for call in calls {
            assert_eq!(call[..5], ["tmux", "-L", "temet-work-x", "-f", "/dev/null"]);
        }
    }

    #[test]
    fn a_name_taken_and_a_missing_session_are_told_apart() {
        let tmux = Emulated::default();
        let server = Server::new(Arc::new(tmux), "temet-work", folder("taken"));
        let start = || {
            server.start(
                "a-1",
                Path::new("/srv"),
                &["cat".into()],
                &[],
                &BTreeMap::new(),
            )
        };
        start().expect("start");
        let script = server.script_path("a-1");
        let written = std::fs::read_to_string(&script).expect("its script");
        // Its pane has not read its script yet: a second start of the name is
        // taken, and leaves that script as it was.
        let again = server.start(
            "a-1",
            Path::new("/srv"),
            &["claude".into()],
            &[("TEMET_WORK_AGENT_TOKEN".into(), "octarine".into())],
            &BTreeMap::new(),
        );
        assert_eq!(again, Err(ServerError::Taken));
        assert_eq!(std::fs::read_to_string(&script).ok(), Some(written));
        // Its pane has read it: tmux finds the name taken, and the second
        // start's own script goes.
        std::fs::remove_file(&script).expect("read by its pane");
        assert_eq!(start(), Err(ServerError::Taken));
        assert!(!script.exists());
        assert_eq!(server.screen("b-1"), Err(ServerError::NoSession));
    }

    #[test]
    fn a_sweep_removes_the_scripts_of_sessions_not_on_the_server() {
        let dir = folder("sweep");
        std::fs::create_dir_all(&dir).expect("dir");
        for name in ["live-1", "gone-2"] {
            std::fs::write(dir.join(format!("{name}.sh")), "exec true\n").expect("write");
        }
        std::fs::write(dir.join("notes.txt"), "kept").expect("write");
        let server = Server::new(Arc::new(Emulated::default()), "temet-work", dir.clone());
        server.sweep(|name| name == "live-1");
        assert!(dir.join("live-1.sh").exists());
        assert!(!dir.join("gone-2.sh").exists());
        assert!(dir.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_scripts_folder_that_is_a_symlink_fails_the_start_and_writes_nothing() {
        let dir = folder("symlink");
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).expect("dir");
        let link = dir.join("scripts");
        std::os::unix::fs::symlink(&elsewhere, &link).expect("symlink");
        let tmux = Emulated::default();
        let server = Server::new(Arc::new(tmux.clone()), "temet-work", link);
        let started = server.start(
            "a-1",
            Path::new("/srv"),
            &["cat".into()],
            &[("TEMET_WORK_AGENT_TOKEN".into(), "octarine".into())],
            &BTreeMap::new(),
        );
        assert!(
            matches!(&started, Err(ServerError::Failed(why)) if why.contains("not a folder")),
            "{started:?}"
        );
        assert_eq!(std::fs::read_dir(&elsewhere).expect("read").count(), 0);
        assert!(tmux.sessions().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
