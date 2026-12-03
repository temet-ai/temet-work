//! Runtimes, runners and trackers from outside the repository. Each is a program the
//! machine file names (`[[extension]]`), started once as a child process and
//! spoken to in JSON-RPC 2.0 lines over its standard input and output: one
//! request a line, its answer a line. The requests and answers are the
//! family's wire types (`harness::wire`, `runner::wire`), the contract whose
//! JSON Schema is committed at `schema/<family>/v<major>.json`; the envelope
//! and `discover` are this crate's ([`rpc`]). `docs/extensions.md` has the
//! whole exchange.

pub mod rpc;

#[cfg(feature = "harness")]
pub mod harness;

#[cfg(feature = "runner")]
pub mod runner;

#[cfg(feature = "tracker")]
pub mod tracker;
