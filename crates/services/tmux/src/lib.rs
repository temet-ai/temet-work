//! tmux as a runner: agents in tmux sessions on a tmux server of temet-work's own.
//! The commands are in [`server`] over a [`shell::Shell`], [`screen`] reads a
//! screen's state, and [`emulated`] answers the commands from memory for tests.

pub mod emulated;
pub mod screen;
pub mod server;
pub mod shell;

#[cfg(feature = "runner")]
pub mod runner;
