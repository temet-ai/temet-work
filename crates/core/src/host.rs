//! The daemon's loop, without its I/O: it logs each event, applies it, and
//! offers each effect to the parts until one takes it. Parts decide here and
//! hand their I/O back as [`Work`], which the daemon runs away from the loop;
//! what the work brings back returns to the same part ([`Host::settle`]).
//!
//! Work runs depth first: what an effect leads to is handled before the next
//! effect, so an agent started by one effect is known before the next one is
//! numbered. A part that needs I/O logs, as it decides, the events that must
//! come first, such as the agent it is starting. Each event is applied at the
//! time it is logged with, so the world knows when each issue last changed.
//!
//! A batch ends with [`Host::flush`]: the parts are asked what is due, agents
//! issues are missing are started, the journal is synced once, and only then
//! is the batch's work handed out, so no work runs before the events behind it
//! are on disk. A host made with [`Host::new`] runs work in place instead, to
//! its end, as it is decided: for tests and one-shot runs. The daemon calls
//! [`Host::defer`].

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::Part;
use crate::effect::Effect;
use crate::event::Event;
use crate::model::{Agent, AgentState};
use crate::work::{Due, Note, Wake, Work};
use crate::world::World;

/// Where the host writes every event before it applies it.
pub trait Journal: Send {
    /// Appends one event, stamped `at_ms`. It need not be on disk until
    /// [`Journal::sync`]. An error stops the host: state that is not logged
    /// would be lost on restart.
    fn append(&mut self, at_ms: u64, event: &Event) -> Result<(), String>;

    /// Makes every event appended so far durable. The host calls it once per
    /// batch, before any work the batch decided on starts. An error stops the
    /// host.
    fn sync(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// A journal in memory, for tests and builds without a store.
#[derive(Default)]
pub struct Memory {
    /// The events, with their times, in order.
    pub events: Vec<(u64, Event)>,
}

impl Journal for Memory {
    fn append(&mut self, at_ms: u64, event: &Event) -> Result<(), String> {
        self.events.push((at_ms, event.clone()));
        Ok(())
    }
}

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
    /// This part's to do, and it failed.
    Failed(String),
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
            (Self::Failed(a), Self::Failed(b)) => a == b,
            _ => false,
        }
    }
}

/// What a part reported when it was asked what is due and its work had run to
/// its end ([`due_here`]): what a part's tests check.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Polled {
    /// What it saw, as events.
    pub events: Vec<Event>,
    /// What is wrong for it now, if anything ([`crate::Part::problem`]).
    pub problem: Option<String>,
}

/// A command waiting on a part's work, such as filing an issue: the host
/// answers it from [`Host::settle`] when the work comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ticket(u64);

/// A waiting command's ticket with what it got: the events its effect led to,
/// or why it failed.
pub type Answer = (Ticket, Result<Vec<Event>, String>);

/// What a command that waits on a part got ([`Host::perform`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Performed {
    /// The events it led to, or why it failed, now.
    Now(Result<Vec<Event>, String>),
    /// Waiting on work: [`Host::settle`] answers the ticket.
    Later(Ticket),
}

/// Where a job came from, so what it brings back is filed in the right place.
#[derive(Clone, Debug)]
struct Origin {
    /// The effect it carries out, by its description, which keys its problem.
    effect: Option<String>,
    /// The command waiting on it.
    ticket: Option<Ticket>,
}

/// Work a part asked for, with the part it goes back to.
pub struct Job {
    part: &'static str,
    work: Work,
    origin: Origin,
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
    part: &'static str,
    origin: Origin,
    note: Note,
}

impl std::fmt::Debug for Finished {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Finished")
            .field("part", &self.part)
            .field("origin", &self.origin)
            .finish_non_exhaustive()
    }
}

/// What the end of a batch hands the daemon ([`Host::flush`]).
#[derive(Debug, Default)]
pub struct Flushed {
    /// The work the batch decided on, to start now: its events are on disk.
    pub jobs: Vec<Job>,
    /// When something is next due if nothing else comes in: the earliest time
    /// a part asked for, or the next investigation.
    pub next_ms: Option<u64>,
}

/// How problems from giving up on an issue's agents are keyed.
const GAVE_UP: &str = "gave up: ";

/// How problems from an agent stopped at a prompt are keyed.
const BLOCKED: &str = "blocked: ";

