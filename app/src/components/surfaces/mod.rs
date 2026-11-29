//! Surfaces: the panels, cards and frames other parts sit on.

pub mod app_shell;
pub mod card;
pub mod cut_panel;
pub mod drag_ghost;
mod edge_drag;
pub mod section;
pub mod status_bar;

pub use app_shell::AppShell;
pub use cut_panel::CutPanel;
pub use drag_ghost::DragGhost;
pub use section::Section;
pub use status_bar::StatusBar;
