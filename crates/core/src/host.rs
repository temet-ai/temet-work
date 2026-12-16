//! The daemon's loop, without its I/O: it records and applies each event, and offers each effect to
//! the parts, which hand their I/O back as [`Work`]. The daemon commits a batch and starts its work
//! only once the commit returns; [`Host::new`] runs work in place for tests, the daemon [`Host::defer`]s.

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
#[derive(Clone)]
struct Origin {
    request: Option<RequestedWork>,
    slot: Option<crate::capacity::Slot>,
    checking: Option<Box<Effect>>,
    /// The effect it carries out, by its description, which keys its problem.
    effect: Option<String>,
    /// The command waiting on it.
    ticket: Option<Ticket>,
}

impl Origin {
    /// Of work a part asked for itself, for no effect and no command.
    fn of_due() -> Self {
        Self {
            request: None,
            slot: None,
            checking: None,
            effect: None,
            ticket: None,
        }
    }

    fn is_due(&self) -> bool {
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

/// A schedule's wait for milestones to empty.
struct Gated {
    /// When it began. A read of the tracker that began earlier does not end it.
    since_ms: u64,
    /// When the read it was last judged on began, none without a read; unset to judge it again.
    judged: Option<Option<u64>>,
}

/// How the time a waiting schedule asks for a read of its tracker is keyed.
const GATE: &str = "schedule gate";

/// Where this machine's file is listed as differing from one listed before it.
const LISTING_PROBLEM: &str = "machine file";

/// How problems from giving up on an issue's agents are keyed.
const GAVE_UP: &str = "gave up: ";

/// How problems from an agent stopped at a prompt are keyed.
const BLOCKED: &str = "blocked: ";

/// How problems from an agent whose turn ended in an error are keyed.
const ERRORED: &str = "errored: ";

/// The most events and effects one call handles before it stops, so a loop
/// between parts cannot hang the daemon.
pub const MAX_STEPS: usize = 10_000;

type RequestedWork = (crate::ids::IssueId, u64, String);

impl Step {
    fn effect(effect: Effect) -> Self {
        Self::Carry(effect, None)
    }
}

enum Step {
    Event(Event),
    /// A condition told as a kept notice: the event it makes depends on the records when
    /// it is reached.
    Tell(crate::notice::Observed),
    /// An event another daemon committed, at its time: applied without being
    /// logged here, and what it leads to carried out where this daemon acts.
    Followed(u64, Event),
    Carry(Effect, Option<RequestedWork>),
    /// A stop for an agent of a claim this daemon lost ([`World::let_go`]):
    /// offered past the claims, and nothing to report when no part holds the
    /// agent.
    LetGo(Effect),
    /// A job to run in place and settle: a host that does not defer.
    Settle(Job),
}

mod observe;

/// The loop with its parts, and the batch it is building.
pub struct Host {
    world: World,
    parts: Vec<Box<dyn Part>>,
    /// The events applied since the last batch was taken, with their times.
    logged: Vec<(u64, Event)>,
    pub(crate) lists: crate::list::Watches,
    /// The stream of each logged event, in the same order.
    streams: Vec<crate::Stream>,
    /// The objects as the last batch left them, to find what the next changed.
    snapshot: Snapshot,
    problems: BTreeMap<String, String>,
    unheld: crate::unheld::Unheld,
    refused_prompts: BTreeMap<String, u64>,
    requested_work: BTreeSet<RequestedWork>,
    move_stops: BTreeMap<crate::ids::AgentId, u64>,
    tracker_reads: BTreeMap<crate::ids::ProjectId, crate::view::TrackerState>,
    /// Whether work waits for [`Host::flush`] instead of running in place.
    deferred: bool,
    /// Work decided on since the last flush.
    queued: Vec<Job>,
    /// When each part asked to be called next.
    next: BTreeMap<&'static str, u64>,
    schedules_changed: bool,
    schedule_deadline: Option<u64>,
    schedule_requests: BTreeSet<crate::capacity::Slot>,
    blocked_schedules: BTreeSet<(crate::ids::ProjectId, String)>,
    /// The runs that wait for milestones to empty.
    gates: BTreeMap<(crate::ids::ProjectId, String), Gated>,
    schedule_zones: crate::schedule::ZoneRequest,
    /// The last ticket given out.
    tickets: u64,
    /// The events each waiting command has led to so far.
    performing: BTreeMap<Ticket, Vec<Event>>,
    creation_reads: BTreeSet<String>,
    workflow_checks: BTreeMap<Ticket, String>,
    /// Waiting commands whose work has come back, with their result.
    answered: Vec<Answer>,
    /// How many events work that a part's `due` asked for has led to.
    from_due: usize,
    /// Whether a part delivers notices ([`Part::delivers_notices`]): only then
    /// does the host work them out.
    notices: bool,
    /// When this host first decided the global stream's work: names its run,
    /// so a replay started in another run with no report is known lost.
    run_ms: Option<u64>,
    /// When it last asked for a trend read ([`Host::trends_wanted`]).
    trends_asked_ms: Option<u64>,
    /// What it has seen of the conditions it tells as kept notices.
    watch: observe::Watch,
    /// The done issues the world was loaded without the rows of, which its
    /// store still keeps ([`Host::rows_left_in_store`]).
    rows_out: BTreeSet<crate::ids::IssueId>,
    /// Those of them a note asked the rows of ([`Host::rows_wait`]), which
    /// are read like a reopened issue's.
    rows_asked: BTreeSet<crate::ids::IssueId>,
    /// Each record, project's top version and text written since the last
    /// batch, with the bodies the world does not keep, and each record removed
    /// since: the next batch puts and removes them in the store.
    record_changes: crate::objects::Changes,
    workflow_owners: BTreeSet<crate::Stream>,
    tidy_watch: Option<crate::tidy::Watch>,
    /// The events that reopen one of those issues, and the events on its
    /// stream after them, set aside in order until [`Host::rows_read`].
    parked: Vec<Event>,
    disk_samples: BTreeMap<crate::ids::MachineId, u64>,
    disk_scope_changed: bool,
    /// Whether what the machines' files list is to be compared with the world again:
    /// this daemon came to write a stream the comparison's events are on.
    relist: bool,
    /// The name this daemon gave `local` since it started ([`Event::LocalNamed`]).
    named: Option<crate::ids::MachineId>,
    /// The same, for events another daemon committed ([`Host::follow`]),
    /// with when each was committed: applied, not carried out, once the rows
    /// are back.
    followed_parked: Vec<(u64, Event)>,
    recover_discussions: bool,
    discussion_slots: BTreeMap<crate::capacity::Slot, Effect>,
    /// Whether to check the loaded parents for pieces completed by another daemon.
    recover_pieces: bool,
    /// Whether to look in the loaded world for issues in progress without flow state.
    recover_flows: bool,
    /// Whether this daemon records [`Event::StageModelsKept`] where its log lacks it.
    keeps_stage_models: bool,
    /// The slots given back by work a part refused, until [`RefusedPlace::waits`] is over.
    refused_places: BTreeMap<crate::capacity::Slot, RefusedPlace>,
    /// How many events applied so far were about more than slots.
    changes: u64,
    /// Whether every open step's lease is to be raised to a whole one at the
    /// next lease check: the world was loaded, and the renewals taken before
    /// were kept in memory alone ([`World::raise_leases`]).
    raise_all: bool,
    /// The issues whose open steps' leases are to be raised at the next lease
    /// check: this daemon came to decide for them, and their last holder kept
    /// its renewals in its memory alone.
    raise: BTreeSet<crate::ids::IssueId>,
    /// The projects whose held client leases are to be given a whole term
    /// at the next lease check ([`World::raise_client_leases`]).
    raise_projects: BTreeSet<crate::ids::ProjectId>,
    /// The streams this daemon gained the claim on since the last batch,
    /// whose rows the next batch writes whole: the daemon that held them
    /// before may have stopped before it wrote its last changes.
    gained: BTreeSet<crate::Stream>,
    /// How many events applied so far can change the view
    /// ([`crate::view::shows`]): the daemon builds the view again only when
    /// this moves ([`Host::shown`]).
    shown: u64,
    /// Whether an event the view shows was applied since the last whole
    /// comparison of the world with its copy ([`Host::take_batch`]).
    wide: bool,
    /// When the world was last compared whole with its copy, on the world's clock.
    whole_at_ms: u64,
    /// The comparisons of the world with its copy since [`Host::take_diffs`].
    diffs: Diffs,
    /// The version and a digest of the body of each record this host set, in
    /// memory only, so a set of the same body at that version makes no event.
    pub(crate) record_bodies: BTreeMap<(crate::ids::ProjectId, String, String), (u64, u64)>,
    /// The summary inputs that could be tried once more when this host started.
    summary_retries: Vec<(crate::ids::IssueId, String)>,
}

/// The longest time, in milliseconds, before work a part refused takes a slot again.
pub const PLACE_AGAIN_MS: u64 = 30_000;

/// When a part refused the work of a slot: the events applied by then, and the time.
#[derive(Clone, Copy, Debug)]
struct RefusedPlace {
    changes: u64,
    at_ms: u64,
}

impl RefusedPlace {
    fn waits(self, changes: u64, now_ms: u64) -> bool {
        self.changes == changes && now_ms < self.at_ms.saturating_add(PLACE_AGAIN_MS)
    }
}

/// The longest time, in milliseconds on the world's clock, between two whole
/// comparisons of the world with its copy.
pub const WHOLE_DIFF_EVERY_MS: u64 = 5_000;

/// How many times the host compared the world with its copy, whole or only
/// what a client's writes change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diffs {
    /// Whole comparisons.
    pub whole: u64,
    /// Comparisons of what a client's lease, record and text writes change.
    pub narrow: u64,
}

/// What the parts offer for the settings that name a service, by
/// setting. The daemon puts it in the world before it replays the log.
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
pub(crate) fn stopped(
    world: &World,
    agent: &Agent,
    place: impl FnOnce() -> String,
) -> Option<(String, String)> {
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
            let next = if crate::quota::Key::of(agent)
                .and_then(|key| world.quotas.get(&key))
                .is_some_and(|q| q.sent)
            {
                "waiting for the account recovery turn".to_string()
            } else if agent.state.on_limit() {
                format!(
                    "the daemon sends continue {} min after it",
                    crate::limit::wait_ms(agent.limits_in_row) / 60_000
                )
            } else {
                "the daemon reminds it and stops it as it does an idle agent".to_string()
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
    pub fn new(mut world: World, mut parts: Vec<Box<dyn Part>>) -> Self {
        let builders = parts.iter().flat_map(|p| p.schedule_builders()).collect();
        let finders: Vec<_> = parts.iter().filter_map(|p| p.schedule_finder()).collect();
        for part in &mut parts {
            part.set_schedule_finders(&finders);
            part.set_schedule_builders(&builders);
        }
        world.catalog = catalog(&parts);
        world.input_checks = parts.iter().flat_map(|p| p.input_checks()).collect();
        world.instruction_rules = parts.iter().flat_map(|p| p.instruction_rules()).collect();
        world.cost_runtimes = parts.iter().flat_map(|p| p.cost_runtimes()).collect();
        world.native_agents = parts.iter().flat_map(|p| p.native_agents()).collect();
        let builders: crate::launch::WarmBuilders =
            parts.iter().flat_map(|p| p.warm_builders()).collect();
        for part in &mut parts {
            part.set_warm_builders(&builders);
        }
        world.fork_runtimes = builders.into_keys().collect();
        world.takes_lessons = parts.iter().any(|p| p.takes_lessons());
        world.takes_replays = parts.iter().any(|p| p.takes_replays());
        world.reads_issue_branches = parts.iter().any(|p| p.reads_issue_branches());
        world.takes_stage_checks = parts.iter().any(|p| p.takes_stage_checks());
        let snapshot = Snapshot::of(&world);
        world.settle_forks();
        let mut host = Self {
            world,
            parts,
            logged: Vec::new(),
            lists: Default::default(),
            streams: Vec::new(),
            snapshot,
            problems: BTreeMap::new(),
            unheld: Default::default(),
            refused_prompts: BTreeMap::new(),
            requested_work: BTreeSet::new(),
            move_stops: BTreeMap::new(),
            tracker_reads: BTreeMap::new(),
            deferred: false,
            queued: Vec::new(),
            next: BTreeMap::new(),
            schedules_changed: true,
            schedule_deadline: None,
            schedule_requests: BTreeSet::new(),
            blocked_schedules: BTreeSet::new(),
            gates: BTreeMap::new(),
            schedule_zones: Default::default(),
            tickets: 0,
            performing: BTreeMap::new(),
            creation_reads: Default::default(),
            workflow_checks: Default::default(),
            answered: Vec::new(),
            from_due: 0,
            notices: false,
            run_ms: None,
            trends_asked_ms: None,
            watch: Default::default(),
            rows_out: BTreeSet::new(),
            rows_asked: BTreeSet::new(),
            workflow_owners: BTreeSet::new(),
            tidy_watch: None,
            record_changes: crate::objects::Changes::default(),
            parked: Vec::new(),
            disk_samples: BTreeMap::new(),
            disk_scope_changed: true,
            relist: true,
            named: None,
            followed_parked: Vec::new(),
            recover_discussions: true,
            discussion_slots: Default::default(),
            recover_pieces: true,
            recover_flows: true,
            keeps_stage_models: false,
            refused_places: BTreeMap::new(),
            changes: 0,
            raise_all: true,
            raise: BTreeSet::new(),
            raise_projects: BTreeSet::new(),
            gained: BTreeSet::new(),
            shown: 0,
            wide: true,
            whole_at_ms: 0,
            diffs: Diffs::default(),
            record_bodies: BTreeMap::new(),
            summary_retries: Vec::new(),
        };
        host.summary_retries = host.world.summary_retries();
        host.world.queue_summary_retries(&host.summary_retries);
        host.notices = host.parts.iter().any(|p| p.delivers_notices());
        host.put_addresses();
        host.restore_summary_problems();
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

    fn put_terminals(&mut self) {
        for part in &mut self.parts {
            for (id, address) in part.terminal_changes() {
                match address {
                    Some(value) => {
                        self.world.terminals.insert(id, value);
                    }
                    None => {
                        self.world.terminals.remove(&id);
                    }
                }
            }
        }
    }

    /// Puts in the world what the parts give that no event carries, the first part to give one
    /// winning: the web addresses of each project and area, each live agent's session reader and
    /// latest reading, and each machine's free disk space. A live agent's reading is not logged.
    fn put_addresses(&mut self) {
        let mut all: BTreeMap<crate::ids::ProjectId, crate::model::Addresses> = BTreeMap::new();
        let mut clones = BTreeMap::new();
        let mut programs = BTreeMap::new();
        let mut readings = BTreeMap::new();
        self.world.branch_holds.clear();
        let mut disks = BTreeMap::new();
        let mut trees = BTreeMap::new();
        let mut sign_ins = BTreeMap::new();
        for part in &self.parts {
            for (account, program) in part.sign_in_programs(&self.world) {
                sign_ins.entry(account).or_insert(program);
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
            for (folder, sample) in part.tree_sizes() {
                if self.world.held_tree(&folder).as_ref() == Some(&sample.tree) {
                    trees.entry(folder).or_insert(sample);
                }
            }
            for (key, hold) in part.branch_holds() {
                self.world.branch_holds.entry(key).or_insert(hold);
            }
            for (machine, reading) in part.disk_free() {
                disks.entry(machine).or_insert(reading);
            }
        }
        let machines = self.world.disk_machines();
        disks.retain(|m, _| machines.contains(m));
        self.put_terminals();
        self.world.addresses = all;
        self.world.clone_addresses = clones;
        self.world.usage_programs = programs;
        self.world.readings = readings;
        self.world.disk_free = disks;
        self.world.tree_sizes = trees;
        self.world.sign_in_programs = sign_ins;
    }

    /// Sets the world's clock to `now_ms`, with the first time zone a part
    /// gives, for what `status` shows ([`World::clock`]).
    pub fn set_clock(&mut self, now_ms: u64) {
        let offset_s = self
            .parts
            .iter()
            .find_map(|p| p.utc_offset_s(now_ms))
            .unwrap_or(0);
        self.world.clock = crate::model::Clock { now_ms, offset_s };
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
    /// then reads. None when it goes ahead.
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

    /// Gives a whole lease from `now_ms` to each open step this daemon has loaded or come to decide
    /// for since it last did ([`World::raise_leases`]). Runs before any step is ended as lost and
    /// before a step command is checked.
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

    /// Does each action set for a time on a milestone that has come by `now_ms`
    /// ([`World::milestone_actions_due`]), once: its event takes the time away.
    pub(crate) fn fire_milestone_actions(&mut self, now_ms: u64) -> Result<(), String> {
        let due = self.world.milestone_actions_due(now_ms);
        if due.is_empty() {
            return Ok(());
        }
        self.run(now_ms, due.into_iter().rev().map(Step::Event).collect())
    }

    /// Ends as lost each step whose lease passed by `now_ms`
    /// ([`World::lapsed_steps`]), after giving a whole lease to each open
    /// step this daemon has just loaded or come to decide for.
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

    /// The running tracker's observations by project.
    pub fn tracker_reads(&self) -> &BTreeMap<crate::ids::ProjectId, crate::view::TrackerState> {
        &self.tracker_reads
    }

    /// The current world with the parts' live problems and tracker readings.
    pub fn view(&self) -> crate::View {
        crate::View::with_tracker_reads(&self.world, &self.problems, &self.tracker_reads)
    }

    /// How many events applied since the host was made can change the view
    /// ([`crate::view::shows`]), whether this daemon logged them or followed
    /// them from another. A client's lease, record or text write leaves it.
    pub fn shown(&self) -> u64 {
        self.shown
    }

    fn changes_schedule_inputs(event: &Event) -> bool {
        matches!(
            event,
            Event::PersonalSchedulesSet { .. } | Event::ProjectFileRead { .. }
        ) || matches!(event, Event::SettingSet { key, .. } | Event::SettingUnset { key, .. }
                if key == crate::flow::FLOW_SETTING)
    }

    /// Counts `event`, about to be applied, toward [`Host::shown`], and makes the
    /// next batch compare the whole world when the view shows it.
    fn note_applied(&mut self, event: &Event) {
        if !matches!(
            event,
            Event::SlotRequested { .. } | Event::SlotGranted { .. } | Event::SlotReleased { .. }
        ) {
            self.changes += 1;
        }
        match event {
            Event::AgentStarted {
                issue: Some(issue),
                agent,
                role: crate::model::Role::Author,
                ..
            } if self.world.reserved_discussion(Some(issue), agent).is_none() => {
                self.unheld.author_started(&self.world, issue);
            }
            Event::ProjectRemoved { project } => self.unheld.forget(project),
            Event::PullRequestReady {
                issue, pull, pulls, ..
            } => {
                self.unheld
                    .before_ready(&self.world, issue, pull.as_ref(), pulls);
            }
            Event::DiscussionFailed {
                issue,
                stage,
                why,
                request,
            } if self.world.issues.get(issue).is_some_and(|i| {
                i.selection.requests == *request && i.selection.start.is_some()
            }) =>
            {
                self.problems
                    .insert(format!("discuss {issue} at {stage}"), why.clone());
            }
            Event::AgentNotStarted { agent, why } => {
                if let Some(a) = self.world.agents.get(agent)
                    && a.discussion.is_some()
                    && let (Some(issue), Some(stage)) = (&a.issue, &a.stage)
                {
                    self.problems
                        .insert(format!("discuss {issue} at {stage}"), why.clone());
                }
            }
            _ => {}
        }
        if let Event::SummarySettled {
            reservation,
            outcome: Some(result),
            said,
            ..
        } = event
            && self.world.summaries.budget.active.as_ref() == Some(reservation)
        {
            let id = &reservation.issue;
            self.set_problem(
                &format!("summary {id}"),
                result
                    .as_ref()
                    .err()
                    .map(|why| crate::summary::problem(id, *why, said.as_deref())),
            );
        }
        self.disk_scope_changed |= matches!(
            event,
            Event::FolderAdded { .. }
                | Event::FolderRemoved { .. }
                | Event::ProjectAdded { .. }
                | Event::ProjectRemoved { .. }
        );
        self.schedules_changed |= matches!(
            event,
            Event::Held
                | Event::Resumed
                | Event::ProjectAdded { .. }
                | Event::ProjectRemoved { .. }
        ) || matches!(event, Event::ScheduleChanged { change, .. }
            if !matches!(**change, crate::schedule::Change::Waits { .. }))
            || Self::changes_schedule_inputs(event);
        let shows = crate::view::shows(event);
        self.shown += u64::from(shows);
        self.wide |= shows;
    }

    /// The comparisons of the world with its copy since the last call, which
    /// start counting again.
    pub fn take_diffs(&mut self) -> Diffs {
        std::mem::take(&mut self.diffs)
    }

    /// Whether nothing waits for the next batch: no event logged, no work queued,
    /// no record written and nothing set aside.
    pub fn settled(&self) -> bool {
        self.logged.is_empty()
            && self.queued.is_empty()
            && self.workflow_owners.is_empty()
            && self.record_changes.is_empty()
            && self.parked.is_empty()
            && self.followed_parked.is_empty()
            && self.gained.is_empty()
    }

    /// Sets this machine's name as other machines reach it over SSH
    /// ([`World::daemon_host`]); an empty name is none.
    pub fn set_daemon_host(&mut self, host: Option<String>) {
        self.world.daemon_host = host.filter(|h| !h.is_empty());
    }

    /// Names this daemon's own machine in the world ([`World::here`]).
    pub fn set_here(&mut self, machine: crate::ids::MachineId) {
        self.world.here = Some(machine);
    }

    /// Sets the `[[agent]]`s the machine file lists ([`World::listed_agents`]).
    pub fn set_listed_agents(&mut self, agents: Vec<crate::machine::ListedAgent>) {
        self.world.listed_agents = agents;
    }

    /// Sets the claims this daemon holds in a store it shares
    /// ([`World::claims`]); `None` for a lone daemon. The rows of each stream
    /// it now writes and did not before go whole in the next batch.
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
                    .chain([
                        crate::Stream::Global,
                        crate::Stream::Origin(now.daemon.clone()),
                    ])
                    .filter(|s| gained(s)),
            );
            self.relist |= self
                .gained
                .iter()
                .any(|s| matches!(s, crate::Stream::Global | crate::Stream::Project(_)));
        }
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
        if self.world.claims != claims {
            self.creation_reads.retain(|id| {
                self.world
                    .writes
                    .get(id)
                    .and_then(|w| w.created_issue())
                    .is_some_and(|i| {
                        claims
                            .as_ref()
                            .is_none_or(|c| c.decides(&crate::Stream::Project(i.project)))
                    })
            });
        }
        self.schedules_changed |= self.world.claims != claims;
        let before = self.world.claims.as_ref();
        self.shown += u64::from(self.world.schedule_plans.keys().any(|p| {
            before.map(|c| c.project_holder(p)) != claims.as_ref().map(|c| c.project_holder(p))
        }));
        if self.world.claims != claims
            && self.world.projects.keys().any(|p| {
                let stream = crate::Stream::Project(p.clone());
                !self.world.decides(&stream)
                    && claims.as_ref().is_none_or(|now| now.decides(&stream))
            })
        {
            self.disk_samples.clear();
            self.disk_scope_changed = true;
        }
        if let Some(c) = &claims {
            self.world
                .gathered
                .retain(|(id, _), _| c.decides(&crate::Stream::Issue(id.clone())));
        }
        let changed = self.world.claims != claims;
        if changed {
            self.watch.again();
        }
        let owner_changed =
            self.world.claims.as_ref().map(|c| &c.daemon) != claims.as_ref().map(|c| &c.daemon);
        self.world.claims = claims;
        if changed
            && let Some(watch) = &self.tidy_watch
            && (owner_changed || self.world.allow_tidy(&watch.project, false).is_err())
        {
            watch.permit.revoke();
        }
        if changed {
            self.recover_discussions = true;
            self.discussion_slots.retain(|_, e| self.world.acts_on(e));
            self.requested_work
                .retain(|(id, _, _)| self.world.decides(&crate::Stream::Issue(id.clone())));
            for part in &mut self.parts {
                part.claims_changed(&self.world);
            }
        }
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
    /// logging it, and carries out what of it this daemon acts on
    /// ([`World::acts_on`]). The error means an event could not be logged.
    pub fn follow(&mut self, at_ms: u64, event: &Event) -> Result<(), String> {
        let mut event = event.clone();
        crate::redact::in_place(&mut event);
        if self.parks(&event) {
            self.check_tidy(&event);
            self.followed_parked.push((at_ms, event));
            return Ok(());
        }
        self.run(at_ms, vec![Step::Followed(at_ms, event)])
    }

    /// Gives each part the kept answers a store gave back ([`Part::kept`]).
    pub fn seed(&mut self, facts: &[crate::Fact]) {
        for part in &mut self.parts {
            part.seed(facts);
        }
    }

    pub fn pending_schedule_zones(&self) -> &crate::schedule::ZoneRequest {
        &self.schedule_zones
    }

    pub fn accept_schedule_zones(
        &mut self,
        request: &crate::schedule::ZoneRequest,
        resolved: crate::schedule::Resolved,
    ) {
        self.world.accept_schedule_zones(request, resolved);
        self.schedules_changed = true;
    }

    /// Sets the gigabytes that must stay free on each machine's disk
    /// ([`World::disk_limits`]), from the machine file; a machine left out has
    /// no limit.
    pub fn set_disk_limits(&mut self, limits: BTreeMap<crate::ids::MachineId, u64>) {
        self.disk_scope_changed |= self.world.disk_limits != limits;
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

    /// Resolves the write's repository alias and installs the mark for its comparison.
    pub fn mirror_guard(&mut self, command: &mut crate::Command) -> bool {
        let crate::Command::Write {
            repo,
            write,
            guard,
            id,
        } = command
        else {
            return true;
        };
        if matches!(write, crate::write::Write::Issue { .. })
            && let Some(resolved) = self.parts.iter().find_map(|p| p.mirror_repo(repo))
        {
            *repo = resolved;
        }
        let Some(object) = crate::version::MirrorObject::edited(write) else {
            return true;
        };
        if let Some((canonical, mark)) = self
            .parts
            .iter()
            .find_map(|part| part.mirror_mark(&self.world, repo, object))
        {
            *repo = canonical;
            self.world.mirror_marks.clear();
            if let Some(mark) = mark {
                self.world
                    .mirror_marks
                    .insert(crate::version::mirror_key(repo, object), mark);
                return true;
            }
        }
        guard.expect.is_none() || guard.force || self.world.writes.contains_key(id)
    }

    /// Whether a cached listing is waiting for its next ordinary build.
    pub fn listing_pending(&self, project: &crate::ids::ProjectId) -> Option<bool> {
        self.lists.pending(project)
    }

    /// Releases listings with no remaining listener.
    pub fn retain_listings(&mut self, heard: impl Fn(&crate::ids::ProjectId) -> bool) {
        self.lists.retain(heard);
    }

    /// Shares the first complete projection with other listeners on this daemon.
    pub fn follow_listing(
        &mut self,
        project: &crate::ids::ProjectId,
        now_ms: u64,
    ) -> Result<crate::Reply, String> {
        if let Some(reply) = self.lists.baseline(project) {
            return Ok(reply);
        }
        self.refresh_listing(project, now_ms)?;
        self.lists
            .baseline(project)
            .ok_or_else(|| format!("no listing for {project}"))
    }

    /// Rebuilds the requested listing from one complete local observation.
    pub fn refresh_listing(
        &mut self,
        project: &crate::ids::ProjectId,
        now_ms: u64,
    ) -> Result<(), String> {
        let result = self
            .listing_source(project, true)
            .and_then(|source| self.lists.prime(project, source, &self.world, now_ms));
        if result.is_err() {
            self.lists.unavailable(project);
        }
        result
    }

    /// Lists with changed inputs still in use by a connection.
    pub fn changed_listings(
        &mut self,
        heard: impl Fn(&crate::ids::ProjectId) -> bool,
    ) -> Vec<crate::ids::ProjectId> {
        self.lists.retain(heard);
        let active: Vec<_> = self.lists.projects().cloned().collect();
        active
            .into_iter()
            .filter(|p| match self.listing_source(p, false) {
                Ok(source) => self.lists.dirty(p, &source),
                Err(_) => {
                    self.lists.unavailable(p);
                    false
                }
            })
            .collect()
    }

    /// Takes the ordered edit and source deltas for the current batch.
    pub fn take_listing_changes(&mut self) -> Vec<crate::list::Frame> {
        self.lists.drain()
    }

    /// The compact tracker data for an open list on this daemon.
    pub fn listing_source(
        &mut self,
        project: &crate::ids::ProjectId,
        rows: bool,
    ) -> Result<crate::list::Source, String> {
        self.parts
            .iter_mut()
            .find_map(|part| part.listing_source(&self.world, project, rows))
            .unwrap_or_else(|| Err(format!("this build cannot follow lists for {project}")))
    }

    pub fn step_archive(&self, step: &crate::model::StepRef) -> Option<crate::ids::IssueId> {
        use crate::model::{StepKind, StepResult, StepStart};
        let s = self.world.steps.get(&(step.issue.clone(), step.step))?;
        let own = s.by_loop.as_ref();
        if s.kind == StepKind::Session {
            let agent = own?.agent.as_ref()?;
            if self.world.agents.contains_key(agent) {
                return None;
            }
            let last = self
                .world
                .steps
                .values()
                .filter(|other| {
                    other.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(agent)
                })
                .max_by_key(|other| {
                    (
                        other.started_ms,
                        other.ended_ms.unwrap_or(u64::MAX),
                        matches!(
                            other.by_loop.as_ref().map(|l| &l.start),
                            Some(StepStart::Continued)
                        ),
                    )
                })?;
            return self
                .world
                .done(Some(&last.issue))
                .then(|| last.issue.clone());
        }
        let note = own.and_then(|l| l.note.as_ref()).or(match &s.result {
            Some(StepResult::Note(id)) => Some(id),
            _ => None,
        })?;
        (self.world.done(Some(&step.issue)) && !self.world.notes.contains_key(note))
            .then(|| step.issue.clone())
    }

    pub fn read_step(
        &self,
        world: &World,
        step: &crate::model::StepRef,
        points: bool,
    ) -> Result<crate::Answer, String> {
        if let Some(rows) = world.step_result_line(step, points)? {
            return Ok(crate::Answer::Now(serde_json::to_string(&rows).unwrap()));
        }
        let source = world.session_source(step)?;
        let program = self
            .parts
            .iter()
            .find_map(|p| p.session_program(&source, points))
            .ok_or("session reads are not offered")??;
        self.parts
            .iter()
            .find_map(|p| p.read_session(world, &source, &program))
            .ok_or("no runner for the session")?
    }

    /// The answer to a command that reads code or CI, from the part that reads
    /// it ([`crate::Part::read`]), or why there is none.
    pub fn read(&mut self, command: &crate::Command) -> Result<crate::Answer, String> {
        if let Some((step, points)) = command.transcript() {
            return self.read_step(&self.world, step, points);
        }
        if let crate::Command::Preview { issue, stage, json } = command {
            return self.preview(issue, stage, *json);
        }
        let world = &self.world;
        if let crate::Command::Docs { project } = command
            && let Some(local) = self
                .parts
                .iter()
                .find_map(|p| p.local_documents(world, project))
        {
            let repository = self
                .parts
                .iter_mut()
                .find_map(|p| p.read(world, command))
                .unwrap_or_else(|| Err("repository reads unavailable".into()));
            return Ok(crate::project_reads::Documents::compose(repository, local));
        }
        self.parts
            .iter_mut()
            .find_map(|p| p.read(world, command))
            .unwrap_or_else(|| {
                Err(match command {
                    crate::Command::Sessions { .. } | crate::Command::Show { on: Some(_), .. } => {
                        "this build cannot read project machines".into()
                    }
                    crate::Command::SearchIssues { .. } => {
                        "no tracker part in this build searches open issues".into()
                    }
                    crate::Command::List { .. }
                    | crate::Command::Repo { .. }
                    | crate::Command::Pulls { .. }
                    | crate::Command::Pull { .. }
                    | crate::Command::ClosedMilestone { .. } => format!(
                        "no part in this build answers {}: it holds repositories through the \
                         mirror part",
                        command.name()
                    ),
                    _ => format!(
                        "no part in this build answers {}: it reads code and CI through the \
                         code-host part",
                        command.name()
                    ),
                })
            })
    }

    /// Marks each done issue in the world as loaded without the rows its store
    /// keeps: an event that reopens one is set aside until [`Host::rows_read`]
    /// puts them back.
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

    /// Puts `rows`, the issue's objects as its store keeps them, back into the world, then applies
    /// the events set aside for it and carries out what they lead to. Without rows (no store, or a
    /// failed read) the events apply as they are.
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
        self.wide = true;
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
        let steps = followed
            .into_iter()
            .chain(mine.into_iter().map(Step::Event));
        self.run(now_ms, steps.rev().collect())?;
        self.investigations(now_ms, false)
    }

    /// The issue whose stream `event` is on, if any.
    fn issue_of(&self, event: &Event) -> Option<crate::ids::IssueId> {
        if let Event::IssueSynced { issue, .. } | Event::IssueBodyObserved { issue, .. } = event {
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

    fn place(&mut self, now: u64, e: &Effect) -> Result<Option<crate::capacity::Slot>, String> {
        let Some(s) = self.world.slot_for(e) else {
            return Ok(None);
        };
        if !self.world.acts_on(e) || !self.world.eligible(e, &s) {
            return Err(format!("{} cannot run on {}", s.job, s.machine));
        }
        self.reserve(now, &s)?;
        Ok(Some(s))
    }

    fn reserve(&mut self, now: u64, s: &crate::capacity::Slot) -> Result<(), String> {
        if self.world.active_slots.contains(s) || !self.world.room_for(s) {
            return Err(format!("{} waits for a free slot on {}", s.job, s.machine));
        }
        if self.world.claims.is_some() && self.world.slot_limit(s).is_some() {
            if !self.world.requests.contains_key(s) {
                let ticket = self
                    .world
                    .applied
                    .max(self.world.grants.get(s).copied().unwrap_or_default())
                    .saturating_add(1);
                self.run(
                    now,
                    vec![Step::Event(Event::SlotRequested {
                        slot: s.clone(),
                        ticket,
                    })],
                )?;
            }
            if !self.world.granted(s) && self.world.decides(&crate::Stream::Global) {
                let ticket = self.world.requests[s];
                self.run(
                    now,
                    vec![Step::Event(Event::SlotGranted {
                        slot: s.clone(),
                        ticket: Some(ticket),
                    })],
                )?;
            }
            if !self.world.granted(s) {
                return Err(format!("{} waits for a slot on {}", s.job, s.machine));
            }
        }
        Ok(())
    }

    fn keep_place(
        &mut self,
        slot: &mut Option<crate::capacity::Slot>,
        outcome: &Outcome,
    ) -> Option<Event> {
        let s = slot.as_ref()?;
        if let Outcome::Later {events,..} = outcome
            && events.iter().any(|e|matches!(e,Event::ScheduleChanged{change,..} if matches!(&**change,crate::schedule::Change::Execution(_)))) {
            let s=slot.take()?;
            return (!self.world.requests.contains_key(&s)).then_some(Event::SlotRequested{slot:s,ticket:0});
        }
        if let Outcome::Later { events, .. } = outcome
            && !events
                .iter()
                .any(|e| matches!(e, Event::AgentStarted { .. } | Event::WarmChanged { .. }))
        {
            self.world.active_slots.insert(s.clone());
            return ((self.world.claims.is_some() || self.world.slot_limit(s).is_some())
                && !self.world.requests.contains_key(s))
            .then(|| Event::SlotRequested {
                slot: s.clone(),
                ticket: 0,
            });
        }
        let s = slot.take()?;
        self.world.active_slots.remove(&s);
        if let Outcome::Done { effects, .. } = outcome
            && effects.iter().any(|e| {
                matches!(e, Effect::Run { .. }) && self.world.slot_for(e).as_ref() == Some(&s)
            })
        {
            return None;
        }
        let ticket = *self.world.requests.get(&s)?;
        self.world
            .writes(&s.owner)
            .then_some(Event::SlotReleased { slot: s, ticket })
    }

    /// [`Self::keep_place`], noting a slot given back because a part refused its work.
    fn give_back(
        &mut self,
        slot: &mut Option<crate::capacity::Slot>,
        outcome: &Outcome,
    ) -> Option<Event> {
        let change = self.keep_place(slot, outcome);
        let refused = match outcome {
            Outcome::Failed(_) | Outcome::NotMine => true,
            Outcome::Done { events, effects } => events.is_empty() && effects.is_empty(),
            Outcome::Later { .. } => false,
        };
        if refused && let Some(Event::SlotReleased { slot, .. }) = &change {
            self.refuse_place(slot);
        }
        change
    }

    fn refuse_place(&mut self, slot: &crate::capacity::Slot) {
        self.refused_places.insert(
            slot.clone(),
            RefusedPlace {
                changes: self.changes,
                at_ms: self.world.clock.now_ms,
            },
        );
    }

    /// Whether `effect` is a start whose launch must wait, so it takes no slot.
    fn waits_for_start(&mut self, now_ms: u64, effect: &Effect) -> bool {
        let Some(wait) = self.world.start_wait(effect, now_ms) else {
            return false;
        };
        self.watch.waits(&effect.describe(), true);
        self.problems.insert(effect.describe(), wait.reason);
        true
    }

    /// Whether a part refused the work of `effect`'s slot and nothing has changed since.
    fn waits_for_place(&self, now_ms: u64, effect: &Effect) -> bool {
        !self.refused_places.is_empty()
            && self
                .world
                .slot_for(effect)
                .and_then(|s| self.refused_places.get(&s))
                .is_some_and(|r| r.waits(self.changes, now_ms))
    }

    fn push_events(stack: &mut Vec<Step>, mut events: Vec<Event>, change: Option<Event>) {
        if let Some(change) = change {
            let at = match &change {
                Event::SlotReleased { slot, .. } if !slot.command => events
                    .iter()
                    .position(|e| {
                        matches!(e, Event::AgentStarted { .. } | Event::WarmChanged { .. })
                    })
                    .map_or(0, |i| i + 1),
                _ => 0,
            };
            events.insert(at, change);
        }
        stack.extend(
            events
                .into_iter()
                .filter(|event| !crate::tidy::preview(event))
                .rev()
                .map(Step::Event),
        );
    }

    fn settle_places(&mut self, now: u64, effects: &[Effect]) -> Result<(), String> {
        if self.world.requests.is_empty() && self.world.grants.is_empty() {
            return Ok(());
        }
        let mut wanted: BTreeSet<_> = effects
            .iter()
            .filter_map(|e| self.world.slot_for(e))
            .collect();
        wanted.extend(
            self.world
                .schedule_runs
                .values()
                .filter(|e| {
                    e.holds_slot()
                        || matches!(e.phase, crate::schedule_run::Phase::Retry(at) if at <= now)
                })
                .map(|e| e.slot.clone()),
        );
        wanted.extend(
            self.world
                .schedule_runs
                .values()
                .filter(|e| e.phase == crate::schedule_run::Phase::Setup)
                .map(|e| e.setup_slot()),
        );
        wanted.extend(self.schedule_requests.iter().cloned());
        let releases: Vec<_> = self
            .world
            .requests
            .iter()
            .filter(|(s, _)| {
                self.world.decides(&s.owner)
                    && !self.discussion_slots.contains_key(*s)
                    && !self.world.active_slots.contains(*s)
                    && !wanted.contains(*s)
            })
            .map(|(s, t)| {
                Step::Event(Event::SlotReleased {
                    slot: s.clone(),
                    ticket: *t,
                })
            })
            .collect();
        self.run(now, releases)?;
        if self.world.decides(&crate::Stream::Global) {
            let stale: Vec<_> = self
                .world
                .grants
                .keys()
                .filter(|s| !self.world.requests.contains_key(*s))
                .map(|s| {
                    Step::Event(Event::SlotGranted {
                        slot: s.clone(),
                        ticket: None,
                    })
                })
                .collect();
            self.run(now, stale)?;
            let requests: Vec<_> = self
                .world
                .requests
                .iter()
                .filter(|(s, _)| !self.world.granted(s))
                .map(|(s, n)| (*n, s.clone()))
                .collect();
            for (n, s) in requests {
                if self.world.room_for(&s) {
                    self.run(
                        now,
                        vec![Step::Event(Event::SlotGranted {
                            slot: s,
                            ticket: Some(n),
                        })],
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Carries out `effect` for a command that waits for a part's answer: the
    /// events it led to, or why it failed, now, or a ticket that
    /// [`Host::settle`] answers once the part's work comes back.
    pub fn perform(&mut self, now_ms: u64, effect: &Effect) -> Result<Performed, String> {
        let slot = match self.place(now_ms, effect) {
            Ok(s) => s,
            Err(why) => return Ok(Performed::Now(Err(why))),
        };
        let (part, outcome) = self.offer(effect, now_ms);
        let outcome = match outcome {
            Outcome::NotMine => Outcome::Failed(no_part(effect)),
            other => other,
        };
        let failed = matches!(outcome, Outcome::Failed(_));
        self.tickets += 1;
        let ticket = Ticket(self.tickets);
        self.performing.insert(ticket, Vec::new());
        let origin = Origin {
            request: None,
            slot,
            checking: None,
            effect: Some(effect.describe()),
            ticket: Some(ticket),
        };
        let mut stack = Vec::new();
        self.take(&mut stack, part, origin, outcome);
        self.run(now_ms, stack)?;
        if !failed {
            self.investigations(now_ms, false)?;
        }
        match self.answered.iter().position(|(t, _)| *t == ticket) {
            Some(i) => Ok(Performed::Now(self.answered.remove(i).1)),
            None => Ok(Performed::Later(ticket)),
        }
    }

    /// Hands what a job's work brought back to its part
    /// ([`crate::Part::settled`]), then carries out what that leads to. Returns
    /// the waiting commands it answered; the error means an event was not logged.
    pub fn settle(&mut self, now_ms: u64, finished: Finished) -> Result<Vec<Answer>, String> {
        let Finished { part, origin, note } = finished;
        self.watch.finished(part, origin.is_due());
        let mut stack = Vec::new();
        if part == GATHER {
            let result = note
                .downcast::<Gathered>()
                .map_err(|_| "missing change read")?;
            self.finish_gather(*result);
            return Ok(Vec::new());
        }
        match self.parts.iter_mut().find(|p| p.id() == part) {
            Some(p) => {
                let lost = note
                    .downcast_ref::<crate::work::Lost>()
                    .map(|l| l.0.clone());
                let ticket = origin.ticket;
                let outcome = p.settled(note, &self.world, now_ms);
                self.finish_work(&mut stack, part, origin, outcome, now_ms);
                self.put_terminals();
                if let (Some(why), Some(ticket)) = (lost, ticket) {
                    for (t, result) in &mut self.answered {
                        if *t == ticket {
                            *result = Err(why.clone());
                        }
                    }
                }
            }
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
        let mut answers = Vec::new();
        for (ticket, result) in std::mem::take(&mut self.answered) {
            if let Some(id) = self.workflow_checks.remove(&ticket) {
                if let Err(why) = result {
                    self.refuse_initial(now_ms, &id, why)?;
                }
            } else {
                answers.push((ticket, result));
            }
        }
        Ok(answers)
    }

    /// Logs and applies what the clock makes due at `now_ms`: investigations
    /// that end or start, and rule trials whose issues have all merged.
    fn investigations(&mut self, now_ms: u64, start: bool) -> Result<(), String> {
        if !self.world.decides(&crate::Stream::Global) {
            return Ok(());
        }
        let mut due = self.world.investigation_events(now_ms, start);
        let run_ms = *self.run_ms.get_or_insert(now_ms);
        due.extend(self.world.analysis_events(now_ms, start));
        due.extend(self.world.offering_events(now_ms, run_ms));
        due.extend(self.world.experiment_events());
        if !due.is_empty() {
            self.run(now_ms, due.into_iter().rev().map(Step::Event).collect())?;
        }
        let mut probes = self.world.outage_events(now_ms);
        probes.extend(self.world.quota_events(now_ms));
        self.run(now_ms, probes.into_iter().rev().map(Step::Event).collect())
    }

    /// The trend read due now, as `(since_ms, measure)`, while this daemon decides the
    /// global stream and a read is due ([`World::trends_due`]); once asked, again only
    /// when no read has come an hour later.
    pub fn trends_wanted(&mut self, now_ms: u64) -> Option<(u64, String)> {
        if !self.world.decides(&crate::Stream::Global) || !self.world.trends_due(now_ms) {
            return None;
        }
        if self
            .trends_asked_ms
            .is_some_and(|at| now_ms < at.saturating_add(crate::offering::TRENDS_RETRY_MS))
        {
            return None;
        }
        self.trends_asked_ms = Some(now_ms);
        let days = crate::trend::RECENT_DAYS + crate::trend::BASE_DAYS;
        Some((
            now_ms.saturating_sub(days * crate::trend::DAY_MS),
            self.world.trend_measure(),
        ))
    }

    /// Records [`Event::StageModelsKept`] once: now, or at the first round in which this
    /// daemon decides the global stream and its log lacks it.
    pub fn keep_stage_models(&mut self, now_ms: u64) -> Result<(), String> {
        self.keeps_stage_models = true;
        self.record_stage_models(now_ms)
    }

    fn record_stage_models(&mut self, now_ms: u64) -> Result<(), String> {
        if self.keeps_stage_models
            && !self.world.counters.stage_models_kept
            && self.world.decides(&crate::Stream::Global)
        {
            self.handle(now_ms, Event::StageModelsKept)?;
        }
        Ok(())
    }

    /// Starts an investigation for each group short of work, then the agents
    /// issues and investigations need and do not have (`World::missing`).
    pub fn recover(&mut self, now_ms: u64) -> Result<(), String> {
        let _graphs = crate::milestone_run::GraphPass::begin();
        if std::mem::take(&mut self.recover_discussions) {
            let failed = self
                .world
                .issues
                .values()
                .filter_map(|i| {
                    let r = i.selection.start.as_ref()?;
                    r.discussion.as_ref()?;
                    let n = i.selection.requests;
                    if !self.world.decides(&crate::Stream::Issue(i.id.clone()))
                        || self
                            .requested_work
                            .iter()
                            .any(|(id, k, _)| id == &i.id && *k == n)
                        || self
                            .discussion_slots
                            .values()
                            .any(|e| e.discussion_request() == Some((i.id.clone(), n)))
                    {
                        return None;
                    }
                    Some(Step::Event(Event::DiscussionFailed {
                        issue: i.id.clone(),
                        stage: r.stage.clone(),
                        request: n,
                        why: "discussion launch interrupted before terminal reservation".into(),
                    }))
                })
                .collect();
            self.run(now_ms, failed)?;
        }
        self.record_stage_models(now_ms)?;
        if self.recover_flows && self.world.decides(&crate::Stream::Global) {
            self.recover_flows = false;
            if self.world.lacks_flow_state() {
                self.handle(now_ms, Event::IssueFlowsEnabled)?;
            }
        }
        if std::mem::take(&mut self.recover_pieces) {
            let mut finished = Vec::new();
            self.world.finish_pieces(&mut finished);
            self.run(
                now_ms,
                finished.into_iter().rev().map(Step::effect).collect(),
            )?;
        }
        self.investigations(now_ms, true)?;
        for failure in self.world.failed_changes() {
            if !self.parks(&failure) {
                self.handle(now_ms, failure)?;
            }
        }
        self.world.readiness_waits = self
            .parts
            .iter()
            .flat_map(|p| p.readiness_waits())
            .collect();
        let retries = self
            .world
            .readiness_waits
            .iter()
            .filter(|wait| wait.until_ms <= now_ms)
            .filter_map(|wait| wait.resume.clone())
            .map(|agent| Step::effect(Effect::ResumeAgent { agent, at: None }))
            .collect();
        self.run(now_ms, retries)?;
        for release in self.world.idle_merge_checks() {
            self.handle(now_ms, release)?;
        }
        let missing = self.world.missing();
        for event in missing.undeliverable {
            self.handle(now_ms, event)?;
        }
        let changes = self.changes;
        self.refused_places.retain(|_, r| r.waits(changes, now_ms));
        let due: Vec<Effect> = missing
            .start
            .iter()
            .filter(|e| !self.waits_for_start(now_ms, e) && !self.waits_for_place(now_ms, e))
            .cloned()
            .collect();
        self.settle_places(now_ms, &due)?;
        let issues = &self.world.issues;
        self.world.gathered.retain(|(id, _), _| {
            let keep = issues.get(id).is_some_and(|i| {
                !i.pulls.is_empty()
                    && matches!(
                        i.stage,
                        crate::model::Stage::InReview { .. }
                            | crate::model::Stage::Arbitration { .. }
                    )
            });
            if !keep {
                self.problems.remove(&format!("change for {id}"));
            }
            keep
        });
        self.requested_work.retain(|(id, n, _)| {
            issues
                .get(id)
                .is_some_and(|i| i.selection.start.is_some() && i.selection.requests == *n)
                && self.world.decides(&crate::Stream::Issue(id.clone()))
        });
        self.refused_prompts.retain(|key, _| {
            let keep = missing.start.iter().any(|e| e.describe() == *key);
            if !keep {
                self.problems.remove(key);
            }
            keep
        });
        self.problems.retain(|k, _| !k.starts_with(GAVE_UP));
        let asked: BTreeSet<String> = missing
            .start
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Effect::SwitchBack { .. }
                        | Effect::RemoveWorktree { .. }
                        | Effect::PrepareReview { .. }
                        | Effect::RunStage { .. }
                        | Effect::RunMergeCheck { .. }
                )
            })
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
        self.problems
            .retain(|k, _| !crate::files::of_a_project_file(k));
        self.problems.extend(self.world.project_file_problems());
        self.problems.retain(|k, _| !crate::disk::of_disk(k));
        self.problems.extend(self.world.disk_problems(now_ms));
        self.problems.retain(|k, _| !crate::outage::of_outage(k));
        self.problems.extend(self.world.outage_problems());
        self.problems
            .retain(|key, _| !key.starts_with("quota ") && !key.starts_with("launch "));
        self.problems.extend(self.world.quota_problems(now_ms));
        self.problems.extend(self.world.launch_problems());
        self.problems.retain(|k, _| !k.starts_with("analyst of "));
        self.problems.extend(self.world.analyst_problems());
        self.problems
            .retain(|k, _| !k.starts_with("after merge of "));
        self.problems.extend(self.world.after_merge_problems());
        self.problems.retain(|k, _| !k.starts_with("run stage "));
        self.problems.extend(self.world.stage_run_problems());
        self.problems
            .retain(|k, _| !k.starts_with(crate::finding::PROBLEM));
        self.problems.extend(self.world.finding_problems());
        self.run(now_ms, due.into_iter().rev().map(Step::effect).collect())?;
        if !self.refused_places.is_empty() {
            let wanted: BTreeSet<_> = missing
                .start
                .iter()
                .filter_map(|e| self.world.slot_for(e))
                .collect();
            self.refused_places.retain(|s, _| wanted.contains(s));
        }
        self.problems.retain(|k, _| !k.starts_with("session "));
        for part in &mut self.parts {
            for (key, reason) in part.flow_problems(&self.world) {
                self.problems.insert(format!("session {key}"), reason);
            }
        }
        let stops = self.world.let_go();
        self.run(now_ms, stops.into_iter().rev().map(Step::LetGo).collect())
    }

    fn invalidate_held_schedules(&self, event: &Event, stack: &mut Vec<Step>) {
        if self.world.held && Self::changes_schedule_inputs(event) {
            stack.extend(
                self.world
                    .schedule_removals()
                    .into_iter()
                    .rev()
                    .map(Step::Event),
            );
        }
    }

    pub fn workflow_command(
        &mut self,
        now_ms: u64,
        request: &crate::Request,
    ) -> Result<crate::Reply, String> {
        let plan = match self
            .world
            .workflow_plan(request.by.as_ref(), &request.command)
        {
            Ok(plan) => plan,
            Err(refusal) => return Ok(crate::Reply::version_refused(refusal)),
        };
        if self.world.claims.is_some() && request.command.changes() {
            self.workflow_owners.extend(
                plan.workflows
                    .iter()
                    .map(|w| crate::Stream::Issue(w.issue.clone())),
            );
        }
        if !plan.events.is_empty() {
            let mut releases = Vec::with_capacity(plan.events.len());
            for mut event in plan.events {
                crate::redact::in_place(&mut event);
                let mut steps = Vec::new();
                self.log_event(now_ms, &event, &mut steps);
                releases.push(steps);
            }
            for steps in releases {
                self.run(now_ms, steps)?;
            }
            self.investigations(now_ms, false)?;
        }
        Ok(crate::Reply::Workflow {
            workflows: plan.workflows,
        })
    }

    fn check_tidy(&mut self, event: &Event) {
        let Some(watch) = &self.tidy_watch else {
            return;
        };
        match event {
            Event::TidyFinished { request } if *request == watch.id => self.tidy_watch = None,
            Event::TidyStarted { reservation } if reservation.id == watch.id => (),
            Event::TidyStarted { .. }
            | Event::FolderAdded { .. }
            | Event::FolderRemoved { .. }
            | Event::ProjectRemoved { .. }
            | Event::ProjectAdded { .. }
            | Event::MachineSet { .. } => watch.permit.revoke(),
            Event::PullBranch { branch, .. } if watch.names.contains(branch) => {
                watch.permit.revoke()
            }
            Event::IssueSynced { closed: true, .. } => (),
            _ if self
                .issue_of(event)
                .is_some_and(|id| watch.issues.contains(&id)) =>
            {
                watch.permit.revoke()
            }
            _ => (),
        }
    }

    fn log_event(&mut self, now_ms: u64, e: &Event, stack: &mut Vec<Step>) {
        self.logged.push((now_ms, e.clone()));
        if let Event::LocalNamed { machine } = e {
            self.named = Some(machine.clone());
        }
        let before = self.stages();
        self.note_applied(e);
        let effects = self.world.apply_redacted_at(now_ms, e);
        self.dispatch_granted_discussion(e, stack);
        self.invalidate_held_schedules(e, stack);
        self.lists.applied(&self.world, e, now_ms);
        self.streams.push(self.world.stream(e));
        let notices = self.notices_of(e, before);
        stack.extend(self.start_told(e).map(Step::Tell));
        stack.extend(effects.into_iter().rev().map(Step::effect));
        stack.extend(
            notices
                .into_iter()
                .rev()
                .map(|notice| Step::effect(Effect::Notify { notice })),
        );
    }

    fn dispatch_granted_discussion(&mut self, e: &Event, stack: &mut Vec<Step>) {
        if let Event::SlotGranted {
            slot,
            ticket: Some(_),
        } = e
            && self.world.granted(slot)
            && let Some(effect) = self.discussion_slots.remove(slot)
        {
            stack.push(Step::effect(effect));
        }
    }

    /// Brings the world in line once `event` gave it a machine's list.
    fn after_listing(&mut self, event: &Event, stack: &mut Vec<Step>) {
        if matches!(event, Event::MachineListed { .. }) {
            self.set_problem(LISTING_PROBLEM, self.world.listing_problem());
            let events = self.world.listing_events();
            stack.extend(events.into_iter().rev().map(Step::Event));
        }
    }

    /// Compares the lists with the world again, after a start, a load or a claim it
    /// gained; the name it gave `local` is logged again when a load lost it.
    fn compare_listings(&mut self, now_ms: u64) -> Result<(), String> {
        if !std::mem::take(&mut self.relist) {
            return Ok(());
        }
        if let Some(machine) = self.named.clone()
            && self.world.counters.local.is_none()
        {
            self.run(now_ms, vec![Step::Event(Event::LocalNamed { machine })])?;
        }
        self.set_problem(LISTING_PROBLEM, self.world.listing_problem());
        let events = self.world.listing_events();
        self.run(now_ms, events.into_iter().rev().map(Step::Event).collect())
    }

    fn fail_discussion(
        &self,
        stack: &mut Vec<Step>,
        identity: Option<(crate::ids::IssueId, u64)>,
        why: &str,
    ) {
        if let Some((issue, request)) = identity
            && let Some(i) = self.world.issues.get(&issue)
            && i.selection.requests == request
            && let Some(r) = &i.selection.start
            && r.discussion.is_some()
        {
            stack.push(Step::Event(Event::DiscussionFailed {
                issue,
                request,
                stage: r.stage.clone(),
                why: why.into(),
            }));
        }
    }

    fn run(&mut self, now_ms: u64, mut stack: Vec<Step>) -> Result<(), String> {
        let mut steps = 0;
        while let Some(mut step) = stack.pop() {
            if let Step::Tell(observed) = &step {
                let Some(event) = self.world.notice_event(observed, now_ms) else {
                    continue;
                };
                step = Step::Event(event);
            }
            if let Step::Event(e) = &mut step {
                crate::redact::in_place(e);
            }
            steps += 1;
            if steps > MAX_STEPS {
                return Err(format!(
                    "stopped after {MAX_STEPS} steps: the parts keep asking for more"
                ));
            }
            if let Step::Event(e) | Step::Followed(_, e) = &step {
                self.check_tidy(e);
            }
            if let Step::Carry(_, Some(key)) = &step
                && (!self.requested_work.remove(key)
                    || !self.world.issues.get(&key.0).is_some_and(|i| {
                        i.selection.requests == key.1 && i.review_request().is_some()
                    }))
            {
                continue;
            }
            match step {
                Step::Tell(_) => {}
                Step::Event(e) if self.parks(&e) => {
                    self.parked.extend(crate::used::at_end(&self.world, &e));
                    self.parked.push(e);
                }
                Step::Event(e) if !self.world.writes(&self.world.stream(&e)) => {}
                Step::Carry(effect, _) if !self.world.acts_on(&effect) => {}
                Step::Carry(effect, _) if self.world.waits_for_outage(&effect) => {
                    self.fail_discussion(
                        &mut stack,
                        effect.discussion_request(),
                        "the runtime account is unavailable",
                    );
                }
                Step::Followed(at_ms, e) => {
                    self.note_applied(&e);
                    let wrong = self.wrong_before(&e);
                    let effects = self.world.apply_redacted_at(at_ms, &e);
                    self.tell_runs_set_right(&wrong, &mut stack);
                    self.dispatch_granted_discussion(&e, &mut stack);
                    self.invalidate_held_schedules(&e, &mut stack);
                    self.lists.applied(&self.world, &e, at_ms);
                    self.after_listing(&e, &mut stack);
                    stack.extend(
                        effects
                            .into_iter()
                            .filter(|e| !e.committer_only())
                            .rev()
                            .map(Step::effect),
                    );
                }
                Step::Event(mut e) => {
                    if let Event::RepositoryChanged { change } = &mut e {
                        if change.source == crate::repository_change::Source::Channel
                            && self.world.delivered(&change.project, &change.id)
                        {
                            continue;
                        }
                        change.at_ms = now_ms;
                    }
                    if let Some(used) = crate::used::at_end(&self.world, &e) {
                        stack.push(Step::Event(e));
                        stack.push(Step::Event(used));
                        continue;
                    }
                    self.drop_pruned_texts(&e);
                    let wrong = self.wrong_before(&e);
                    self.log_event(now_ms, &e, &mut stack);
                    self.after_listing(&e, &mut stack);
                    self.tell_runs_set_right(&wrong, &mut stack);
                    self.after_schedule_change(now_ms, &e, &mut stack);
                    self.tell_run_gone_wrong(&e, &mut stack);
                    if let Event::RepositoryChanged { change } = &e {
                        stack.extend(
                            self.world
                                .match_schedules(change)
                                .into_iter()
                                .rev()
                                .map(Step::Event),
                        );
                    }
                }
                Step::Carry(effect, resumed) => {
                    if let Effect::StopAgent { agent } = &effect
                        && let Some(a) = self.world.agents.get(agent)
                        && self.world.before_move(a)
                    {
                        if a.state == AgentState::Ended
                            || self.move_stops.get(agent).is_some_and(|at| now_ms < *at)
                        {
                            continue;
                        }
                        self.move_stops
                            .insert(agent.clone(), now_ms.saturating_add(60_000));
                    }
                    if let Effect::KeepPrompt {
                        issue,
                        agent,
                        upto,
                        prompt,
                    } = effect
                    {
                        if let Some(a) = self.world.agents.get(&agent)
                            && a.works_on(&issue)
                            && a.heard == upto
                            && self.world.agent_step(&issue, &agent).is_some()
                        {
                            let mut texts = Vec::new();
                            let receipt = self.world.receipt(
                                &issue,
                                a.stage.as_deref(),
                                &prompt,
                                None,
                                true,
                                &mut texts,
                            );
                            self.put_texts(&issue.project, texts, now_ms);
                            stack.push(Step::Event(Event::PromptRecorded {
                                issue,
                                agent,
                                receipt: Box::new(receipt),
                            }));
                        }
                        continue;
                    }
                    if !self.refused_prompts.is_empty()
                        && self.refused_prompts.get(&effect.describe()) == Some(&self.world.applied)
                    {
                        continue;
                    }
                    if self.wait_for_change(&effect) {
                        continue;
                    }
                    if let Effect::RunSchedule { project, run } = &effect
                        && let crate::schedule::Action::Milestone(work) = &run.work.action
                    {
                        let events = self.world.hand_over(project, run, work, now_ms);
                        stack.extend(events.into_iter().rev().map(Step::Event));
                        continue;
                    }
                    if let Effect::Run {
                        launch, runtime, ..
                    } = &effect
                    {
                        if let Some((id, n)) = effect.discussion_request()
                            && !self.requested_work.contains(&(id, n, effect.describe()))
                        {
                            continue;
                        }
                        let why = self.world.launch_refused(launch).or_else(|| {
                            self.world
                                .launch_wait(launch, runtime, now_ms)
                                .map(|w| w.reason)
                        });
                        if let Some(why) = why {
                            self.fail_discussion(&mut stack, effect.discussion_request(), &why);
                            self.watch.waits(&effect.describe(), true);
                            self.problems.insert(effect.describe(), why);
                            if let Some(slot) = self.world.slot_for(&effect)
                                && !self.world.active_slots.contains(&slot)
                                && let Some(ticket) = self.world.requests.get(&slot).copied()
                            {
                                self.refuse_place(&slot);
                                stack.push(Step::Event(Event::SlotReleased { slot, ticket }));
                            }
                            continue;
                        }
                    }
                    let mut scoped = None;
                    let requested = match &effect {
                        Effect::Run { .. } => resumed,
                        Effect::Discuss { issue, request, .. } => {
                            Some((issue.clone(), *request, effect.describe()))
                        }
                        Effect::StartAgent { issue, role, .. }
                            if self
                                .world
                                .issues
                                .get(issue)
                                .is_some_and(|i| i.review_request().is_some()) =>
                        {
                            let i = &self.world.issues[issue];
                            let r = i.review_request().unwrap();
                            if Some(*role) != r.role || !self.world.request_permits(i, &effect) {
                                continue;
                            }
                            let key = |seat: &str| {
                                (
                                    issue.clone(),
                                    i.selection.requests,
                                    format!("{} {seat}", effect.describe()),
                                )
                            };
                            let seat = if *role == crate::model::Role::Reviewer {
                                let Some(seat) = r.seats.iter().find(|s| {
                                    !self.requested_work.contains(&key(s))
                                        && !self.world.review_busy(
                                            issue,
                                            &r.stage,
                                            r.execution,
                                            Some(s),
                                        )
                                }) else {
                                    continue;
                                };
                                Some(seat)
                            } else {
                                None
                            };
                            let mut view = i.for_review(Some(&r.stage)).into_owned();
                            if let Some(seat) = seat {
                                view.selection.start.as_mut().unwrap().seats = vec![seat.clone()];
                            }
                            scoped = Some((issue.clone(), view));
                            Some(key(seat.map_or("", String::as_str)))
                        }
                        Effect::PrepareReview {
                            issue, sequence, ..
                        } if self.world.issues[issue].review_request().is_some() => Some((
                            issue.clone(),
                            self.world.issues[issue].selection.requests,
                            format!("{} {sequence}", effect.describe()),
                        )),
                        Effect::RunBugTest { issue, .. }
                            if self.world.issues[issue].review_request().is_some() =>
                        {
                            Some((
                                issue.clone(),
                                self.world.issues[issue].selection.requests,
                                effect.describe(),
                            ))
                        }
                        Effect::Prepare { issue, .. }
                        | Effect::RequestFix { issue, .. }
                        | Effect::ReadIssueBranches { issue, .. }
                        | Effect::StartAgent { issue, .. } => self
                            .world
                            .issues
                            .get(issue)
                            .filter(|i| i.selection.start.is_some())
                            .map(|i| (issue.clone(), i.selection.requests, effect.describe())),
                        _ => None,
                    };
                    if requested
                        .as_ref()
                        .is_some_and(|key| self.requested_work.contains(key))
                    {
                        continue;
                    }
                    if self.waits_for_start(now_ms, &effect) {
                        continue;
                    }
                    let slot = match self.place(now_ms, &effect) {
                        Ok(slot) => slot,
                        Err(why) => {
                            if matches!(effect, Effect::Discuss { .. })
                                && let Some(slot) = self.world.slot_for(&effect)
                                && self.world.requests.contains_key(&slot)
                                && !self.world.granted(&slot)
                            {
                                self.discussion_slots.insert(slot, effect);
                                continue;
                            }
                            self.fail_discussion(&mut stack, effect.discussion_request(), &why);
                            if matches!(effect, Effect::ResumeAgent { .. }) {
                                self.problems.insert(effect.describe(), why);
                            }
                            continue;
                        }
                    };
                    let (part, mut outcome) = if let Some((id, view)) = scoped {
                        let original = self.world.issues.insert(id.clone(), view).unwrap();
                        let result = self.offer(&effect, now_ms);
                        self.world.issues.insert(id, original);
                        result
                    } else {
                        self.offer(&effect, now_ms)
                    };
                    let discussion = effect.discussion_request();
                    if discussion.is_some() && matches!(outcome, Outcome::NotMine) {
                        outcome = Outcome::Failed("no part in this build does this".into());
                    }
                    if let Some((id, n)) = &discussion {
                        self.requested_work
                            .insert((id.clone(), *n, effect.describe()));
                    }
                    let request = discussion
                        .map(|(id, n)| (id, n, effect.describe()))
                        .or_else(|| {
                            requested.and_then(|key| {
                                let pending = match &outcome {
                                    Outcome::Later { .. } => true,
                                    Outcome::Done { effects, .. } => effects.is_empty(),
                                    Outcome::Failed(_) | Outcome::NotMine => false,
                                };
                                if !pending {
                                    return None;
                                }
                                self.requested_work.insert(key.clone());
                                Some(key)
                            })
                        });
                    let reads = self.stamp_start(&effect, &mut outcome, now_ms);
                    stack.extend(reads.into_iter().rev().map(Step::effect));
                    let mut origin = Origin {
                        request,
                        slot,
                        checking: None,
                        effect: Some(effect.describe()),
                        ticket: None,
                    };
                    if let Effect::Run { launch, .. } = &effect
                        && launch.check.is_some()
                        && matches!(&outcome, Outcome::Later { events, .. } if events.is_empty())
                    {
                        self.world.checking.insert(
                            launch.agent.clone(),
                            Some((crate::admission::Key::for_launch(launch), launch.execution)),
                        );
                        origin.checking = Some(Box::new(effect.clone()));
                    }
                    if let Effect::RunSchedule { project, run } = &effect
                        && matches!(outcome, Outcome::NotMine | Outcome::Failed(_))
                    {
                        let change = self.keep_place(&mut origin.slot, &outcome);
                        stack.push(Step::Event(Event::ScheduleChanged {
                            project: project.clone(),
                            name: run.name.clone(),
                            change: Box::new(crate::schedule::Change::Finished {
                                id: run.id,
                                result: if let Outcome::Failed(why) = outcome {
                                    crate::schedule::ResultOfRun::Refused(why.into())
                                } else {
                                    crate::schedule::ResultOfRun::Unavailable
                                },
                            }),
                        }));
                        stack.extend(change.map(Step::Event));
                        continue;
                    }
                    match outcome {
                        Outcome::NotMine if effect.needs_a_part() => {
                            stack.extend(
                                self.give_back(&mut origin.slot, &outcome).map(Step::Event),
                            );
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
                            request: None,
                            slot: None,
                            checking: None,
                            effect: Some(effect.describe()),
                            ticket: None,
                        };
                        self.take(&mut stack, part, origin, outcome);
                    }
                },
                Step::Settle(job) => {
                    let Finished { part, origin, note } = job.run();
                    self.watch.finished(part, origin.is_due());
                    if let Some(p) = self.parts.iter_mut().find(|p| p.id() == part) {
                        let outcome = p.settled(note, &self.world, now_ms);
                        self.finish_work(&mut stack, part, origin, outcome, now_ms);
                    }
                }
            }
        }
        self.drop_stops_of_ended();
        Ok(())
    }

    /// Puts what `outcome` leads to on `stack`, to run next, and files its
    /// problem and its waiting command's answer under `origin`.
    fn finish_work(
        &mut self,
        stack: &mut Vec<Step>,
        part: &'static str,
        mut origin: Origin,
        mut outcome: Outcome,
        now_ms: u64,
    ) {
        if let Some(effect) = origin.checking.take()
            && let Effect::Run { launch, .. } = effect.as_ref()
        {
            self.world.checking.remove(&launch.agent);
            let reads = self.stamp_start(&effect, &mut outcome, now_ms);
            stack.extend(reads.into_iter().rev().map(Step::effect));
        }
        self.take(stack, part, origin, outcome);
    }

    fn take(
        &mut self,
        stack: &mut Vec<Step>,
        part: &'static str,
        mut origin: Origin,
        outcome: Outcome,
    ) {
        match &outcome {
            Outcome::Failed(why) => self.fail_discussion(
                stack,
                origin.request.as_ref().map(|(id, n, _)| (id.clone(), *n)),
                why,
            ),
            Outcome::Done { events, effects } if events.is_empty() && effects.is_empty() => self
                .fail_discussion(
                    stack,
                    origin.request.as_ref().map(|(id, n, _)| (id.clone(), *n)),
                    "discussion launch did not start",
                ),
            _ => {}
        }
        if matches!(outcome, Outcome::Failed(_) | Outcome::NotMine)
            && let Some(key) = origin.request.take()
        {
            self.requested_work.remove(&key);
        }
        let change = self.give_back(&mut origin.slot, &outcome);
        if origin.effect.is_none() && origin.ticket.is_none() {
            self.from_due += match &outcome {
                Outcome::Done { events, .. } | Outcome::Later { events, .. } => events.len(),
                _ => 0,
            };
        }
        match outcome {
            Outcome::NotMine => {
                stack.extend(change.map(Step::Event));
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
                if let Some(d) = &origin.effect
                    && let Some(why) = crate::tidy::failures(&events)
                {
                    self.problems.insert(d.clone(), why);
                }
                stack.extend(effects.into_iter().rev().map(|effect| {
                    if let Effect::Run { launch, .. } = &effect
                        && matches!(
                            launch.brief.role,
                            crate::model::Role::Reviewer | crate::model::Role::Arbiter
                        )
                        && effect.discussion_request().is_none()
                    {
                        Step::Carry(effect, origin.request.take())
                    } else {
                        Step::effect(effect)
                    }
                }));
                Self::push_events(stack, events, change);
            }
            Outcome::Later { events, work } => {
                if let Some(ticket) = origin.ticket
                    && let Some(so_far) = self.performing.get_mut(&ticket)
                {
                    so_far.extend(events.iter().cloned());
                }
                let job = Job { part, work, origin };
                self.watch.started(part, job.origin.is_due());
                if self.deferred {
                    self.queued.push(job);
                } else {
                    stack.push(Step::Settle(job));
                }
                Self::push_events(stack, events, change);
            }
            Outcome::Failed(why) => {
                stack.extend(change.map(Step::Event));
                match (origin.ticket, &origin.effect) {
                    (Some(ticket), _) => {
                        self.performing.remove(&ticket);
                        self.answered.push((ticket, Err(why)));
                    }
                    (None, Some(d)) => {
                        if why.starts_with("context_budget ") {
                            self.refused_prompts.insert(d.clone(), self.world.applied);
                        }
                        self.watch.waits(d, observe::rests(d, &why));
                        self.problems.insert(d.clone(), why);
                    }
                    (None, None) => {
                        self.problems.insert(format!("{part}: work"), why);
                    }
                }
            }
        }
    }

    /// Each issue's stage before an event is applied, when notices are worked
    /// out and a project sends them; none otherwise.
    fn stages(&self) -> Option<BTreeMap<crate::ids::IssueId, crate::model::Stage>> {
        (self.notices && self.world.notifies()).then(|| {
            self.world
                .issues
                .iter()
                .map(|(id, i)| (id.clone(), i.stage))
                .collect()
        })
    }

    /// The notices an event just applied gives: one for each issue whose stage
    /// it changed, from `before` ([`Host::stages`]), so an issue it first
    /// brought in gives none; and one for a decision recorded with `choose`.
    fn notices_of(
        &self,
        event: &Event,
        before: Option<BTreeMap<crate::ids::IssueId, crate::model::Stage>>,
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
        for (id, from) in before.into_iter().flatten() {
            let Some(issue) = self.world.issues.get(&id) else {
                continue;
            };
            if issue.stage != from {
                out.push(Notice::Stage {
                    issue: id,
                    title: issue.title.clone(),
                    from,
                    to: issue.stage,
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

    /// Drops the problem of each failed stop whose agent has ended, whatever
    /// ended it.
    fn drop_stops_of_ended(&mut self) {
        let agents = &self.world.agents;
        self.move_stops
            .retain(|id, _| agents.get(id).is_some_and(|a| a.state != AgentState::Ended));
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

    fn refuse_initial(&mut self, now_ms: u64, id: &str, why: String) -> Result<(), String> {
        if let Some(w) = self.world.writes.get(id)
            && self.world.pending_creations.contains(id)
            && self.world.write_workflow_status(w) == Ok(false)
            && let Some(issue) = w.created_issue()
            && self.world.holds_claim(&crate::Stream::Issue(issue.clone()))
        {
            self.handle(
                now_ms,
                Event::InitialWorkflowRefused {
                    id: id.into(),
                    issue,
                    why,
                },
            )?;
        }
        Ok(())
    }

    fn initialize_creations(&mut self, now_ms: u64) -> Result<(), String> {
        self.next.remove("initial-workflow");
        self.creation_reads
            .retain(|id| self.world.pending_creations.contains(id));
        for id in self.world.pending_creations.clone() {
            let record = &self.world.writes[&id];
            let Some(issue) = record.created_issue() else {
                continue;
            };
            if !self
                .world
                .projects
                .get(&issue.project)
                .is_some_and(|p| crate::write::tracks(p, &record.repo))
            {
                continue;
            }
            if record.next_blocker().is_some() {
                continue;
            }
            if !self.world.issues.contains_key(&issue) {
                if self
                    .world
                    .decides(&crate::Stream::Project(issue.project.clone()))
                    && self.creation_reads.insert(id)
                {
                    self.run_effects(
                        now_ms,
                        vec![Effect::ReadIssue {
                            issue: issue.clone(),
                        }],
                    )?;
                    if self.world.issues.contains_key(&issue) {
                        self.next.insert("initial-workflow", now_ms);
                    }
                }
                continue;
            }
            if self.world.write_workflow_status(record) != Ok(false)
                || !self.world.holds_claim(&crate::Stream::Issue(issue.clone()))
                || self.workflow_checks.values().any(|x| x == &id)
            {
                continue;
            }
            let crate::write::Write::Issue {
                workflow: Some(initial),
                ..
            } = &record.write
            else {
                continue;
            };
            let command = initial.command(issue, now_ms);
            let result = match self.world.workflow_read_for(None, &command) {
                Ok(Some(read)) => {
                    match self.perform(now_ms, &Effect::CheckWorkflow(Box::new(read)))? {
                        Performed::Later(ticket) => {
                            self.workflow_checks.insert(ticket, id);
                            continue;
                        }
                        Performed::Now(result) => result.map(|_| ()),
                    }
                }
                Ok(None) => match self.world.checked_workflow(&command) {
                    Ok(event) => self.handle(now_ms, event),
                    Err(why) => Err(why),
                },
                Err(why) => Err(why),
            };
            if let Err(why) = result {
                self.refuse_initial(now_ms, &id, why)?;
            }
        }
        Ok(())
    }

    /// Asks each part what is due ([`crate::Part::due`]) and handles the events
    /// it reports, then starts the agents issues are missing and lists what is
    /// wrong. Returns how many events the parts reported.
    pub fn advance(&mut self, now_ms: u64) -> Result<usize, String> {
        self.set_clock(now_ms);
        self.next.remove(GATE);
        self.put_addresses();
        let crossings = self.world.disk_crossings(
            now_ms,
            &mut self.disk_samples,
            std::mem::take(&mut self.disk_scope_changed),
        );
        self.run(
            now_ms,
            crossings.into_iter().rev().map(Step::Event).collect(),
        )?;
        let probes = self.world.quota_events(now_ms);
        self.run(now_ms, probes.into_iter().rev().map(Step::Event).collect())?;
        self.compare_listings(now_ms)?;
        let homed = self.world.homings();
        self.run(now_ms, homed.into_iter().rev().map(Step::Event).collect())?;
        self.initialize_creations(now_ms)?;
        self.resume_schedules(now_ms)?;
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
                origin: Origin::of_due(),
            }));
        }
        for job in &jobs {
            self.watch.started(job.part, true);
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
        self.tracker_reads = self
            .parts
            .iter()
            .flat_map(|p| p.tracker_reads(&self.world))
            .collect();
        self.lapse_steps(now_ms)?;
        self.lapse_leases(now_ms)?;
        self.fire_milestone_actions(now_ms)?;
        self.advance_schedules(now_ms)?;
        self.recover(now_ms)?;
        self.world.readiness_waits = self
            .parts
            .iter()
            .flat_map(|p| p.readiness_waits())
            .collect();
        if self.deferred {
            self.advance_summaries(now_ms)?;
        }
        self.report_blocked();
        self.report_parts();
        self.observe(now_ms)?;
        self.put_terminals();
        Ok(n + self.from_due - before)
    }

    fn restore_summary_problems(&mut self) {
        self.problems.retain(|key, _| !key.starts_with("summary "));
        for (id, history) in &self.world.summaries.history {
            if let Some(why) = history.failure {
                self.problems.insert(
                    format!("summary {id}"),
                    crate::summary::problem(id, why, history.said.as_deref()),
                );
            }
        }
    }

    fn advance_summaries(&mut self, now: u64) -> Result<(), String> {
        const KEY: &str = "issue summaries";
        self.next.remove(KEY);
        self.problems.remove(KEY);
        if !self.world.decides(&crate::Stream::Global) {
            return Ok(());
        }
        let limit = self.world.summary_limit();
        let budget = &self.world.summaries.budget;
        if let Some(active) = &budget.active {
            let until = budget.deadline(limit, now).expect("active call expires");
            if until > now {
                self.next.insert(KEY, until);
                return Ok(());
            }
            self.handle(
                now,
                Event::SummarySettled {
                    reservation: active.clone(),
                    outcome: Some(Err(crate::summary::Failure::Lost)),
                    said: None,
                    unsent: false,
                },
            )?;
        }
        if limit == 0 || self.world.held {
            return Ok(());
        }
        let Some((_, id)) = self.world.summaries.pending.first() else {
            return Ok(());
        };
        if let Some(at) = self.world.summaries.budget.deadline(limit, now) {
            self.next.insert(KEY, at);
            return Ok(());
        }
        let (runtime, model) = match self
            .world
            .summary_model(|runtime| self.parts.iter().find_map(|p| p.summary_model(runtime)))
        {
            Ok(selection) => selection,
            Err(why) => {
                self.problems.insert(KEY.into(), format!("{id} {why}"));
                return Ok(());
            }
        };
        let request = self.world.summary_request(id, runtime, model, now);
        self.handle(
            now,
            Event::SummaryStarted {
                reservation: request.reservation.clone(),
            },
        )?;
        if self.world.summaries.budget.active.as_ref() == Some(&request.reservation) {
            self.run_effects(now, vec![Effect::Summarize(Box::new(request))])?;
        }
        let budget = &self.world.summaries.budget;
        if budget.active.is_some() || !self.world.summaries.pending.is_empty() {
            self.next
                .insert(KEY, budget.deadline(limit, now).unwrap_or(now));
        }
        Ok(())
    }

    fn resume_schedules(&mut self, now: u64) -> Result<(), String> {
        use crate::schedule_run::Phase;
        let due = self
            .world
            .schedule_runs
            .values()
            .filter(|e| {
                (matches!(e.phase,Phase::Retry(at) if at<=now) || e.phase == Phase::Setup)
                    && self.world.decides(&e.slot.owner)
            })
            .cloned()
            .collect::<Vec<_>>();
        for mut e in due {
            if !self.world.schedule_current(&e) {
                for event in e.finish(crate::schedule::ResultOfRun::Unavailable, now) {
                    self.handle(now, event)?;
                }
                continue;
            }
            if self.world.held
                || self.parts.iter_mut().any(|part| {
                    part.schedule_candidate(&self.world, &e.target, now)
                        .is_err()
                })
            {
                continue;
            }
            if e.phase == Phase::Setup {
                let slot = e.setup_slot();
                if self.reserve(now, &slot).is_ok() && !self.world.requests.contains_key(&slot) {
                    self.handle(now, Event::SlotRequested { slot, ticket: 0 })?;
                }
                continue;
            }
            let effect = Effect::RunSchedule {
                project: e.window.project.clone(),
                run: Box::new(e.run.clone()),
            };
            if self.place(now, &effect).is_err() {
                continue;
            }
            if !self.world.requests.contains_key(&e.slot) {
                self.handle(
                    now,
                    Event::SlotRequested {
                        slot: e.slot.clone(),
                        ticket: 0,
                    },
                )?;
            }
            e.phase = Phase::Preparing;
            self.handle(now, e.event())?;
        }
        Ok(())
    }

    fn admit_schedule(
        &mut self,
        now: u64,
        p: &crate::ids::ProjectId,
        name: &str,
    ) -> Result<bool, String> {
        use crate::schedule::{Action, Change};
        let Some(Effect::RunSchedule { mut run, .. }) = self.world.waiting_schedule(p, name) else {
            return Ok(false);
        };
        if let Action::Milestone(work) = &run.work.action {
            return self.gate_schedule(now, p, name, run.input.due_ms, work);
        }
        if !run.work.action.on_machine() {
            return Ok(true);
        }
        let mut reasons = vec![];
        for m in self.world.schedule_machines(&run) {
            let slot = run.slot(p, m.clone());
            let target = match self.world.schedule_place(p, &run, &m).and_then(|t| {
                for part in &mut self.parts {
                    part.schedule_candidate(&self.world, &t, now)
                        .map_err(|why| format!("{m}: {why}"))?;
                }
                Ok(t)
            }) {
                Ok(t) => t,
                Err(why) => {
                    reasons.push(why);
                    continue;
                }
            };
            let old = &self.world.schedule_queues[p].entries[name].target;
            if old.as_ref() != Some(&target) {
                self.handle(
                    now,
                    Event::ScheduleChanged {
                        project: p.clone(),
                        name: name.to_owned(),
                        change: Box::new(Change::Placed {
                            target: Box::new(target),
                        }),
                    },
                )?;
            }
            run.work.options.insert("machine".into(), m.0.into());
            let effect = Effect::RunSchedule {
                project: p.clone(),
                run,
            };
            match self.place(now, &effect) {
                Ok(_) => return Ok(true),
                Err(why) => {
                    if self.world.requests.contains_key(&slot) {
                        self.schedule_requests.insert(slot);
                    }
                    reasons.push(why);
                    break;
                }
            }
        }
        self.problems
            .insert(crate::schedule::placement_key(p, name), reasons.join(", "));
        Ok(false)
    }

    fn read_began(&self, p: &crate::ids::ProjectId) -> Option<u64> {
        let read = self.parts.iter().find_map(|part| part.open_issues(p))?;
        Some(read.started_ms)
    }

    /// Whether the milestones the waiting run of `name` waits for are empty. It is judged again
    /// only on a newer read of the tracker.
    fn gate_schedule(
        &mut self,
        now: u64,
        p: &crate::ids::ProjectId,
        name: &str,
        due_ms: u64,
        work: &crate::schedule::Handover,
    ) -> Result<bool, String> {
        use crate::schedule_milestone::Gate;
        let key = (p.clone(), name.to_owned());
        let judged = Some(self.read_began(p));
        let held = self.gates.get(&key);
        if held.is_some_and(|held| held.judged == judged) {
            return Ok(false);
        }
        let since_ms = held.map_or(due_ms, |held| held.since_ms);
        let none = crate::schedule::Catalog::new();
        let gate = work.gate(
            self.world.milestones.get(p).unwrap_or(&none),
            since_ms,
            self.parts.iter().find_map(|part| part.open_issues(p)),
        );
        let why = match gate {
            Gate::Ready => {
                self.gates.remove(&key);
                return Ok(true);
            }
            Gate::Unconfirmed(why) => {
                let wanted = self.world.reads_wanted.entry(p.clone()).or_default();
                *wanted = since_ms.max(*wanted);
                self.next.insert(GATE, now);
                why
            }
            Gate::Waits(why) => why,
        };
        self.gates.insert(key, Gated { since_ms, judged });
        let why = crate::schedule::Diagnostic::from(why);
        if self.world.schedule_queues[p].entries[name].waits.as_ref() != Some(&why) {
            self.handle(
                now,
                Event::ScheduleChanged {
                    project: p.clone(),
                    name: name.to_owned(),
                    change: Box::new(crate::schedule::Change::Waits { why }),
                },
            )?;
        }
        Ok(false)
    }

    /// Removes the texts of pruned runs in the batch that removes the runs.
    fn drop_pruned_texts(&mut self, event: &Event) {
        if let Event::ScheduleChanged {
            project, change, ..
        } = event
            && let crate::schedule::Change::Pruned { runs } = &**change
        {
            for key in self.world.pruned_texts(project, runs) {
                self.record_removed(crate::ObjectKey::Text(project.clone(), key));
            }
        }
    }

    /// Keeps the report of a run that wrote none, and prunes the schedule's older runs.
    fn after_schedule_change(&mut self, now_ms: u64, event: &Event, stack: &mut Vec<Step>) {
        use crate::schedule::Change;
        let Event::ScheduleChanged {
            project,
            name,
            change,
        } = event
        else {
            return;
        };
        match &**change {
            Change::Finished { id, .. } => {
                if let Some(e) = self.world.schedule_runs.get(&(project.clone(), *id))
                    && !e.noted()
                    && let Some(key) = e.report.clone()
                {
                    let text = e.summary();
                    self.put_text(project, key, text, now_ms);
                }
            }
            Change::Execution(e) if e.cleaned => {}
            Change::Made { .. } | Change::Sent { .. } => {}
            _ => return,
        }
        stack.extend(self.world.schedule_prune(project, name).map(Step::Event));
    }

    pub(crate) fn advance_schedules(&mut self, now_ms: u64) -> Result<(), String> {
        if self.schedules_changed {
            let queues = &self.world.schedule_queues;
            self.gates.retain(|(p, name), held| {
                held.judged = None;
                let entry = queues.get(p).and_then(|q| q.entries.get(name));
                entry.is_some_and(|e| e.waiting.is_some())
            });
            self.world.reads_wanted.clear();
            for e in self.world.schedule_prunes() {
                self.handle(now_ms, e)?;
            }
            self.schedule_zones = self.world.schedule_zones_needed();
            for e in self.world.configure_schedules(now_ms) {
                self.handle(now_ms, e)?;
            }
            self.schedule_deadline = self.world.schedule_due_ms();
            self.schedules_changed = false;
        }
        if !self.blocked_schedules.is_empty()
            || self
                .gates
                .iter()
                .any(|((p, _), held)| held.judged != Some(self.read_began(p)))
            || self.schedule_deadline.is_some_and(|at| at <= now_ms)
        {
            self.problems
                .retain(|k, _| !k.starts_with("schedule placement "));
            self.blocked_schedules.clear();
            self.schedule_requests.clear();
            for e in self.world.schedule_elapsed(now_ms) {
                self.handle(now_ms, e)?;
            }
            for (project, name) in self.world.schedules_ready(now_ms) {
                if !self.admit_schedule(now_ms, &project, &name)? {
                    let key = (project, name);
                    if !self.gates.contains_key(&key) {
                        self.blocked_schedules.insert(key);
                    }
                    continue;
                }
                if let Some(e) = self.world.request_schedule(&project, &name) {
                    self.handle(now_ms, e)?;
                }
            }
            let reads: BTreeMap<_, _> = self
                .gates
                .keys()
                .map(|(p, _)| (p.clone(), self.read_began(p)))
                .collect();
            self.gates
                .retain(|(p, _), held| held.judged == reads.get(p).copied());
            let stuck: BTreeSet<_> = self
                .blocked_schedules
                .iter()
                .chain(self.gates.keys())
                .cloned()
                .collect();
            self.schedule_deadline = self.world.schedule_deadline(&stuck);
        }
        Ok(())
    }

    /// Ends a batch: asks each part what is due and starts the agents issues are
    /// missing ([`Host::advance`]), and hands out what the batch applied, the
    /// work it decided on, and the time something is next due.
    pub fn flush(&mut self, now_ms: u64) -> Result<Flushed, String> {
        self.advance(now_ms)?;
        let batch = self.take_batch();
        let next_ms = self
            .next
            .values()
            .copied()
            .chain(self.world.investigation_due_ms(now_ms))
            .chain(self.world.analysis_due_ms(now_ms))
            .chain(self.world.outage_due_ms(now_ms))
            .chain(self.world.quota_due_ms(now_ms))
            .chain(self.world.launch_due_ms(now_ms))
            .chain(
                self.refused_places
                    .values()
                    .map(|r| r.at_ms.saturating_add(PLACE_AGAIN_MS)),
            )
            .chain(self.world.step_due_ms(now_ms))
            .chain(self.world.lease_due_ms(now_ms))
            .chain(self.world.milestone_due_ms(now_ms))
            .chain(self.schedule_deadline)
            .min();
        Ok(Flushed {
            batch,
            jobs: std::mem::take(&mut self.queued),
            next_ms,
        })
    }

    /// What was applied since the last batch was taken: its events, and the
    /// objects they changed, found by comparing the world with the copy the
    /// last batch left ([`Snapshot::diff`]).
    pub fn take_batch(&mut self) -> Batch {
        let now_ms = self.world.clock.now_ms;
        let whole = self.wide || now_ms.saturating_sub(self.whole_at_ms) >= WHOLE_DIFF_EVERY_MS;
        let mut changes = if whole {
            self.wide = false;
            self.whole_at_ms = now_ms;
            self.diffs.whole += 1;
            self.snapshot.diff(&self.world)
        } else {
            self.diffs.narrow += 1;
            self.snapshot.diff_client_writes(&self.world)
        };
        let records = std::mem::take(&mut self.record_changes);
        changes.put.extend(records.put);
        changes.removed.extend(records.removed);
        let mut owners = std::mem::take(&mut self.workflow_owners);
        if self.world.claims.is_some() {
            let w = &self.world;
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
    /// failed, keeping what no event carries. Returns the work decided on since
    /// the last flush, which must not run.
    pub fn reload(&mut self, mut world: World) -> Vec<Job> {
        if let Some(watch) = self.tidy_watch.take() {
            watch.permit.revoke();
        }
        self.move_stops
            .retain(|id, _| world.agents.get(id).is_some_and(|a| world.before_move(a)));
        self.creation_reads.clear();
        self.workflow_checks.clear();
        self.refused_prompts.clear();
        self.requested_work.clear();
        let now = &self.world;
        world.checking = now.checking.keys().cloned().map(|id| (id, None)).collect();
        world.catalog = now.catalog.clone();
        world.input_checks = now.input_checks.clone();
        world.instruction_rules = now.instruction_rules.clone();
        world.cost_runtimes = now.cost_runtimes.clone();
        world.native_agents = now.native_agents.clone();
        world.fork_runtimes = now.fork_runtimes.clone();
        world.takes_lessons = now.takes_lessons;
        world.takes_replays = now.takes_replays;
        world.reads_issue_branches = now.reads_issue_branches;
        world.branch_holds.clone_from(&now.branch_holds);
        world.takes_stage_checks = now.takes_stage_checks;
        world.addresses = now.addresses.clone();
        world.terminals = now.terminals.clone();
        world.readers = now.readers.clone();
        world.worktrees = now.worktrees.clone();
        world.daemon_host = now.daemon_host.clone();
        world.here.clone_from(&now.here);
        world.readings = now.readings.clone();
        world.disk_limits.clone_from(&now.disk_limits);
        self.disk_samples.clear();
        self.disk_scope_changed = true;
        world.usage_programs = now.usage_programs.clone();
        world.sign_in_programs = now.sign_in_programs.clone();
        world.clock = now.clock;
        world.claims = now.claims.clone();
        world.drop_undecided_leases();
        world.drop_unkept_lease_terms();
        for part in &mut self.parts {
            part.reloaded(now, &world);
        }
        self.raise_all = true;
        self.relist = true;
        self.schedules_changed = true;
        world.queue_summary_retries(&self.summary_retries);
        self.snapshot = Snapshot::of(&world);
        world.settle_forks();
        self.world = world;
        self.unheld = Default::default();
        self.watch.again();
        self.problems.retain(|key, _| !crate::unheld::listed(key));
        self.restore_summary_problems();
        self.lists = Default::default();
        self.logged.clear();
        self.streams.clear();
        self.parked.clear();
        self.followed_parked.clear();
        self.recover_pieces = true;
        self.recover_flows = true;
        self.refused_places.clear();
        self.recover_discussions = true;
        self.discussion_slots.clear();
        self.rows_out.clear();
        self.rows_asked.clear();
        self.workflow_owners.clear();
        self.record_changes = crate::objects::Changes::default();
        self.record_bodies.clear();
        self.wide = true;
        std::mem::take(&mut self.queued)
    }

    /// Lists what each part says is wrong for it now, under its id.
    fn report_parts(&mut self) {
        self.unheld.report(
            &mut self.world,
            &mut self.problems,
            self.parts.iter_mut().flat_map(|p| p.observations()),
        );
        for part in &self.parts {
            let id = part.id();
            match part.problem() {
                Some(why) => self.problems.insert(id.to_string(), why),
                None => self.problems.remove(id),
            };
        }
    }

    /// Lists as a problem every agent stopped at a prompt, and every agent whose
    /// turn ended in an error, with what the daemon will do about it. Rebuilt on
    /// each batch.
    fn report_blocked(&mut self) {
        self.problems.retain(|k, _| !of_a_stopped_agent(k));
        let person_stops = &self.world.person_stops;
        for agent in self
            .world
            .agents
            .values()
            .filter(|a| !person_stops.contains_key(&a.id))
        {
            let place = || {
                self.world
                    .folder_of(agent)
                    .map_or_else(String::new, |f| format!(" in {}", f.display()))
            };
            if let Some((key, line)) = stopped(&self.world, agent, place) {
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
            effects.into_iter().rev().map(Step::effect).collect(),
        )
    }

    fn offer(&mut self, effect: &Effect, now_ms: u64) -> (&'static str, Outcome) {
        if let Effect::Prepare { folder, issue } = effect
            && let Some(watch) = &self.tidy_watch
            && self
                .world
                .worktree_for(folder, issue)
                .is_some_and(|(_, name)| watch.names.contains(&name))
        {
            watch.permit.revoke();
        }
        if let Effect::Tidy { project, dry_run } = effect {
            let request = match self.world.tidy_request(project, *dry_run) {
                Ok(request) => request,
                Err(why) => return ("host", Outcome::Failed(why)),
            };
            if request.machines.is_empty() {
                return ("host", Outcome::done());
            }
            let mut checks = self
                .parts
                .iter()
                .find_map(|p| p.tidy_sources(&self.world, &request));
            for part in &mut self.parts {
                let outcome = part.tidy(&request, &mut checks);
                if !matches!(outcome, Outcome::NotMine) {
                    if !dry_run && matches!(outcome, Outcome::Later { .. }) {
                        if let Some(prior) = self.tidy_watch.replace(request.watch()) {
                            prior.permit.revoke();
                        }
                        if self.world.claims.is_some() {
                            self.workflow_owners.insert(crate::tidy::stream(project));
                        }
                    }
                    return (part.id(), outcome);
                }
            }
            return ("host", Outcome::NotMine);
        }
        if let Effect::ComparePlan { issue, revision } = effect {
            return (
                "host",
                Outcome::Done {
                    events: vec![Event::PlanCompared {
                        issue: issue.clone(),
                        revision: *revision,
                    }],
                    effects: Vec::new(),
                },
            );
        }
        if let Effect::KeepTexts { project, texts } = effect {
            for (key, text) in &texts.0 {
                self.put_text(project, key.clone(), text.clone(), now_ms);
            }
            return ("host", Outcome::done());
        }
        if let Effect::KeepCaseBody {
            project,
            key,
            diff,
            text,
        } = effect
        {
            let at = crate::ObjectKey::CaseBody(project.clone(), key.clone());
            let held = match self.record_changes.put.get(&at) {
                Some(crate::Object::CaseBody(b)) => b.clone(),
                _ => crate::cases::CaseBody::default(),
            };
            self.record_put(
                at,
                crate::Object::CaseBody(crate::cases::CaseBody {
                    diff: diff.clone().or(held.diff),
                    text: text.clone().or(held.text),
                }),
            );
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
/// asks for here to its end and settles it, for a part's own tests.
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

const GATHER: &str = "stage change";

struct Gathered {
    request: crate::prompt::Request,
    effect: Effect,
    changes: Option<Vec<crate::prompt::Change>>,
}

impl Host {
    fn changes_for(&self, effect: &Effect) -> Option<Vec<crate::prompt::Request>> {
        use crate::model::Role;
        let (issue, role) = match effect {
            Effect::StartReview { issue, .. } => (issue, Role::Reviewer),
            Effect::Brief { issue, agent } => {
                let a = self.world.agents.get(agent)?;
                if !matches!(a.role, Role::Reviewer | Role::Arbiter) || !a.awaits_brief() {
                    return None;
                }
                (issue, a.role)
            }
            Effect::StartAgent {
                issue,
                role: role @ (Role::Reviewer | Role::Arbiter),
                ..
            } => (issue, *role),
            _ => return None,
        };
        let i = self.world.issues.get(issue)?;
        if i.pulls.is_empty() {
            return None;
        }
        let mut pass = crate::workflow::Pass::default();
        let flow = pass.flow(&self.world, issue);
        let stages: Vec<_> = match effect {
            Effect::Brief { agent, .. } => self
                .world
                .agents
                .get(agent)?
                .stage
                .clone()
                .into_iter()
                .collect(),
            _ => i
                .active_reviews()
                .filter(|r| {
                    !r.pre_worktree
                        && flow.is_none_or(|def| def.control.allows(&r.stage))
                        && match effect {
                            Effect::StartReview { round, .. } => {
                                r.round == *round && !r.arbitrating
                            }
                            _ => r.arbitrating == (role == Role::Arbiter),
                        }
                })
                .map(|r| r.stage.clone())
                .collect(),
        };
        let stages = if stages.is_empty() {
            vec![
                self.world
                    .launch_stage(issue, role)
                    .unwrap_or_else(|| "review".into()),
            ]
        } else {
            stages
        };
        Some(
            stages
                .into_iter()
                .filter_map(|stage| {
                    let round = i
                        .review_for(Some(&stage))
                        .map_or(i.round.max(1), |r| r.round);
                    self.world.change_request(i, &stage, round)
                })
                .collect(),
        )
    }

    fn wait_for_change(&mut self, effect: &Effect) -> bool {
        let Some(requests) = self.changes_for(effect) else {
            return false;
        };
        let mut waiting = false;
        for request in requests {
            waiting |= self.gather_change(effect, request);
        }
        waiting
    }

    fn gather_change(&mut self, effect: &Effect, request: crate::prompt::Request) -> bool {
        if let Some(g) = self.world.gathered.get(&request.key())
            && g.request == request
        {
            return g.changes.is_none();
        }
        let read = self.change_reader(&request);
        self.world.gathered.insert(
            request.key(),
            crate::prompt::Gather {
                request: request.clone(),
                changes: None,
            },
        );
        let effect = effect.clone();
        let lost = (request.clone(), effect.clone());
        let run = move || Gathered {
            request,
            effect,
            changes: Some(read()),
        };
        if !self.deferred {
            self.finish_gather(run());
            return false;
        }
        self.watch.started(GATHER, true);
        self.queued.push(Job {
            part: GATHER,
            origin: Origin::of_due(),
            work: Work::blocking_or(run, move |_| Gathered {
                request: lost.0,
                effect: lost.1,
                changes: None,
            }),
        });
        true
    }

    fn finish_gather(&mut self, result: Gathered) {
        let Gathered {
            request,
            effect,
            changes,
        } = result;
        let issue = &request.issue;
        if !self
            .world
            .gathered
            .get(&request.key())
            .is_some_and(|g| g.request == request && g.changes.is_none())
        {
            return;
        }
        self.world.gathered.remove(&request.key());
        if self.world.held
            || !self.world.acts_on(&effect)
            || self.world.waits_for_person(&effect)
            || self.world.waits_for_scope(&effect)
            || !self
                .changes_for(&effect)
                .is_some_and(|v| v.contains(&request))
        {
            return;
        }
        let Some(changes) = changes else { return };
        let key = format!("change for {issue}");
        self.set_problem(
            &key,
            changes.iter().find_map(|change| change.problem(&request)),
        );
        self.world.gathered.insert(
            request.key(),
            crate::prompt::Gather {
                request,
                changes: Some(std::sync::Arc::new(changes)),
            },
        );
    }

    pub(crate) fn change_reader(&self, request: &crate::prompt::Request) -> crate::prompt::Read {
        self.parts
            .iter()
            .find_map(|p| p.gather(&self.world, request))
            .unwrap_or_else(|| {
                let request = request.clone();
                Box::new(move || request.unavailable("no part in this build reads changes"))
            })
    }
}
