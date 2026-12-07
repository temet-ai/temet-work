//! Runtimes, runners and trackers from outside the repository: programs the machine
//! file names, each started once as a child process and spoken to in JSON-RPC 2.0
//! lines over its standard input and output ([`rpc`]).

pub mod rpc;

#[cfg(feature = "harness")]
pub mod harness;

#[cfg(feature = "runner")]
pub mod runner;

#[cfg(feature = "tracker")]
pub mod tracker;
