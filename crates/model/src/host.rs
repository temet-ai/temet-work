//! The daemon's loop, without its I/O: it records and applies each event, and offers each effect to
//! the parts, which hand their I/O back as [`Work`]. The daemon commits a batch and starts its work
//! only once the commit returns; [`Host::new`] runs work in place for tests, the daemon [`Host::defer`]s.

use crate::command::Command;
use crate::effect::Effect;
use crate::event::Event;
use crate::ids::AgentId;
use crate::objects::Changes;
use crate::work::{Note, Work};
use crate::workflow::RoleRead;
use std::collections::{BTreeMap, BTreeSet};

/// What a part did with an effect it was offered, or with what its work
/// brought back ([`crate::Part::settled`]).
#[derive(Default)]
pub enum Outcome {
    /// Not this part's to do.
    #[default]
    NotMine,
    /// Done, with what it led to.
    Done {
        /// Events to log and apply.
        events: Vec<Event>,
        /// Effects to offer next.
        effects: Vec<Effect>,
    },
    /// This part's to do, and it needs I/O. `events` are logged now, as the part
    /// decides, such as the agent it is starting; `work` starts once they are on
    /// disk, and what it brings back goes to the part's `settled`.
    Later {
        /// Events to log and apply now.
        events: Vec<Event>,
        /// The I/O.
        work: Work,
    },
    /// What it read for a command, which the host finishes at once with the same world.
    Finish(Finish),
    /// This part's to do, and it failed.
    Failed(String),
}

/// What a part read for a command whose events only the host can decide
/// ([`Outcome::Finish`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Finish {
    /// The role files a workflow command names.
    Roles {
        read: Box<RoleRead>,
        texts: BTreeMap<String, String>,
    },
    /// What a reviewer opened before its verdict. `events`, the verdict's with that in
    /// them, stand while `command` from `by` still gives `given`, timed at `took_ms`.
    Verdict {
        by: AgentId,
        command: Box<Command>,
        took_ms: Option<u64>,
        given: Vec<Event>,
        events: Vec<Event>,
    },
}

impl Outcome {
    /// Done, leading to nothing more.
    pub fn done() -> Self {
        Self::Done {
            events: Vec::new(),
            effects: Vec::new(),
        }
    }

    /// Done once `work` has run and come back, with nothing to log before.
    pub fn later(work: Work) -> Self {
        Self::Later {
            events: Vec::new(),
            work,
        }
    }
}

impl std::fmt::Debug for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotMine => f.write_str("NotMine"),
            Self::Done { events, effects } => f
                .debug_struct("Done")
                .field("events", events)
                .field("effects", effects)
                .finish(),
            Self::Later { events, work } => f
                .debug_struct("Later")
                .field("events", events)
                .field("work", work)
                .finish(),
            Self::Finish(read) => f.debug_tuple("Finish").field(read).finish(),
            Self::Failed(why) => f.debug_tuple("Failed").field(why).finish(),
        }
    }
}

/// Outcomes compare by what they say. Work cannot be compared, so a `Later` is
/// equal to nothing: a test settles it first ([`carry_out_here`]).
impl PartialEq for Outcome {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::NotMine, Self::NotMine) => true,
            (
                Self::Done { events, effects },
                Self::Done {
                    events: e,
                    effects: f,
                },
            ) => events == e && effects == f,
            (Self::Finish(a), Self::Finish(b)) => a == b,
            (Self::Failed(a), Self::Failed(b)) => a == b,
            _ => false,
        }
    }
}

/// A command waiting on a part's work, such as filing an issue: the host
/// answers it from [`Host::settle`] when the work comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket(pub u64);

/// Where a job came from, so what it brings back is filed in the right place.
#[derive(Clone)]
pub struct Origin {
    pub request: Option<RequestedWork>,
    pub slot: Option<crate::capacity::Slot>,
    pub checking: Option<Box<Effect>>,
    /// The effect it carries out, by its description, which keys its problem.
    pub effect: Option<String>,
    /// The command waiting on it.
    pub ticket: Option<Ticket>,
}

impl Origin {
    /// Of work a part asked for itself, for no effect and no command.
    pub fn of_due() -> Self {
        Self {
            request: None,
            slot: None,
            checking: None,
            effect: None,
            ticket: None,
        }
    }

    pub fn is_due(&self) -> bool {
        self.effect.is_none() && self.ticket.is_none()
    }
}

