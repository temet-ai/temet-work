//! A [`Shell`] that answers the tmux commands [`crate::server::Server`] sends
//! from memory and runs nothing: for tests, here and in other crates, that
//! need a tmux runner without tmux. A session's screen shows what was pasted
//! into it, or the screen a test set. A program run to its end exits 0, but
//! `false`, which exits 1.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::server::{LABELS, TURNS};
use crate::shell::{Call, Ran, Shell, ShellError};

#[derive(Clone, Debug, Default)]
struct Pane {
    screen: String,
    options: BTreeMap<String, String>,
    dead: bool,
}

#[derive(Debug, Default)]
struct State {
    sessions: BTreeMap<String, Pane>,
    buffers: BTreeMap<String, String>,
    calls: Vec<Vec<String>>,
    no_tmux: bool,
    fail_lists: bool,
}

/// tmux, from memory. Clones share one state.
#[derive(Clone, Debug, Default)]
pub struct Emulated(Arc<Mutex<State>>);

fn ran(code: i32, stdout: impl Into<String>, stderr: impl Into<String>) -> Ran {
    Ran {
        code: Some(code),
        stdout: stdout.into(),
        stderr: stderr.into(),
    }
}

/// The session a target such as `=NAME:` names.
fn session_of(target: &str) -> &str {
    target.trim_start_matches('=').trim_end_matches(':')
}

/// The value after `flag` in `args`.
fn flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

impl Emulated {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One where tmux is not installed: every tmux call fails as not found.
    #[must_use]
    pub fn without_tmux(self) -> Self {
        self.state().no_tmux = true;
        self
    }

    /// Makes each list of sessions fail, as a server that answers with an
    /// error does.
    pub fn fail_lists(&self, fail: bool) {
        self.state().fail_lists = fail;
    }

    /// Sets the screen of session `name`.
    pub fn set_screen(&self, name: &str, screen: &str) {
        if let Some(p) = self.state().sessions.get_mut(name) {
            p.screen = screen.to_string();
        }
    }

    /// Marks the program of session `name` ended with its pane kept, as with
    /// `remain-on-exit` on.
    pub fn kill_program(&self, name: &str) {
        if let Some(p) = self.state().sessions.get_mut(name) {
            p.dead = true;
        }
    }

    /// Removes session `name`, as when its program ends.
    pub fn end(&self, name: &str) {
        self.state().sessions.remove(name);
    }

    /// The sessions, by name.
    pub fn sessions(&self) -> Vec<String> {
        self.state().sessions.keys().cloned().collect()
    }

    /// The labels of session `name`.
    pub fn labels(&self, name: &str) -> Option<BTreeMap<String, String>> {
        let s = self.state();
        let p = s.sessions.get(name)?;
        serde_json::from_str(p.options.get(LABELS)?).ok()
    }

    /// The turns stored on session `name`.
    pub fn turns(&self, name: &str) -> Option<u64> {
        self.state()
            .sessions
            .get(name)?
            .options
            .get(TURNS)?
            .parse()
            .ok()
    }

    /// The screen of session `name`.
    pub fn screen(&self, name: &str) -> Option<String> {
        Some(self.state().sessions.get(name)?.screen.clone())
    }

    /// Every tmux call made, with its arguments, oldest first.
    pub fn calls(&self) -> Vec<Vec<String>> {
        self.state().calls.clone()
    }

    fn command(s: &mut State, args: &[String], stdin: Option<&str>) -> Ran {
        let Some(cmd) = args.first() else {
            return ran(1, "", "no command");
        };
        let missing = |t: &str| ran(1, "", format!("can't find session: {}", session_of(t)));
        let target = flag(args, "-t").unwrap_or_default();
        let name = session_of(target).to_string();
        match cmd.as_str() {
            "new-session" => {
                let name = flag(args, "-s").unwrap_or_default().to_string();
                if s.sessions.contains_key(&name) {
                    return ran(1, "", format!("duplicate session: {name}"));
                }
                s.sessions.insert(name, Pane::default());
                ran(0, "", "")
            }
            "set-option" => {
                let (Some(key), Some(value)) = (args.get(3), args.get(4)) else {
                    return ran(1, "", "usage");
                };
                match s.sessions.get_mut(&name) {
                    Some(p) => {
                        p.options.insert(key.clone(), value.clone());
                        ran(0, "", "")
                    }
                    None => missing(target),
                }
            }
            "list-panes" if s.fail_lists => ran(1, "", "server exited unexpectedly"),
            "list-panes" if s.sessions.is_empty() => ran(1, "", "no server running on /tmp/x"),
            "list-panes" => {
                let out: String = s
                    .sessions
                    .iter()
                    .map(|(n, p)| {
                        format!(
                            "{n} {} {} {}\n",
                            u8::from(p.dead),
                            p.options.get(TURNS).map_or("", String::as_str),
                            p.options.get(LABELS).map_or("", String::as_str)
                        )
                    })
                    .collect();
                ran(0, out, "")
            }
            "capture-pane" => match s.sessions.get(&name) {
                Some(p) => ran(0, p.screen.clone(), ""),
                None => missing(target),
            },
            "load-buffer" => {
                let b = flag(args, "-b").unwrap_or_default().to_string();
                s.buffers.insert(b, stdin.unwrap_or_default().to_string());
                ran(0, "", "")
            }
            "paste-buffer" => {
                let b = flag(args, "-b").unwrap_or_default().to_string();
                let text = s.buffers.remove(&b).unwrap_or_default();
                match s.sessions.get_mut(&name) {
                    Some(p) => {
                        p.screen.push_str(&text);
                        ran(0, "", "")
                    }
                    None => missing(target),
                }
            }
            "send-keys" => match s.sessions.get_mut(&name) {
                Some(p) => {
                    if args.iter().any(|a| a == "Enter") {
                        p.screen.push('\n');
                    }
                    ran(0, "", "")
                }
                None => missing(target),
            },
            "kill-session" => match s.sessions.remove(&name) {
                Some(_) => ran(0, "", ""),
                None => missing(target),
            },
            other => ran(1, "", format!("unknown command: {other}")),
        }
    }
}

impl Shell for Emulated {
    fn run(&self, call: &Call, _limit: Duration) -> Result<Ran, ShellError> {
        let mut s = self.state();
        let Some(program) = call.argv.first() else {
            return Err(ShellError::Other("no program".into()));
        };
        if program != "tmux" {
            return Ok(ran(i32::from(program == "false"), "", ""));
        }
        if s.no_tmux {
            return Err(ShellError::NotFound("tmux".into()));
        }
        s.calls.push(call.argv.clone());
        if call.argv.get(1).is_some_and(|a| a == "-V") {
            return Ok(ran(0, "tmux 3.8\n", ""));
        }
        // tmux -L SOCKET -f /dev/null COMMAND ... [; COMMAND ...]
        let rest = call.argv.get(5..).unwrap_or_default();
        let mut last = ran(0, "", "");
        for args in rest.split(|a| a == ";") {
            last = Self::command(&mut s, args, call.stdin.as_deref());
            if !last.ok() {
                break;
            }
        }
        Ok(last)
    }
}
