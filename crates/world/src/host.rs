//! The daemon's loop, without its I/O: it records and applies each event, and offers each effect to
//! the parts, which hand their I/O back as [`Work`]. The daemon commits a batch and starts its work
//! only once the commit returns; [`Host::new`] runs work in place for tests, the daemon [`Host::defer`]s.

pub use temet_work_model::host::{Back, Batch, Finish, Finished, Flushed, Job, Outcome, Ticket};

use crate::Part;
use crate::event::Event;
use crate::work::Due;
use crate::world::World;

/// What a part reported when it was asked what is due and its work had run to
/// its end ([`due_here`]): what a part's tests check.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reported {
    /// What it saw, as events.
    pub events: Vec<Event>,
    /// What is wrong for it now, if anything ([`crate::Part::problem`]).
    pub problem: Option<String>,
}

/// How problems from an agent stopped at a prompt are keyed.
pub const BLOCKED: &str = "blocked: ";

/// How problems from an agent whose turn ended in an error are keyed.
pub const ERRORED: &str = "errored: ";

/// Whether the problem under `key` is one the host writes for a stopped agent
/// ([`stopped`]).
pub fn of_a_stopped_agent(key: &str) -> bool {
    key.starts_with(BLOCKED) || key.starts_with(ERRORED)
}

/// Calls `part`'s [`Part::due`] as the host does, runs its work here to its end
/// and settles it, and returns the events and the part's problem: what a
/// part's own tests check, with no host.
pub fn due_here(part: &mut dyn Part, world: &World, now_ms: u64) -> Reported {
    let Due {
        mut events, work, ..
    } = part.due(world, now_ms);
    for work in work {
        let outcome = part.settled(work.wait(), world, now_ms);
        if let Outcome::Done { events: more, .. } = settle_here(part, world, now_ms, outcome) {
            events.extend(more);
        }
    }
    Reported {
        events,
        problem: part.problem(),
    }
}

/// Runs the work of a `Later` here and settles it, until the part is done.
pub fn settle_here(part: &mut dyn Part, world: &World, now_ms: u64, outcome: Outcome) -> Outcome {
    let mut before = Vec::new();
    let mut outcome = outcome;
    loop {
        match outcome {
            Outcome::Later { events, work } => {
                before.extend(events);
                outcome = part.settled(work.wait(), world, now_ms);
            }
            Outcome::Done { events, effects } => {
                before.extend(events);
                return Outcome::Done {
                    events: before,
                    effects,
                };
            }
            other => return other,
        }
    }
}
