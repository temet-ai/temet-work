//! tmux as a runner: agents in tmux sessions on a tmux server of temet-work's
//! own, on this machine.
//!
//! The tmux commands are in [`server`], over a [`shell::Shell`] that runs one
//! command, and name no runner type, so another runner that reaches a shell
//! some other way (an AgentCore session, #286) shares them: it is a second
//! [`runner::Tmux`] built with its own id and shell. [`screen`] tells a turn
//! from a prompt and from an idle input line by reading the screen, and
//! [`emulated`] answers the commands from memory, for tests that need a tmux
//! runner without tmux.

pub mod emulated;
pub mod screen;
pub mod server;
pub mod shell;

#[cfg(feature = "runner")]
pub mod runner;
