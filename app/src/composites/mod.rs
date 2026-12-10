//! Composites: working pieces of a screen, arranged from components. A composite reads only
//! the theme's `space` and `size` values; its components set every colour, type and shape
//! (`docs/ui.md`, Composites).

pub mod board;
pub mod daemon;
pub mod decisions;
pub mod issues;
pub mod manage;
pub mod milestones;
pub mod navigation;
pub mod projects;