/// How problems from an agent whose turn ended in an error are keyed.
const ERRORED: &str = "errored: ";

/// How problems from an issue a failed verify sent back are keyed.
const VERIFY_FAILED: &str = "verify failed: ";

/// The most events and effects one call handles before it stops, so a loop
/// between parts cannot hang the daemon.
pub const MAX_STEPS: usize = 10_000;

enum Step {
    Event(Event),
    Effect(Effect),
    /// A job to run in place and settle: a host that does not defer.
    Settle(Job),
}

/// The loop with its parts and journal.
pub struct Host {
    world: World,
    parts: Vec<Box<dyn Part>>,
    journal: Box<dyn Journal>,
    problems: BTreeMap<String, String>,
    /// Whether work waits for [`Host::flush`] instead of running in place.
    deferred: bool,
    /// Work decided on since the last flush.
    queued: Vec<Job>,
    /// When each part asked to be called next.
    next: BTreeMap<&'static str, u64>,
    /// What a part's old `poll` last said was wrong, while parts still poll.
    polled_problems: BTreeMap<&'static str, String>,
    /// The last ticket given out.
    tickets: u64,
    /// The events each waiting command has led to so far.
    performing: BTreeMap<Ticket, Vec<Event>>,
    /// Waiting commands whose work has come back, with their result.
    answered: Vec<Answer>,
    /// How many events work that a part's `due` asked for has led to.
    from_due: usize,
}

/// What the parts' families offer for the settings that name an adapter, by
/// setting. The daemon puts it in the world before it replays the log, since an
/// older log's plain model is bound to the build's default runtime.
pub fn catalog(parts: &[Box<dyn Part>]) -> BTreeMap<String, crate::settings::Choice> {
    parts
        .iter()
        .flat_map(|p| p.choices())
        .map(|c| (c.key.clone(), c))
        .collect()
}

/// Whether the problem under `key` is one the host writes for a stopped agent
/// ([`stopped`]).
pub(crate) fn of_a_stopped_agent(key: &str) -> bool {
    key.starts_with(BLOCKED) || key.starts_with(ERRORED)
}

/// The problem an agent stopped at a prompt or on an error is listed as, with
/// its key; none for an agent in any other state. `place` says where it runs, as
/// ` in PATH`, or is empty.
pub(crate) fn stopped(agent: &Agent, place: impl FnOnce() -> String) -> Option<(String, String)> {
    match &agent.state {
        AgentState::Blocked { reason } => Some((
            format!("{BLOCKED}{}", agent.id),
            format!(
                "{}{} is blocked: {reason}; the daemon cannot answer it",
                agent.id,
                place()
            ),
        )),
        AgentState::Errored { line, .. } => {
            let line = if line.is_empty() {
                String::new()
            } else {
                format!(": {line}")
            };
            let next = if agent.limit_reset().is_some() {
                "the daemon sends continue after it resets"
            } else {
                "the daemon reminds it and stops it as it does an idle agent"
            };
            Some((
                format!("{ERRORED}{}", agent.id),
                format!("{}{} stopped on an error{line}; {next}", agent.id, place()),
            ))
        }
        _ => None,
    }
}

impl Host {
    /// A host over `world`, already built from the journal's events.
    pub fn new(mut world: World, parts: Vec<Box<dyn Part>>, journal: Box<dyn Journal>) -> Self {
        world.catalog = catalog(&parts);
        let mut host = Self {
            world,
            parts,
            journal,
            problems: BTreeMap::new(),
            deferred: false,
            queued: Vec::new(),
            next: BTreeMap::new(),
            polled_problems: BTreeMap::new(),
            tickets: 0,
            performing: BTreeMap::new(),
            answered: Vec::new(),
            from_due: 0,
        };
        host.put_addresses();
        host.report_verify_failed();
        host
    }

    /// Holds each part's work until [`Host::flush`] hands it out, instead of
    /// running it in place: the daemon's way, which runs it away from the loop.
    pub fn defer(mut self) -> Self {
        self.deferred = true;
        self
    }

