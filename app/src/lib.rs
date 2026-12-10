//! temet-work's desktop app. It draws the daemon's view and sends commands, and owns no state.
//! `theme.rs` and the parts in `components/`, `composites/` and `pages/` draw; `daemon.rs`,
//! `view_map.rs`, `runs.rs`, `sample.rs`, `assets.rs` and `launch.rs` are plumbing that draws nothing.

pub mod assets;
pub mod components;
pub mod composites;
pub mod daemon;
pub mod install;
pub mod launch;
pub mod list_state;
pub mod pages;
pub mod repo_state;
pub mod runs;
pub mod sample;
pub mod theme;
pub mod view_map;
