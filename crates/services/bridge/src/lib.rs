//! A runtime, a runner or a tracker from outside the repository: a program the machine file
//! names, spoken to in JSON-RPC lines ([`rpc`], `docs/extensions.md`), started with what
//! its manifest asks for and the machine file grants ([`manifest`], [`launch`]).

pub mod confine;
pub mod launch;
pub mod manifest;
pub mod rpc;
pub mod secret;

#[cfg(feature = "harness")]
pub mod harness;
#[cfg(feature = "runner")]
pub mod runner;
#[cfg(feature = "tracker")]
pub mod tracker;
