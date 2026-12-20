//! temet-work's desktop app: it draws the daemon's view, sends commands and owns no state. The
//! theme and the parts in `components/`, `composites/` and `pages/` draw; `daemon.rs`, `view_map.rs`,
//! `daemons.rs`, `windows.rs`, `diagnosis.rs`, `setup.rs`, `runs.rs`, `stages.rs`, `sample.rs`, `assets.rs` and `launch.rs` are plumbing.

pub mod activity;
pub mod assets;
pub mod components;
pub mod composites;
pub mod daemon;
pub mod daemons;
pub mod diagnosis;
pub mod install;
pub mod kept_room;
pub mod launch;
pub mod list_state;
pub mod live;
pub mod pages;
pub mod problem_key;
pub mod repo_state;
pub mod runs;
pub mod sample;
pub mod setup;
pub mod stages;
pub mod theme;
pub mod view_map;
pub mod windows;

pub mod stage_edit;

pub mod pane_reads;
