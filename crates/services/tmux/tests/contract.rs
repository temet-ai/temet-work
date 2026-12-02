//! The runner contract against tmux. It always runs replayed from
//! `tests/recordings/contract.jsonl`, the tmux calls a live run made and what
//! tmux answered, so it needs no tmux. The live run starts real sessions on
//! a tmux server of its own (`tmux -L temet-work-contract`), so it runs only
//! with the `live` feature and with the sandbox off; with `TEMET_WORK_RECORD=1`
//! it writes the recording again:
//!
//! ```sh
//! TEMET_WORK_SANDBOX= TEMET_WORK_RECORD=1 cargo nextest run -p tmux --features live --run-ignored only
//! ```
//!
//! A change to the calls `tmux::server` sends needs a new recording.

use std::path::PathBuf;
use std::sync::Arc;

use runner::Runner;
use runner::contract::{self, Harness};
use tmux::runner::Tmux;
use tmux::shell::{Placeholders, Recorded};

const SOCKET: &str = "temet-work-contract";

fn recording() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/recordings/contract.jsonl")
}

fn scripts(name: &str) -> PathBuf {
    // mike-keep: rust-temp-dir Server::write_script sets the folder to 0700 with set_permissions, which fails on a folder another user made, so the start fails and nothing is written there.
    let dir = std::env::temp_dir().join(format!("tmux-contract-{name}-{}", std::process::id()));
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

/// Drives the contract: `settle` reads every session once, as the poll
/// thread does each second, after waiting for real tmux when `wait` is set.
struct Contract {
    tmux: Tmux,
    wait: bool,
}

impl Harness for Contract {
    fn folder(&self) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    fn echo_program(&self) -> Vec<String> {
        vec!["cat".into()]
    }

    fn prompt_program(&self) -> Option<Vec<String>> {
        // Claude Code's permission prompt, as recorded in tests/screens, then
        // a program that waits.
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

    fn reached(&self, _machine: &str, _terminal: &runner::TerminalId) -> bool {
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
fn passes_the_runner_contract_on_recorded_tmux_output() {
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
    let result = contract::check(
        &tmux,
        &mut Contract {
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
fn passes_the_runner_contract_against_the_tmux_on_this_machine() {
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
    let result = contract::check(
        &tmux,
        &mut Contract {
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
