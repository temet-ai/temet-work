//! The loop's state as plain text, for the command line, for agents and for
//! tests: one section per kind of object, one line per object.

use crate::flow::Flow;
use crate::ids::{GroupId, IssueId};
use crate::model::Issue;
use crate::placement::{Hold, StartWait, Unlisted, Why};
use crate::world::World;
use std::fmt::Write;
pub use temet_work_model::text::clean;
pub use temet_work_model::text::{agent_state, stage};

/// The stage name and the line describing the issue's place.
pub fn stage_line(world: &World, issue: &Issue, flow: &Flow) -> (String, String) {
    let (name, mut at) = match flow.place(issue) {
        Some(place) => {
            let mut at = format!("{}, round {}", place.stage, place.round);
            let stage = flow.stage_by_name(&place.stage);
            if let Some(from) = stage.and_then(|s| world.stage_continues(&issue.id, s)) {
                let _ = write!(at, ", continued from {from}");
            }
            if place.waiting {
                at.push_str(", waiting to start");
            }
            if place.with_arbiter {
                at.push_str(", with the arbiter");
            }
            if let Some(state) = &issue.flow {
                for rev in &state.siblings {
                    let round = state.stage_rounds.get(&rev.stage).copied().unwrap_or(1);
                    let _ = write!(at, " / {}, round {round}", rev.stage);
                    if rev.arbitrating {
                        at.push_str(", with the arbiter");
                    }
                }
            }
            (place.stage, at)
        }
        None => {
            let name = stage(issue.stage);
            (name.clone(), name)
        }
    };
    if let Some(why) = issue.move_wait() {
        let _ = write!(at, ", {why}");
    }
    if world.out_of_scope(issue) {
        at.push_str(", out of scope");
    } else if let Some(why) = world.milestone_wait(issue, flow) {
        let _ = write!(at, ", {why}");
    }
    (name, at)
}

pub(crate) fn unlisted_reason(group: &GroupId, unlisted: &Unlisted) -> String {
    match unlisted {
        Unlisted::Project(p) => format!("{p} is not a project of {group}"),
        Unlisted::Area(a) => format!("{a} is not an area of {group}"),
        Unlisted::Milestone(m) => format!("{m} is not a milestone of {group}"),
        Unlisted::NoMilestone => "it has no milestone".to_string(),
    }
}

fn through_issues(through: &[IssueId]) -> String {
    let through: Vec<String> = through.iter().map(ToString::to_string).collect();
    match through.split_last() {
        None => String::new(),
        Some((only, [])) => format!(" through {only}"),
        Some((last, rest)) => format!(" through {} and {last}", rest.join(", ")),
    }
}

/// Why a ready issue waits, after its key: `waiting on klatch#5, never synced`.
pub fn start_wait(w: &StartWait) -> String {
    let group = &w.group;
    let (on, through, hold) = match &w.why {
        Why::OutOfScope(unlisted) => {
            let what = unlisted_reason(group, unlisted);
            return format!("waiting, out of scope ({what})");
        }
        Why::On { on, through, hold } => (on, through, hold),
    };
    let through = through_issues(through);
    let why = match hold {
        Hold::NeverSynced => "never synced".to_string(),
        Hold::OutOfScope(None) => "out of scope (no group covers it)".to_string(),
        Hold::OutOfScope(Some(m)) => {
            format!("out of scope ({m} is not a milestone of {group})")
        }
        Hold::NotDone(at) => format!("not done ({})", stage(*at)),
    };
    let on = on
        .unmatched()
        .map_or_else(|| on.to_string(), str::to_string);
    format!("waiting on {on}{through}, {why}")
}
