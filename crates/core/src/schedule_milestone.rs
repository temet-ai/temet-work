//! A schedule's run or pause of milestones, and its wait for other milestones to empty.

pub(crate) use temet_work_model::schedule_milestone::Gate;
pub use temet_work_model::schedule_milestone::OpenIssues;
use temet_work_model::schedule_milestone::names;

use crate::ids::{MilestoneId, ProjectId};
use crate::milestone_run::{Action, RunState};
use crate::schedule::{Catalog, Change, Handover, ResultOfRun, Run};
use crate::{Event, World};

impl World {
    /// The events of a run that runs or pauses milestones: all its targets in one event, then its
    /// end. One target refused leaves every target as it was.
    pub(crate) fn hand_over(
        &self,
        project: &ProjectId,
        run: &Run,
        work: &Handover,
        now: u64,
    ) -> Vec<Event> {
        let change = |change| Event::ScheduleChanged {
            project: project.clone(),
            name: run.name.clone(),
            change: Box::new(change),
        };
        let mut e = match self.own_run(project, run, now) {
            Ok(e) => e,
            Err(why) => {
                return vec![change(Change::Finished {
                    id: run.id,
                    result: ResultOfRun::Refused(why.into()),
                })];
            }
        };
        e.cleaned = true;
        let (mut events, result) = match self.milestone_changes(project, work) {
            Ok((moved, note)) => {
                e.note = Some(note);
                (
                    moved.map(change).into_iter().collect::<Vec<_>>(),
                    ResultOfRun::Passed,
                )
            }
            Err(why) => (Vec::new(), ResultOfRun::Failed(why.into())),
        };
        events.extend(e.finish(result, now));
        events
    }

    /// The change `work` makes to the open milestones it names, none when each is already so, and
    /// what it did in words.
    fn milestone_changes(
        &self,
        project: &ProjectId,
        work: &Handover,
    ) -> Result<(Option<Change>, String), String> {
        let none = Catalog::new();
        let targets = work
            .which
            .pick(self.milestones.get(project).unwrap_or(&none))?;
        if targets.is_empty() {
            return Err(format!("no open milestone matches {}", work.which));
        }
        let mut limit = (None, None);
        for target in &targets {
            limit = self
                .milestone_limit_named(project, target, work.until.as_deref())
                .map_err(|why| format!("{target}: {why}"))?;
        }
        let (until, until_stage) = limit;
        let moved: Vec<&MilestoneId> = targets
            .iter()
            .copied()
            .filter(|target| {
                let run = self
                    .milestone_runs
                    .get(&(project.clone(), (*target).clone()));
                !run.is_some_and(|run| {
                    if work.pause {
                        matches!(run.state, RunState::Paused | RunState::Stopped)
                    } else {
                        run.state == RunState::Running
                            && (&run.until, &run.until_stage) == (&until, &until_stage)
                    }
                })
            })
            .collect();
        let until_said = work
            .until
            .as_ref()
            .map_or_else(String::new, |s| format!(" to {s}"));
        let note = match (moved.is_empty(), work.pause) {
            (false, true) => format!("paused {}", names(&moved)),
            (false, false) => format!("ran {}{until_said}", names(&moved)),
            (true, true) => format!("{} already paused or stopped", names(&targets)),
            (true, false) => format!("{} already running{until_said}", names(&targets)),
        };
        let change = (!moved.is_empty()).then(|| Change::Milestones {
            action: if work.pause {
                Action::Pause
            } else {
                Action::Run
            },
            until,
            until_stage,
            milestones: moved.into_iter().cloned().collect(),
        });
        Ok((change, note))
    }
}
