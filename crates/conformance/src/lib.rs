//! The contract of each family an adapter serves (tracker, code host, runner,
//! runtime), as checks any adapter can be run against, and the rule that says
//! whether a change to a family's schema is major or minor.
//!
//! [`tracker::check`], [`codehost::check`], [`runner::check`] and
//! [`harness::check`] each drive an adapter through its family's trait and
//! return the first step it failed, in words. This crate's tests run them
//! against every adapter in this repository, in process, each on the stand-in
//! its service keeps behind its `fixture` feature; `tests/live.rs` runs them
//! against the real services. A bridge to an adapter outside this process runs
//! the same checks through the bridge.
//!
//! Each family's wire types and schema are in its own crate
//! (`<family>::wire`); [`schema`] compares two versions of a schema, and its
//! tests check that the committed `schema/<family>/v<major>.json` is the one
//! the types make. Only the root package depends on this crate, for
//! `temet-work ext test`, which runs these checks through the subprocess
//! bridge against an extension outside the repository.

pub mod codehost;
pub mod harness;
pub mod runner;
pub mod schema;
pub mod tracker;
