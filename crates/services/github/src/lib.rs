//! GitHub, as temet-work's tracker and as its code host: [`tracker`] reads and
//! writes issues and milestones, [`codehost`] reads pull requests and their CI
//! and merges them. Both call GitHub's REST API through one client, [`rest`],
//! from the daemon's own process, signed in with `GITHUB_TOKEN` (or
//! `GH_TOKEN`), and both hear a repository's webhook deliveries through
//! [`channel`]. Each part GitHub serves is a feature of its name.

pub mod channel;
pub mod rest;

#[cfg(feature = "codehost")]
pub mod codehost;
#[cfg(feature = "tracker")]
pub mod tracker;

pub use channel::Channels;
pub use rest::Api;
