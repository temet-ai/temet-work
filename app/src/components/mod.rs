//! Components: one control or container each, drawn from the theme module's values
//! (`docs/ui.md`, Components). Each part is a file of its own, in its family.

/// The design system's intents, as the components' `intent` props take them.
pub use crate::theme::Intent;

pub mod class;
pub mod controls;
pub mod feedback;
pub mod labels;
pub mod lists;
pub(crate) mod look;
pub mod motion;
pub mod nav;
pub mod overlays;
pub mod surfaces;
