//! The contract of each family an adapter serves (tracker, code host, runner,
//! runtime), as checks any adapter can be run against, and the rule that says
//! whether a change to a family's schema is major or minor ([`schema`]).

pub mod codehost;
pub mod harness;
pub mod runner;
pub mod schema;
pub mod tracker;