    /// Gives each part the [`Wake`] that `make` builds for its id, for its
    /// adapters to call when something they follow has news.
    pub fn wake_with(&mut self, mut make: impl FnMut(&'static str) -> Wake) {
        for part in &mut self.parts {
            let wake = make(part.id());
            part.wake_with(wake);
        }
    }

    /// Lists every issue a failed verify sent back and that is not done yet as
    /// a problem: a change of it merged and failed the verify check. The line
    /// says what a close in its tracker does now. Rebuilt after each event, so
    /// it follows the issue's stage and goes when the issue is done.
    fn report_verify_failed(&mut self) {
        self.problems.retain(|k, _| !k.starts_with(VERIFY_FAILED));
        for i in self.world.issues.values() {
            if !i.verify_failed || i.stage == crate::model::Stage::Done {
                continue;
            }
            // Finishing comes first: the close is not applied then, whether or
            // not the reopen has happened.
            let finish: Cow<str> = if i.finishing() {
                format!(
                    "it is {}, a stage where a close in its tracker is not applied",
                    crate::text::stage(i.stage)
                )
                .into()
            } else if i.reopen_due {
                "once the daemon has reopened it in its tracker, closing it there finishes it"
                    .into()
            } else {
                "closing it in its tracker finishes it".into()
            };
            self.problems.insert(
                format!("{VERIFY_FAILED}{}", i.id),
                format!(
                    "the merged change of {} failed the verify check and is being fixed; {finish}",
                    i.id
                ),
            );
        }
    }

    /// Puts in the world the web addresses the parts give for each project and
    /// area; the first part to give one wins.
    fn put_addresses(&mut self) {
        let mut all: BTreeMap<crate::ids::ProjectId, crate::model::Addresses> = BTreeMap::new();
        for part in &self.parts {
            for (id, given) in part.addresses(&self.world) {
                let a = all.entry(id).or_default();
                a.issues = a.issues.take().or(given.issues);
                a.code = a.code.take().or(given.code);
            }
        }
        self.world.addresses = all;
    }

    /// The loop's state.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// What is wrong now, by where it came from: a part whose last poll failed,
    /// or an effect that no part carried out.
    pub fn problems(&self) -> &BTreeMap<String, String> {
        &self.problems
    }

    /// What `agent`'s terminal shows now, from the part that runs it: the
    /// text, or work that reads it away from the loop ([`crate::Answer`]).
    pub fn screen(&mut self, agent: &crate::ids::AgentId) -> Result<crate::Answer, String> {
        self.parts
            .iter_mut()
            .find_map(|p| p.screen(agent))
            .unwrap_or_else(|| Err(format!("no part in this build shows {agent}'s terminal")))
    }

    /// The text of `issue`, from the part that reads it, or why there is none to
    /// show.
    pub fn issue_text(&self, issue: &crate::ids::IssueId) -> Result<crate::IssueText, String> {
        self.parts
            .iter()
            .find_map(|p| p.issue_text(&self.world, issue))
            .unwrap_or_else(|| Err("no part in this build reads issue text".into()))
    }

    /// The answer to a command that reads code or CI, from the part that reads
    /// it ([`crate::Part::read`]), or why there is none.
    pub fn read(&mut self, command: &crate::Command) -> Result<crate::Answer, String> {
        let world = &self.world;
        self.parts
            .iter_mut()
            .find_map(|p| p.read(world, command))
            .unwrap_or_else(|| {
                Err(format!(
                    "no part in this build answers {}: it reads code and CI through the code-host \
                     family",
                    command.name()
                ))
            })
    }

    /// Logs and applies `event`, then carries out everything it leads to, and
    /// ends the investigations that it ended (`World::investigation_events`).
    pub fn handle(&mut self, now_ms: u64, event: Event) -> Result<(), String> {
        self.run(now_ms, vec![Step::Event(event)])?;
        self.investigations(now_ms, false)
    }

    /// Carries out `effect` for a command that waits for a part's answer, such
    /// as filing an issue, offered to the parts in order: the events it led to,
    /// or why it failed, now, or a ticket that [`Host::settle`] answers once the
    /// part's work comes back. A failure here lists no problem: the command's
    /// reply says it. The outer error stops the daemon: an event could not be
    /// logged.
    pub fn perform(&mut self, now_ms: u64, effect: &Effect) -> Result<Performed, String> {
        let (part, outcome) = self.offer(effect);
        match outcome {
            Outcome::Done { events, effects } => {
                self.problems.remove(&effect.describe());
                let mut stack: Vec<Step> = effects.into_iter().rev().map(Step::Effect).collect();
                stack.extend(events.iter().cloned().rev().map(Step::Event));
                self.run(now_ms, stack)?;
                self.investigations(now_ms, false)?;
                Ok(Performed::Now(Ok(events)))
            }
            Outcome::Failed(why) => Ok(Performed::Now(Err(why))),
            Outcome::NotMine => Ok(Performed::Now(Err(format!(
                "no part in this build can {}",
                effect.describe()
            )))),
            later @ Outcome::Later { .. } => {
                self.tickets += 1;
                let ticket = Ticket(self.tickets);
                self.performing.insert(ticket, Vec::new());
                let origin = Origin {
                    effect: Some(effect.describe()),
                    ticket: Some(ticket),
                };
                let mut stack = Vec::new();
                self.take(&mut stack, part, origin, later);
                self.run(now_ms, stack)?;
                self.investigations(now_ms, false)?;
                // Run in place, the work has come back already.
                match self.answered.iter().position(|(t, _)| *t == ticket) {
                    Some(i) => Ok(Performed::Now(self.answered.remove(i).1)),
                    None => Ok(Performed::Later(ticket)),
                }
            }
        }
    }

    /// Hands what a job's work brought back to its part
    /// ([`crate::Part::settled`]), then carries out what that leads to. Returns
    /// the waiting commands it answered, each with the events its effect led to
    /// or why it failed. The error stops the daemon: an event could not be
    /// logged.
    pub fn settle(&mut self, now_ms: u64, finished: Finished) -> Result<Vec<Answer>, String> {
        let Finished { part, origin, note } = finished;
        let mut stack = Vec::new();
        match self.parts.iter_mut().find(|p| p.id() == part) {
            Some(p) => {
                let outcome = p.settled(note, &self.world, now_ms);
                self.take(&mut stack, part, origin, outcome);
            }
            // No part of that id: nothing takes the note, and a command waiting
            // on it is answered.
            None => {
                if let Some(ticket) = origin.ticket {
                    self.performing.remove(&ticket);
                    self.answered
                        .push((ticket, Err(format!("no part {part} in this build"))));
                }
            }
        }
        self.run(now_ms, stack)?;
        self.investigations(now_ms, false)?;
        Ok(std::mem::take(&mut self.answered))
    }

    /// Logs and applies what the clock makes due at `now_ms`: the end of each
    /// investigation whose investigator is done, and, when `start`, the start of
    /// one for each group short of work.
    fn investigations(&mut self, now_ms: u64, start: bool) -> Result<(), String> {
        let due = self.world.investigation_events(now_ms, start);
        if due.is_empty() {
            return Ok(());
        }
        self.run(now_ms, due.into_iter().rev().map(Step::Event).collect())
    }

    /// Starts an investigation for each group short of work, then the agents
    /// issues and investigations need and do not have (`World::missing`).
    pub fn recover(&mut self, now_ms: u64) -> Result<(), String> {
        self.investigations(now_ms, true)?;
        let missing = self.world.missing();
        self.problems.retain(|k, _| !k.starts_with(GAVE_UP));
        for line in missing.given_up {
            self.problems.insert(
                format!("{GAVE_UP}{line}"),
                "a person has to look at it".into(),
            );
        }
        self.run(
            now_ms,
            missing.start.into_iter().rev().map(Step::Effect).collect(),
        )
    }

    fn run(&mut self, now_ms: u64, mut stack: Vec<Step>) -> Result<(), String> {
        let mut steps = 0;
        while let Some(step) = stack.pop() {
            steps += 1;
            if steps > MAX_STEPS {
                return Err(format!(
                    "stopped after {MAX_STEPS} steps: the parts keep asking for more"
                ));
            }
            match step {
                Step::Event(e) => {
                    self.journal.append(now_ms, &e)?;
                    let effects = self.world.apply_at(now_ms, &e);
                    stack.extend(effects.into_iter().rev().map(Step::Effect));
                }
                Step::Effect(effect) => {
                    let (part, outcome) = self.offer(&effect);
                    let origin = Origin {
                        effect: Some(effect.describe()),
                        ticket: None,
                    };
                    match outcome {
                        Outcome::NotMine if effect.needs_a_part() => {
                            self.problems.insert(
                                effect.describe(),
                                "no part in this build does this".into(),
                            );
                        }
                        outcome => self.take(&mut stack, part, origin, outcome),
                    }
                }
                Step::Settle(job) => {
                    let Finished { part, origin, note } = job.run();
                    if let Some(p) = self.parts.iter_mut().find(|p| p.id() == part) {
                        let outcome = p.settled(note, &self.world, now_ms);
                        self.take(&mut stack, part, origin, outcome);
                    }
                }
            }
        }
        self.report_verify_failed();
        self.drop_stops_of_ended();
        Ok(())
    }

    /// Puts what `outcome` leads to on `stack`, to run next, and files its
    /// problem and its waiting command's answer under `origin`. The work of a
    /// `Later` waits for [`Host::flush`], or runs next in a host that does not
    /// defer, after the events it logs now.
    fn take(
        &mut self,
        stack: &mut Vec<Step>,
        part: &'static str,
        origin: Origin,
        outcome: Outcome,
    ) {
        if origin.effect.is_none() && origin.ticket.is_none() {
            self.from_due += match &outcome {
                Outcome::Done { events, .. } | Outcome::Later { events, .. } => events.len(),
                _ => 0,
            };
        }
        match outcome {
            Outcome::NotMine => {
                if let Some(ticket) = origin.ticket {
                    let events = self.performing.remove(&ticket).unwrap_or_default();
                    self.answered.push((ticket, Ok(events)));
                }
            }
            Outcome::Done { events, effects } => {
                if let Some(d) = &origin.effect {
                    self.problems.remove(d);
                }
                if let Some(ticket) = origin.ticket {
                    let mut all = self.performing.remove(&ticket).unwrap_or_default();
                    all.extend(events.iter().cloned());
                    self.answered.push((ticket, Ok(all)));
                }
                stack.extend(effects.into_iter().rev().map(Step::Effect));
                stack.extend(events.into_iter().rev().map(Step::Event));
            }
            Outcome::Later { events, work } => {
                if let Some(ticket) = origin.ticket
                    && let Some(so_far) = self.performing.get_mut(&ticket)
                {
                    so_far.extend(events.iter().cloned());
                }
                let job = Job { part, work, origin };
                // Under the events, so they are applied before it runs.
                if self.deferred {
                    self.queued.push(job);
                } else {
                    stack.push(Step::Settle(job));
                }
                stack.extend(events.into_iter().rev().map(Step::Event));
            }
            Outcome::Failed(why) => match (origin.ticket, &origin.effect) {
                // A waiting command's reply says why; the loop lists nothing.
                (Some(ticket), _) => {
                    self.performing.remove(&ticket);
                    self.answered.push((ticket, Err(why)));
                }
                (None, Some(d)) => {
                    self.problems.insert(d.clone(), why);
                }
                (None, None) => {
                    self.problems.insert(format!("{part}: work"), why);
                }
            },
        }
    }

    /// Drops the problem of each failed stop whose agent has ended, whatever
    /// ended it: the runner's later try, or its terminal found gone or unknown.
    /// The line otherwise goes only when the same stop is carried out, which
    /// no one asks for once the agent has ended.
    fn drop_stops_of_ended(&mut self) {
        let agents = &self.world.agents;
        // A key names the agent last; the description is checked whole.
        let of_ended = |key: &str| {
            let id = key.rsplit(' ').next()?;
            let a = agents.get(&crate::ids::AgentId::new(id))?;
            let stop = Effect::StopAgent {
                agent: a.id.clone(),
            };
            Some(a.state == AgentState::Ended && stop.describe() == key)
        };
        self.problems.retain(|key, _| of_ended(key) != Some(true));
    }

    /// Asks each part what is due ([`crate::Part::due`]) and handles the events
    /// it reports, then starts the agents issues are missing and lists what is
    /// wrong. Returns how many events the parts reported, with those their work
    /// led to when it ran here: in a host that does not defer, that work runs
    /// here, to its end.
    pub fn advance(&mut self, now_ms: u64) -> Result<usize, String> {
        self.put_addresses();
        let before = self.from_due;
        let mut seen = Vec::new();
        let mut jobs = Vec::new();
        for part in &mut self.parts {
            let id = part.id();
            let Due {
                events,
                work,
                next_ms,
            } = part.due(&self.world, now_ms);
            match next_ms {
                Some(at) => self.next.insert(id, at),
                None => self.next.remove(id),
            };
            seen.extend(events);
            jobs.extend(work.into_iter().map(|work| Job {
                part: id,
                work,
                origin: Origin {
                    effect: None,
                    ticket: None,
                },
            }));
            let polled = part.poll(&self.world, now_ms);
            match polled.problem {
                Some(why) => self.polled_problems.insert(id, why),
                None => self.polled_problems.remove(id),
            };
            seen.extend(polled.events);
        }
        let n = seen.len();
        for event in seen {
            self.handle(now_ms, event)?;
        }
        if self.deferred {
            self.queued.extend(jobs);
        } else {
            self.run(now_ms, jobs.into_iter().rev().map(Step::Settle).collect())?;
            self.investigations(now_ms, false)?;
        }
        self.recover(now_ms)?;
        self.report_blocked();
        self.report_parts();
        Ok(n + self.from_due - before)
    }

    /// Ends a batch: asks each part what is due and starts the agents issues are
    /// missing ([`Host::advance`]), syncs the journal, and hands out the work
    /// the batch decided on, with the time something is next due. The error
    /// stops the daemon: an event could not be logged or synced.
    pub fn flush(&mut self, now_ms: u64) -> Result<Flushed, String> {
        self.advance(now_ms)?;
        self.journal.sync()?;
        let next_ms = self
            .next
            .values()
            .copied()
            .chain(self.world.investigation_due_ms(now_ms))
            .min();
        Ok(Flushed {
            jobs: std::mem::take(&mut self.queued),
            next_ms,
        })
    }

    /// Lists what each part says is wrong for it now, under its id.
    fn report_parts(&mut self) {
        for part in &self.parts {
            let id = part.id();
            match part
                .problem()
                .or_else(|| self.polled_problems.get(id).cloned())
            {
                Some(why) => self.problems.insert(id.to_string(), why),
                None => self.problems.remove(id),
            };
        }
    }

    /// Lists every agent stopped at a prompt as a problem: the daemon never
    /// answers a prompt, so a person has to. Lists every agent whose turn ended in
    /// an error too, with what the daemon will do about it. Rebuilt on each batch,
    /// so each goes when the agent leaves the state or ends.
    fn report_blocked(&mut self) {
        self.problems.retain(|k, _| !of_a_stopped_agent(k));
        // An agent a person stopped is not reminded, continued or answered: its
        // stop's own line says what is left to do.
        let person_stops = &self.world.person_stops;
        for agent in self
            .world
            .agents
            .values()
            .filter(|a| !person_stops.contains_key(&a.id))
        {
            // A reader's place is its readers' folder, made on its machine.
            let place = || {
                self.world
                    .folder_of(agent)
                    .map_or_else(String::new, |f| format!(" in {}", f.display()))
            };
            if let Some((key, line)) = stopped(agent, place) {
                self.problems.insert(key, line);
            }
        }
    }

    fn offer(&mut self, effect: &Effect) -> (&'static str, Outcome) {
        for part in &mut self.parts {
            match part.carry_out(effect, &self.world) {
                Outcome::NotMine => {}
                outcome => return (part.id(), outcome),
            }
        }
        ("", Outcome::NotMine)
    }
}

/// Calls `part`'s [`Part::due`] as the host does, runs its work here to its end
/// and settles it, and returns the events and the part's problem: what a
/// part's own tests check, with no host.
pub fn due_here(part: &mut dyn Part, world: &World, now_ms: u64) -> Polled {
    let Due {
        mut events, work, ..
    } = part.due(world, now_ms);
    let polled = part.poll(world, now_ms);
    events.extend(polled.events);
    for work in work {
        let outcome = part.settled(work.wait(), world, now_ms);
        if let Outcome::Done { events: more, .. } = settle_here(part, world, now_ms, outcome) {
            events.extend(more);
        }
    }
    Polled {
        events,
        problem: part.problem().or(polled.problem),
    }
}

/// Offers `effect` to `part` alone, as the host does, and runs any work it
/// asks for here to its end and settles it: what a part's own tests check,
/// with no host. A `Later` comes back as `Done`, with the events it logged
/// first and then those its work led to, or as `Failed`.
pub fn carry_out_here(part: &mut dyn Part, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
    let outcome = part.carry_out(effect, world);
    settle_here(part, world, now_ms, outcome)
}

/// Runs the work of a `Later` here and settles it, until the part is done.
fn settle_here(part: &mut dyn Part, world: &World, now_ms: u64, outcome: Outcome) -> Outcome {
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

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
