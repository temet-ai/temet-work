//! Surfaces: the panels, cards and frames other parts sit on.

pub mod app_shell;
pub mod card;
pub mod cut_panel;
pub mod drag_ghost;
mod edge_drag;
pub mod head_row;
pub mod milestone_card;
pub mod pane_body;
pub mod section;
pub mod status_bar;

pub use app_shell::AppShell;
pub use card::Card;
pub use cut_panel::CutPanel;
pub use drag_ghost::DragGhost;
pub use head_row::{HeadRow, HeadRowKind};
pub use pane_body::PaneBody;
pub use section::Section;
pub use status_bar::StatusBar;

pub mod terminal_view;
