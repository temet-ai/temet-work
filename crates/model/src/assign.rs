//! A person's `assign` and `unassign` (`docs/commands.md`, "Assigning an agent"):
//! which agent a person may put on which issue, and what an accepted one does to
//! the agents of both issues.

use crate::model::Role;

/// "a" or "an" before a role's name.
pub fn article(role: Role) -> &'static str {
    match role {
        Role::Author | Role::Arbiter | Role::Investigator | Role::Analyst => "an",
        Role::Refiner | Role::Reviewer => "a",
    }
}
