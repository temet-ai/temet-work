//! The runner contract as it crosses a process boundary: one [`Request`] for
//! each [`Runner`](crate::Runner) and [`Feed`](crate::Feed) method a runner
//! outside this process answers, the [`Reply`] to it, and [`RunnerError`] when
//! it fails. The methods in [`IN_PROCESS`] stay in this process. [`schema`]
//! writes the three as one JSON Schema document, committed at
//! `schema/runner/v<MAJOR>.json`.
//!
//! Removing or renaming a method or a field, making a field required, or
//! changing a field's type raises [`MAJOR`]; adding a method or an optional
//! field raises [`MINOR`] (`docs/extensions.md`, "The contracts").

use std::time::Duration;

use crate::{Delivery, Program, Runner, RunnerError, Start, Status, TerminalId, Update};

/// The family, as its schema folder names it.
pub const FAMILY: &str = "runner";

/// The contract's major version.
pub const MAJOR: u32 = 1;

/// The contract's minor version.
pub const MINOR: u32 = 0;

/// The trait methods no request names: the runner's id, whether it is the
/// build's default, the feed, a live object whose own methods are requests,
/// the waker its thread calls in this process, and `exec_within`, which is
/// `exec` with its `limit_ms`.
pub const IN_PROCESS: &[&str] = &["id", "is_default", "feed", "wake_with", "exec_within"];

/// A call to a runner or its feed, by its method's name.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum Request {
    /// Starts a program in a new labelled terminal.
    Start(Start),
    /// Runs a program to its end, with no terminal.
    Exec {
        /// The machine, this one when none.
        machine: Option<String>,
        /// The program.
        program: Program,
        /// The longest it may take, in milliseconds; the runner's own limit
        /// when none.
        limit_ms: Option<u64>,
    },
    /// Types text into a terminal and presses Enter.
    Send {
        /// The terminal.
        terminal: TerminalId,
        /// The text.
        text: String,
        /// Whether a terminal in a turn refuses it.
        only_if_idle: bool,
    },
    /// Presses Enter in a terminal, typing nothing else.
    Enter {
        /// The terminal.
        terminal: TerminalId,
    },
    /// The terminal's visible screen.
    Screen {
        /// The terminal.
        terminal: TerminalId,
    },
    /// Ends the terminal's program and removes the terminal.
    Stop {
        /// The terminal.
        terminal: TerminalId,
    },
    /// Opens what brings the runner's updates into its feed.
    Follow,
    /// The feed's updates since the last call.
    Updates,
    /// The terminals the feed has listed in full since the last call.
    Listed,
    /// The latest status of a terminal among the updates not handed back yet.
    Latest {
        /// The terminal.
        terminal: TerminalId,
    },
    /// What stops the runner from reporting updates now.
    Problem,
    /// Whether its updates are coming in.
    Following,
}

/// A runner's answer to a [`Request`] of the same method.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(tag = "method", content = "result", rename_all = "snake_case")]
pub enum Reply {
    /// The new terminal.
    Start(TerminalId),
    /// What the program wrote to standard output.
    Exec(String),
    /// The text was typed, and what the program did next.
    Send(Delivery),
    /// Enter was pressed.
    Enter,
    /// The screen, as text.
    Screen(String),
    /// The terminal is stopped.
    Stop,
    /// The updates are followed.
    Follow,
    /// The updates, oldest first.
    Updates(Vec<Update>),
    /// The terminals listed, if it has listed them.
    Listed(Option<Vec<Update>>),
    /// The status, when it holds one for the terminal.
    Latest(Option<Status>),
    /// The problem, when there is one.
    Problem(Option<String>),
    /// Whether its updates are coming in.
    Following(bool),
}

/// Calls `adapter`'s method named by `request`: what a bridge does with a
/// request on the adapter's side. The match names every request and field, so
/// a trait method whose parameters or answer change does not compile until its
/// request or reply changes too, which changes the schema.
pub fn answer(adapter: &dyn Runner, request: Request) -> Result<Reply, RunnerError> {
    Ok(match request {
        Request::Start(start) => Reply::Start(adapter.start(&start)?),
        Request::Exec {
            machine,
            program,
            limit_ms,
        } => Reply::Exec(match limit_ms {
            Some(ms) => {
                adapter.exec_within(machine.as_deref(), &program, Duration::from_millis(ms))?
            }
            None => adapter.exec(machine.as_deref(), &program)?,
        }),
        Request::Send {
            terminal,
            text,
            only_if_idle,
        } => Reply::Send(adapter.send(&terminal, &text, only_if_idle)?),
        Request::Enter { terminal } => {
            adapter.enter(&terminal)?;
            Reply::Enter
        }
        Request::Screen { terminal } => Reply::Screen(adapter.screen(&terminal)?),
        Request::Stop { terminal } => {
            adapter.stop(&terminal)?;
            Reply::Stop
        }
        Request::Follow => {
            adapter.follow()?;
            Reply::Follow
        }
        Request::Updates => Reply::Updates(adapter.feed().updates()),
        Request::Listed => Reply::Listed(adapter.feed().listed()),
        Request::Latest { terminal } => Reply::Latest(adapter.feed().latest(&terminal)),
        Request::Problem => Reply::Problem(adapter.feed().problem()),
        Request::Following => Reply::Following(adapter.feed().following()),
    })
}

/// The contract as one JSON Schema document.
pub fn schema() -> serde_json::Value {
    temet_work_core::wire::document::<Request, Reply, RunnerError>(FAMILY, MAJOR, MINOR, IN_PROCESS)
}