impl std::fmt::Debug for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Origin")
            .field("effect", &self.effect)
            .field("ticket", &self.ticket)
            .finish()
    }
}

/// Work a part asked for, with the part it goes back to.
pub struct Job {
    pub part: &'static str,
    pub work: Work,
    pub origin: Origin,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("part", &self.part)
            .field("work", &self.work)
            .field("origin", &self.origin)
            .finish()
    }
}

impl Job {
    /// The part it goes back to.
    pub fn part(&self) -> &'static str {
        self.part
    }

    /// The work, to run, and what takes its note back to the host.
    pub fn split(self) -> (Work, Back) {
        (
            self.work,
            Back {
                part: self.part,
                origin: self.origin,
            },
        )
    }

    /// Runs the work here, to its end.
    pub fn run(self) -> Finished {
        let (work, back) = self.split();
        back.with(work.wait())
    }
}

/// What takes a job's note back to the host once its work has run.
#[derive(Debug)]
pub struct Back {
    part: &'static str,
    origin: Origin,
}

impl Back {
    /// The part it goes back to.
    pub fn part(&self) -> &'static str {
        self.part
    }

    /// The job done, with what its work brought back.
    pub fn with(self, note: Note) -> Finished {
        Finished {
            part: self.part,
            origin: self.origin,
            note,
        }
    }
}

/// A job whose work has run, for [`Host::settle`].
pub struct Finished {
    pub part: &'static str,
    pub origin: Origin,
    pub note: Note,
}

impl std::fmt::Debug for Finished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Finished")
            .field("part", &self.part)
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

/// What one batch applied: its events, each with the time it was applied at,
/// and the objects they changed. A store keeps both in one commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Batch {
    /// The events, in the order they were applied, each with its time in
    /// milliseconds since 1970.
    pub events: Vec<(u64, Event)>,
    /// The stream of each event, in the same order, as the world read it once
    /// the event was applied ([`World::stream`]). A batch made by hand may
    /// leave it empty: [`Batch::stream_of`] then reads every event as global.
    pub streams: Vec<crate::Stream>,
    /// The objects the events changed, as they are after the last one.
    pub changes: Changes,
    /// Streams checked at commit for changed rows and every member of a workflow edit.
    pub owners: BTreeSet<crate::Stream>,
    /// The parts' kept answers that changed since the last batch
    /// ([`crate::Part::kept`]), for a daemon that shares its store.
    pub facts: Vec<crate::Fact>,
    /// The last number applied for each stream whose version guards the batch.
    pub applied: BTreeMap<crate::Stream, u64>,
}

impl Batch {
    /// Whether it holds nothing to keep.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
            && self.changes.is_empty()
            && self.facts.is_empty()
            && self.owners.is_empty()
    }

    /// The stream of its `n`th event; global for one the batch has no stream
    /// for.
    pub fn stream_of(&self, n: usize) -> crate::Stream {
        self.streams
            .get(n)
            .cloned()
            .unwrap_or(crate::Stream::Global)
    }

    /// Streams whose versions must still hold, including the source of personal schedules.
    pub fn guarded_streams(&self) -> BTreeSet<crate::Stream> {
        let mut streams = self.writes();
        let scheduled = |(_, e): &(u64, Event)| matches!(e, Event::ScheduleChanged { .. });
        if self.events.iter().any(scheduled) {
            streams.insert(crate::Stream::Global);
        }
        streams
    }

    /// Every stream it writes, once each: its events' streams, and those
    /// whose rows its changes write ([`Batch::owners`]).
    pub fn writes(&self) -> BTreeSet<crate::Stream> {
        (0..self.events.len())
            .map(|n| self.stream_of(n))
            .chain(self.owners.iter().cloned())
            .collect()
    }
}

/// What the end of a batch hands the daemon ([`Host::flush`]).
#[derive(Debug, Default)]
pub struct Flushed {
    /// What the batch applied, for the store to commit before anything else
    /// of the batch leaves the daemon.
    pub batch: Batch,
    /// The work the batch decided on, to start once the batch is committed.
    pub jobs: Vec<Job>,
    /// When something is next due if nothing else comes in: the earliest time
    /// a part asked for, or the next investigation.
    pub next_ms: Option<u64>,
}

pub type RequestedWork = (crate::ids::IssueId, u64, String);
