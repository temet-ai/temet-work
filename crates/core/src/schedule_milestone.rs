//! A schedule's run or pause of milestones, and its wait for other milestones to empty.

use crate::ids::{MilestoneId, ProjectId};
use crate::milestone_run::{Action, RunState};
use crate::schedule::{Catalog, Change, Handover, ResultOfRun, Run};
use crate::{Event, World};
use std::collections::BTreeMap;

/// How many issues each milestone of a project had open in one whole read of its tracker.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenIssues {
    /// When the read began.
    pub started_ms: u64,
    pub counts: BTreeMap<MilestoneId, usize>,
}

/// Whether a schedule may act on its milestones now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    Ready,
    /// No read of the tracker began since the run was due.
    Unconfirmed(String),
    Waits(String),
}

fn names(milestones: &[&MilestoneId]) -> String {
    milestones
        .iter()
        .map(|m| m.0.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

impl Handover {
    pub(crate) fn gate(&self, open: &Catalog, due_ms: u64, read: Option<&OpenIssues>) -> Gate {
        let Some(before) = &self.when_empty else {
            return Gate::Ready;
        };
        let Some(read) = read.filter(|r| r.started_ms >= due_ms) else {
            return Gate::Unconfirmed(format!(
                "waits for the tracker to be read, to see that {before} is empty"
            ));
        };
        let picked = match before.pick(open) {
            Ok(picked) if picked.is_empty() => {
                return Gate::Waits(format!("waits, as no open milestone matches {before}"));
            }
            Ok(picked) => picked,
            Err(why) => return Gate::Waits(format!("waits, as {why}")),
        };
        let busy: Vec<String> = picked
            .into_iter()
            .filter_map(|m| Some((m, *read.counts.get(m)?)))
            .filter(|(_, n)| *n > 0)
            .map(|(m, n)| format!("{m} has {n} open issue{}", if n == 1 { "" } else { "s" }))
            .collect();
        if busy.is_empty() {
            Gate::Ready
        } else {
            Gate::Waits(format!("waits, as {}", busy.join(", ")))
        }
    }
}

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
