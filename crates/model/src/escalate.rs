//! The escalation ladder: from the second send-back on, an author steps up one effort to
//! `effort_cap`, then to its agent's `escalate_to`, else from a plan's model to its group's
//! agent. A conflict, a closed pull request and a refused merge never escalate.

/// The effort cap when no `effort_cap` is set.
pub const DEFAULT_CAP: &str = "high";
