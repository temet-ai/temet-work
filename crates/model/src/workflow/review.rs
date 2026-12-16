use crate::flow::{Flow, Stage as Node};
use crate::ids::ProjectId;
use crate::model::{Issue, Role, Stage};
use crate::selection::{Deferred, StageStart};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub enum PullChecks {
    Unknown,
    Pending,
    Passed,
    Failed,
    None,
    MainRed,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct PullReadiness {
    pub number: String,
    pub head: String,
    pub draft: bool,
    pub conflicting: bool,
    pub checks: PullChecks,
}

impl Flow {
    pub fn complete_submission(&self, flow: &mut crate::model::FlowState, author: &Node) {
        if flow.stage != author.name {
            flow.enter(&author.name);
        }
        let downstream = self.descendants(&author.name);
        flow.completed
            .retain(|name| !downstream.contains(name.as_str()));
        flow.retain_reviews(|r| !downstream.contains(r.stage.as_str()));
        flow.completed
            .extend(self.ancestors(&author.name).into_iter().map(str::to_owned));
        flow.completed.insert(author.name.clone());
        flow.revised_by = None;
    }
}

impl StageStart {
    pub fn review(&self) -> bool {
        matches!(self.role, Some(Role::Reviewer | Role::Arbiter))
    }

    pub fn targets(&self, stage: &str, generation: u32, seat: Option<&str>) -> bool {
        self.stage == stage
            && self.execution == generation
            && match seat {
                Some(s) => self.role == Some(Role::Reviewer) && self.seats.iter().any(|n| n == s),
                None => self.role == Some(Role::Arbiter),
            }
    }
}

impl Issue {
    pub fn waiting_for_review(&self) -> bool {
        matches!(
            self.selection.deferred.as_deref(),
            Some(
                Deferred::Submit { .. }
                    | Deferred::Advance {
                        phase: Stage::InReview { .. } | Stage::Arbitration { .. },
                        ..
                    }
                    | Deferred::Resume(Stage::Arbitration { .. })
            )
        ) || self.preparation.session()
    }

    pub fn review_request(&self) -> Option<&StageStart> {
        self.selection.start.as_ref().filter(|r| r.review())
    }

    pub fn forget_obsolete_pulls(&mut self) {
        let current = |repo: &ProjectId, head: &String| {
            self.stage != Stage::Done
                && !self.merged.contains(repo)
                && self.heads.get(repo) == Some(head)
        };
        self.selection.readiness.retain(|repo, obs| {
            current(repo, &obs.head) && self.pulls.get(repo) == Some(&obs.number)
        });
        if self
            .selection
            .failed_check
            .as_ref()
            .is_some_and(|(repo, head, _)| !current(repo, head))
        {
            self.selection.failed_check = None;
        }
    }
}
