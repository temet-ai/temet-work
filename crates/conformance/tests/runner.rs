//! The runner contract against every runner in this repository that runs
//! without a terminal service: the fake, with the runners it must reject, and
//! tmux on recorded output. herdr's run reaches herdr-core, so it is in
//! `tests/live.rs`.
//!
//! The tmux run is replayed from `tests/recordings/tmux-runner.jsonl`, the
//! tmux calls a live run made and what tmux answered, so it needs no tmux.
//! The live run starts real sessions on a tmux server of its own
//! (`tmux -L temet-work-contract`), so it runs only with the `live` feature
//! and with the sandbox off; with `TEMET_WORK_RECORD=1` it writes the
//! recording again:
//!
//! ```sh
//! TEMET_WORK_SANDBOX= TEMET_WORK_RECORD=1 cargo nextest run -p temet-work-conformance --features live --run-ignored only -E 'test(tmux)'
//! ```
//!
//! A change to the calls `tmux::server` sends needs a new recording.

use std::path::PathBuf;
use std::sync::Arc;

use ::runner::fake::{FakeRunner, PROMPT_PROGRAM};
use ::runner::{Delivery, Feed, Program, Runner, RunnerError, Start, TerminalId};
use temet_work_conformance::runner::{Harness, check};
use tmux::runner::Tmux;
use tmux::shell::{Placeholders, Recorded};

/// The contract harness for [`FakeRunner`].
struct FakeHarness;

impl Harness for FakeHarness {
    fn folder(&self) -> PathBuf {
        PathBuf::from(".")
    }

    fn echo_program(&self) -> Vec<String> {
        vec!["cat".into()]
    }

    fn prompt_program(&self) -> Option<Vec<String>> {
        Some(vec![PROMPT_PROGRAM.into()])
    }

    fn machine(&self) -> Option<String> {
        Some("elsewhere".into())
    }

    fn reached(&self, machine: &str, terminal: &TerminalId) -> bool {
        terminal.0.starts_with(&format!("{machine}/"))
    }

    fn settle(&mut self, _runner: &dyn Runner) {}
}

#[test]
fn the_fake_passes_the_runner_contract() {
    assert_eq!(check(&FakeRunner::default(), &mut FakeHarness), Ok(()));
}

/// A runner that ignores the machine of a start.
struct IgnoresMachine(FakeRunner);

impl Runner for IgnoresMachine {
    fn id(&self) -> &'static str {
        "ignores-machine"
    }
    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        self.0.start(&Start {
            machine: None,
            ..start.clone()
        })
    }
    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError> {
        self.0.send(terminal, text, only_if_idle)
    }
    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError> {
        self.0.screen(terminal)
    }
    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        self.0.stop(terminal)
    }
    fn exec(&self, _machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        self.0.exec(None, program)
    }
    fn feed(&self) -> Arc<dyn Feed> {
        self.0.feed()
    }
}

#[test]
fn the_contract_rejects_a_runner_that_ignores_the_machine() {
    let runner = IgnoresMachine(FakeRunner::default());
    let err = check(&runner, &mut FakeHarness).expect_err("must fail");
    assert!(err.contains("machine"), "{err}");
}

/// A runner that types into a prompt.
struct TypesIntoPrompts(FakeRunner);

impl Runner for TypesIntoPrompts {
    fn id(&self) -> &'static str {
        "types-into-prompts"
    }
    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        self.0.start(start)
    }
    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError> {
        match self.0.send(terminal, text, only_if_idle) {
            Err(RunnerError::Blocked) => Ok(Delivery::Started),
            other => other,
        }
    }
    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError> {
        self.0.screen(terminal)
    }
    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        self.0.stop(terminal)
    }
    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        self.0.exec(machine, program)
    }
    fn feed(&self) -> Arc<dyn Feed> {
        self.0.feed()
    }
}

#[test]
fn the_contract_rejects_a_runner_that_types_into_a_prompt() {
    let runner = TypesIntoPrompts(FakeRunner::default());
    assert_eq!(
        check(&runner, &mut FakeHarness),
        Err("a send to a terminal at a prompt is refused, and nothing is typed".into())
    );
}

