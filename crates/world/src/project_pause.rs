//! The automatic work of one project, which a person pauses and starts: while it is paused each
//! stage of its issues waits for a person's start, and nothing else starts on it.

use crate::World;
use crate::ids::{IssueId, ProjectId};
use crate::model::Group;

/// Why nothing starts on a project by itself while a person has paused it.
pub const PAUSED: &str = "the project's automatic work is paused";

impl World {
    /// Whether a person paused the automatic work of `project`.
    pub fn project_paused(&self, project: &ProjectId) -> bool {
        self.project_pauses.contains_key(project)
    }

    /// Why nothing of `project` starts by itself now: the daemon is held, or the project paused.
    pub fn project_held(&self, project: &ProjectId) -> Option<&'static str> {
        if self.held {
            Some("the daemon is held")
        } else {
            self.project_paused(project).then_some(PAUSED)
        }
    }

    /// Whether the stages of `issue` wait for a person because its project is paused. One with a
    /// pull request merged finishes.
    pub(crate) fn waits_with_project(&self, issue: &IssueId) -> bool {
        self.project_paused(&issue.project)
            && self.issues.get(issue).is_none_or(|i| i.merged.is_empty())
    }

    /// Whether every project and area `group` takes issues from is paused.
    pub(crate) fn group_paused(&self, group: &Group) -> bool {
        let mut taken = group.projects.iter().chain(&group.areas).peekable();
        taken.peek().is_some() && taken.all(|p| self.project_paused(p))
    }

    /// The issues that may go on once `project` starts again.
    pub(crate) fn started_with(&self, project: &ProjectId) -> Vec<IssueId> {
        self.issues
            .keys()
            .filter(|id| id.project == *project)
            .cloned()
            .collect()
    }
}
