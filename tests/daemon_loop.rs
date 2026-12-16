//! The daemon's loop run in the test's process: its writer, its saves, the eval cases it
//! builds, and two daemons on one store.

mod each;
#[path = "common/git_history.rs"]
mod git_history;
#[cfg(feature = "tracker")]
mod reports;
mod rota;
mod short_dir;
mod with_database;

#[path = "daemon_loop/eval_cases.rs"]
mod eval_cases;
#[path = "daemon_loop/saves.rs"]
mod saves;
#[path = "daemon_loop/shared.rs"]
mod shared;
#[path = "daemon_loop/writer.rs"]
mod writer;