const SOCKET: &str = "temet-work-contract";

fn recording() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/recordings/tmux-runner.jsonl")
}

fn scripts(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("tmux-contract-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn places(scripts: &std::path::Path) -> Placeholders {
    vec![
        ("scripts".to_string(), scripts.to_path_buf()),
        (
            "folder".to_string(),
            PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        ),
    ]
}

/// Drives the contract against tmux: `settle` reads every session once, as
/// the poll thread does each second, after waiting for real tmux when `wait`
/// is set.
struct OnTmux {
    tmux: Tmux,
    wait: bool,
}

impl Harness for OnTmux {
    fn folder(&self) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn echo_program(&self) -> Vec<String> {
        vec!["cat".into()]
    }

    fn prompt_program(&self) -> Option<Vec<String>> {
        // Claude Code's permission prompt, as recorded in tmux's tests/screens,
        // then a program that waits.
        Some(vec![
            "sh".into(),
            "-c".into(),
            "printf ' Do you want to proceed?\\n ❯ 1. Yes\\n   2. No\\n'; exec cat".into(),
        ])
    }

    fn machine(&self) -> Option<String> {
        // tmux runs agents on this machine only.
        None
    }

    fn reached(&self, _machine: &str, _terminal: &TerminalId) -> bool {
        false
    }

    fn settle(&mut self, _runner: &dyn Runner) {
        if self.wait {
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        self.tmux.poll_now();
    }
}

#[test]
fn tmux_passes_the_runner_contract_on_recorded_output() {
    let folder = scripts("replay");
    let text = std::fs::read_to_string(recording()).expect("the recording");
    let replay = Arc::new(Recorded::from_text(&text, places(&folder)));
    let misses = replay.misses();
    let tmux = Tmux::default()
        .socket(SOCKET)
        .scripts(&folder)
        .seed(1)
        .by_hand()
        .shell(replay.clone());
    let result = check(
        &tmux,
        &mut OnTmux {
            tmux: tmux.clone(),
            wait: false,
        },
    );
    assert_eq!(result, Ok(()), "{:?}", misses.lock().map(|m| m.clone()));
    assert_eq!(replay.left(), 0, "every recorded call is made");
    let _ = std::fs::remove_dir_all(&folder);
}

#[cfg(feature = "live")]
#[test]
#[ignore = "reaches tmux: run with --features live --run-ignored only and TEMET_WORK_SANDBOX unset"]
fn tmux_passes_the_runner_contract_against_the_tmux_on_this_machine() {
    use tmux::shell::{Local, Recording, Shell};
    let folder = scripts("live");
    let _ = std::process::Command::new("tmux")
        .args(["-L", SOCKET, "-f", "/dev/null", "kill-server"])
        .output();
    let shell: Arc<dyn Shell> = if std::env::var_os("TEMET_WORK_RECORD").is_some() {
        Arc::new(Recording::to(&recording(), places(&folder)).expect("the recording"))
    } else {
        Arc::new(Local)
    };
    let tmux = Tmux::default()
        .socket(SOCKET)
        .scripts(&folder)
        .seed(1)
        .by_hand()
        .shell(shell);
    let result = check(
        &tmux,
        &mut OnTmux {
            tmux: tmux.clone(),
            wait: true,
        },
    );
    let _ = std::process::Command::new("tmux")
        .args(["-L", SOCKET, "-f", "/dev/null", "kill-server"])
        .output();
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(result, Ok(()));
}

/// A request as it arrives, answered by the fake, as it leaves.
#[test]
fn a_runner_request_in_json_is_answered_by_the_fake_in_json() {
    use ::runner::wire::{Request, answer};
    let request: Request = serde_json::from_str(r#"{"method": "following"}"#).expect("a request");
    let reply = answer(&FakeRunner::default(), request).expect("an answer");
    assert_eq!(
        serde_json::to_value(reply).expect("a reply"),
        serde_json::json!({"method": "following", "result": true})
    );
}
