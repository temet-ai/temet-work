use crate::flow::{Flow, Kind};
use crate::model::{Issue, Role, Stage, Step};
use crate::selection::Deferred;
use crate::view::{StageWord, Wait, WaitKind};
use std::collections::{BTreeSet, HashSet};

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Control {
    pub requested: Option<String>,
    /// Whether the issue's own workflow waits for a person at each stage.
    pub manual: bool,
    /// Whether a person paused the automatic work of the issue's project.
    pub paused: bool,
    pub milestone: Option<std::sync::Arc<HashSet<String>>>,
    pub stop: Option<(String, HashSet<String>)>,
    /// The stages after the merge that only a person starts.
    pub by_person: BTreeSet<String>,
}

impl Control {
    pub fn request(&mut self, name: &str) {
        self.requested = Some(name.to_owned());
    }

    pub fn until(&self) -> Option<&str> {
        self.stop.as_ref().map(|(name, _)| name.as_str())
    }

    pub fn outside(&self, stage: &str) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|(_, allowed)| !allowed.contains(stage))
    }

    pub fn allows(&self, stage: &str) -> bool {
        !self.beyond_milestone(stage) && self.continues(stage)
    }

    /// Whether each stage waits for a person to start it.
    pub fn waits(&self) -> bool {
        self.manual || self.paused
    }

    pub fn continues(&self, stage: &str) -> bool {
        self.requested.as_deref() == Some(stage)
            || (!self.waits() && !self.outside(stage) && !self.by_person.contains(stage))
    }

    pub fn beyond_milestone(&self, stage: &str) -> bool {
        self.milestone
            .as_ref()
            .is_some_and(|stages| !stages.contains(stage))
    }

    pub fn wait(&self, stage: &str) -> Option<Wait> {
        if self.requested.as_deref() == Some(stage) {
            return None;
        }
        if let Some(until) = self.until()
            && self.outside(stage)
        {
            return Some(Wait {
                kind: WaitKind::WorkflowStop,
                words: format!("stopped at {until}"),
            });
        }
        if self.by_person.contains(stage) {
            return Some(Wait {
                kind: WaitKind::WorkflowManual,
                words: format!("{stage} waits for a person to start it"),
            });
        }
        if self.paused {
            return Some(Wait {
                kind: WaitKind::ProjectPaused,
                words: "the project's automatic work is paused".into(),
            });
        }
        self.manual.then(|| Wait {
            kind: WaitKind::WorkflowManual,
            words: "paused".into(),
        })
    }
}

impl Flow {
    pub fn first_name(&self) -> &str {
        self.stages
            .first()
            .map_or_else(|| self.stage_name(StageWord::Refining), |s| &s.name)
    }

    pub(crate) fn review_name<'a>(&'a self, i: &'a Issue) -> &'a str {
        i.active_review()
            .map_or_else(|| self.stage_name(StageWord::InReview), |r| &r.stage)
    }

    pub fn next_name<'a>(&'a self, i: &'a Issue) -> &'a str {
        if let Some(crate::stage_check::Job {
            action: crate::stage_check::Action::Check { stage, .. },
            ..
        }) = i.preparing()
        {
            return stage;
        }
        if let Some(job) = i.pending_command() {
            return &job.stage;
        }
        match i.stage {
            Stage::New => self.first_name(),
            Stage::Refining => i
                .flow
                .as_ref()
                .filter(|f| !f.stage.is_empty())
                .map_or_else(|| self.stage_name(StageWord::Refining), |f| &f.stage),
            Stage::InReview { .. } if i.fixing_in_review() => self.stage_name(StageWord::Working),
            Stage::Ready | Stage::Working | Stage::Fixing { .. } => {
                self.stage_name(StageWord::Working)
            }
            Stage::InReview { .. } | Stage::Arbitration { .. } if !i.review_ok => {
                self.review_name(i)
            }
            _ => self.stage_name(StageWord::Merging),
        }
    }

    pub fn due_after<'a>(
        &'a self,
        completed: &BTreeSet<String>,
    ) -> impl Iterator<Item = &'a crate::flow::Stage> {
        self.stages.iter().filter(move |s| {
            !completed.contains(&s.name) && s.after.iter().all(|p| completed.contains(p))
        })
    }

    pub fn role_allowed(&self, i: &Issue, role: Role) -> bool {
        let name = match role {
            Role::Refiner => self.stage_name(StageWord::Refining),
            Role::Author => self.stage_name(StageWord::Working),
            Role::Reviewer | Role::Arbiter if i.active_review().is_some() => {
                return i.active_reviews().any(|r| {
                    r.arbitrating == (role == Role::Arbiter) && self.control.allows(&r.stage)
                });
            }
            Role::Reviewer | Role::Arbiter => self.review_name(i),
            _ => return true,
        };
        self.control.allows(name)
    }
}

pub type Inherited = (
    crate::ids::ProjectId,
    bool,
    bool,
    Option<String>,
    Option<String>,
);

impl Flow {
    pub fn blocked_after_author<'a>(&'a self, i: &Issue) -> Option<&'a str> {
        if !self.control.waits() && self.control.stop.is_none() && self.control.milestone.is_none()
        {
            return None;
        }
        if !i.review_waived
            && let Some(author) = self.stage_of(Step::Author)
        {
            let mut completed: BTreeSet<_> = self
                .ancestors(&author.name)
                .into_iter()
                .map(str::to_owned)
                .collect();
            completed.insert(author.name.clone());
            if let Some(first) = self
                .due_after(&completed)
                .find(|s| matches!(s.kind, Kind::Run | Kind::Review | Kind::Merge))
            {
                if self.due_after(&completed).any(|s| {
                    matches!(s.kind, Kind::Run | Kind::Review | Kind::Merge)
                        && self.control.allows(&s.name)
                }) {
                    return None;
                }
                return Some(&first.name);
            }
        }
        let name = self.stage_name(if i.review_waived {
            StageWord::Merging
        } else {
            StageWord::InReview
        });
        (!self.control.allows(name)).then_some(name)
    }

    pub fn blocks_next(&self, i: &Issue) -> bool {
        let stage = self.next_name(i);
        if !i.merged.is_empty() && i.stage == Stage::Merging {
            !self.control.continues(stage)
        } else {
            !self.control.allows(stage)
        }
    }

    pub fn pending_name<'a>(&'a self, i: &'a Issue, deferred: &Deferred) -> Option<&'a str> {
        match deferred {
            Deferred::Advance { .. } => {
                let state = i.flow.as_ref()?;
                self.due_after(&state.completed)
                    .next()
                    .map(|s| s.name.as_str())
            }
            Deferred::Submit { .. } => self.blocked_after_author(i),
            Deferred::Revise { from, .. } => self.revise_target(from).map(|s| s.name.as_str()),
            Deferred::Resume(Stage::InReview { .. }) if i.checks_ok == Some(false) => {
                Some(self.stage_name(StageWord::Working))
            }
            Deferred::Resume(Stage::Merging) => Some(self.stage_name(StageWord::Merging)),
            Deferred::Resume(Stage::Arbitration { .. } | Stage::InReview { .. }) => {
                Some(self.review_name(i))
            }
            Deferred::Resume(Stage::Refining) => Some(self.stage_name(StageWord::Refining)),
            Deferred::Resume(_) => Some(self.stage_name(StageWord::Working)),
        }
    }
}

impl Issue {
    pub fn defer(&mut self, due: Deferred) {
        self.selection.deferred = Some(Box::new(due));
        self.stage = Stage::Ready;
    }
}
