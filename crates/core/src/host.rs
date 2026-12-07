//! The daemon's loop, without its I/O: it records each event in the batch it
//! is building, applies it, and offers each effect to the parts until one
//! takes it. Parts decide here and hand their I/O back as [`Work`], which the
//! daemon runs away from the loop; what the work brings back returns to the
//! same part ([`Host::settle`]).
//!
//! Work runs depth first: what an effect leads to is handled before the next
//! effect, so an agent started by one effect is known before the next one is
//! numbered. A part that needs I/O logs, as it decides, the events that must
//! come first, such as the agent it is starting. Each event is applied at the
//! time it is logged with, so the world knows when each issue last changed.
//!
//! A batch ends with [`Host::flush`]: the parts are asked what is due, agents
//! issues are missing are started, and the batch is handed out: its events,
//! the objects they changed ([`crate::objects`]) and the work it decided on.
//! The daemon commits the batch to its store and starts the work only once the
//! commit returns, so no work runs before the events behind it are kept. A
//! host made with [`Host::new`] runs work in place instead, to its end, as it
//! is decided: for tests and one-shot runs, which take the batch with
//! [`Host::take_batch`]. The daemon calls [`Host::defer`].

use std::collections::{BTreeMap, BTreeSet};

use crate::Part;
use crate::effect::Effect;
use crate::event::Event;
use crate::model::{Agent, AgentState};
use crate::notice::Notice;
use crate::objects::{Changes, Snapshot};
use crate::records::claim_free;
use crate::work::{Due, Note, Wake, Work};
use crate::world::World;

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
pub struct Reported {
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
    /// The streams whose rows `changes` writes ([`World::owner`]), which a
    /// commit checks the claims on as it does its events' streams. Empty for
    /// a lone daemon's batch.
    pub owners: BTreeSet<crate::Stream>,
    /// The parts' kept answers that changed since the last batch
    /// ([`crate::Part::kept`]), for a daemon that shares its store.
    pub facts: Vec<crate::Fact>,
    /// Each stream's last number this daemon had applied, loaded or
    /// followed, when it made the batch, for the streams the batch writes
    /// ([`Batch::writes`]): a store several daemons share refuses the commit
    /// when one is at another number than the higher of this and what its
    /// handle's last load or commit left the stream at. Put in by a daemon
    /// that shares its store; empty for a lone daemon's batch.
    pub applied: BTreeMap<crate::Stream, u64>,
}

impl Batch {
    /// Whether it holds nothing to keep.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.changes.is_empty() && self.facts.is_empty()
    }

    /// The stream of its `n`th event; global for one the batch has no stream
    /// for.
    pub fn stream_of(&self, n: usize) -> crate::Stream {
        self.streams
            .get(n)
            .cloned()
            .unwrap_or(crate::Stream::Global)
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

/// An issue's stage, and the pull request a person is to merge next, before an
/// event is applied.
type Before = (crate::model::Stage, Option<(crate::ids::ProjectId, String)>);

/// How problems from giving up on an issue's agents are keyed.
const GAVE_UP: &str = "gave up: ";

/// How problems from an agent stopped at a prompt are keyed.
const BLOCKED: &str = "blocked: ";

/// How problems from an agent whose turn ended in an error are keyed.
const ERRORED: &str = "errored: ";

/// The most events and effects one call handles before it stops, so a loop
/// between parts cannot hang the daemon.
pub const MAX_STEPS: usize = 10_000;

enum Step {
    Event(Event),
    /// An event another daemon committed, at its time: applied without being
    /// logged here, and what it leads to carried out where this daemon acts.
    Followed(u64, Event),
    Effect(Effect),
    /// A stop for an agent of a claim this daemon lost ([`World::let_go`]):
    /// offered past the claims, and nothing to report when no part holds the
    /// agent.
    LetGo(Effect),
    /// A job to run in place and settle: a host that does not defer.
    Settle(Job),
}

/// The loop with its parts, and the batch it is building.
pub struct Host {
    world: World,
    parts: Vec<Box<dyn Part>>,
    /// The events applied since the last batch was taken, with their times.
    logged: Vec<(u64, Event)>,
    /// The stream of each logged event, in the same order.
    streams: Vec<crate::Stream>,
    /// The objects as the last batch left them, to find what the next changed.
    snapshot: Snapshot,
    problems: BTreeMap<String, String>,
    /// Whether work waits for [`Host::flush`] instead of running in place.
    deferred: bool,
    /// Work decided on since the last flush.
    queued: Vec<Job>,
    /// When each part asked to be called next.
    next: BTreeMap<&'static str, u64>,
    /// The last ticket given out.
    tickets: u64,
    /// The events each waiting command has led to so far.
    performing: BTreeMap<Ticket, Vec<Event>>,
    /// Waiting commands whose work has come back, with their result.
    answered: Vec<Answer>,
    /// How many events work that a part's `due` asked for has led to.
    from_due: usize,
    /// Whether a part delivers notices ([`Part::delivers_notices`]): only then
    /// does the host work them out.
    notices: bool,
    /// The keys of the problems listed at the end of the last batch, which
    /// a notice has been given for or which were there when the host started;
    /// none before the first batch.
    told_problems: Option<BTreeSet<String>>,
    /// The done issues the world was loaded without the rows of, which its
    /// store still keeps ([`Host::rows_left_in_store`]).
    rows_out: BTreeSet<crate::ids::IssueId>,
    /// Those of them a note asked the rows of ([`Host::rows_wait`]), which
    /// are read like a reopened issue's.
    rows_asked: BTreeSet<crate::ids::IssueId>,
    /// Each record, project's top version and text written since the last
    /// batch, with the record's body and the text's text, which the world
    /// does not keep, and each record removed since: the next batch puts and
    /// removes them in the store ([`Host::take_batch`]). No batch compares
    /// the world's records and texts, which grow with every key a client
    /// keeps ([`crate::objects::Snapshot::of`]).
    record_changes: crate::objects::Changes,
    /// The events that reopen one of those issues, and the events on its
    /// stream after them, set aside in order until [`Host::rows_read`].
    parked: Vec<Event>,
    /// The same, for events another daemon committed ([`Host::follow`]),
    /// with when each was committed: applied, not carried out, once the rows
    /// are back.
    followed_parked: Vec<(u64, Event)>,
    /// Whether every open step's lease is to be raised to a whole one at the
    /// next lease check: the world was loaded, and the renewals taken before
    /// were kept in memory alone ([`World::raise_leases`]).
    raise_all: bool,
    /// The issues whose open steps' leases are to be raised at the next lease
    /// check: this daemon came to decide for them, and their last holder kept
    /// its renewals in its memory alone.
    raise: BTreeSet<crate::ids::IssueId>,
    /// The projects whose held client leases are to be given a whole term
    /// at the next lease check: this daemon came to keep their leases, and
    /// their last keeper kept the renewals in its memory alone
    /// ([`World::raise_client_leases`]). `raise_all` raises every project's.
    raise_projects: BTreeSet<crate::ids::ProjectId>,
    /// The streams this daemon gained the claim on since the last batch,
    /// whose rows the next batch writes whole: the daemon that held them
    /// before may have stopped before it wrote its last changes.
    gained: BTreeSet<crate::Stream>,
}

/// What the parts offer for the settings that name a service, by
/// setting. The daemon puts it in the world before it replays the log, since an
/// older log's plain model is bound to the build's default runtime.
pub fn catalog(parts: &[Box<dyn Part>]) -> BTreeMap<String, crate::settings::Choice> {
    parts
        .iter()
        .flat_map(|p| p.choices())
        .map(|c| (c.key.clone(), c))
        .collect()
}

/// What [`Host::perform`] answers when no part in the build carries `effect`
/// out, so a caller can tell that from a part's refusal.
pub fn no_part(effect: &Effect) -> String {
    format!("no part in this build can {}", effect.describe())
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
    /// A host over `world`, as its store last kept it.
    pub fn new(mut world: World, parts: Vec<Box<dyn Part>>) -> Self {
        world.catalog = catalog(&parts);
        world.input_checks = parts.iter().flat_map(|p| p.input_checks()).collect();
        let snapshot = Snapshot::of(&world);
        let mut host = Self {
            world,
            parts,
            logged: Vec::new(),
            streams: Vec::new(),
            snapshot,
            problems: BTreeMap::new(),
            deferred: false,
            queued: Vec::new(),
            next: BTreeMap::new(),
            tickets: 0,
            performing: BTreeMap::new(),
            answered: Vec::new(),
            from_due: 0,
            notices: false,
            told_problems: None,
            rows_out: BTreeSet::new(),
            rows_asked: BTreeSet::new(),
            record_changes: crate::objects::Changes::default(),
            parked: Vec::new(),
            followed_parked: Vec::new(),
            raise_all: true,
            raise: BTreeSet::new(),
            raise_projects: BTreeSet::new(),
            gained: BTreeSet::new(),
        };
        host.notices = host.parts.iter().any(|p| p.delivers_notices());
        host.put_addresses();
        host
    }

    /// Holds each part's work until [`Host::flush`] hands it out, instead of
    /// running it in place: the daemon's way, which runs it away from the loop.
    pub fn defer(mut self) -> Self {
        self.deferred = true;
        self
    }

    /// Gives each part the [`Wake`] that `make` builds for its id, for its
    /// services to call when something they follow has news.
    pub fn wake_with(&mut self, mut make: impl FnMut(&'static str) -> Wake) {
        for part in &mut self.parts {
            let wake = make(part.id());
            part.wake_with(wake);
        }
    }

    /// Puts in the world what the parts give that no event carries: the web
    /// addresses for each project and area, the first part to give one winning;
    /// the program that reads each live agent's session; and each live agent's
    /// latest reading, the first part to give one winning; and the latest
    /// reading of each machine's free disk space, the first part to give one
    /// winning. A live agent's reading is not logged; the last one of an agent
    /// that ends is, as [`Event::AgentUsed`], built in [`Host::run`] from what
    /// this put in the world.
    fn put_addresses(&mut self) {
        let mut all: BTreeMap<crate::ids::ProjectId, crate::model::Addresses> = BTreeMap::new();
        let mut clones = BTreeMap::new();
        let mut programs = BTreeMap::new();
        let mut readings = BTreeMap::new();
        let mut disks = BTreeMap::new();
        let mut accounts = BTreeMap::new();
        let mut sign_ins = BTreeMap::new();
        let mut confirmed = BTreeMap::new();
        for part in &self.parts {
            for (account, program) in part.account_programs(&self.world) {
                accounts.entry(account).or_insert(program);
            }
            for (account, program) in part.sign_in_programs(&self.world) {
                sign_ins.entry(account).or_insert(program);
            }
            for (window, at) in part.usage_confirmed() {
                confirmed.entry(window).or_insert(at);
            }
            for (id, given) in part.addresses(&self.world) {
                let a = all.entry(id).or_default();
                a.issues = a.issues.take().or(given.issues);
                a.code = a.code.take().or(given.code);
                a.issue = a.issue.take().or(given.issue);
                a.pull = a.pull.take().or(given.pull);
            }
            for (id, address) in part.clone_addresses(&self.world) {
                clones.entry(id).or_insert(address);
            }
            for (agent, program) in part.usage_programs(&self.world) {
                programs.entry(agent).or_insert(program);
            }
            for (agent, reading) in part.readings() {
                readings.entry(agent).or_insert(reading);
            }
            for (machine, reading) in part.disk_free() {
                disks.entry(machine).or_insert(reading);
            }
        }
        // Only the machines whose disk is read now: one the configuration no
        // longer uses is no longer shown or held.
        let machines = self.world.disk_machines();
        disks.retain(|m, _| machines.contains(m));
        self.world.addresses = all;
        self.world.clone_addresses = clones;
        self.world.usage_programs = programs;
        self.world.readings = readings;
        self.world.disk_free = disks;
        self.world.account_programs = accounts;
        self.world.sign_in_programs = sign_ins;
        self.world.usage_confirmed = confirmed;
    }

    /// Sets the world's clock to `now_ms`, with the first time zone a part
    /// gives, for what `status` shows ([`World::clock`]). Each batch sets it,
    /// and the daemon sets it before it answers a request, so a `status`
    /// after a quiet stretch reads the time it is asked at.
    pub fn set_clock(&mut self, now_ms: u64) {
        let offset_s = self
            .parts
            .iter()
            .find_map(|p| p.utc_offset_s(now_ms))
            .unwrap_or(0);
        self.world.clock = crate::usage::Clock { now_ms, offset_s };
    }

    /// The loop's state.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The world, for a command that changes what it keeps in memory alone,
    /// as a lease's renewal does.
    pub(crate) fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// Moves the world's clock on to `now_ms`, never back.
    pub(crate) fn at_least(&mut self, now_ms: u64) {
        self.world.clock.now_ms = self.world.clock.now_ms.max(now_ms);
    }

    /// Renews the lease of each of `steps` that `machine` runs
    /// ([`World::renew_steps`]), in memory: it logs no event and writes no
    /// row.
    pub fn renew_steps(
        &mut self,
        now_ms: u64,
        machine: &crate::ids::MachineId,
        steps: &[crate::model::StepRef],
    ) -> Result<String, String> {
        self.world.renew_steps(now_ms, machine, steps)
    }

    /// Whether events on `issue` wait for its rows to be read
    /// ([`Host::rows_read`]): a step written now would not see them.
    pub(crate) fn waits_for_rows(&self, issue: &crate::ids::IssueId) -> bool {
        self.wanted_rows().contains(issue)
    }

    /// Why `command` from `by` waits for its issue's rows, which the daemon
    /// then reads: a step write, or a person's or outside client's note, on
    /// an issue whose events wait for them, or a note on a done issue loaded
    /// without its notes, whose rows it asks for now so the note is checked
    /// against the ones its store keeps. None when it goes ahead.
    pub fn rows_wait(
        &mut self,
        by: Option<&crate::ids::AgentId>,
        command: &crate::command::Command,
    ) -> Option<String> {
        use crate::command::Command;
        let issue = match command {
            Command::Note { issue, .. } if by.is_none() => {
                if self.rows_out.contains(issue) {
                    self.rows_asked.insert(issue.clone());
                }
                issue
            }
            Command::StartStep { issue, .. }
            | Command::ChangeStep { issue, .. }
            | Command::EndStep { issue, .. }
            | Command::ImportSteps { issue, .. } => issue,
            _ => return None,
        };
        self.waits_for_rows(issue).then(|| {
            format!(
                "{issue}'s events wait for its rows to be read from the store: send this again \
                 in a moment"
            )
        })
    }

    /// Holds a record or a text written, with the body or text the world
    /// keeps without, for the next batch to put ([`Host::take_batch`]).
    pub(crate) fn record_put(&mut self, key: crate::ObjectKey, object: crate::Object) {
        self.record_changes.removed.remove(&key);
        self.record_changes.put.insert(key, object);
    }

    /// Holds a record removed, for the next batch to remove.
    pub(crate) fn record_removed(&mut self, key: crate::ObjectKey) {
        self.record_changes.put.remove(&key);
        self.record_changes.removed.insert(key);
    }

    /// Gives a whole lease from `now_ms` to each open step this daemon has
    /// loaded or come to decide for since it last did ([`World::raise_leases`]):
    /// before it ends any step as lost, and before it checks a step command,
    /// so a start never passes a step its old holder kept renewing.
    pub(crate) fn raise_leases(&mut self, now_ms: u64) {
        if self.raise_all {
            self.raise_all = false;
            self.raise.clear();
            self.raise_projects.clear();
            self.world.raise_leases(now_ms, None);
            self.world.raise_client_leases(now_ms, None);
            return;
        }
        if !self.raise.is_empty() {
            let issues = std::mem::take(&mut self.raise);
            self.world.raise_leases(now_ms, Some(&issues));
        }
        if !self.raise_projects.is_empty() {
            let projects = std::mem::take(&mut self.raise_projects);
            self.world.raise_client_leases(now_ms, Some(&projects));
        }
    }

    /// Ends each client lease whose term passed by `now_ms`
    /// ([`World::lapsed_leases`]), after giving a whole term to each held
    /// lease this daemon has just loaded or come to keep.
    pub(crate) fn lapse_leases(&mut self, now_ms: u64) -> Result<(), String> {
        self.raise_leases(now_ms);
        let lapsed = self.world.lapsed_leases(now_ms);
        if lapsed.is_empty() {
            return Ok(());
        }
        self.run(now_ms, lapsed.into_iter().rev().map(Step::Event).collect())
    }

    /// Ends as lost each step whose lease passed by `now_ms`
    /// ([`World::lapsed_steps`]), after giving a whole lease to each open
    /// step this daemon has just loaded or come to decide for. A loss on an
    /// issue whose events wait for its rows waits with them: it is made
    /// again once they are read, if the step is still open.
    fn lapse_steps(&mut self, now_ms: u64) -> Result<(), String> {
        self.raise_leases(now_ms);
        let lapsed: Vec<Event> = self
            .world
            .lapsed_steps(now_ms)
            .into_iter()
            .filter(|e| !self.parks(e))
            .collect();
        if lapsed.is_empty() {
            return Ok(());
        }
        self.run(now_ms, lapsed.into_iter().rev().map(Step::Event).collect())
    }

    /// What is wrong now, by where it came from: a part whose last poll failed,
    /// or an effect that no part carried out.
    pub fn problems(&self) -> &BTreeMap<String, String> {
        &self.problems
    }

    /// Sets this machine's name as other machines reach it over SSH
    /// ([`World::daemon_host`]); an empty name is none.
    pub fn set_daemon_host(&mut self, host: Option<String>) {
        self.world.daemon_host = host.filter(|h| !h.is_empty());
    }

    /// Sets the claims this daemon holds in a store it shares
    /// ([`World::claims`]); `None` for a lone daemon. The rows of each stream
    /// it now writes and did not before go whole in the next batch. The open
    /// steps of each issue it now decides for and did not before get a whole
    /// lease at the next lease check, and it drops the leases of the issues it
    /// no longer decides for: their holder keeps them.
    pub fn set_claims(&mut self, claims: Option<crate::Claims>) {
        if let Some(now) = &claims {
            let before = self.world.claims.clone();
            let decided = |i: &crate::ids::IssueId| {
                let on = crate::Stream::Issue(i.clone());
                now.decides(&on) && before.as_ref().is_none_or(|b| !b.decides(&on))
            };
            self.raise
                .extend(now.issues.iter().filter(|i| decided(i)).cloned());
            let gained =
                |s: &crate::Stream| now.writes(s) && before.as_ref().is_some_and(|b| !b.writes(s));
            self.gained.extend(
                now.issues
                    .iter()
                    .map(|i| crate::Stream::Issue(i.clone()))
                    .chain(
                        now.projects
                            .iter()
                            .map(|p| crate::Stream::Project(p.clone())),
                    )
                    .chain(std::iter::once(crate::Stream::Global))
                    .filter(|s| gained(s)),
            );
        }
        // A done issue's open steps go with the claim on its project.
        let open: BTreeSet<crate::ids::IssueId> = self
            .world
            .steps
            .values()
            .filter(|s| s.is_open() && s.until_ms.is_some())
            .map(|s| s.issue.clone())
            .collect();
        let kept_before: BTreeSet<crate::ids::IssueId> = open
            .iter()
            .filter(|i| self.world.keeps_steps(i))
            .cloned()
            .collect();
        // So do the held leases of each project it now keeps the leases of.
        let held: BTreeSet<crate::ids::ProjectId> = self
            .world
            .client_leases
            .values()
            .filter(|l| l.holder.is_some())
            .map(|l| l.project.clone())
            .collect();
        let leases_before: BTreeSet<crate::ids::ProjectId> = held
            .iter()
            .filter(|p| self.world.keeps_leases(p))
            .cloned()
            .collect();
        self.world.claims = claims;
        let world = &self.world;
        self.raise.extend(
            open.into_iter()
                .filter(|i| !kept_before.contains(i) && world.keeps_steps(i)),
        );
        self.raise_projects.extend(
            held.into_iter()
                .filter(|p| !leases_before.contains(p) && world.keeps_leases(p)),
        );
        self.world.drop_undecided_leases();
        self.world.drop_unkept_lease_terms();
    }

    /// Applies `event`, which another daemon committed at `at_ms`, without
    /// logging it. Of what it leads to, this daemon carries out what it acts
    /// on ([`World::acts_on`]), as about an issue it holds when the event was
    /// its project's claimant's, as a tracker's sync is; the daemon that
    /// committed it carried out the rest. The rows it changes that this
    /// daemon writes go in the next batch. One that reopens a done issue
    /// loaded without its rows, or follows such an event on its stream, waits
    /// for them as this daemon's own would ([`Host::rows_read`]). The error
    /// stops the daemon: an event could not be logged.
    pub fn follow(&mut self, at_ms: u64, event: &Event) -> Result<(), String> {
        if self.parks(event) {
            self.followed_parked.push((at_ms, event.clone()));
            return Ok(());
        }
        self.run(at_ms, vec![Step::Followed(at_ms, event.clone())])
    }

    /// Gives each part the kept answers a store gave back ([`Part::kept`]).
    pub fn seed(&mut self, facts: &[crate::Fact]) {
        for part in &mut self.parts {
            part.seed(facts);
        }
    }

    /// Sets the gigabytes that must stay free on each machine's disk
    /// ([`World::disk_limits`]), from the machine file; a machine left out has
    /// no limit.
    pub fn set_disk_limits(&mut self, limits: BTreeMap<crate::ids::MachineId, u64>) {
        self.world.disk_limits = limits;
    }

    /// Sets what is wrong under `key`, or clears it with `None`: for what the
    /// daemon finds outside the parts, as a configuration file it refused.
    pub fn set_problem(&mut self, key: &str, problem: Option<String>) {
        match problem {
            Some(what) => self.problems.insert(key.to_string(), what),
            None => self.problems.remove(key),
        };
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
                Err(match command {
                    crate::Command::Repo { .. } => {
                        "no part in this build answers repo: it holds repositories through the \
                         mirror part"
                            .to_string()
                    }
                    _ => format!(
                        "no part in this build answers {}: it reads code and CI through the \
                         code-host part",
                        command.name()
                    ),
                })
            })
    }

    /// Marks each done issue in the world as loaded without its plan, rounds,
    /// notes, decisions and ended agents, which its store keeps: an event that
    /// reopens one is set aside until [`Host::rows_read`] puts them back, so
    /// the issue is worked again with its earlier notes.
    pub fn rows_left_in_store(&mut self) {
        self.rows_out = self
            .world
            .issues
            .values()
            .filter(|i| i.stage == crate::model::Stage::Done)
            .map(|i| i.id.clone())
            .collect();
    }

    /// The issues whose rows must be read from the store before the events
    /// set aside for them apply.
    pub fn wanted_rows(&self) -> BTreeSet<crate::ids::IssueId> {
        self.parked
            .iter()
            .chain(self.followed_parked.iter().map(|(_, e)| e))
            .filter_map(|e| self.issue_of(e))
            .chain(self.rows_asked.iter().cloned())
            .collect()
    }

    /// Puts `rows`, the issue's objects as its store keeps them, back into
    /// the world, then applies the events set aside for it and carries out
    /// what they lead to. Without rows (no store, or a read that failed) they
    /// apply as they are.
    pub fn rows_read(
        &mut self,
        now_ms: u64,
        issue: &crate::ids::IssueId,
        rows: Option<crate::Loaded>,
    ) -> Result<(), String> {
        if let Some(rows) = rows {
            self.snapshot.with_held_out(issue, rows.clone());
            self.world.with_held_out(issue, rows);
        }
        self.rows_out.remove(issue);
        self.rows_asked.remove(issue);
        let followed = std::mem::take(&mut self.followed_parked);
        let (mine, rest): (Vec<_>, Vec<_>) = followed
            .into_iter()
            .partition(|(_, e)| self.issue_of(e).as_ref() == Some(issue));
        self.followed_parked = rest;
        let followed: Vec<Step> = mine
            .into_iter()
            .map(|(at_ms, e)| Step::Followed(at_ms, e))
            .collect();
        let parked = std::mem::take(&mut self.parked);
        let (mine, rest): (Vec<Event>, Vec<Event>) = parked
            .into_iter()
            .partition(|e| self.issue_of(e).as_ref() == Some(issue));
        self.parked = rest;
        // The other daemons' events first, as they were committed before.
        let steps = followed
            .into_iter()
            .chain(mine.into_iter().map(Step::Event));
        self.run(now_ms, steps.rev().collect())?;
        self.investigations(now_ms, false)
    }

    /// The issue whose stream `event` is on, if any.
    fn issue_of(&self, event: &Event) -> Option<crate::ids::IssueId> {
        // A sync goes on its project's stream, which its claimant writes, but
        // it is about its issue.
        if let Event::IssueSynced { issue, .. } = event {
            return Some(issue.clone());
        }
        match self.world.stream(event) {
            crate::Stream::Issue(id) => Some(id),
            _ => None,
        }
    }

    /// Whether `event` waits for its issue's rows: it reopens a done issue
    /// loaded without them, or follows such an event on its stream.
    fn parks(&self, event: &Event) -> bool {
        let Some(id) = self.issue_of(event) else {
            return false;
        };
        if self
            .parked
            .iter()
            .chain(self.followed_parked.iter().map(|(_, e)| e))
            .any(|p| self.issue_of(p).as_ref() == Some(&id))
        {
            return true;
        }
        self.rows_out.contains(&id)
            && matches!(event, Event::IssueSynced { closed: false, .. })
            && self
                .world
                .issues
                .get(&id)
                .is_some_and(|i| i.stage == crate::model::Stage::Done && !i.closed_by_loop)
    }

    /// Logs and applies `event`, then carries out everything it leads to, and
    /// ends the investigations that it ended (`World::investigation_events`).
    pub fn handle(&mut self, now_ms: u64, event: Event) -> Result<(), String> {
        self.at_least(now_ms);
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
        let (part, outcome) = self.offer(effect, now_ms);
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
            Outcome::NotMine => Ok(Performed::Now(Err(no_part(effect)))),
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
                // Work that was lost never did what the command waits on, so
                // a command it ends is answered with why, whatever its part
                // makes of the note.
                let lost = note
                    .downcast_ref::<crate::work::Lost>()
                    .map(|l| l.0.clone());
                let ticket = origin.ticket;
                let outcome = p.settled(note, &self.world, now_ms);
                self.take(&mut stack, part, origin, outcome);
                if let (Some(why), Some(ticket)) = (lost, ticket) {
                    for (t, result) in &mut self.answered {
                        if *t == ticket {
                            *result = Err(why.clone());
                        }
                    }
                }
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
    /// one for each group short of work. It also ends each rule's trial whose
    /// issues have all merged (`World::trial_events`), so a trial ends in the
    /// batch of its last merge, and each account's usage limit whose time to
    /// open has come (`World::limit_events`), so the starts that waited on it
    /// go in the same batch.
    fn investigations(&mut self, now_ms: u64, start: bool) -> Result<(), String> {
        // Investigations and rule trials are the global stream's: its holder
        // alone decides.
        if !self.world.decides(&crate::Stream::Global) {
            return Ok(());
        }
        let mut due = self.world.investigation_events(now_ms, start);
        // Experiments' assignments, and rule trials' ends with their outcome
        // decisions.
        due.extend(self.world.experiment_events());
        due.extend(self.world.limit_events(now_ms));
        if !due.is_empty() {
            self.run(now_ms, due.into_iter().rev().map(Step::Event).collect())?;
        }
        // A usage limit may have opened in this batch. Choose the recovery
        // attempt against the resulting world, so it does not wait for more input.
        let probes = self.world.outage_events(now_ms);
        self.run(now_ms, probes.into_iter().rev().map(Step::Event).collect())
    }

    /// Starts an investigation for each group short of work, then the agents
    /// issues and investigations need and do not have (`World::missing`).
    pub fn recover(&mut self, now_ms: u64) -> Result<(), String> {
        self.investigations(now_ms, true)?;
        let missing = self.world.missing();
        self.problems.retain(|k, _| !k.starts_with(GAVE_UP));
        // A failed switch back or worktree removal is listed while the loop
        // still asks for it: one no longer owed, as a removal whose project or
        // machine has left the configuration, says nothing more.
        let asked: BTreeSet<String> = missing
            .start
            .iter()
            .filter(|e| matches!(e, Effect::SwitchBack { .. } | Effect::RemoveWorktree { .. }))
            .map(Effect::describe)
            .collect();
        self.problems
            .retain(|k, _| !crate::effect::of_folder_work(k) || asked.contains(k));
        for line in missing.given_up {
            self.problems.insert(
                format!("{GAVE_UP}{line}"),
                "a person has to look at it".into(),
            );
        }
        // A project's own file that was not applied, until one is.
        self.problems
            .retain(|k, _| !crate::files::of_a_project_file(k));
        self.problems.extend(self.world.project_file_problems());
        // A machine whose disk is below its limit, until it is back above it.
        self.problems.retain(|k, _| !crate::disk::of_disk(k));
        self.problems.extend(self.world.disk_problems(now_ms));
        self.problems.retain(|k, _| !crate::outage::of_outage(k));
        self.problems.extend(self.world.outage_problems());
        self.run(
            now_ms,
            missing.start.into_iter().rev().map(Step::Effect).collect(),
        )?;
        // Asked each round until the agent is heard to have ended: its end is
        // the new holder's to write.
        let stops = self.world.let_go();
        self.run(now_ms, stops.into_iter().rev().map(Step::LetGo).collect())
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
                // An end that waits for its issue's rows takes its agent's
                // reading with it: the world has dropped the reading by the
                // time the rows are read, and the reading is logged first.
                Step::Event(e) if self.parks(&e) => {
                    self.parked.extend(crate::used::at_end(&self.world, &e));
                    self.parked.push(e);
                }
                // Another daemon holds its stream, and writes it from what its
                // own parts report: this daemon hears it from that one.
                Step::Event(e) if !self.world.writes(&self.world.stream(&e)) => {}
                Step::Effect(effect)
                    if !self.world.acts_on(&effect) || self.world.waits_for_outage(&effect) => {}
                Step::Followed(at_ms, e) => {
                    let effects = self.world.apply_at(at_ms, &e);
                    stack.extend(effects.into_iter().rev().map(Step::Effect));
                }
                Step::Event(e) => {
                    // The reading of an agent that ends is logged first, so
                    // it is applied before anything reacts to the end. It sets
                    // the agent's `used`, so the end finds none to build.
                    if let Some(used) = crate::used::at_end(&self.world, &e) {
                        stack.push(Step::Event(e));
                        stack.push(Step::Event(used));
                        continue;
                    }
                    self.logged.push((now_ms, e.clone()));
                    let before = self.stages();
                    let effects = self.world.apply_at(now_ms, &e);
                    self.streams.push(self.world.stream(&e));
                    let notices = self.notices_of(&e, before);
                    stack.extend(effects.into_iter().rev().map(Step::Effect));
                    // Told first, so notices go out in the order of the events.
                    stack.extend(
                        notices
                            .into_iter()
                            .rev()
                            .map(|notice| Step::Effect(Effect::Notify { notice })),
                    );
                }
                Step::Effect(effect) => {
                    let (part, mut outcome) = self.offer(&effect, now_ms);
                    // An agent's start is filled with its brief, base and issue
                    // text before it is applied, and its manifest is read once
                    // it is.
                    let reads = self.stamp_start(&effect, &mut outcome, now_ms);
                    stack.extend(reads.into_iter().rev().map(Step::Effect));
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
                Step::LetGo(effect) => match self.offer(&effect, now_ms) {
                    (_, Outcome::NotMine | Outcome::Failed(_)) => {}
                    (part, outcome) => {
                        let origin = Origin {
                            effect: Some(effect.describe()),
                            ticket: None,
                        };
                        self.take(&mut stack, part, origin, outcome);
                    }
                },
                Step::Settle(job) => {
                    let Finished { part, origin, note } = job.run();
                    if let Some(p) = self.parts.iter_mut().find(|p| p.id() == part) {
                        let outcome = p.settled(note, &self.world, now_ms);
                        self.take(&mut stack, part, origin, outcome);
                    }
                }
            }
        }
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

    /// Each issue's stage before an event is applied, when notices are worked
    /// out and a project sends them; none otherwise.
    fn stages(&self) -> Option<BTreeMap<crate::ids::IssueId, Before>> {
        (self.notices && self.world.notifies()).then(|| {
            self.world
                .issues
                .iter()
                .map(|(id, i)| (id.clone(), (i.stage, self.to_merge(i))))
                .collect()
        })
    }

    /// The pull request a person is to merge next for `issue`, by repository
    /// and number ([`World::person_to_merge`]).
    fn to_merge(&self, issue: &crate::model::Issue) -> Option<(crate::ids::ProjectId, String)> {
        self.world
            .person_to_merge(issue)
            .map(|(repo, number, _)| (repo, number))
    }

    /// The notices an event just applied gives: one for each issue whose stage
    /// it changed, from `before` ([`Host::stages`]), so an issue it first
    /// brought in gives none; and one for a decision recorded with `choose`.
    fn notices_of(
        &self,
        event: &Event,
        before: Option<BTreeMap<crate::ids::IssueId, Before>>,
    ) -> Vec<Notice> {
        if !self.notices {
            return Vec::new();
        }
        let title = |id: &crate::ids::IssueId| {
            self.world
                .issues
                .get(id)
                .map(|i| i.title.clone())
                .unwrap_or_default()
        };
        let mut out: Vec<Notice> = Vec::new();
        for (id, (from, merge_before)) in before.into_iter().flatten() {
            let Some(issue) = self.world.issues.get(&id) else {
                continue;
            };
            if issue.stage != from {
                out.push(Notice::Stage {
                    issue: id.clone(),
                    title: issue.title.clone(),
                    from,
                    to: issue.stage,
                });
            }
            // An issue that starts waiting on a person to merge a pull request,
            // or, after one merged, on the next.
            if let Some((repo, number)) = self.to_merge(issue)
                && merge_before.as_ref() != Some(&(repo.clone(), number.clone()))
            {
                out.push(Notice::ToMerge {
                    issue: id,
                    title: issue.title.clone(),
                    repo,
                    number,
                });
            }
        }
        if let Event::DecisionMade { decision } = event
            && decision.kind == crate::model::DecisionKind::Choice
        {
            out.push(Notice::Decision {
                issue: decision.issue.clone(),
                title: title(&decision.issue),
                question: decision.question.clone(),
                took: decision
                    .options
                    .get(decision.chosen)
                    .cloned()
                    .unwrap_or_default(),
            });
        }
        out
    }

    /// Gives a notice of each problem line that appeared since the last batch:
    /// its key is new, or came back after it was cleared. A line that stays, or
    /// only changes its text, gives none, and neither does the problem of a
    /// part that delivers notices. The first batch only takes note of the
    /// lines there are, so a restart tells nothing again.
    fn tell_problems(&mut self, now_ms: u64) -> Result<(), String> {
        if !self.notices {
            return Ok(());
        }
        let own: BTreeSet<&str> = self
            .parts
            .iter()
            .filter(|p| p.delivers_notices())
            .map(|p| p.id())
            .collect();
        let listed: BTreeSet<String> = self
            .problems
            .keys()
            .filter(|k| !own.contains(k.as_str()))
            .cloned()
            .collect();
        let Some(told) = self.told_problems.replace(listed.clone()) else {
            return Ok(());
        };
        let mut steps: Vec<Step> = listed
            .difference(&told)
            .map(|key| {
                Step::Effect(Effect::Notify {
                    notice: Notice::problem(key, &self.problems[key]),
                })
            })
            .collect();
        steps.reverse();
        self.run(now_ms, steps)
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
        self.set_clock(now_ms);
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
        self.lapse_steps(now_ms)?;
        self.lapse_leases(now_ms)?;
        self.recover(now_ms)?;
        self.report_blocked();
        self.report_parts();
        self.tell_problems(now_ms)?;
        Ok(n + self.from_due - before)
    }

    /// Ends a batch: asks each part what is due and starts the agents issues are
    /// missing ([`Host::advance`]), and hands out what the batch applied, the
    /// work it decided on, and the time something is next due. The error stops
    /// the daemon: the parts kept asking for more.
    pub fn flush(&mut self, now_ms: u64) -> Result<Flushed, String> {
        self.advance(now_ms)?;
        let batch = self.take_batch();
        let next_ms = self
            .next
            .values()
            .copied()
            .chain(self.world.investigation_due_ms(now_ms))
            .chain(self.world.limit_due_ms(now_ms))
            .chain(self.world.outage_due_ms(now_ms))
            .chain(self.world.step_due_ms(now_ms))
            .chain(self.world.lease_due_ms(now_ms))
            .min();
        Ok(Flushed {
            batch,
            jobs: std::mem::take(&mut self.queued),
            next_ms,
        })
    }

    /// What was applied since the last batch was taken: its events, and the
    /// objects they changed, found by comparing the world with the copy the
    /// last batch left ([`Snapshot::diff`]). [`Host::flush`] takes it; a host
    /// that does not defer, as in a one-shot run, takes it itself.
    ///
    /// A daemon that shares its store keeps only the rows of the streams it
    /// writes ([`World::writes`]), and the whole of each stream it gained;
    /// the holder of each other row writes it once it has applied the event.
    pub fn take_batch(&mut self) -> Batch {
        let mut changes = self.snapshot.diff(&self.world);
        let records = std::mem::take(&mut self.record_changes);
        changes.put.extend(records.put);
        changes.removed.extend(records.removed);
        let mut owners = BTreeSet::new();
        if self.world.claims.is_some() {
            let w = &self.world;
            // A text kept by its content has one possible content, so no claim
            // covers it: every daemon that writes it writes the same row.
            changes
                .put
                .retain(|k, o| claim_free(k) || w.writes(&w.owner(k, Some(o))));
            changes.removed.retain(|k| w.writes(&w.owner(k, None)));
            let gained = std::mem::take(&mut self.gained);
            if !gained.is_empty() {
                for (k, o) in w.objects().objects {
                    if !claim_free(&k) && gained.contains(&w.owner(&k, Some(&o))) {
                        changes.put.entry(k).or_insert(o);
                    }
                }
            }
            owners.extend(
                changes
                    .put
                    .iter()
                    .filter(|(k, _)| !claim_free(k))
                    .map(|(k, o)| w.owner(k, Some(o))),
            );
            owners.extend(changes.removed.iter().map(|k| w.owner(k, None)));
        }
        // Only a store shared with other daemons keeps them: a lone daemon
        // starts from its own parts' answers again.
        let facts = if self.world.claims.is_some() {
            self.parts.iter_mut().flat_map(|p| p.kept()).collect()
        } else {
            Vec::new()
        };
        Batch {
            events: std::mem::take(&mut self.logged),
            streams: std::mem::take(&mut self.streams),
            changes,
            owners,
            facts,
            applied: BTreeMap::new(),
        }
    }

    /// The events applied since the last batch was taken, each with its time:
    /// for tests, whose host never hands one out.
    pub fn logged(&self) -> &[(u64, Event)] {
        &self.logged
    }

    /// Starts again from `world`, as the store gave it back after a commit
    /// failed: the batches decided since were not kept, so what they applied
    /// is dropped. What no event carries (the catalog, the runtimes' input box
    /// checks, the addresses, the readings, the daemon's folders and host
    /// name) stays as it was. Returns
    /// the work decided on since the last flush, which must not run: the
    /// daemon tells each part its work was lost, so a part that holds
    /// something in flight hears back.
    pub fn reload(&mut self, mut world: World) -> Vec<Job> {
        let now = &self.world;
        world.catalog = now.catalog.clone();
        world.input_checks = now.input_checks.clone();
        world.addresses = now.addresses.clone();
        world.readers = now.readers.clone();
        world.worktrees = now.worktrees.clone();
        world.daemon_host = now.daemon_host.clone();
        world.readings = now.readings.clone();
        world.usage_programs = now.usage_programs.clone();
        world.account_programs = now.account_programs.clone();
        world.sign_in_programs = now.sign_in_programs.clone();
        world.usage_confirmed = now.usage_confirmed.clone();
        world.clock = now.clock;
        world.claims = now.claims.clone();
        world.drop_undecided_leases();
        world.drop_unkept_lease_terms();
        self.raise_all = true;
        self.snapshot = Snapshot::of(&world);
        self.world = world;
        self.logged.clear();
        self.streams.clear();
        // What was set aside rests on what was not kept; a sync brings it again.
        self.parked.clear();
        self.followed_parked.clear();
        self.rows_out.clear();
        self.rows_asked.clear();
        self.record_changes = crate::objects::Changes::default();
        std::mem::take(&mut self.queued)
    }

    /// Lists what each part says is wrong for it now, under its id.
    fn report_parts(&mut self) {
        for part in &self.parts {
            let id = part.id();
            match part.problem() {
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

    /// Carries out `effects` and what they lead to, in order. The host's own
    /// effects (a step's manifest read) run here; a part's I/O waits for the
    /// batch like any other.
    pub(crate) fn run_effects(&mut self, now_ms: u64, effects: Vec<Effect>) -> Result<(), String> {
        if effects.is_empty() {
            return Ok(());
        }
        self.run(
            now_ms,
            effects.into_iter().rev().map(Step::Effect).collect(),
        )
    }

    fn offer(&mut self, effect: &Effect, now_ms: u64) -> (&'static str, Outcome) {
        // The host keeps texts a part read, by their keys, itself.
        if let Effect::KeepTexts { project, texts } = effect {
            for (key, text) in &texts.0 {
                self.put_text(project, key.clone(), text.clone(), now_ms);
            }
            return ("host", Outcome::done());
        }
        for part in &mut self.parts {
            match part.carry_out(effect, &self.world, now_ms) {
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

/// Offers `effect` to `part` alone, as the host does, and runs any work it
/// asks for here to its end and settles it: what a part's own tests check,
/// with no host. A `Later` comes back as `Done`, with the events it logged
/// first and then those its work led to, or as `Failed`.
pub fn carry_out_here(part: &mut dyn Part, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
    let outcome = part.carry_out(effect, world, now_ms);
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
