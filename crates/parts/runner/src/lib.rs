//! Runners: where agent sessions run. A runner starts a labelled terminal, sends
//! it text, reads its screen, stops it, and reports how each terminal's status
//! changes through its [`Feed`]. The part calls runners only from [`Work`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
#[cfg(test)]
use temet_work_core::Commands as _;

use temet_work_world::brief;
use temet_work_world::corpus::{Dir, Rule, Subject};
use temet_work_world::ids::{AgentId, FolderId, IssueId, MachineId, ProjectId};
use temet_work_world::launch::{AGENT_VAR, InputCheck, Launch, PERSON_VAR, ResumeRun, SECRET_VAR};
use temet_work_world::model::{
    Account, AgentState, BranchHold, DiskReading, FolderKind, Reading, Role,
};
use temet_work_world::records::TEXT_BYTES;
use temet_work_world::review_requests::ReviewRead;
use temet_work_world::sender::Digest;
use temet_work_world::settings::{Choice, Scope};
use temet_work_world::tests_changed::BugRun;
use temet_work_world::unheld::Observation;
use temet_work_world::work_health::{TreeSample, Worktree};
use temet_work_world::world::LOCAL;
use temet_work_world::{Answer, Due, Effect, Event, Note, Outcome, Part, Work, World};

/// The core types this contract uses, re-exported so services need no other crate.
pub use temet_work_world::launch::Program;
pub use temet_work_world::work::Wake;

mod after_merge;
pub mod bug_test;
mod case;
pub mod corpus;
pub mod deliver;
pub mod disk;
pub mod errored;
pub mod fake;
mod merge_check;
pub mod prepare;
mod project_of;
pub mod project_reads;
mod prompt;
mod quota_turn;
mod readiness;
pub mod rebase;
pub mod schedule;
pub mod stage_check;
mod stage_run;
mod startup;
pub mod tidy;
pub mod unpushed;
mod warm;
pub mod wire;

/// What the daemon types into an agent whose turn ended on a usage limit, once
/// its wait is over ([`temet_work_world::model::Agent::continue_ms`]).
pub const CONTINUE: &str = "continue";

/// How long the runner part waits after a failed stop before it tries again,
/// the delay doubling after each consecutive failure up to thirty minutes.
pub const STOP_AGAIN_MS: u64 = 60_000;

/// Consecutive operation failures double their wait, up to thirty minutes.
const RETRY_MAX_MS: u64 = 30 * 60_000;

fn retry_delay(base: u64, failures: u32) -> u64 {
    base.saturating_mul(1u64 << failures.saturating_sub(1).min(31))
        .min(RETRY_MAX_MS)
}

/// How long the runner part waits after a terminal failed to start on a runner
/// and machine before it starts another there, the delay doubling after each
/// failure up to thirty minutes.
pub const START_AGAIN_MS: u64 = 60_000;

/// How long the runner part waits after a work folder's preparation for an
/// issue failed, or found a main folder not clean, before it prepares that
/// folder for that issue again, doubling after each failure up to thirty minutes.
pub const PREPARE_AGAIN_MS: u64 = 60_000;

const FETCH_LOCK_RETRIES: usize = 3;
const FETCH_LOCK_WAITS: [Duration; FETCH_LOCK_RETRIES] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
];

struct HeldBranch {
    machine: MachineId,
    hold: BranchHold,
    next_ms: u64,
}

/// The initial wait before sending again. Busy input waits until a new idle
/// report or this delay; unreachable delivery doubles it and stops after
/// three attempts. A possibly delivered message is never automatically retried.
pub const SEND_AGAIN_MS: u64 = 30_000;

/// A known-safe delivery failure gets at most three attempts.
const SEND_ATTEMPTS: u32 = 3;

struct SendFailure {
    count: u32,
    reason: String,
    issue: Option<IssueId>,
    again: Option<u64>,
}

/// How long after a try to open a runner's feed ([`Runner::follow`]) the next
/// try waits. Each failed try doubles the wait, up to [`FOLLOW_AGAIN_MAX_MS`];
/// one that opens the feed brings it back to this.
pub const FOLLOW_AGAIN_MS: u64 = 5_000;

/// The longest the part waits between tries to open a feed that stays closed.
pub const FOLLOW_AGAIN_MAX_MS: u64 = 60_000;

/// How long after the runner part asked for a live agent's reading it asks
/// again ([`World::usage_programs`]).
pub const READ_USAGE_EVERY_MS: u64 = 60_000;

/// How often the free space on each machine's work disk is read: a disk fills
/// over minutes, not seconds.
pub const READ_DISK_EVERY_MS: u64 = 60_000;

/// How often each declared account's sign-in is checked: ten minutes. A
/// sign-in is lost or made by a person, rarely, and each check starts the
/// runtime's own status command on the account's machine.
pub const CHECK_SIGN_IN_EVERY_MS: u64 = 10 * 60_000;

/// How many times `remind_after` an idle agent is held as starting before it
/// is listed under Problems as never reported working: thirty minutes at the
/// default ten. See [`Runners::remind`].
const STARTING_FOR: u64 = 3;

/// A terminal, by the id its runner gave it.
#[derive(
    Clone,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub struct TerminalId(pub String);

impl fmt::Display for TerminalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What to start, where, and how to label it.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Start {
    /// The program.
    pub program: Program,
    /// The folder it starts in.
    pub cwd: PathBuf,
    /// Labels, such as `item` and `role`, so updates can be told apart. They are
    /// set when the terminal starts, so its first update already carries them.
    pub labels: BTreeMap<String, String>,
    /// The machine, when the runner reaches more than one.
    pub machine: Option<String>,
}

/// A terminal's status.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum Status {
    /// Between turns. A runner that tells "idle" from "done" reports both as this:
    /// neither means the agent is ready for its next task, only that a turn ended.
    Between,
    /// In a turn.
    Working,
    /// Stopped at a prompt; typing into it would answer the prompt.
    Blocked {
        /// What kind of prompt, as the runner names it (`question`, `permission`).
        kind: String,
    },
    /// The turn ended in an error, such as a usage limit. This is not a prompt:
    /// typing starts a new turn.
    Error {
        /// What the runner says about the error, when it says anything.
        message: Option<String>,
    },
    /// The program ended by itself, or the terminal was stopped or removed.
    Gone,
    /// The program was lost, as to a signal or a reboot, and a shell has taken
    /// or is taking its place in the terminal.
    Lost,
    /// The program reports no status, as a plain shell does.
    Unknown,
}

/// A change in one terminal.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Update {
    /// The terminal.
    pub terminal: TerminalId,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
    /// Its status now.
    pub status: Status,
    /// What the agent says it is doing, when it says.
    pub doing: Option<String>,
    /// How many turns the terminal has finished, as its runner counts them: the count
    /// goes up each time the status leaves working, and belongs to the runner, so it
    /// outlives a daemon restart. `None` from a runner that does not count them.
    pub turns: Option<u64>,
}

/// A terminal's status as its runner read it for one call ([`Runner::status`]).
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Seen {
    /// Its status.
    pub status: Status,
    /// How many turns it has finished, counted as [`Update::turns`] is.
    pub turns: Option<u64>,
}

/// What a send that typed its text and pressed Enter saw the program do.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum Delivery {
    /// The program started a turn.
    Started,
    /// The program did not start a turn within the runner's wait: the text may
    /// still be in its input box.
    NotStarted,
    /// The program reports no status, so the runner cannot tell.
    Unknown,
}

/// Why a runner call failed.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum RunnerError {
    /// The terminal is at a prompt; nothing was typed.
    Blocked,
    /// The terminal is in a turn and the send asked for idle only; nothing was typed.
    Busy,
    /// The terminal's program has ended.
    Gone,
    /// No such terminal.
    Unknown(TerminalId),
    /// This service does not do this yet; the text says what is missing.
    NotBuilt(String),
    /// The runner could not be reached, so nothing was sent and the call changed nothing;
    /// the text says why. A call that may have reached the runner before it failed is
    /// [`RunnerError::Other`].
    Unreached(String),
    /// Anything else, as the runner reported it.
    Other(String),
}

impl fmt::Display for RunnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blocked => f.write_str("the terminal is at a prompt; nothing was typed"),
            Self::Busy => f.write_str("the terminal is in a turn; nothing was typed"),
            Self::Gone => f.write_str("the terminal's program has ended"),
            Self::Unknown(t) => write!(f, "no terminal {t}"),
            Self::NotBuilt(what) => write!(f, "not built yet: {what}"),
            Self::Unreached(e) | Self::Other(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for RunnerError {}

/// One runner, added by a service. The part calls it from work only, several
/// calls at once, so a runner keeps what its calls share safe itself.
pub trait Runner: Send + Sync {
    /// Whether successful starts and closes should retain terminal evidence.
    fn tracks_terminals(&self) -> bool {
        false
    }

    fn start_with_core(&self, start: &Start) -> Result<(TerminalId, Option<String>), RunnerError> {
        self.start(start).map(|terminal| (terminal, None))
    }

    /// Inspect this machine's live inventory once and act only on proved launches.
    fn tidy_terminals(
        &self,
        _on: Option<&str>,
        _terminals: &[temet_work_world::tidy::Terminal],
        _dry_run: bool,
    ) -> Result<tidy::Terminals, RunnerError> {
        Err(RunnerError::Other("terminal cleanup is not offered".into()))
    }

    /// A short, stable id: the name of the service that adds it (`herdr`).
    fn id(&self) -> &'static str;

    /// Whether this is the runner used when no setting names one. The build's
    /// first default one wins.
    fn is_default(&self) -> bool {
        false
    }

    /// Starts a program in a new labelled terminal. A start that fails after it
    /// may have reached the runner is [`RunnerError::Other`].
    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError>;

    /// Runs `program` to its end on `machine` (this one when `None`), with no
    /// terminal and no shell, and returns its standard output. A program that cannot
    /// start, exits nonzero or runs out of time is an error that says why in one line.
    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        let _ = (machine, program);
        Err(RunnerError::NotBuilt(
            "running a program to its end without a terminal".into(),
        ))
    }

    /// Runs `program` as [`Runner::exec`] does, giving it up to `limit` to finish.
    /// A runner whose `exec` has no limit of its own runs it with `exec`.
    fn exec_within(
        &self,
        machine: Option<&str>,
        program: &Program,
        limit: Duration,
    ) -> Result<String, RunnerError> {
        let _ = limit;
        self.exec(machine, program)
    }

    /// Types `text`, presses Enter and says whether a turn started ([`Delivery`]). A
    /// terminal at a prompt refuses with [`RunnerError::Blocked`], and with `only_if_idle`
    /// one in a turn refuses with [`RunnerError::Busy`]; a refusal types nothing.
    fn send(
        &self,
        terminal: &TerminalId,
        text: &str,
        only_if_idle: bool,
    ) -> Result<Delivery, RunnerError>;

    /// Presses Enter, typing nothing else: for text a send left in the
    /// program's input box. The default does not.
    fn enter(&self, terminal: &TerminalId) -> Result<(), RunnerError> {
        let _ = terminal;
        Err(RunnerError::NotBuilt("pressing Enter on its own".into()))
    }

    /// The visible screen, as text. Cheap; history is not included.
    fn screen(&self, terminal: &TerminalId) -> Result<String, RunnerError>;

    /// The terminal's status now, read where the terminal runs. One on a machine the
    /// runner has lost is an error, whatever it last reported. The default reads none.
    fn status(&self, terminal: &TerminalId) -> Result<Seen, RunnerError> {
        let _ = terminal;
        Err(RunnerError::NotBuilt("reading a terminal's status".into()))
    }

    /// Ends the terminal's program and removes the terminal.
    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError>;

    /// Opens what brings this runner's updates into its feed when it is not open,
    /// such as an event subscription. A runner whose updates need nothing opened
    /// does nothing.
    fn follow(&self) -> Result<(), RunnerError> {
        Ok(())
    }

    /// Where this runner's updates come in, read on the daemon's loop while a call
    /// may be running: it touches only what the runner's own thread fills, never
    /// what a call holds.
    fn feed(&self) -> Arc<dyn Feed>;
}

/// What a runner has seen, read without its calls ([`Runner::feed`]): every
/// method returns at once and waits on nothing a runner call holds.
pub trait Feed: Send + Sync {
    /// The updates since the last call, oldest first.
    fn updates(&self) -> Vec<Update>;

    /// The terminals it has listed in full since the last call, each with its
    /// labels, if it has. A runner lists every terminal it holds when it connects,
    /// and a terminal that is not on the list is gone.
    fn listed(&self) -> Option<Vec<Update>> {
        None
    }

    /// The latest status of `terminal` among the updates `updates` has not handed
    /// back yet, read without taking them, as [`latest_of`] picks it. `None` when
    /// it holds none for the terminal.
    fn latest(&self, terminal: &TerminalId) -> Option<Status> {
        let _ = terminal;
        None
    }

    /// What stops the runner from reporting updates now, such as a terminal
    /// service it cannot reach.
    fn problem(&self) -> Option<String> {
        None
    }

    /// Whether its updates are coming in. While it says no, the part opens
    /// them with [`Runner::follow`].
    fn following(&self) -> bool {
        true
    }

    /// Takes the wake the runner's own thread calls after it brings an update
    /// or a list in, and when it stops bringing them, so the part takes them
    /// in at once. A feed filled only by the runner's calls ignores it.
    fn wake_with(&self, wake: Wake) {
        let _ = wake;
    }
}

/// The status [`Feed::latest`] answers for `terminal` from `updates`, oldest
/// first: the first that ends the terminal, gone or lost, else the newest.
/// `None` when none is `terminal`'s.
pub fn latest_of(updates: &[Update], terminal: &TerminalId) -> Option<Status> {
    let mut newest = None;
    for u in updates.iter().filter(|u| &u.terminal == terminal) {
        if matches!(u.status, Status::Gone | Status::Lost) {
            return Some(u.status.clone());
        }
        newest = Some(&u.status);
    }
    newest.cloned()
}

/// A runner, shared with the work that calls it. Work that panics brings its
/// part a failed call ([`Work::blocking_or`]), so nothing stays in flight.
type Held = Arc<dyn Runner>;

/// The error a call that panicked fails with: it may have reached the
/// runner.
fn panicked(why: String) -> RunnerError {
    RunnerError::Other(why)
}

/// A runner in the part.
struct Adapter {
    id: &'static str,
    default: bool,
    /// Its calls that change something, as the wire names them, which a read-only run may
    /// not make.
    acts: BTreeSet<String>,
    /// Its calls, for work.
    runner: Held,
    /// What it has seen, for the loop.
    feed: Arc<dyn Feed>,
    /// Whether work is opening its feed.
    following: bool,
    /// When its feed may next be opened.
    follow_again_ms: u64,
    /// How long the next failed try will make it wait.
    follow_delay_ms: u64,
}

/// Text waiting for an agent to finish its turn.
struct Message {
    /// Its number, by which its send's result finds it.
    id: u64,
    agent: String,
    /// The issue it is about; none for an investigator's.
    issue: Option<IssueId>,
    text: String,
    /// Whether it is what the issue's stage needs the agent to hear, so its
    /// arrival counts as told. A reminder does not.
    tells: bool,
    /// For a message that tells: the count of events the world had applied
    /// when it was written, so its arrival marks the notes heard up to there
    /// and a note written while it waits goes in the next message. 0 otherwise.
    upto: u64,
    /// Whether it is the brief for the issue a person moved its agent to
    /// ([`Effect::Brief`]), so its arrival is reported as
    /// [`Event::Briefed`].
    briefs: bool,
    /// For a message from another agent of its issue (`temet-work tell`):
    /// its number on the issue, so its arrival is reported as
    /// [`Event::MessageHeard`].
    hears: Option<u32>,
    /// Whether its send is running. It stays queued until the send comes
    /// back, so the same message asked for again is not queued twice.
    sending: bool,
    /// A verdict request expires with its review step.
    review: Option<ReviewRead>,
    prompt: Option<Box<temet_work_world::prompt::Prompt>>,
    reminder: bool,
}

/// The count of reminders to an agent its issue waits on.
#[derive(Clone)]
struct Count {
    /// When its clock last started: when the count began (at the error, after
    /// a retry that recovered), or the last reminder.
    since: u64,
    /// The reminders sent.
    nudges: u32,
    /// What the latest `due` saw the agent doing.
    saw: Saw,
    /// Whether the agent is held as starting: idle, and neither seen working nor
    /// reported by its runner to have finished a turn. Such a count is never
    /// reminded or stopped.
    starting: bool,
    /// Whether it has been held as starting for `remind_after` ×
    /// [`STARTING_FOR`] or longer, so it is listed under Problems as never
    /// reported working.
    never_worked: bool,
    /// When the stop after the last reminder last failed. It is tried again
    /// after a growing delay beginning at [`STOP_AGAIN_MS`].
    last_try_ms: Option<u64>,
    checked_checkout: bool,
    stop_failures: u32,
    /// Why that try failed.
    refusal: Option<RunnerError>,
    /// Whether a refused try of that stop may have reached the runner: any
    /// refusal but [`RunnerError::Unreached`]. Once set it stays set.
    may_have_stopped: bool,
    /// Whether the read of its terminal for a stall question is running.
    stalling: bool,
}

/// What an agent's issue had moved to ([`World::movement`]) at the agent's last
/// reminder, kept after its count is dropped.
#[derive(Clone, Copy)]
struct Reminded {
    moved: u64,
    /// Whether the read of its terminal for a stall question failed at this
    /// movement, so the next reminder is an ordinary one.
    read_failed: bool,
}

/// A stop the loop asked for ([`Effect::StopAgent`]) whose last try failed.
struct Refused {
    failures: u32,
    /// When that try came back.
    at_ms: u64,
    /// Why it failed.
    why: String,
    /// Whether any refused try of it may have reached the runner: any refusal but
    /// [`RunnerError::Unreached`].
    reached: bool,
}

/// A terminal that failed to start, which holds back the next start on its
/// runner and machine ([`START_AGAIN_MS`]).
#[derive(Clone)]
struct Failure {
    failures: u32,
    /// When the start came back.
    at_ms: u64,
    /// Why it failed.
    why: String,
}

impl Failure {
    fn next(&self, base: u64) -> u64 {
        self.at_ms.saturating_add(retry_delay(base, self.failures))
    }
}

/// What a problem line says of an operation that is tried again.
fn retried(operation: String, f: &Failure, base: u64) -> String {
    format!(
        "{operation}: {}; failed {} time(s), next attempt at {} ms",
        f.why,
        f.failures,
        f.next(base)
    )
}

fn remember_failure<K: Ord>(map: &mut BTreeMap<K, Failure>, key: K, now_ms: u64, why: &str) {
    let failures = map.get(&key).map_or(1, |f| f.failures.saturating_add(1));
    map.insert(
        key,
        Failure {
            at_ms: now_ms,
            why: why.into(),
            failures,
        },
    );
}

/// How a stop that ended an agent's session went.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// The runner stopped the terminal.
    Stopped,
    /// The runner answered that the terminal was gone or unknown: there was
    /// nothing for the stop to end.
    NotThere,
}

/// What a `due` saw an agent with a [`Count`] doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Saw {
    /// Between turns.
    Idle,
    /// Stopped on an error that is not a usage limit.
    Errored,
    /// In a turn that followed a reminder and an error, first seen working by the
    /// `due` at `from`. The count is kept until the turn shows how it ends.
    Retrying { from: u64 },
}

/// Which stop a stop's work is.
#[derive(Clone, Copy)]
enum Stop {
    /// One the loop asked for ([`Effect::StopAgent`]).
    Asked,
    /// One the loop asked for, tried again after it failed. `lost_before` is
    /// whether the runner's feed held a loss of the terminal just before it,
    /// and `spared` whether no refused try may have caused one.
    Again { lost_before: bool, spared: bool },
    /// The stop after an agent's last reminder, with `lost_before` and
    /// `spared` as for [`Stop::Again`].
    Reminded { lost_before: bool, spared: bool },
    /// The terminal of an agent that has ended, so nothing stays under its
    /// labels.
    Ended,
}

/// What a send's work typed.
#[derive(Clone, Copy)]
enum Sending {
    /// The queued message with this number.
    Message(u64),
    /// [`CONTINUE`], due at `at`.
    Continue { at: u64 },
}

/// What a runner call brought back, for [`Part::settled`].
enum Called {
    First(String, TerminalId, startup::Attempt),
    Checked(u64, readiness::ResultOfCheck),
    Cleaned(String, bool, Option<String>),
    StageRun {
        key: stage_run::Key,
        result: Result<String, RunnerError>,
    },
    StageWork {
        key: stage_check::Key,
        result: Result<String, RunnerError>,
    },
    Unpushed {
        agent: AgentId,
        result: Result<String, RunnerError>,
    },
    MergeCheck {
        key: merge_check::CheckKey,
        result: Result<String, RunnerError>,
    },
    AfterMerge {
        key: String,
        project: ProjectId,
        commit: String,
        result: Result<String, RunnerError>,
    },
    Opened {
        events: Vec<Event>,
        reviewer: temet_work_world::ids::AgentId,
        heads: BTreeMap<temet_work_world::ids::ProjectId, String>,
        result: Result<String, RunnerError>,
    },
    /// What the program that checks an account's sign-in printed, or why it
    /// could not run.
    SignIn {
        account: Account,
        result: Result<String, RunnerError>,
    },
    /// A try to open the runner's feed has ended.
    Followed {
        runner: usize,
    },
    /// An agent's terminal started, or why not.
    Started {
        agent: String,
        runner: usize,
        machine: Option<String>,
        result: StartedTerminal,
        prompt: Option<prompt::Prompt>,
        /// For a start that was to resume a session: whether it did, or why
        /// the fresh program started instead.
        resumed: Option<Result<(), String>>,
        /// The machine and checkout whose readers' folder was made ready first.
        readers_ready: Option<(MachineId, String)>,
        /// How removing the old readers' folder went, when that step ran
        /// ([`ReadersPrep::cleanup`]).
        old_readers: Option<Result<(), String>>,
    },
    /// A reader's folder on a machine could not be made a worktree of the
    /// checkout there, so its agent did not start.
    ReadersUnprepared {
        agent: String,
        checkout: (MachineId, String),
        why: String,
    },
    /// A stop of an agent's terminal.
    Stopped(Stopped),
    /// A send to an agent's terminal.
    Sent(Sent),
    /// The line naming the error on the screen of a terminal whose turn ended
    /// in one, read for the `due` at `seen_ms` that took the error in, which
    /// gave it the number `read`.
    Read {
        agent: String,
        read: u64,
        seen_ms: u64,
        line: String,
    },
    /// The screen of the terminal of an agent reminded again with no movement on
    /// its issue since its last reminder, read when the issue's movement was `moved`.
    Stalled {
        agent: String,
        moved: u64,
        screen: Result<String, RunnerError>,
    },
    /// The status of the terminal of an agent whose turn may open its account.
    QuotaTurn {
        agent: String,
        read: u64,
        result: Result<Seen, RunnerError>,
    },
    /// What the program that reads an agent's session printed, or why it
    /// could not run.
    Usage {
        agent: String,
        review: Option<ReviewRead>,
        result: Result<String, RunnerError>,
    },
    /// What the program that reads a machine's work disk printed, asked at
    /// `read_ms`, or why it could not run.
    Disk {
        machine: MachineId,
        trees: Vec<Worktree>,
        read_ms: u64,
        result: Result<String, RunnerError>,
    },
    /// A work folder's preparation for an issue.
    Prepared(Prepared),
    /// A run of a plan's bug test: what its program printed, or why it could
    /// not run.
    BugTested(BugTested),
    /// The folder of a bug test whose program ended badly, put back: what the
    /// program that puts it back printed, or why it could not run, with why
    /// the test's own program ended badly.
    BugRestored {
        tested: BugTested,
        why: String,
        result: Result<String, RunnerError>,
    },
    /// A run of an eval case's tests: what its program printed, or why it
    /// could not run.
    CaseTested(case::CaseTested),
    /// The case worktree of a case whose program ended badly, put back: what
    /// the program that puts it back printed, or why it could not run, with
    /// why the case's own program ended badly.
    CaseRestored {
        tested: case::CaseTested,
        why: String,
        result: Result<String, RunnerError>,
    },
    /// What the program that lists a config folder's instruction files
    /// printed, or why it could not run.
    Config {
        subject: Subject,
        project: ProjectId,
        machine: MachineId,
        dir: Dir,
        result: Result<String, RunnerError>,
    },
    /// A main folder's switch back to its default branch: what its program
    /// printed, or why it could not run.
    SwitchedBack {
        machine: MachineId,
        path: String,
        result: Result<String, RunnerError>,
    },
    /// A worktree's removal: what its program printed, or why it could not run.
    Removed {
        project: ProjectId,
        folder: FolderId,
        machine: MachineId,
        path: String,
        result: Result<String, RunnerError>,
    },
    /// A readers' worktree's removal: what its program printed, or why it could
    /// not run.
    ReadersRemoved {
        machine: MachineId,
        path: String,
        result: Result<String, RunnerError>,
    },
}

/// A declared account's sign-in check, as [`Runners::check_sign_ins`] keeps it.
struct SignInCheck {
    /// When it was last asked.
    asked_ms: u64,
    /// The program asked then.
    program: Program,
    /// What the last check that came back found: `Err` with the line to list
    /// under Problems. `None` before the first comes back.
    found: Option<Result<Option<Vec<String>>, String>>,
    retry: Option<Failure>,
}

fn default_probe(account: &Account) -> Program {
    Program {
        argv: vec![
            "temet-work".into(),
            "signed-in".into(),
            account.runtime.clone(),
        ],
        env: vec![],
    }
}

/// What an account's sign-in check found, from what its program printed: one
/// [`temet_work_world::launch::SignIn`] as JSON. Only that answer saying no is
/// "not signed in"; anything else is a check that could not be made.
fn sign_in_found(result: Result<String, RunnerError>) -> Result<Option<Vec<String>>, String> {
    let out = result.map_err(|e| format!("cannot check the sign-in: {e}"))?;
    let line = out
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    match serde_json::from_str::<temet_work_world::launch::SignIn>(line.trim()) {
        Ok(s) if s.signed_in => Ok(s.plugins),
        Ok(s) => Err(s.why.map_or_else(
            || "not signed in".to_string(),
            |why| format!("not signed in: {why}"),
        )),
        Err(_) => Err(format!(
            "cannot check the sign-in: its check printed {:?}, not its answer",
            line.chars().take(120).collect::<String>()
        )),
    }
}

/// A work folder's preparation for an issue that came back: the verdict of
/// its git program, and of the setup after it when that one was done, or why
/// one of them could not run. `None` when a program printed no verdict.
#[derive(Clone)]
struct Prepared {
    revision: u64,
    created: Option<String>,
    seen: Vec<Observation>,
    folder: FolderId,
    issue: IssueId,
    machine: MachineId,
    path: String,
    result: Result<Option<prepare::Said>, RunnerError>,
}

/// A run of a plan's bug test for review round `round` of `issue`, in the
/// work folder at `path` on `machine`, that came back.
#[derive(Clone)]
struct BugTested {
    issue: IssueId,
    round: u8,
    command: String,
    /// The merge base and head it was asked to run at; the base is empty when
    /// the program finds it.
    base: String,
    head: String,
    runner: usize,
    machine: MachineId,
    path: String,
    /// The person's checkout the folder is a worktree of, whose lock a fetch
    /// holds.
    checkout: Option<String>,
    result: Result<String, RunnerError>,
}

/// A stop of an agent's terminal that came back.
struct Stopped {
    agent: String,
    runner: usize,
    terminal: TerminalId,
    stop: Stop,
    result: Result<(), RunnerError>,
}

/// A send to an agent's terminal that came back. `heard` is how many updates
/// of the agent had been taken in when it began.
struct Sent {
    agent: String,
    terminal: TerminalId,
    what: Sending,
    heard: u64,
    result: Result<deliver::Delivered, RunnerError>,
}

/// The sends to one agent held in a row because its input box held text or a
/// dialog was open ([`deliver::How::Held`]).
struct Hold {
    /// How many in a row.
    count: u32,
    /// Why the last one was held.
    reason: String,
    /// Whether the last one was a [`CONTINUE`], which waits in no outbox.
    continues: bool,
    issue: Option<IssueId>,
}

/// The earliest time after `now` that something is due, for [`Due::next_ms`]:
/// a time that has come is not one to wait for.
struct Next {
    now: u64,
    at: Option<u64>,
}

impl Next {
    fn after(now: u64) -> Self {
        Self { now, at: None }
    }

    fn at(&mut self, t: u64) {
        if t > self.now {
            self.at = Some(self.at.map_or(t, |a| a.min(t)));
        }
    }
}

#[derive(Default)]
struct Terminals {
    held: BTreeMap<String, (usize, TerminalId)>,
    changes: BTreeMap<AgentId, Option<String>>,
}

impl std::ops::Deref for Terminals {
    type Target = BTreeMap<String, (usize, TerminalId)>;
    fn deref(&self) -> &Self::Target {
        &self.held
    }
}

impl Terminals {
    fn insert(&mut self, agent: String, entry: (usize, TerminalId)) {
        if self.held.get(&agent) != Some(&entry) {
            self.changes
                .insert(AgentId::new(&agent), Some(entry.1.0.clone()));
            self.held.insert(agent, entry);
        }
    }
    fn remove(&mut self, agent: &str) {
        if self.held.remove(agent).is_some() {
            self.changes.insert(AgentId::new(agent), None);
        }
    }
}

/// The runner part: the runners compiled into this build, in the order they
/// were added. It starts agents' programs in labelled terminals, turns runner
/// updates into agent events, and delivers text to an agent between its turns.
#[derive(Default)]
pub struct Runners {
    /// Which machines this daemon runs programs on, from the world the part last saw.
    reach: temet_work_world::here::Reach,
    observations: Vec<Observation>,
    schedules: schedule::Schedules,
    warms: warm::Warms,
    /// The warm session each starting agent is to be a fork of.
    forking: BTreeMap<String, String>,
    tidying: Option<u64>,
    prompt_dir: Option<PathBuf>,
    first: BTreeMap<String, startup::Pending>,
    checks: readiness::Checks,
    adapters: Vec<Adapter>,
    /// Each agent's terminal: the runner that holds it and its id there.
    terminals: Terminals,
    /// Text waiting for its agent to finish a turn.
    outbox: Vec<Message>,
    /// Agents started since the runner last listed its terminals: a list taken
    /// before they started does not have them.
    started_here: BTreeSet<String>,
    /// The reminder count of each idle or errored agent its issue waits on.
    counts: BTreeMap<String, Count>,
    unpushed: BTreeMap<String, unpushed::Wait>,
    turns: BTreeMap<String, u64>,
    /// The turn each agent's terminal last reported working on.
    working: BTreeMap<String, quota_turn::Watch>,
    /// What each agent's issue had moved to when the agent was last reminded.
    reminded: BTreeMap<String, Reminded>,
    /// Whether each agent whose terminal has reported to this daemon is past
    /// starting: the terminal has reported working or an error, or its runner a
    /// finished turn.
    begun: BTreeMap<String, bool>,
    /// Agents whose terminal this daemon has stopped, so the update saying
    /// it is gone is not taken for a terminal left behind.
    stopped: BTreeSet<String>,
    /// The terminals of ended agents whose stop failed: the runner that holds
    /// each and when it was last tried.
    unstopped: BTreeMap<String, (usize, TerminalId, u64, u32)>,
    /// The agents whose stop the loop asked for ([`Effect::StopAgent`]) and whose
    /// last try failed, each tried again after its growing delay until the stop
    /// works or its runner says the terminal is gone or unknown.
    refused: BTreeMap<String, Refused>,
    /// The stage and seat of each pending terminal start, keyed by agent.
    starting: BTreeMap<String, Option<String>>,
    /// Starts cancelled before their terminal returned.
    cancelled_starts: BTreeSet<String>,
    /// The agents whose start is to resume an earlier agent's session: that
    /// agent, the session's id and the numbers of the messages the resume was
    /// started to hear, until the start comes back.
    resuming: BTreeMap<String, (AgentId, String, Vec<u32>)>,
    /// The agents whose terminal resumed a session and has not yet shown it is
    /// past starting. One that ends before it does is reported as not started.
    resumed: BTreeSet<String>,
    /// The agents recorded as not started whose start reached the runner and
    /// failed with no answer: a terminal reported for one later is stopped.
    unknown: BTreeSet<String>,
    /// The agents whose terminal a stop's work is stopping.
    stopping: BTreeSet<String>,
    /// The agents a send's work is typing into.
    sending: BTreeSet<String>,
    /// The agents whose screen is being read for the error their turn ended
    /// in, by the number of that read. A report of another state since makes
    /// the read's result out of date.
    reading: BTreeMap<String, u64>,
    /// How many updates of each agent's terminal have been taken in, so a
    /// send that failed can tell whether the agent has reported since.
    heard: BTreeMap<String, u64>,
    /// When each agent whose last send failed may be sent to again, unless
    /// its terminal reports first.
    send_again: BTreeMap<String, u64>,
    /// Actual delivery failures cannot be retried by a terminal update.
    send_failures: BTreeMap<String, SendFailure>,
    /// The last start that failed on each runner, machine and stage execution seat.
    start_failed: BTreeMap<(usize, Option<String>, Option<String>), Failure>,
    /// The last number given to a message or a read.
    serial: u64,
    /// When `due` last ran: a start or stop the loop asks for is timed by it,
    /// since the host calls `due` before it starts missing agents.
    due_ms: u64,
    /// The wake each runner's feed is given.
    wake: Wake,
    /// The time zone the daemon's clock is shown in ([`Part::utc_offset_s`]).
    zone: Zone,
    /// The folder of the daemon's own programs, put first on a local agent's
    /// `PATH`.
    programs: Programs,
    local_socket: Option<PathBuf>,
    /// Where each new agent's secret comes from.
    secrets: Secrets,
    /// The latest reading of each live agent's session, from the program the
    /// world holds for it. A read that fails keeps the last one; one that
    /// prints nothing drops it. Not logged.
    readings: BTreeMap<String, Reading>,
    /// When the read of each agent's session was last asked for. The next is
    /// asked [`READ_USAGE_EVERY_MS`] later.
    read_at: BTreeMap<String, u64>,
    usage_failed: BTreeMap<String, Failure>,
    /// The agents whose session a read's work is reading.
    usage_reads: BTreeSet<String>,
    /// The latest reading of the free space on each machine's work disk. A
    /// read that fails keeps the last one. Not logged.
    disks: BTreeMap<MachineId, DiskReading>,
    trees: BTreeMap<FolderId, TreeSample>,
    free_only: BTreeSet<MachineId>,
    /// When each machine's disk was last asked to be read, with the limit it
    /// had then: the next read is asked [`READ_DISK_EVERY_MS`] later, or at
    /// once when its limit changed.
    disk_asked: BTreeMap<MachineId, (u64, Option<u64>)>,
    disk_failed: BTreeMap<MachineId, Failure>,
    /// The machines whose disk a read's work is reading.
    disk_reads: BTreeSet<MachineId>,
    /// Each declared account's sign-in check ([`World::sign_in_programs`]): when it
    /// was last asked, with the program asked, and what the last check found. Not
    /// logged.
    sign_ins: BTreeMap<Account, SignInCheck>,
    plugin_accounts: BTreeSet<Account>,
    plugin_waits:
        BTreeMap<temet_work_world::admission::Key, temet_work_world::admission::ReadinessWait>,
    /// The accounts whose sign-in a check's work is checking.
    sign_in_reads: BTreeSet<Account>,
    /// The work folders whose preparation is running. A folder is prepared
    /// once at a time: the loop asks again after every batch.
    preparing: BTreeSet<FolderId>,
    /// The bug tests running, by issue and review round: each runs once at a
    /// time, however often the loop asks.
    bug_tests: BTreeSet<(IssueId, u8)>,
    after_merges: BTreeSet<(ProjectId, String)>,
    stage_runs: BTreeSet<stage_run::Key>,
    run_failures: BTreeMap<stage_run::Key, Failure>,
    stage_work: BTreeSet<stage_check::Key>,
    stage_failures: BTreeMap<stage_check::Key, Failure>,
    merge_checks: BTreeSet<ProjectId>,
    merge_check_failures: BTreeMap<merge_check::CheckKey, Failure>,
    /// How long one run of a bug test or a case's tests may take;
    /// [`bug_test::LIMIT`] when not set.
    bug_test_limit: Option<Duration>,
    /// The eval cases whose run is running, by project and key: each runs
    /// once at a time, however often the loop asks ([`Effect::RunCase`]).
    cases: BTreeSet<(ProjectId, String)>,
    /// The last preparation of each folder for each issue that failed, or found a
    /// main folder not clean on its default branch.
    unprepared: BTreeMap<(FolderId, IssueId), Failure>,
    branch_holds: BTreeMap<(FolderId, IssueId), HeldBranch>,
    fetch_lock_waits: Option<[Duration; FETCH_LOCK_RETRIES]>,
    /// The last failed preparation of the readers' folder of each checkout on
    /// each machine; that folder's readers start no sooner than its retry delay.
    readers_unprepared: BTreeMap<(MachineId, String), Failure>,
    /// Why the last removal of the old readers' folder of each checkout on each
    /// machine failed; the next reader to start there with no other running
    /// tries again, and a success clears it.
    old_readers_kept: BTreeMap<(MachineId, String), String>,
    /// A lock for each person's checkout on each machine, held while a program
    /// adds, fetches into or removes one of its worktrees.
    checkouts: BTreeMap<(MachineId, String), Arc<Mutex<()>>>,
    /// Main folders a switch back after a merge left where they were, by machine
    /// and path, with why.
    not_switched: BTreeMap<(MachineId, String), String>,
    /// A line for each agent whose state its runner has not been able to
    /// tell for [`STARTING_FOR`] times its `remind_after`, as the last `due`
    /// found them ([`Runners::unreadable_problems`]).
    unreadable: Vec<String>,
    /// The main folders whose switch back is running, by machine and path. A
    /// folder is switched back once at a time: the loop asks again after every
    /// batch until the switch back is reported finished.
    switching: BTreeSet<(MachineId, String)>,
    /// The last switch back of each main folder that failed, by machine and
    /// path. It is tried again after its growing retry delay; an ask
    /// before then, or while the next try runs, is answered with its reason.
    unswitched: BTreeMap<(MachineId, String), Failure>,
    /// The work folders whose worktree's removal is running. A worktree is
    /// removed once at a time: the loop asks again after every batch until
    /// its removal is reported done.
    removing: BTreeSet<FolderId>,
    /// The last removal of each folder's worktree that failed. It is tried
    /// again after its growing retry delay; an ask before then, or
    /// while the next try runs, is answered with its reason.
    unremoved: BTreeMap<FolderId, Failure>,
    /// The pauses between the steps of a send ([`deliver::Pauses`]).
    pauses: deliver::Pauses,
    /// The agents whose last sends were held, typing nothing, because the input
    /// box held text or a dialog was open.
    held: BTreeMap<String, Hold>,
    /// When each agent's held input is next checked.
    hold_until: BTreeMap<String, u64>,
    /// The agents whose last message stayed in their input box after the
    /// extra Enter presses, with the problem line, until a send to the agent
    /// goes or its terminal reports a turn. In memory only.
    stuck: BTreeMap<String, String>,
}

/// The folder of the daemon's own programs, read once when the part is made:
/// finding it reads `/proc/self/exe`, which is file work, and the part decides
/// on the loop.
struct Programs(Option<PathBuf>);

impl Default for Programs {
    fn default() -> Self {
        Self(
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(PathBuf::from)),
        )
    }
}

/// New agents' secrets: each is the SHA-256 of random bits read once, when
/// the part is made, and a count. The bits stay in this process only.
struct Secrets {
    seed: Result<[u8; 32], String>,
    made: u64,
}

impl Default for Secrets {
    fn default() -> Self {
        use std::io::Read;
        let mut seed = [0u8; 32];
        let seed = std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut seed))
            .map(|()| seed)
            .map_err(|e| format!("/dev/urandom: {e}"));
        Self { seed, made: 0 }
    }
}

impl Secrets {
    /// The next secret: 256 bits as 64 hex digits.
    fn next(&mut self) -> Result<String, String> {
        use sha2::Digest as _;
        let seed = self.seed.as_ref().map_err(Clone::clone)?;
        self.made += 1;
        let mut hash = sha2::Sha256::new();
        hash.update(seed);
        hash.update(self.made.to_le_bytes());
        Ok(Digest::from_bytes(&hash.finalize()).0)
    }
}

/// The machine's time zone, read once when the part is made: reading it takes
/// the `TZ` variable and `/etc/localtime`, which is file work, and the part
/// decides on the loop.
struct Zone(jiff::tz::TimeZone);

impl Default for Zone {
    fn default() -> Self {
        Self(jiff::tz::TimeZone::system())
    }
}

impl Runners {
    /// Gives local agents the pathname of this daemon's listener.
    #[must_use]
    pub fn local_socket(mut self, socket: Option<&Path>) -> Self {
        self.local_socket = socket.map(Path::to_path_buf);
        self
    }

    /// Reads error times in `zone`, instead of the machine's, which is read
    /// when the part is made.
    #[must_use]
    pub fn zone(mut self, zone: jiff::tz::TimeZone) -> Self {
        self.zone = Zone(zone);
        self
    }

    #[must_use]
    pub fn fetch_lock_waits(mut self, waits: [Duration; FETCH_LOCK_RETRIES]) -> Self {
        self.fetch_lock_waits = Some(waits);
        self
    }

    fn released_branch(&mut self, machine: &MachineId, path: &str) {
        for held in self.branch_holds.values_mut() {
            if &held.machine == machine && held.hold.holder == path.trim_end_matches('/') {
                held.next_ms = 0;
            }
        }
    }

    /// Gives each run of a plan's bug test, and of an eval case's tests,
    /// `limit` in place of [`bug_test::LIMIT`].
    #[must_use]
    pub fn bug_test_limit(mut self, limit: Duration) -> Self {
        self.bug_test_limit = Some(limit);
        self
    }

    /// Waits `pauses` between the steps of a send, in place of the real ones:
    /// tests give [`deliver::Pauses::none`], so no test sleeps.
    #[must_use]
    pub fn pauses(mut self, pauses: deliver::Pauses) -> Self {
        self.pauses = pauses;
        self
    }

    /// The check of what `agent`'s input box shows, from the runtime it was
    /// started with; none for a runtime with no check, or an agent from a log
    /// older than runtimes.
    fn input_check(world: &World, agent: &str) -> Option<InputCheck> {
        let runtime = world
            .agents
            .get(&AgentId::new(agent.to_string()))?
            .runtime
            .as_deref()?;
        world.input_checks.get(runtime).copied()
    }

    /// Adds a runner. The root package calls this once per compiled-in service.
    pub fn add(&mut self, adapter: Box<dyn Runner>) {
        self.add_acting(adapter, BTreeSet::new());
    }

    /// [`Runners::add`], for a runner whose calls `acts` a read-only run may not make. Each
    /// is the method's name on the wire, such as `exec`.
    pub fn add_acting(&mut self, adapter: Box<dyn Runner>, acts: BTreeSet<String>) {
        let feed = adapter.feed();
        feed.wake_with(self.wake.clone());
        self.adapters.push(Adapter {
            id: adapter.id(),
            default: adapter.is_default(),
            acts,
            runner: Arc::from(adapter),
            feed,
            following: false,
            follow_again_ms: 0,
            follow_delay_ms: FOLLOW_AGAIN_MS,
        });
    }

    /// The ids of the runners in this build.
    pub fn ids(&self) -> Vec<&'static str> {
        self.adapters.iter().map(|a| a.id).collect()
    }

    /// The id of the runner used when no setting names one.
    pub fn default_id(&self) -> Option<&'static str> {
        self.adapters.iter().find(|a| a.default).map(|a| a.id)
    }

    /// The index of the runner an agent of `role` runs in at `scope` (its issue's,
    /// or its group's for an agent with none): the one its `runner` setting
    /// names, else this build's default.
    fn pick(&self, world: &World, scope: &Scope, role: Role) -> Result<usize, String> {
        let list = || {
            let ids = self.ids();
            if ids.is_empty() {
                "none".to_string()
            } else {
                ids.join(", ")
            }
        };
        let named = world.text_at(scope, Some(role), "runner");
        let id = named
            .as_deref()
            .or_else(|| self.default_id())
            .ok_or_else(|| {
                format!(
                    "no runner is set for {scope}'s {}s and this build has no default; set runner \
                 globally. This build has: {}",
                    role.name(),
                    list()
                )
            })?;
        self.adapters
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| {
                format!(
                    "no runner \"{id}\" in this build; this build has: {}",
                    list()
                )
            })
    }

    /// How many messages are waiting for their agent to finish a turn.
    pub fn waiting(&self) -> usize {
        self.outbox.len()
    }

    /// Work that stops `agent`'s terminal, which `runner` holds, as `stop`
    /// says; the agent is marked as stopping until it comes back.
    fn stop_work(&mut self, agent: &str, runner: usize, terminal: TerminalId, stop: Stop) -> Work {
        let pending = self.first.remove(agent);
        self.stopping.insert(agent.to_string());
        let held = Arc::clone(&self.adapters[runner].runner);
        let agent = agent.to_string();
        let lost = (agent.clone(), terminal.clone());
        Work::blocking_or(
            move || {
                drop(pending);
                let result = held.stop(&terminal);
                Called::Stopped(Stopped {
                    agent,
                    runner,
                    terminal,
                    stop,
                    result,
                })
            },
            move |why| {
                let (agent, terminal) = lost;
                Called::Stopped(Stopped {
                    agent,
                    runner,
                    terminal,
                    stop,
                    result: Err(panicked(why)),
                })
            },
        )
    }

    /// Work that types `text` into `agent`'s terminal, only if it is idle,
    /// checking its input box with `check` before and after
    /// ([`deliver::deliver_one`]).
    fn send_work(
        &mut self,
        agent: &str,
        runner: usize,
        terminal: TerminalId,
        text: String,
        what: Sending,
        check: Option<InputCheck>,
    ) -> Work {
        self.sending.insert(agent.to_string());
        let heard = self.heard.get(agent).copied().unwrap_or_default();
        let held = Arc::clone(&self.adapters[runner].runner);
        let pauses = self.pauses;
        let agent = agent.to_string();
        let lost = (agent.clone(), terminal.clone());
        Work::blocking_or(
            move || {
                let result = deliver::deliver_one(&*held, &terminal, &text, check, &pauses);
                Called::Sent(Sent {
                    agent,
                    terminal,
                    what,
                    heard,
                    result,
                })
            },
            move |why| {
                let (agent, terminal) = lost;
                Called::Sent(Sent {
                    agent,
                    terminal,
                    what,
                    heard,
                    result: Err(panicked(why)),
                })
            },
        )
    }

    /// Whether `agent` takes no send now: a send or a stop of it is running, its
    /// screen is being read, or its last send failed and neither its terminal has
    /// reported since nor [`SEND_AGAIN_MS`] has passed.
    fn cannot_send(&self, agent: &str, now_ms: u64) -> bool {
        self.starting.contains_key(agent)
            || self.sending.contains(agent)
            || self.stopping.contains(agent)
            || self.reading.contains_key(agent)
            || self.send_again.get(agent).is_some_and(|at| now_ms < *at)
            || self.hold_until.get(agent).is_some_and(|at| now_ms < *at)
            || self
                .held
                .get(agent)
                .is_some_and(|h| h.count >= deliver::HOLD_POLLS)
            || self
                .send_failures
                .get(agent)
                .is_some_and(|f| f.again.is_none_or(|at| now_ms < at))
    }

    /// Reminds an idle agent its issue waits on, `reminders` times, `remind_after`
    /// minutes apart, then stops its session so the loop starts a fresh one. Returns
    /// the stops' work and notes in `next` when the next reminder or stop is due.
    fn remind(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        let mut counts = std::mem::take(&mut self.counts);
        self.reminded.retain(|agent, _| {
            world
                .agents
                .get(&AgentId::new(agent.clone()))
                .is_some_and(|a| a.state != AgentState::Ended)
        });
        let mut work = Vec::new();
        for a in world
            .agents
            .values()
            .filter(|a| world.reminds(a) && world.looks_after(&a.id) && !world.quota_paused(a))
        {
            let before = counts.remove(&a.id.0);
            work.extend(self.remind_one(world, a, before, seen, now_ms, next));
        }
        work
    }

    /// [`Runners::remind`] for one agent its issue waits on, whose count was
    /// `before`: puts its count back unless it is dropped, queues its
    /// reminder, and returns its stop's work when its stop is due.
    fn remind_one(
        &mut self,
        world: &World,
        a: &temet_work_world::model::Agent,
        before: Option<Count>,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Option<Work> {
        let issue = a.issue.as_ref();
        let agent = &a.id.0;
        if self.starting.contains_key(agent)
            || self.unpushed.contains_key(agent)
            || self.stopping.contains(agent)
        {
            if let Some(count) = before {
                self.counts.insert(agent.clone(), count);
            }
            return None;
        }
        if before
            .as_ref()
            .is_some_and(|c| c.checked_checkout && c.last_try_ms.is_some())
        {
            return self.stop_reminded(world, a, before?, now_ms, next);
        }
        let read = self.reading.contains_key(agent);
        let errored = AgentState::Errored {
            line: String::new(),
            limit: false,
        };
        let state = if read {
            &errored
        } else {
            seen.get(&a.id).unwrap_or(&a.state)
        };
        let saw = match state {
            AgentState::Idle => Saw::Idle,
            AgentState::Errored { limit: false, .. } => Saw::Errored,
            AgentState::Working { .. } => {
                if let Some(count) = before.filter(|c| c.nudges > 0 && c.saw != Saw::Idle) {
                    let from = match count.saw {
                        Saw::Retrying { from } => from,
                        _ => now_ms,
                    };
                    let saw = Saw::Retrying { from };
                    self.counts.insert(agent.clone(), Count { saw, ..count });
                }
                return None;
            }
            _ => return None,
        };
        let starting = saw == Saw::Idle && self.begun.get(agent) == Some(&false);
        let scope = world.agent_scope(&a.group, issue);
        let after_ms = world.number_at(&scope, Some(a.role), "remind_after") * 60_000;
        let mut count = before
            .filter(|c| c.starting == starting)
            .filter(|c| match c.saw {
                Saw::Retrying { from } => saw != Saw::Idle && now_ms < from + after_ms,
                Saw::Idle | Saw::Errored => true,
            })
            .unwrap_or(Count {
                since: now_ms,
                nudges: 0,
                saw,
                starting,
                never_worked: false,
                last_try_ms: None,
                checked_checkout: false,
                stop_failures: 0,
                refusal: None,
                may_have_stopped: false,
                stalling: false,
            });
        count.saw = saw;
        if starting {
            let limit = count.since.saturating_add(after_ms * STARTING_FOR);
            count.never_worked = now_ms >= limit;
            next.at(limit);
            self.counts.insert(agent.clone(), count);
            return None;
        }
        let reminders = world.number_at(&scope, Some(a.role), "reminders");
        if read {
            self.counts.insert(agent.clone(), count);
            return None;
        }
        if now_ms < count.since + after_ms {
            next.at(count.since + after_ms);
            self.counts.insert(agent.clone(), count);
            return None;
        }
        if count.stalling {
            self.counts.insert(agent.clone(), count);
            return None;
        }
        if u64::from(count.nudges) < reminders {
            let moved = issue.map_or(0, |i| world.movement(i));
            if let Some(work) = self.stall_read(world, a, &mut count, saw, moved) {
                self.counts.insert(agent.clone(), count);
                return Some(work);
            }
            let read_failed = self
                .reminded
                .get(agent)
                .is_some_and(|r| r.moved == moved && r.read_failed);
            self.reminded
                .insert(agent.clone(), Reminded { moved, read_failed });
            count.since = now_ms;
            count.nudges += 1;
            let last = u64::from(count.nudges) == reminders;
            next.at(now_ms + after_ms);
            self.counts.insert(agent.clone(), count);
            self.queue(Message {
                id: 0,
                agent: agent.clone(),
                issue: issue.cloned(),
                text: issue.map_or_else(
                    || brief::investigation_nudge(&a.group),
                    |issue| brief::nudge_before_stop(a.role, issue, last),
                ),
                tells: false,
                upto: 0,
                briefs: false,
                hears: None,
                sending: false,
                prompt: None,
                review: None,
                reminder: true,
            });
            return None;
        }
        self.stop_reminded(world, a, count, now_ms, next)
    }

    fn stop_reminded(
        &mut self,
        world: &World,
        a: &temet_work_world::model::Agent,
        count: Count,
        now_ms: u64,
        next: &mut Next,
    ) -> Option<Work> {
        let agent = &a.id.0;
        let again = count
            .last_try_ms
            .map(|at| at.saturating_add(retry_delay(STOP_AGAIN_MS, count.stop_failures)));
        let too_soon = again.is_some_and(|at| now_ms < at);
        if let Some(at) = again {
            next.at(at);
        }
        let Some((i, terminal)) = self.terminals.get(agent).cloned().filter(|_| !too_soon) else {
            self.counts.insert(agent.clone(), count);
            return None;
        };
        let spared = !count.may_have_stopped;
        let lost_before = spared && self.adapters[i].feed.latest(&terminal) == Some(Status::Lost);
        self.counts.insert(agent.clone(), count);
        let stop = Stop::Reminded {
            lost_before,
            spared,
        };
        if again.is_none()
            && !lost_before
            && let Some(work) = self.before_stop(world, a, stop, now_ms)
        {
            if let Some(count) = self.counts.get_mut(agent) {
                count.checked_checkout = true;
            }
            return Some(work);
        }
        Some(self.stop_work(agent, i, terminal, stop))
    }

    /// The read of the terminal of an agent reminded again with nothing of its issue moved since
    /// its last reminder, for a question to the arbiter; none when the agent should be reminded
    /// as before.
    fn stall_read(
        &mut self,
        world: &World,
        a: &temet_work_world::model::Agent,
        count: &mut Count,
        saw: Saw,
        moved: u64,
    ) -> Option<Work> {
        let issue = a.issue.as_ref()?;
        let last = self.reminded.get(&a.id.0)?;
        if saw != Saw::Idle
            || last.moved != moved
            || last.read_failed
            || !matches!(a.role, Role::Refiner | Role::Author | Role::Reviewer)
            || world.stall_asked(issue, a.role, moved)
        {
            return None;
        }
        let (i, terminal) = self.terminals.get(&a.id.0).cloned()?;
        count.stalling = true;
        let held = Arc::clone(&self.adapters[i].runner);
        let agent = a.id.0.clone();
        let lost = agent.clone();
        Some(Work::blocking_or(
            move || Called::Stalled {
                agent,
                moved,
                screen: held.screen(&terminal),
            },
            move |why| Called::Stalled {
                agent: lost,
                moved,
                screen: Err(panicked(why)),
            },
        ))
    }

    /// Takes in what a stalled agent's terminal showed: its question to the arbiter, or, when
    /// the read failed or showed nothing, the reminder it would have had.
    fn after_stalled(
        &mut self,
        agent: String,
        moved: u64,
        screen: Result<String, RunnerError>,
        world: &World,
        now_ms: u64,
    ) -> Outcome {
        let id = AgentId::new(agent.clone());
        let Some(a) = world.agents.get(&id) else {
            self.counts.remove(&agent);
            return Outcome::done();
        };
        let Some(count) = self.counts.get_mut(&agent) else {
            return Outcome::done();
        };
        count.stalling = false;
        let issue = a.issue.clone();
        let text = screen
            .ok()
            .filter(|s| !s.trim().is_empty())
            .zip(issue.as_ref())
            .filter(|(_, issue)| world.movement(issue) == moved && world.reminds(a))
            .map(|(s, issue)| {
                (
                    issue.clone(),
                    temet_work_world::question::stalled_text(a.role, &a.id, issue, &s),
                )
            });
        let Some((issue, text)) = text else {
            if let Some(r) = self.reminded.get_mut(&agent) {
                r.read_failed = true;
            }
            let before = self.counts.remove(&agent);
            let work = world
                .reminds(a)
                .then(|| {
                    self.remind_one(
                        world,
                        a,
                        before,
                        &BTreeMap::new(),
                        now_ms,
                        &mut Next::after(now_ms),
                    )
                })
                .flatten();
            let work = work.or_else(|| {
                self.deliver(world, &BTreeMap::new(), Some(&agent), now_ms)
                    .pop()
            });
            return match work {
                Some(work) => Outcome::Later {
                    events: Vec::new(),
                    work,
                },
                None => Outcome::done(),
            };
        };
        self.counts.remove(&agent);
        Outcome::Done {
            events: vec![Event::QuestionAsked {
                question: temet_work_world::model::Question {
                    n: world.question_number(&issue),
                    from: a.id.clone(),
                    from_role: a.role,
                    text,
                    options: Vec::new(),
                    stall: true,
                    moved,
                    ruled: None,
                },
                issue,
            }],
            effects: Vec::new(),
        }
    }

    /// A line for each agent whose stop after its last reminder keeps failing,
    /// in agent order. A count that is dropped takes its line with it, and an
    /// agent whose terminal is gone has none.
    fn stop_problems(&self) -> impl Iterator<Item = String> {
        self.counts.iter().filter_map(|(agent, count)| {
            let why = count.refusal.as_ref()?;
            let (_, terminal) = self.terminals.get(agent)?;
            Some(format!("cannot stop {agent}'s terminal {terminal}: {why}"))
        })
    }

    /// What is wrong now in one line, `starts` among it.
    fn listed(&self, starts: Vec<String>) -> Option<String> {
        let problems: Vec<String> = self
            .adapters
            .iter()
            .filter_map(|a| a.feed.problem())
            .chain(self.stop_problems())
            .chain(starts)
            .chain(self.retry_problems())
            .chain(self.checks.problems())
            .chain(self.warms.problems())
            .chain(self.plugin_waits.values().map(|w|w.reason.clone()))
            .chain(self.starting_problems())
            .chain(self.unreadable.iter().cloned())
            .chain(self.not_switched.values().cloned())
            .chain(
                self.held
                    .iter()
                    .filter(|(_, h)| h.count >= deliver::HOLD_POLLS)
                    .map(|(agent, h)| format!("{agent}{}: {}; automatic input checks paused after {} holds; send the draft or restart the agent", h.issue.as_ref().map_or(String::new(), |i| format!(" on {i}")), h.reason, h.count)),
            )
            .chain(self.send_failures.iter().map(|(agent, f)| {
                let next = f.again.map_or_else(
                    || "automatic delivery paused; restart the agent after fixing the runner".to_string(),
                    |at| format!("next attempt at {at} ms"));
                format!("{agent}{}: delivery failed {} time(s): {}; {next}", f.issue.as_ref().map_or(String::new(), |i| format!(" on {i}")), f.count, f.reason)
            }))
            .chain(self.stuck.values().cloned())
            .chain(self.sign_in_problems())
            .collect();
        (!problems.is_empty()).then(|| problems.join("; "))
    }

    /// A line for each start whose runner rests after it failed.
    fn start_problems(&self) -> impl Iterator<Item = String> + '_ {
        self.start_failed
            .iter()
            .map(|((runner, machine, seat), f)| {
                retried(
                    format!(
                        "start via {} on {}{}",
                        self.adapters[*runner].id,
                        machine.as_deref().unwrap_or("this machine"),
                        seat.as_deref().unwrap_or_default()
                    ),
                    f,
                    START_AGAIN_MS,
                )
            })
    }

    fn retry_problems(&self) -> impl Iterator<Item = String> + '_ {
        let describe = retried;
        self.run_failures.iter().map(move |((issue, step), f)| {
            describe(format!("run command step {step} of {issue}"), f, START_AGAIN_MS)
        })
        .chain(self.unprepared.iter().map(move |((folder, issue), f)| {
            describe(format!("prepare {folder} for {issue}"), f, PREPARE_AGAIN_MS)
        }))
        .chain(self.unswitched.iter().map(move |((machine, path), f)| {
            describe(format!("switch back {path} on {machine}"), f, PREPARE_AGAIN_MS)
        }))
        .chain(self.unremoved.iter().map(move |(folder, f)| {
            describe(format!("remove {folder}"), f, PREPARE_AGAIN_MS)
        }))
        .chain(self.old_readers_kept.iter().map(|((machine, checkout), why)| {
            format!(
                "remove the old readers' folder of {checkout} on {machine}: {why}; \
                 tried again when the next reader starts there with no other running"
            )
        }))
        .chain(self.usage_failed.iter().map(move |(agent, f)| describe(format!("read usage of {agent}"), f, READ_USAGE_EVERY_MS)))
        .chain(self.disk_failed.iter().map(move |(machine, f)| describe(format!("read disk on {machine}"), f, READ_DISK_EVERY_MS)))
        .chain(self.refused.iter().map(|(agent, f)| {
            format!("stop {agent}: {}; failed {} time(s), next attempt at {} ms", f.why, f.failures, f.at_ms.saturating_add(retry_delay(STOP_AGAIN_MS, f.failures)))
        }))
        .chain(self.unstopped.iter().map(|(agent, (_, terminal, at, failures))| {
            format!("stop ended {agent}'s terminal {terminal}: failed {failures} time(s), next attempt at {} ms", at.saturating_add(retry_delay(STOP_AGAIN_MS, *failures)))
        }))
    }

    /// A line for each agent held as starting for its limit or longer, in agent
    /// order ([`Runners::remind`]).
    fn starting_problems(&self) -> impl Iterator<Item = String> {
        self.counts
            .iter()
            .filter(|(_, count)| count.never_worked)
            .filter_map(|(agent, _)| {
                let (_, terminal) = self.terminals.get(agent)?;
                Some(format!(
                    "{agent}'s terminal {terminal} is idle and never reported working: it may \
                     be working unseen or stuck, so it is neither reminded nor stopped; read \
                     it with temet-work screen {agent}"
                ))
            })
    }

    /// A line for each agent whose state has been unknown ([`AgentState::Unknown`])
    /// for [`STARTING_FOR`] times its `remind_after` or longer, timed from when its
    /// state word last changed, in agent order.
    fn unreadable_problems(
        &self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        for a in world.agents.values() {
            let state = seen.get(&a.id).unwrap_or(&a.state);
            if *state != AgentState::Unknown || a.state != AgentState::Unknown {
                continue;
            }
            let Some(since) = world.activity.since_ms(&a.id) else {
                continue;
            };
            let Some((_, terminal)) = self.terminals.get(&a.id.0) else {
                continue;
            };
            let scope = world.agent_scope(&a.group, a.issue.as_ref());
            let after_ms = world.number_at(&scope, Some(a.role), "remind_after") * 60_000;
            let limit = since.saturating_add(after_ms * STARTING_FOR);
            if now_ms < limit {
                next.at(limit);
                continue;
            }
            let agent = &a.id.0;
            lines.push(format!(
                "{agent}'s terminal {terminal} has shown a state its runner cannot tell for {} \
                 minutes: it may be working unseen or stuck at a prompt, so it is neither \
                 reminded nor stopped; read it with temet-work screen {agent}",
                (now_ms - since) / 60_000
            ));
        }
        lines
    }

    /// Forgets the terminal of an agent whose stop worked, or whose runner said
    /// it was gone or unknown, with its queued messages; the caller reports the
    /// agent ended.
    fn end_session(&mut self, agent: &str) {
        self.forget_wait(agent);
        self.turns.remove(agent);
        self.working.remove(agent);
        self.terminals.remove(agent);
        self.send_failures.remove(agent);
        self.outbox.retain(|m| m.agent != agent);
        self.stopped.insert(agent.to_string());
    }

    /// Tries again each stop the loop asked for that failed [`STOP_AGAIN_MS`] or
    /// more before `now_ms`, and returns the stops' work. An agent with no terminal
    /// here, or one its issue waits on again, is dropped.
    fn stop_refused_again(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        let mut work = Vec::new();
        for (agent, refused) in std::mem::take(&mut self.refused) {
            let id = AgentId::new(agent.clone());
            let dropped = seen.get(&id) == Some(&AgentState::Ended)
                || world.agents.get(&id).is_none_or(|a| {
                    a.state == AgentState::Ended
                        || (world.waiting_on(a) && !world.launch_pending(&id))
                });
            let Some((i, terminal)) = self.terminals.get(&agent).cloned().filter(|_| !dropped)
            else {
                continue;
            };
            let at = refused
                .at_ms
                .saturating_add(retry_delay(STOP_AGAIN_MS, refused.failures));
            if self.stopping.contains(&agent) || now_ms < at {
                next.at(at);
                self.refused.insert(agent, refused);
                continue;
            }
            let spared = !refused.reached;
            let lost_before =
                spared && self.adapters[i].feed.latest(&terminal) == Some(Status::Lost);
            self.refused.insert(agent.clone(), refused);
            work.push(self.stop_work(
                &agent,
                i,
                terminal,
                Stop::Again {
                    lost_before,
                    spared,
                },
            ));
        }
        work
    }

    /// Tries again each stop of an ended agent's terminal that failed
    /// [`STOP_AGAIN_MS`] or more before `now_ms`.
    fn stop_again(&mut self, now_ms: u64, next: &mut Next) -> Vec<Work> {
        let due: Vec<(String, usize, TerminalId)> = self
            .unstopped
            .iter()
            .filter(|(agent, _)| !self.stopping.contains(*agent))
            .filter(|(_, (_, _, at, failures))| {
                let again = at.saturating_add(retry_delay(STOP_AGAIN_MS, *failures));
                next.at(again);
                now_ms >= again
            })
            .map(|(agent, (i, terminal, _, _))| (agent.clone(), *i, terminal.clone()))
            .collect();
        due.into_iter()
            .map(|(agent, i, terminal)| self.stop_work(&agent, i, terminal, Stop::Ended))
            .collect()
    }

    /// Queues a message unless the same one is already waiting or being sent.
    /// [`Runners::deliver`] sends it.
    fn queue(&mut self, message: Message) {
        self.queue_since(message, 0);
    }

    fn queue_since(&mut self, mut message: Message, since: u64) {
        let waiting = self.outbox.iter().any(|m| {
            m.agent == message.agent
                && m.text == message.text
                && m.review == message.review
                && m.upto >= since
        });
        if !waiting {
            self.serial += 1;
            message.id = self.serial;
            self.outbox.push(message);
        }
    }

    /// Starts sending what is waiting, at most one message per agent and none to an
    /// agent that cannot take it yet ([`Runners::cannot_send`]). `seen` holds the states
    /// this `due` has seen that `world` does not have yet; `only` limits it to one agent.
    fn deliver(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        only: Option<&str>,
        now_ms: u64,
    ) -> Vec<Work> {
        let mut keep = Vec::new();
        let mut work = Vec::new();
        self.outbox.retain(|m| {
            let id = AgentId::new(m.agent.clone());
            let waits_for_peer = !m.sending
                && m.reminder
                && m.issue
                    .as_ref()
                    .and_then(|issue| world.issues.get(issue))
                    .zip(world.agents.get(&id))
                    .is_some_and(|(issue, agent)| issue.peers.waits_for(agent.role));
            !waits_for_peer
                && world.person_stopped(&id).is_none()
                && !(m.tells
                    && m.issue
                        .as_ref()
                        .and_then(|issue| world.issues.get(issue))
                        .zip(world.agents.get(&id))
                        .is_some_and(|(i, a)| {
                            !world.agent_is_active_for_stage(a, i)
                                || (!m.sending
                                    && match a.role {
                                        Role::Author | Role::Refiner => m.upto < i.tells_from,
                                        Role::Reviewer => {
                                            !i.review_for(a.stage.as_deref())
                                                .is_some_and(|r| r.pre_worktree)
                                                && !world.review_open(&i.id)
                                        }
                                        _ => false,
                                    })
                        }))
        });
        for mut m in std::mem::take(&mut self.outbox) {
            if m.sending || only.is_some_and(|a| a != m.agent) {
                keep.push(m);
                continue;
            }
            if let Some(read) = &m.review {
                if !world.verdict_due(read) {
                    continue;
                }
                if matches!(
                    seen.get(&read.agent)
                        .or_else(|| world.agents.get(&read.agent).map(|a| &a.state)),
                    Some(AgentState::Working { .. } | AgentState::Ended)
                ) {
                    keep.push(m);
                    continue;
                }
            }
            let preserve = self.unpushed.get(&m.agent).is_some_and(|w| w.message(m.id));
            if !preserve && self.unpushed.contains_key(&m.agent) {
                keep.push(m);
                continue;
            }
            if let (Some(n), Some(issue)) = (m.hears, &m.issue)
                && world
                    .message(issue, n)
                    .is_some_and(|told| !world.may_deliver(told, &AgentId::new(&m.agent)))
            {
                continue;
            }
            if !preserve
                && world
                    .agents
                    .get(&AgentId::new(m.agent.clone()))
                    .is_some_and(|a| world.before_move(a))
            {
                continue;
            }
            let Some((i, terminal)) = self.terminals.get(&m.agent).cloned() else {
                keep.push(m);
                continue;
            };
            if !preserve
                && let Some(issue) = &m.issue
                && let Some(a) = world.agents.get(&AgentId::new(m.agent.clone()))
                && (!a.works_on(issue)
                    || ((m.tells || m.hears.is_some() || m.briefs)
                        && world
                            .issues
                            .get(issue)
                            .is_some_and(|i| !world.agent_is_active_for_stage(a, i))))
            {
                continue;
            }
            if !preserve
                && m.issue
                    .as_ref()
                    .and_then(|i| world.issues.get(i))
                    .is_some_and(|i| world.paused(i))
            {
                keep.push(m);
                continue;
            }
            if world
                .agents
                .get(&AgentId::new(m.agent.clone()))
                .is_some_and(|a| on_limit(a, seen) || world.quota_paused(a))
            {
                keep.push(m);
                continue;
            }
            let id = AgentId::new(m.agent.clone());
            let state = seen
                .get(&id)
                .or_else(|| world.agents.get(&id).map(|a| &a.state));
            if state == Some(&AgentState::Unknown)
                || (m.hears.is_some() && matches!(state, Some(AgentState::Working { .. })))
            {
                keep.push(m);
                continue;
            }
            if self.cannot_send(&m.agent, now_ms) {
                keep.push(m);
                continue;
            }
            if let Some(wait) = self.unpushed.get_mut(&m.agent) {
                wait.sending(self.turns.get(&m.agent).copied());
            }
            m.sending = true;
            let text = m.text.clone();
            let check = Self::input_check(world, &m.agent);
            work.push(self.send_work(&m.agent, i, terminal, text, Sending::Message(m.id), check));
            keep.push(m);
        }
        keep.append(&mut self.outbox);
        self.outbox = keep;
        let outbox = &self.outbox;
        self.held
            .retain(|agent, h| h.continues || outbox.iter().any(|m| m.agent == *agent));
        let held = &self.held;
        self.hold_until.retain(|agent, _| held.contains_key(agent));
        work
    }

    /// Queues the brief for the issue a person moved `agent` to
    /// ([`World::moved_brief`]), in place of any other brief or next-round message
    /// still waiting for it.
    fn brief_moved(&mut self, world: &World, agent: &AgentId, issue: &IssueId) -> Outcome {
        let Some(prompt) = world
            .agents
            .get(agent)
            .filter(|a| a.awaits_brief() && a.issue.as_ref() == Some(issue))
            .and_then(|_| world.moved_prompt(agent))
        else {
            return Outcome::done();
        };
        if let Some(why) = world.prompt_refusal(issue, &prompt) {
            return Outcome::Failed(why);
        }
        let text = prompt.text();
        self.outbox
            .retain(|m| !(m.agent == agent.0 && (m.briefs || m.tells) && m.text != text));
        self.queue(Message {
            id: 0,
            agent: agent.0.clone(),
            issue: Some(issue.clone()),
            text,
            tells: false,
            upto: world.applied,
            briefs: true,
            hears: None,
            sending: false,
            prompt: Some(Box::new(prompt)),
            reminder: false,
            review: None,
        });
        self.deliver_to(world, &agent.0)
    }

    /// Sends what waits for `agent`, for an effect the loop asked for: the
    /// send's work, or done when nothing can go now.
    fn deliver_to(&mut self, world: &World, agent: &str) -> Outcome {
        match self
            .deliver(world, &BTreeMap::new(), Some(agent), self.due_ms)
            .pop()
        {
            Some(work) => Outcome::later(work),
            None => Outcome::done(),
        }
    }

    /// Starts typing [`CONTINUE`] into each agent whose turn ended on a usage
    /// limit, once its wait is over ([`temet_work_world::model::Agent::continue_ms`]),
    /// and returns the sends' work. Notes in `next` when the next one is due.
    fn continue_after_wait(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        let due: Vec<(AgentId, u64)> = world
            .agents
            .values()
            .filter(|a| !world.before_move(a) && world.looks_after(&a.id))
            .filter(|a| world.person_stopped(&a.id).is_none())
            .filter(|a| a.discussion.is_none())
            .filter_map(|a| {
                if world.quota_paused(a) {
                    if !matches!(
                        seen.get(&a.id).unwrap_or(&a.state),
                        AgentState::Errored { .. }
                    ) {
                        return None;
                    }
                } else {
                    continue_due(a, seen)?;
                }
                let at = world.quota_continue_ms(a)?;
                next.at(at);
                (now_ms >= at).then(|| (a.id.clone(), at))
            })
            .collect();
        let mut work = Vec::new();
        for (agent, at) in due {
            let Some((i, terminal)) = self.terminals.get(&agent.0).cloned() else {
                continue;
            };
            if self.cannot_send(&agent.0, now_ms) {
                continue;
            }
            let check = Self::input_check(world, &agent.0);
            work.push(self.send_work(
                &agent.0,
                i,
                terminal,
                CONTINUE.to_string(),
                Sending::Continue { at },
                check,
            ));
        }
        work
    }

    /// Starts each read of a live agent's session that is due, once
    /// [`READ_USAGE_EVERY_MS`] has passed since the last, with the program the world
    /// holds for the agent ([`World::usage_programs`]).
    fn read_usage(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        let read = |agent: &String| {
            let id = AgentId::new(agent.clone());
            world.usage_programs.contains_key(&id)
                && seen.get(&id) != Some(&AgentState::Ended)
                && world
                    .agents
                    .get(&id)
                    .is_some_and(|a| a.state != AgentState::Ended)
        };
        self.readings.retain(|agent, _| read(agent));
        self.read_at.retain(|agent, _| read(agent));
        self.usage_failed.retain(|agent, _| read(agent));
        let mut work = Vec::new();
        for (id, program) in &world.usage_programs {
            let agent = &id.0;
            if !read(agent) || self.usage_reads.contains(agent) {
                continue;
            }
            let Some((i, _)) = self.terminals.get(agent) else {
                continue;
            };
            if let Some(due) = self
                .usage_failed
                .get(agent)
                .map(|f| f.next(READ_USAGE_EVERY_MS))
                .or_else(|| {
                    self.read_at
                        .get(agent)
                        .map(|at| at.saturating_add(READ_USAGE_EVERY_MS))
                })
                .filter(|due| now_ms < *due)
            {
                next.at(due);
                continue;
            }
            let Ok(machine) = world
                .agents
                .get(id)
                .map_or(Ok(None), |a| self.reach.host(&a.machine))
            else {
                continue;
            };
            self.read_at.insert(agent.clone(), now_ms);
            next.at(now_ms.saturating_add(READ_USAGE_EVERY_MS));
            self.usage_reads.insert(agent.clone());
            let mut program = program.clone();
            if machine.is_none()
                && let Ok(env) = daemon_env(None, None, None, self.programs.0.as_deref())
            {
                program
                    .env
                    .extend(env.into_iter().filter(|(k, _)| k == "PATH"));
            }
            let held = Arc::clone(&self.adapters[*i].runner);
            let (agent, lost) = (agent.clone(), agent.clone());
            let review = world.review_read(id);
            if let Some(start) = review
                .as_ref()
                .and_then(|r| world.continued_review_start(r))
            {
                program.env.push((
                    temet_work_world::review_requests::REVIEW_STARTED_MS.into(),
                    start.to_string(),
                ));
            }
            work.push(Work::blocking_or(
                move || Called::Usage {
                    agent,
                    review,
                    result: held.exec(machine.as_deref(), &program),
                },
                move |why| Called::Usage {
                    agent: lost,
                    review: None,
                    result: Err(panicked(why)),
                },
            ));
        }
        work
    }

    fn plugins_missing(&mut self, w: &World, launch: &Launch, runtime: &str) -> bool {
        use temet_work_world::admission::{Key, ReadinessWait};
        let key = Key::for_launch(launch);
        self.plugin_waits.remove(&key);
        let required = w
            .session_stage(launch)
            .map(|s| s.plugins())
            .unwrap_or_default();
        if required.is_empty() {
            return false;
        }
        let account = Account {
            runtime: runtime.into(),
            machine: launch.machine.clone(),
            name: launch.account.as_ref().map(|a| a.name.clone()),
        };
        if account.name.is_none() {
            self.plugin_accounts.insert(account.clone());
        }
        let check = self
            .sign_ins
            .get(&account)
            .filter(|c| match &launch.account {
                Some(a) => {
                    w.sign_in_programs.get(&account) == Some(&c.program)
                        && c.program.env.iter().any(|(_, v)| v == &a.folder)
                }
                None => c.program == default_probe(&account),
            });
        let installed = check.and_then(|c| c.found.as_ref()?.as_ref().ok()?.as_ref());
        let missing: Vec<_> = required
            .into_iter()
            .filter(|p| !installed.is_some_and(|names| names.contains(p)))
            .collect();
        if missing.is_empty() {
            return false;
        }
        self.plugin_waits.insert(
            key.clone(),
            ReadinessWait {
                reason: format!("{key} waits for {} on {account}", missing.join(", ")),
                key,
                execution: launch.execution,
                until_ms: 0,
                resume: launch
                    .resume
                    .as_ref()
                    .filter(|r| r.by_person && launch.cut.is_none())
                    .map(|r| r.from.clone()),
            },
        );
        true
    }

    /// Starts each check of a declared account's sign-in that is due
    /// ([`World::sign_in_programs`]): when its program is new or changed, and again
    /// [`CHECK_SIGN_IN_EVERY_MS`] after the last. One check per account runs at a time.
    fn check_sign_ins(&mut self, world: &World, now_ms: u64, next: &mut Next) -> Vec<Work> {
        self.plugin_waits.retain(|key, _| {
            world.decides(&key.stream())
                && match key.stream() {
                    temet_work_world::Stream::Issue(id) => world
                        .issues
                        .get(&id)
                        .is_some_and(|i| i.stage != temet_work_world::model::Stage::Done),
                    _ => true,
                }
        });
        self.schedules.waiting.extend(
            world
                .schedule_runs
                .values()
                .filter(|e| e.holds_slot())
                .filter_map(|e| e.target.account.clone())
                .filter(|a| a.name.is_none()),
        );
        self.sign_ins.retain(|a, c| {
            world.sign_in_programs.get(a) == Some(&c.program)
                || self.plugin_accounts.contains(a)
                || self.schedules.waiting.contains(a)
                || self.sign_in_reads.contains(a)
        });
        let mut work = Vec::new();
        let mut programs = world.sign_in_programs.clone();
        for account in self.plugin_accounts.iter().chain(&self.schedules.waiting) {
            programs
                .entry(account.clone())
                .or_insert_with(|| default_probe(account));
        }
        for (account, program) in &programs {
            let Ok(host) = self.reach.host(&account.machine) else {
                continue;
            };
            if self.sign_in_reads.contains(account) {
                continue;
            }
            if let Some(check) = self.sign_ins.get(account) {
                let due = check.retry.as_ref().map_or_else(
                    || check.asked_ms.saturating_add(CHECK_SIGN_IN_EVERY_MS),
                    |f| f.next(CHECK_SIGN_IN_EVERY_MS),
                );
                if &check.program == program && now_ms < due {
                    next.at(due);
                    continue;
                }
            }
            let Ok(runner) = self.disk_runner(world, &account.machine) else {
                continue;
            };
            let retry = self
                .sign_ins
                .get(account)
                .filter(|c| &c.program == program)
                .and_then(|c| c.retry.clone());
            let found = self
                .sign_ins
                .get(account)
                .filter(|c| &c.program == program)
                .and_then(|c| c.found.clone());
            self.sign_ins.insert(
                account.clone(),
                SignInCheck {
                    asked_ms: now_ms,
                    program: program.clone(),
                    found,
                    retry,
                },
            );
            next.at(now_ms.saturating_add(CHECK_SIGN_IN_EVERY_MS));
            self.sign_in_reads.insert(account.clone());
            let mut program = program.clone();
            if host.is_none()
                && let Ok(env) = daemon_env(None, None, None, self.programs.0.as_deref())
            {
                program
                    .env
                    .extend(env.into_iter().filter(|(k, _)| k == "PATH"));
            }
            let (a, lost) = (account.clone(), account.clone());
            work.push(self.git_work(
                runner,
                &account.machine,
                None,
                move |held, on| Called::SignIn {
                    account: a,
                    result: held.exec(on, &program),
                },
                move |e| Called::SignIn {
                    account: lost,
                    result: Err(e),
                },
            ));
        }
        work
    }

    /// A line for each declared account whose last check found it not signed
    /// in, or could not check it.
    fn sign_in_problems(&self) -> impl Iterator<Item = String> + '_ {
        self.sign_ins
            .iter()
            .filter_map(|(account, check)| match &check.found {
                Some(Err(why)) => Some(format!(
                    "account {account}: {why}{}",
                    check.retry.as_ref().map_or(String::new(), |f| format!(
                        "; failed {} time(s), next attempt at {} ms",
                        f.failures,
                        f.next(CHECK_SIGN_IN_EVERY_MS)
                    ))
                )),
                _ => None,
            })
    }

    /// Starts each read of a machine's work disk that is due
    /// ([`World::disk_machines`]): once [`READ_DISK_EVERY_MS`] has passed since the
    /// last, or at once for one never read or whose limit changed.
    fn read_disk(&mut self, world: &World, now_ms: u64, next: &mut Next) -> Vec<Work> {
        let machines = world.disk_machines();
        self.disks.retain(|m, _| machines.contains(m));
        self.free_only.retain(|m| machines.contains(m));
        self.trees.retain(|id, s| {
            machines.contains(&s.tree.machine) && world.held_tree(id).as_ref() == Some(&s.tree)
        });
        self.disk_asked.retain(|m, _| machines.contains(m));
        self.disk_failed.retain(|m, _| machines.contains(m));
        let mut work = Vec::new();
        for machine in machines {
            if self.disk_reads.contains(&machine) {
                continue;
            }
            let limit = world.disk_limits.get(&machine).copied();
            if let Some(&(at, seen)) = self.disk_asked.get(&machine) {
                let due = self.disk_failed.get(&machine).map_or_else(
                    || at.saturating_add(READ_DISK_EVERY_MS),
                    |f| f.next(READ_DISK_EVERY_MS),
                );
                if seen == limit && now_ms < due {
                    next.at(due);
                    continue;
                }
            }
            let paths = world.disk_paths(&machine);
            if paths.is_empty() {
                continue;
            }
            let Ok(runner) = self.disk_runner(world, &machine) else {
                continue;
            };
            if self
                .disk_asked
                .get(&machine)
                .is_some_and(|(_, old)| *old != limit)
            {
                self.disk_failed.remove(&machine);
            }
            self.disk_asked.insert(machine.clone(), (now_ms, limit));
            next.at(now_ms.saturating_add(READ_DISK_EVERY_MS));
            self.disk_reads.insert(machine.clone());
            let trees = if self.free_only.contains(&machine) {
                Vec::new()
            } else {
                world
                    .folders
                    .values()
                    .filter(|f| f.machine == machine)
                    .filter_map(|f| world.held_tree(&f.id))
                    .collect()
            };
            let program = disk::program(&paths, &trees);
            let on_failure = trees.clone();
            let (m, lost) = (machine.clone(), machine.clone());
            work.push(self.git_work(
                runner,
                &machine,
                None,
                move |held, on| Called::Disk {
                    trees,
                    machine: m,
                    read_ms: now_ms,
                    result: held.exec_within(on, &program, disk::WITHIN),
                },
                move |e| Called::Disk {
                    trees: on_failure,
                    machine: lost,
                    read_ms: now_ms,
                    result: Err(e),
                },
            ));
        }
        work
    }

    /// The runner that reads `machine`'s disk: the one that runs the git programs
    /// on its work folders, or for this machine with none, the global one.
    fn disk_runner(&self, world: &World, machine: &MachineId) -> Result<usize, String> {
        let scope = world
            .folders
            .values()
            .filter(|f| !f.leaving && &f.machine == machine)
            .map(|f| f.project.clone())
            .min()
            .map_or(Scope::Global, Scope::Project);
        self.pick(world, &scope, Role::Author)
    }

    fn register_prompt(
        &mut self,
        agent: &str,
        runner: usize,
        machine: Option<String>,
        request: Option<&prompt::Request>,
    ) {
        if let Some(request) = request {
            self.first.insert(
                agent.to_owned(),
                startup::Pending::new(
                    runner,
                    machine,
                    request.input.check,
                    request.identity.clone(),
                ),
            );
        }
    }

    /// Starts work that opens each runner's feed whose updates are not coming in,
    /// once the wait after the last try has passed, and notes the next try in
    /// `next`.
    fn follow(&mut self, now_ms: u64, next: &mut Next) -> Vec<Work> {
        let mut work = Vec::new();
        for (i, a) in self.adapters.iter_mut().enumerate() {
            if a.following {
                continue;
            }
            if a.feed.following() {
                a.follow_delay_ms = FOLLOW_AGAIN_MS;
                continue;
            }
            if now_ms < a.follow_again_ms {
                next.at(a.follow_again_ms);
                continue;
            }
            a.following = true;
            let held = Arc::clone(&a.runner);
            work.push(Work::blocking_or(
                move || {
                    let _ = held.follow();
                    Called::Followed { runner: i }
                },
                move |_| Called::Followed { runner: i },
            ));
        }
        work
    }

    /// Starts `launch`'s program in a terminal of the runner its settings name:
    /// the agent is logged as started now and the terminal starts in work. Refused
    /// when the last start on that runner and machine failed within [`START_AGAIN_MS`].
    fn run(
        &mut self,
        world: &World,
        launch: &Launch,
        runtime: &str,
        program: &Program,
        before: Option<&Program>,
        resume: Option<&ResumeRun>,
    ) -> Outcome {
        if self.starting.contains_key(&launch.agent.0) {
            return Outcome::Failed(format!("{} is already starting", launch.agent));
        }
        if let Some(wait) = world.launch_wait(launch, runtime, self.due_ms) {
            return Outcome::Failed(wait.reason);
        }
        if self.plugins_missing(world, launch, runtime) {
            if launch.discussion.is_some() || launch.cut.is_some() {
                let key = temet_work_world::admission::Key::for_launch(launch);
                let wait = self.plugin_waits.remove(&key).expect("missing plugins");
                return Outcome::Failed(wait.reason);
            }
            return Outcome::done();
        }
        let brief = &launch.brief;
        let scope = world.agent_scope(&launch.group, brief.issue.as_ref());
        let chosen = match self.pick(world, &scope, brief.role) {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e),
        };
        if self.checks.busy(launch, runtime, chosen, self.due_ms) {
            return Outcome::done();
        }
        let machine = match self.reach.host(&launch.machine) {
            Ok(machine) => machine,
            Err(why) => return Outcome::Failed(why),
        };
        let place = machine.clone().unwrap_or_else(|| "this machine".into());
        let seat = launch.execution.map(|execution| {
            format!(
                " for {} execution {execution}",
                temet_work_world::admission::Key::for_launch(launch)
            )
        });
        if let Some(f) = self
            .start_failed
            .get(&(chosen, machine.clone(), seat.clone()))
            && self.due_ms < f.next(START_AGAIN_MS)
        {
            return Outcome::Failed(format!(
                "{}; the {} runner{}{place} until {} ms after {} failures ({} minute wait)",
                f.why,
                self.adapters[chosen].id,
                temet_work_world::admission::RESTS,
                f.next(START_AGAIN_MS),
                f.failures,
                retry_delay(START_AGAIN_MS, f.failures) / 60_000
            ));
        }
        let remote = match (&machine, &world.daemon_host) {
            (None, _) => None,
            (Some(_), Some(host)) => Some(host.clone()),
            (Some(m), None) => {
                return Outcome::Failed(format!(
                    "{} would run on the machine {m} (the `machine` of its work folder, or \
                     for a reader its `machine` setting), but \
                     `daemon_host` is not set in config.toml: set it to this machine's \
                     name as {m} reaches it over SSH, so the agent can report back",
                    launch.agent
                ));
            }
        };
        let readers = match world.readers_checkout(launch) {
            Some(temet_work_world::placement::ReadersCheckout {
                project,
                checkout,
                in_use: true,
            }) => {
                let Some(path) = brief.folder.clone() else {
                    return Outcome::Failed(format!("{} has no folder to prepare", launch.agent));
                };
                let key = (launch.machine.clone(), checkout.path.clone());
                let steps = vec![prepare::refresh_readers_folder(
                    &checkout.path,
                    &path.to_string_lossy(),
                    &world.worktrees_root(&project, &checkout.path),
                )];
                let lock = Arc::clone(self.checkouts.entry(key.clone()).or_default());
                Some(ReadersPrep {
                    path,
                    steps,
                    cleanup: None,
                    lock,
                    key,
                    in_use: true,
                })
            }
            Some(temet_work_world::placement::ReadersCheckout {
                project, checkout, ..
            }) => {
                let Some(path) = brief.folder.clone() else {
                    return Outcome::Failed(format!("{} has no folder to prepare", launch.agent));
                };
                let key = (launch.machine.clone(), checkout.path.clone());
                if let Some(f) = self.readers_unprepared.get(&key)
                    && self.due_ms < f.next(PREPARE_AGAIN_MS)
                {
                    return Outcome::Failed(f.why.clone());
                }
                let mut steps = Vec::new();
                if checkout.clones {
                    let setup = world
                        .text_at(&Scope::Project(project.clone()), None, "setup")
                        .filter(|s| !s.trim().is_empty());
                    match clone_program(
                        world,
                        &project,
                        &launch.machine,
                        &checkout.path,
                        setup.as_deref(),
                        &launch.agent.0,
                    ) {
                        Ok(p) => steps.push(p),
                        Err(why) => return Outcome::Failed(why),
                    }
                }
                steps.push(prepare::readers_folder(
                    &checkout.path,
                    &path.to_string_lossy(),
                    &world.worktrees_root(&project, &checkout.path),
                ));
                let cleanup = world.readers.as_ref().and_then(|root| {
                    let old = root.join(&project.0);
                    (old != path).then(|| {
                        prepare::remove_old_readers_folder(
                            &checkout.path,
                            &old.to_string_lossy(),
                            &root.to_string_lossy(),
                        )
                    })
                });
                let lock = Arc::clone(self.checkouts.entry(key.clone()).or_default());
                Some(ReadersPrep {
                    path,
                    steps,
                    cleanup,
                    lock,
                    key,
                    in_use: false,
                })
            }
            None => None,
        };
        let mut labels = BTreeMap::from([
            ("agent".to_string(), launch.agent.0.clone()),
            ("group".to_string(), launch.group.0.clone()),
            ("role".to_string(), brief.role.name().to_string()),
        ]);
        if let Some(issue) = &brief.issue {
            labels.insert("issue".to_string(), issue.to_string());
        }
        if let Some(log) = &world.log {
            labels.insert("log".to_string(), log.clone());
        }
        let mut program = program.clone();
        let mut before = before.cloned();
        let secret = match self.secrets.next() {
            Ok(s) => s,
            Err(e) => {
                return Outcome::Failed(format!("cannot make a secret for {}: {e}", launch.agent));
            }
        };
        let secret_digest = digest(&secret);
        if self.adapters[chosen].runner.tracks_terminals() {
            labels.insert("launch".into(), secret_digest.0.clone());
        }
        let mut added = vec![
            (AGENT_VAR.to_string(), launch.agent.0.clone()),
            (SECRET_VAR.to_string(), secret),
            (PERSON_VAR.to_string(), String::new()),
        ];
        let socket = std::env::var("TEMET_WORK_SOCKET").ok();
        let path = match daemon_env(
            remote.as_deref(),
            socket.as_deref(),
            self.local_socket.as_deref(),
            self.programs.0.as_deref(),
        ) {
            Ok(env) => {
                let path: Vec<(String, String)> =
                    env.iter().filter(|(k, _)| k == "PATH").cloned().collect();
                if let Some(before) = before.as_mut() {
                    before.env.extend(path.iter().cloned());
                }
                added.extend(env);
                path
            }
            Err(why) => return Outcome::Failed(why),
        };
        program.env.extend(added.iter().cloned());
        let mut not_resumed = None;
        let hears = launch
            .resume
            .as_ref()
            .map(|r| r.messages.clone())
            .unwrap_or_default();
        if let (Some(ResumeRun::Skipped { why, .. }), false) = (resume, hears.is_empty()) {
            eprintln!("not resumed: {}: {why}", launch.agent);
            let issue = brief.issue.clone();
            return Outcome::Done {
                events: issue
                    .map(|issue| not_heard(&issue, &hears, why))
                    .unwrap_or_default(),
                effects: Vec::new(),
            };
        }
        let manual_resume = launch.resume.as_ref().is_some_and(|r| r.by_person);
        let by_person = manual_resume || launch.discussion.is_some();
        if manual_resume {
            match resume {
                Some(ResumeRun::Try { .. }) => {}
                Some(ResumeRun::Skipped { why, .. }) => return Outcome::Failed(why.clone()),
                Some(ResumeRun::Fork { .. }) | None => {
                    return Outcome::Failed("the runtime supplied no resume program".into());
                }
            }
        }
        let fresh = hears.is_empty() && !manual_resume;
        let resume = match resume {
            Some(ResumeRun::Try {
                from,
                session_id,
                check,
                program: resumed,
            }) => {
                let mut check = check.clone();
                check.env.extend(path.iter().cloned());
                let mut resumed = resumed.clone();
                resumed.env.extend(added);
                self.resuming.insert(
                    launch.agent.0.clone(),
                    (from.clone(), session_id.clone(), hears.clone()),
                );
                Some((check, resumed))
            }
            Some(ResumeRun::Fork {
                warm,
                check,
                program: forked,
            }) => {
                let mut check = check.clone();
                check.env.extend(path.iter().cloned());
                let mut forked = forked.clone();
                forked.env.extend(added);
                self.forking.insert(launch.agent.0.clone(), warm.clone());
                Some((check, forked))
            }
            Some(ResumeRun::Skipped { from, why }) => {
                eprintln!("not resumed: {}: {why}", launch.agent);
                not_resumed = Some(Event::SessionNotResumed {
                    agent: launch.agent.clone(),
                    from: from.clone(),
                    why: why.clone(),
                });
                None
            }
            None => None,
        };
        let start = Start {
            program,
            cwd: brief
                .folder
                .clone()
                .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
                .unwrap_or_else(|| PathBuf::from("/")),
            labels,
            machine: machine.clone(),
        };
        let agent = launch.agent.0.clone();
        let request = launch.initial.clone().map(|input| {
            let identity = secret_digest.0.clone();
            prompt::Request {
                dir: self
                    .prompt_dir
                    .clone()
                    .unwrap_or_else(|| startup::directory(world.log.as_deref())),
                identity,
                task: brief.task.clone(),
                role: brief.role.name(),
                input,
                continues: launch.continues.is_some(),
            }
        });
        let cutting = launch.cut.is_some();
        let started = Event::AgentStarted {
            agent: launch.agent.clone(),
            group: launch.group.clone(),
            role: brief.role,
            issue: brief.issue.clone(),
            machine: launch.machine.clone(),
            folder: launch.folder.clone(),
            fresh: launch.fresh,
            secret_digest: Some(secret_digest),
            runtime: Some(runtime.to_string()),
            model: brief.model.clone(),
            effort: brief.effort.clone(),
            session_id: brief.session_id.clone(),
            brief: None,
            base: None,
            issue_text: None,
        };
        let under = launch.account.clone().map(|account| Event::AgentAccount {
            agent: launch.agent.clone(),
            account,
        });
        let stage = launch
            .stage
            .as_ref()
            .zip(launch.execution)
            .map(|(stage, execution)| Event::AgentStage {
                location: Some(temet_work_world::transcript::Location {
                    cwd: start.cwd.clone(),
                    home: launch.config_home.clone(),
                }),
                agent: launch.agent.clone(),
                stage: stage.clone(),
                execution,
                seat: launch.seat.clone(),
            });
        let variant = launch.variant.as_ref().map(|v| Event::AgentVariant {
            agent: launch.agent.clone(),
            variant: temet_work_world::variants::VariantUsed::of(v),
        });
        let events = std::iter::once(started)
            .chain(by_person.then(|| Event::AgentByPerson {
                agent: launch.agent.clone(),
            }))
            .chain(under)
            .chain(stage)
            .chain(variant)
            .chain(not_resumed)
            .chain([Event::LaunchPending {
                agent: launch.agent.clone(),
            }])
            .collect();
        let discussion = launch.discussion.is_some();
        let forks = self.forking.contains_key(&launch.agent.0);
        if let Some(check) = &launch.check {
            let mut pending = launch.clone();
            if let Some(cleanup) = pending.check.as_mut().and_then(|c| c.cleanup.as_mut()) {
                cleanup.env.extend(path);
            }
            let id = self.checks.reserve(pending, runtime, chosen, seat, events);
            let held = Arc::clone(&self.adapters[chosen].runner);
            let check = check.clone();
            return Outcome::later(Work::blocking_or(
                move || {
                    let result = readiness::Attempt {
                        discussion,
                        cutting,
                        request,
                        held,
                        agent,
                        start,
                        readers,
                        before,
                        resume,
                        fresh,
                        forks,
                    }
                    .run(&check);
                    Called::Checked(id, result)
                },
                move |_| {
                    Called::Checked(
                        id,
                        readiness::ResultOfCheck::Failed("readiness command interrupted".into()),
                    )
                },
            ));
        }
        self.starting.insert(agent.clone(), seat);
        self.started_here.insert(agent.clone());
        let held = Arc::clone(&self.adapters[chosen].runner);
        self.register_prompt(&agent, chosen, machine.clone(), request.as_ref());
        let lost = (agent.clone(), machine.clone());
        let work = Work::blocking_or(
            move || {
                if cutting
                    && (readers.is_some() || before.is_some())
                    && let Err(why) = original_folder(&held, &start)
                {
                    return Called::Started {
                        agent,
                        runner: chosen,
                        machine,
                        result: Err(NotUp {
                            why: why.clone(),
                            sent: false,
                        }),
                        prompt: None,
                        resumed: Some(Err(why)),
                        readers_ready: None,
                        old_readers: None,
                    };
                }
                let mut old_readers = None;
                if let Some(r) = &readers {
                    let place = start.machine.as_deref().unwrap_or("this machine");
                    match r.run(&held, start.machine.as_deref(), place) {
                        Ok(cleaned) => old_readers = cleaned,
                        Err(why) if r.in_use => {
                            eprintln!("starting {agent} in the folder as it stands: {why}");
                        }
                        Err(why) => {
                            eprintln!("not started: {agent}: {why}");
                            return Called::ReadersUnprepared {
                                agent,
                                checkout: r.key.clone(),
                                why,
                            };
                        }
                    }
                }
                let (chosen_start, resumed) = select_start(
                    &held,
                    &agent,
                    &start,
                    Preparation::new(discussion, before.as_ref()),
                    resume.as_ref(),
                    fresh,
                    cutting,
                );
                let (result, prompt) = start_selected(
                    &held,
                    &agent,
                    chosen_start,
                    !forks && resumed == Some(Ok(())),
                    request,
                );
                Called::Started {
                    prompt,
                    agent,
                    runner: chosen,
                    machine,
                    result,
                    resumed,
                    readers_ready: readers.filter(|r| !r.in_use).map(|r| r.key),
                    old_readers,
                }
            },
            move |why| {
                let (agent, machine) = lost;
                Called::Started {
                    agent,
                    runner: chosen,
                    machine,
                    result: Err(NotUp { why, sent: true }),
                    prompt: None,
                    resumed: None,
                    readers_ready: None,
                    old_readers: None,
                }
            },
        );
        Outcome::Later { events, work }
    }

    /// Stops `agent`'s terminal for the loop ([`Effect::StopAgent`]). One whose
    /// terminal is still starting keeps its slot until that terminal is stopped.
    fn stop_asked(&mut self, world: &World, agent: &AgentId, now_ms: u64) -> Outcome {
        if let Some(first) = self.first.get(&agent.0) {
            first.cancel();
            if first.terminal.is_some() {
                return self.fail_first(&agent.0, "first prompt cancelled", now_ms);
            }
        }
        if self.starting.contains_key(&agent.0) {
            self.cancelled_starts.insert(agent.0.clone());
            return Outcome::done();
        }
        let refusal = self.refused.get(&agent.0).map(|r| {
            (
                r.at_ms
                    .saturating_add(retry_delay(STOP_AGAIN_MS, r.failures)),
                r.why.clone(),
            )
        });
        if self.stopping.contains(&agent.0) {
            return refusal.map_or_else(Outcome::done, |(_, why)| Outcome::Failed(why));
        }
        if let Some((at, why)) = &refusal
            && self.due_ms < *at
        {
            return Outcome::Failed(why.clone());
        }
        let Some((i, terminal)) = self.terminals.get(&agent.0).cloned() else {
            return Outcome::Failed(format!("no terminal is known for {agent}"));
        };
        if world.person_stopped(agent).is_some() {
            self.forget_wait(&agent.0);
        } else if let Some(wait) = self.unpushed.get_mut(&agent.0) {
            wait.ask();
            return Outcome::done();
        } else if refusal.is_none()
            && let Some(a) = world.agents.get(agent)
            && let Some(read) = self.before_stop(world, a, Stop::Asked, now_ms)
        {
            return Outcome::later(read);
        }
        Outcome::later(self.stop_work(&agent.0, i, terminal, Stop::Asked))
    }

    /// Takes in a start that came back. A terminal that started for an agent that
    /// has ended meanwhile is stopped; a terminal that did not start ends its agent
    /// as not started.
    fn after_start(
        &mut self,
        agent: String,
        runner: usize,
        machine: Option<String>,
        result: StartedTerminal,
        world: &World,
        now_ms: u64,
    ) -> Outcome {
        if !self.starting.contains_key(&agent)
            && world
                .agents
                .get(&AgentId::new(&agent))
                .is_some_and(|a| a.discussion.is_some())
        {
            return Outcome::done();
        }
        let seat = self.starting.remove(&agent).flatten();
        let cancelled = self.cancelled_starts.remove(&agent);
        let id = AgentId::new(agent.clone());
        let ended = world
            .agents
            .get(&id)
            .is_some_and(|a| a.state == AgentState::Ended);
        let key = (runner, machine.clone(), seat);
        let launch = result
            .as_ref()
            .ok()
            .and_then(|(terminal, core)| self.opened(world, &id, runner, terminal, core.clone()));
        let result = match result.map(|(terminal, _)| terminal) {
            Err(NotUp { sent: true, .. }) if self.terminals.contains_key(&agent) => {
                Ok(self.terminals[&agent].1.clone())
            }
            result => result,
        };
        match result {
            Ok(terminal) if ended || cancelled => {
                self.start_failed.remove(&key);
                self.started_here.remove(&agent);
                self.terminals
                    .insert(agent.clone(), (runner, terminal.clone()));
                Outcome::Later {
                    events: launch.into_iter().collect(),
                    work: self.stop_work(
                        &agent,
                        runner,
                        terminal,
                        if ended { Stop::Ended } else { Stop::Asked },
                    ),
                }
            }
            Ok(terminal) => {
                self.start_failed.remove(&key);
                self.terminals.insert(agent.clone(), (runner, terminal));
                self.started_here.insert(agent);
                Outcome::Done {
                    events: launch
                        .into_iter()
                        .chain(
                            world
                                .pending_prompt(&id)
                                .then(|| Event::PromptDelivered { agent: id.clone() }),
                        )
                        .chain([Event::LaunchSettled {
                            agent: id.clone(),
                            up: true,
                        }])
                        .collect(),
                    effects: Vec::new(),
                }
            }
            Err(NotUp { why, sent }) => {
                if sent {
                    self.unknown.insert(agent.clone());
                }
                self.started_here.remove(&agent);
                remember_failure(&mut self.start_failed, key, now_ms, &why);
                if ended {
                    return Outcome::Done {
                        events: (!sent)
                            .then_some(Event::LaunchSettled {
                                agent: id,
                                up: false,
                            })
                            .into_iter()
                            .collect(),
                        effects: Vec::new(),
                    };
                }
                Outcome::Done {
                    events: std::iter::once(Event::AgentNotStarted {
                        agent: id.clone(),
                        why,
                    })
                    .chain((!sent).then_some(Event::LaunchSettled {
                        agent: id,
                        up: false,
                    }))
                    .collect(),
                    effects: Vec::new(),
                }
            }
        }
    }

    /// Takes in a stop that came back. One that ended the terminal, or found it
    /// gone or unknown, ends its agent; a failed stop is recorded for its next try.
    fn after_stop(&mut self, stopped: Stopped, world: &World, now_ms: u64) -> Outcome {
        let Stopped {
            agent,
            runner,
            terminal,
            stop,
            result,
        } = stopped;
        self.stopping.remove(&agent);
        let id = AgentId::new(agent.clone());
        let ended = world
            .agents
            .get(&id)
            .is_some_and(|a| a.state == AgentState::Ended);
        let closed = result
            .as_ref()
            .ok()
            .and_then(|()| self.closed(world, &id, runner, &terminal));
        let how = match &result {
            Ok(()) => Ok(Ended::Stopped),
            Err(RunnerError::Gone | RunnerError::Unknown(_)) => Ok(Ended::NotThere),
            Err(e) => Err(e.clone()),
        };
        if ended || matches!(stop, Stop::Ended) {
            match how {
                Ok(_) => {
                    self.unstopped.remove(&agent);
                    self.refused.remove(&agent);
                    self.unknown.remove(&agent);
                    self.end_session(&agent);
                    return Outcome::Done {
                        events: closed
                            .into_iter()
                            .chain(world.launch_pending(&id).then_some(Event::LaunchSettled {
                                agent: id,
                                up: false,
                            }))
                            .collect(),
                        effects: Vec::new(),
                    };
                }
                Err(e) => {
                    let failures = self
                        .unstopped
                        .get(&agent)
                        .map_or(1, |(_, _, _, n)| n.saturating_add(1));
                    eprintln!(
                        "cannot stop {agent}'s terminal {terminal}: {e}; failure {failures}, retry in {} s",
                        retry_delay(STOP_AGAIN_MS, failures) / 1_000
                    );
                    self.unstopped
                        .insert(agent, (runner, terminal, now_ms, failures));
                }
            }
            return Outcome::done();
        }
        let lost_now = || self.adapters[runner].feed.latest(&terminal) == Some(Status::Lost);
        let reminded = matches!(stop, Stop::Reminded { .. });
        let lost = match (stop, how) {
            (Stop::Asked, Err(e)) => {
                let why = e.to_string();
                let reached = !matches!(e, RunnerError::Unreached(_))
                    || self.refused.get(&agent).is_some_and(|r| r.reached);
                let failures = self
                    .refused
                    .get(&agent)
                    .map_or(1, |r| r.failures.saturating_add(1));
                self.refused.insert(
                    agent,
                    Refused {
                        failures,
                        at_ms: now_ms,
                        why: why.clone(),
                        reached,
                    },
                );
                return Outcome::Failed(why);
            }
            (Stop::Again { .. }, Err(e)) => {
                let reached = !matches!(e, RunnerError::Unreached(_))
                    || self.refused.get(&agent).is_some_and(|r| r.reached);
                let failures = self
                    .refused
                    .get(&agent)
                    .map_or(1, |r| r.failures.saturating_add(1));
                self.refused.insert(
                    agent,
                    Refused {
                        failures,
                        at_ms: now_ms,
                        why: e.to_string(),
                        reached,
                    },
                );
                return Outcome::done();
            }
            (Stop::Reminded { .. }, Err(e)) => {
                if let Some(count) = self.counts.get_mut(&agent) {
                    count.may_have_stopped |= !matches!(e, RunnerError::Unreached(_));
                    count.last_try_ms = Some(now_ms);
                    count.stop_failures = count.stop_failures.saturating_add(1);
                    count.refusal = Some(e);
                }
                return Outcome::done();
            }
            (Stop::Asked, Ok(_)) => false,
            (
                Stop::Again {
                    lost_before,
                    spared,
                }
                | Stop::Reminded {
                    lost_before,
                    spared,
                },
                Ok(how),
            ) => match how {
                Ended::Stopped => lost_before,
                Ended::NotThere => lost_before || (spared && lost_now()),
            },
            (Stop::Ended, _) => return Outcome::done(),
        };
        self.end_session(&agent);
        self.refused.remove(&agent);
        self.counts.remove(&agent);
        let idle = (reminded && !lost).then(|| Event::StoppedAfterReminders { agent: id.clone() });
        Outcome::Done {
            events: closed
                .into_iter()
                .chain(idle)
                .chain(world.launch_pending(&id).then_some(Event::LaunchSettled {
                    agent: id.clone(),
                    up: false,
                }))
                .chain([Event::AgentChanged {
                    agent: id,
                    state: AgentState::Ended,
                    lost,
                }])
                .collect(),
            effects: Vec::new(),
        }
    }

    /// Takes in a send that came back. A message that arrived reports its issue
    /// told, or its agent briefed, and the next message waiting for the agent goes.
    /// A terminal found gone ends its agent; any other failure keeps the message.
    fn after_send(&mut self, sent: Sent, world: &World, now_ms: u64) -> Outcome {
        let Sent {
            agent,
            terminal,
            what,
            heard,
            result,
        } = sent;
        self.sending.remove(&agent);
        let id = AgentId::new(agent.clone());
        let ended = world
            .agents
            .get(&id)
            .is_some_and(|a| a.state == AgentState::Ended);
        let queued = match what {
            Sending::Message(n) => self.outbox.iter().position(|m| m.id == n),
            Sending::Continue { .. } => None,
        };
        let result = result.map(|d| {
            for line in &d.log {
                eprintln!("input box: {agent}: {line}");
            }
            d.how
        });
        match result {
            Ok(deliver::How::Held(reason)) => {
                if let Some(at) = queued {
                    self.outbox[at].sending = false;
                }
                if ended {
                    return Outcome::done();
                }
                let hold = self.held.entry(agent.clone()).or_insert(Hold {
                    count: 0,
                    reason: String::new(),
                    continues: false,
                    issue: world.agents.get(&id).and_then(|a| a.issue.clone()),
                });
                hold.count = hold.count.saturating_add(1);
                hold.reason.clone_from(&reason);
                hold.continues = matches!(what, Sending::Continue { .. });
                eprintln!(
                    "input box: {agent}: {reason}; held ({} of {})",
                    hold.count,
                    deliver::HOLD_POLLS
                );
                if hold.count < deliver::HOLD_POLLS {
                    self.hold_until.insert(
                        agent,
                        now_ms.saturating_add(
                            SEND_AGAIN_MS.saturating_mul(1 << (hold.count - 1).min(10)),
                        ),
                    );
                } else {
                    self.hold_until.remove(&agent);
                }
                Outcome::done()
            }
            Ok(how) => {
                self.send_failures.remove(&agent);
                self.send_again.remove(&agent);
                self.held.remove(&agent);
                self.hold_until.remove(&agent);
                if how == deliver::How::Stuck && !ended {
                    self.stuck.insert(
                        agent.clone(),
                        format!(
                            "{agent}: the message stays unsent in its input box after {} more \
                             Enter presses",
                            deliver::ENTERS
                        ),
                    );
                } else {
                    self.stuck.remove(&agent);
                }
                let mut events = Vec::new();
                let mut keep = None;
                if let Some(at) = queued {
                    let m = self.outbox.remove(at);
                    if let Some(wait) = self.unpushed.get_mut(&agent) {
                        wait.sent(m.id);
                    }
                    if !ended {
                        if m.tells {
                            if let Some(issue) = m.issue {
                                if how == deliver::How::Went
                                    && let Some(prompt) = m.prompt
                                    && world
                                        .issues
                                        .get(&issue)
                                        .is_some_and(|i| m.upto >= i.tells_from)
                                {
                                    keep = Some(Effect::KeepPrompt {
                                        issue: issue.clone(),
                                        agent: id.clone(),
                                        upto: m.upto,
                                        prompt,
                                    });
                                }
                                if let Some(a) = world.agents.get(&id)
                                    && let Some(flow) =
                                        world.issues.get(&issue).and_then(|i| i.flow.as_ref())
                                    && world.agent_is_active_for_stage(a, &world.issues[&issue])
                                {
                                    events.push(Event::StageTold {
                                        issue,
                                        stage: if a.role == Role::Reviewer {
                                            a.stage.clone().unwrap_or_else(|| flow.stage.clone())
                                        } else {
                                            flow.stage.clone()
                                        },
                                        generation: if a.role == Role::Reviewer {
                                            a.execution.unwrap_or(flow.generation)
                                        } else {
                                            flow.generation
                                        },
                                        seat: a.seat.clone(),
                                        upto: m.upto,
                                    });
                                } else if world.issues.get(&issue).is_none_or(|i| i.flow.is_none())
                                {
                                    events.push(Event::Told {
                                        issue,
                                        upto: m.upto,
                                    });
                                }
                            }
                        } else if m.briefs {
                            if let Some(issue) = m.issue {
                                if how == deliver::How::Went
                                    && let Some(prompt) = m.prompt
                                    && world.agents.get(&id).is_some_and(|a| {
                                        a.awaits_brief()
                                            && a.works_on(&issue)
                                            && a.assigned_at.is_some_and(|at| at <= m.upto)
                                    })
                                {
                                    keep = Some(Effect::KeepPrompt {
                                        issue: issue.clone(),
                                        agent: id.clone(),
                                        upto: world.agents[&id].heard,
                                        prompt,
                                    });
                                }
                                events.push(Event::Briefed {
                                    agent: id.clone(),
                                    issue,
                                });
                            }
                        } else if let (Some(n), Some(issue)) = (m.hears, m.issue) {
                            if how == deliver::How::Stuck {
                                events.push(Event::MessageNotHeard {
                                    issue,
                                    message: n,
                                    why: "the message remains in the input box after delivery"
                                        .into(),
                                });
                            } else {
                                events.push(Event::MessageHeard {
                                    issue,
                                    message: n,
                                    agent: id.clone(),
                                    resumed: false,
                                });
                            }
                        }
                    }
                }
                if let Some(effect) = keep
                    && !events.is_empty()
                {
                    return Outcome::Done {
                        events,
                        effects: vec![effect],
                    };
                }
                if let (Sending::Continue { at }, false) = (what, ended) {
                    events.push(Event::Continued {
                        agent: id,
                        due_ms: at,
                    });
                }
                if ended {
                    return Outcome::Done {
                        events,
                        effects: Vec::new(),
                    };
                }
                let mut seen = BTreeMap::new();
                if let Sending::Continue { .. } = what {
                    seen.insert(
                        AgentId::new(agent.clone()),
                        AgentState::Working {
                            doing: String::new(),
                        },
                    );
                }
                match self.deliver(world, &seen, Some(&agent), now_ms).pop() {
                    Some(work) => Outcome::Later { events, work },
                    None => Outcome::Done {
                        events,
                        effects: Vec::new(),
                    },
                }
            }
            Err(RunnerError::Gone | RunnerError::Unknown(_)) => {
                if let Some(at) = queued {
                    self.outbox.remove(at);
                }
                let same = self
                    .terminals
                    .get(&agent)
                    .is_some_and(|(_, t)| *t == terminal);
                if ended || !same {
                    return Outcome::done();
                }
                self.terminals.remove(&agent);
                Outcome::Done {
                    events: vec![Event::AgentChanged {
                        agent: id,
                        state: AgentState::Ended,
                        lost: false,
                    }],
                    effects: Vec::new(),
                }
            }
            Err(RunnerError::Busy | RunnerError::Blocked) => {
                if let Some(at) = queued {
                    self.outbox[at].sending = false;
                }
                let newly_ready = self.heard.get(&agent).copied().unwrap_or_default() != heard
                    && self.terminals.get(&agent).is_some_and(|(i, t)| {
                        matches!(
                            self.adapters[*i].feed.latest(t),
                            Some(Status::Between | Status::Error { .. })
                        )
                    });
                if !newly_ready {
                    self.send_again
                        .insert(agent, now_ms.saturating_add(SEND_AGAIN_MS));
                }
                Outcome::done()
            }
            Err(error) => {
                if let Some(at) = queued {
                    self.outbox[at].sending = false;
                }
                if ended {
                    return Outcome::done();
                }
                let failure = self
                    .send_failures
                    .entry(agent.clone())
                    .or_insert(SendFailure {
                        count: 0,
                        reason: String::new(),
                        issue: world.agents.get(&id).and_then(|a| a.issue.clone()),
                        again: None,
                    });
                failure.count = failure.count.saturating_add(1);
                failure.reason = error.to_string();
                failure.again = (matches!(error, RunnerError::Unreached(_))
                    && failure.count < SEND_ATTEMPTS)
                    .then(|| {
                        now_ms.saturating_add(
                            SEND_AGAIN_MS.saturating_mul(1 << (failure.count - 1).min(10)),
                        )
                    });
                let events = if failure.again.is_none() {
                    self.outbox
                        .iter()
                        .filter(|m| m.agent == agent)
                        .filter_map(|m| {
                            Some(Event::MessageNotHeard {
                                issue: m.issue.clone()?,
                                message: m.hears?,
                                why: format!(
                                    "delivery paused after {} attempts: {}",
                                    failure.count, failure.reason
                                ),
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                if failure.again.is_none() {
                    self.outbox
                        .retain(|m| m.agent != agent || m.hears.is_none());
                }
                Outcome::Done {
                    events,
                    effects: Vec::new(),
                }
            }
        }
    }

    /// Takes in the error line read from a terminal's screen: the agent's errored
    /// state, and whether the line names a usage limit. What waited on the read is
    /// sent, unless the line names a limit.
    fn after_read(
        &mut self,
        agent: String,
        read: u64,
        seen_ms: u64,
        line: String,
        world: &World,
        now_ms: u64,
    ) -> Outcome {
        if self.reading.get(&agent) != Some(&read) {
            return Outcome::done();
        }
        self.reading.remove(&agent);
        let id = AgentId::new(agent);
        let recorded = world.agents.get(&id).map(|a| &a.state);
        if recorded.is_none_or(|s| matches!(s, AgentState::Ended | AgentState::Errored { .. })) {
            return Outcome::done();
        }
        let limit = errored::names_limit(&line);
        let state = AgentState::Errored { line, limit };
        let events = vec![Event::AgentChanged {
            agent: id.clone(),
            state: state.clone(),
            lost: false,
        }];
        let seen = BTreeMap::from([(id.clone(), state)]);
        let stop = world
            .agents
            .get(&id)
            .filter(|a| world.reminds(a))
            .and_then(|a| {
                let before = self.counts.remove(&id.0);
                self.remind_one(world, a, before, &seen, seen_ms, &mut Next::after(seen_ms))
            });
        match stop.or_else(|| self.deliver(world, &seen, Some(&id.0), now_ms).pop()) {
            Some(work) => Outcome::Later { events, work },
            None => Outcome::Done {
                events,
                effects: Vec::new(),
            },
        }
    }

    /// Work that calls `run` with the runner at `runner` and `machine`, holding the lock
    /// of the person's checkout at `checkout` when given, and brings back what it returns,
    /// or `lost` with why it panicked or why this daemon runs nothing on `machine`.
    fn git_work<T: std::any::Any + Send>(
        &mut self,
        runner: usize,
        machine: &MachineId,
        checkout: Option<&str>,
        run: impl FnOnce(&dyn Runner, Option<&str>) -> T + Send + 'static,
        lost: impl FnOnce(RunnerError) -> T + Send + 'static,
    ) -> Work {
        let lock = checkout.map(|c| {
            Arc::clone(
                self.checkouts
                    .entry((machine.clone(), c.to_string()))
                    .or_default(),
            )
        });
        let held = Arc::clone(&self.adapters[runner].runner);
        let on = match self.reach.host(machine) {
            Ok(on) => on,
            Err(why) => return Work::blocking(move || lost(RunnerError::Unreached(why))),
        };
        Work::blocking_or(
            move || {
                let _one_at_a_time = lock
                    .as_ref()
                    .map(|l| l.lock().unwrap_or_else(PoisonError::into_inner));
                run(held.as_ref(), on.as_deref())
            },
            move |why| lost(panicked(why)),
        )
    }

    /// Makes `folder` ready for `issue`'s author ([`Effect::Prepare`]), on its
    /// machine, in work, then runs the project's `setup` there. Within
    /// [`PREPARE_AGAIN_MS`] of a failed one, it answers with that one's reason.
    fn prepare(
        &mut self,
        world: &World,
        issue: &IssueId,
        folder: &FolderId,
        now_ms: u64,
    ) -> Outcome {
        if self
            .branch_holds
            .get(&(folder.clone(), issue.clone()))
            .is_some_and(|hold| now_ms < hold.next_ms)
        {
            return Outcome::done();
        }
        let waits = self.fetch_lock_waits.unwrap_or(FETCH_LOCK_WAITS);
        let last = self.unprepared.get(&(folder.clone(), issue.clone()));
        if self.preparing.contains(folder) {
            return last.map_or_else(Outcome::done, |f| Outcome::Failed(f.why.clone()));
        }
        if let Some(f) = last
            && now_ms < f.next(PREPARE_AGAIN_MS)
        {
            return Outcome::Failed(f.why.clone());
        }
        let Some(f) = world.folders.get(folder) else {
            return Outcome::Failed(format!("no work folder {folder} is known"));
        };
        let (git, checkout, at) = match &f.kind {
            FolderKind::Clone => return Outcome::done(),
            FolderKind::Worktree { checkout } => {
                let Some((path, branch)) = world.worktree_for(folder, issue) else {
                    return Outcome::Failed(format!("no worktree is known for {issue}"));
                };
                let worktrees = world.worktrees_root(&f.project, checkout);
                let program = prepare::issue_worktree(prepare::IssueWorktree {
                    checkout,
                    path: &path,
                    branch: &branch,
                    worktrees: &worktrees,
                    legacy: &f.path,
                    pool: &worktrees_of(world),
                });
                (program, Some(checkout.as_str()), path)
            }
            FolderKind::Main => (
                prepare::main_folder(&f.path),
                f.clones.then_some(f.path.as_str()),
                f.path.clone(),
            ),
        };
        let command = world.setup_command(&f.project);
        let clone = if f.clones {
            let checkout = checkout.unwrap_or(&f.path);
            let base = match f.kind {
                FolderKind::Main => None,
                _ => command.as_deref(),
            };
            match clone_program(
                world,
                &f.project,
                &f.machine,
                checkout,
                base,
                &issue.to_string(),
            ) {
                Ok(p) => Some(p),
                Err(why) => return Outcome::Failed(why),
            }
        } else {
            None
        };
        let setup = command.map(|s| prepare::setup(&at, &s));
        let runner = match self.pick(world, &Scope::Task(issue.clone()), Role::Author) {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e),
        };
        self.preparing.insert(folder.clone());
        let machine = f.machine.clone();
        let project = f.project.clone();
        let legacy = f.path.clone();
        let done = Prepared {
            revision: world.updated.revision(issue),
            created: None,
            seen: Vec::new(),
            folder: folder.clone(),
            issue: issue.clone(),
            machine: machine.clone(),
            path: at,
            result: Ok(None),
        };
        let lost = done.clone();
        let work = self.git_work(
            runner,
            &machine,
            checkout,
            move |held, on| {
                let cloned = match &clone {
                    Some(clone) => held
                        .exec_within(on, clone, prepare::WITHIN)
                        .map(|out| prepare::said(&out)),
                    None => Ok(Some(prepare::Said::Done { commit: None })),
                };
                let mut created = None;
                let mut seen = Vec::new();
                let git = match cloned {
                    Ok(Some(prepare::Said::Done { .. })) => {
                        let mut delays = waits.into_iter();
                        loop {
                            let result = held.exec_within(on, &git, prepare::WITHIN).map(|out| {
                                let (trees, verdict) = prepare::inspected(&out);
                                for (path, state) in
                                    [(&legacy, trees.legacy), (&done.path, trees.target)]
                                {
                                    if let Some(dirty) = state {
                                        seen.push(Observation::Worktree {
                                            project: project.clone(),
                                            folder: done.folder.clone(),
                                            machine: done.machine.clone(),
                                            path: path.clone(),
                                            dirty,
                                        });
                                    }
                                }
                                created = prepare::created(verdict);
                                prepare::said(verdict)
                            });
                            let Ok(Some(prepare::Said::RefLock { .. })) = result else {
                                break result;
                            };
                            let Some(wait) = delays.next() else {
                                break result;
                            };
                            std::thread::sleep(wait);
                        }
                    }
                    other => other,
                };
                let result = match git {
                    Ok(Some(prepare::Said::Done { commit })) => match &setup {
                        Some(setup) => held
                            .exec_within(on, setup, prepare::WITHIN)
                            .map(|out| prepare::said(&out))
                            .map(|said| match said {
                                Some(prepare::Said::Done { .. }) => {
                                    Some(prepare::Said::Done { commit })
                                }
                                other => other,
                            }),
                        None => Ok(Some(prepare::Said::Done { commit })),
                    },
                    other => other,
                };
                Called::Prepared(Prepared {
                    created,
                    seen,
                    result,
                    ..done
                })
            },
            move |e| {
                Called::Prepared(Prepared {
                    result: Err(e),
                    ..lost
                })
            },
        );
        Outcome::later(work)
    }

    /// Runs the plan's bug test of `issue` for review round `round`
    /// ([`Effect::RunBugTest`]) in its first work folder, in work
    /// ([`bug_test::run`]). Where it cannot run, it is reported not run at once.
    fn run_bug_test(&mut self, world: &World, issue: &IssueId, round: u8) -> Outcome {
        let Some(i) = world.issues.get(issue) else {
            return Outcome::done();
        };
        let (Some(command), Some(tests)) = (
            i.plan.as_ref().and_then(|p| p.bug_test.clone()),
            i.tests.as_ref().filter(|t| t.round == round),
        ) else {
            return Outcome::done();
        };
        if self.bug_tests.contains(&(issue.clone(), round)) {
            return Outcome::done();
        }
        let base = tests.base.clone().unwrap_or_default();
        let head = tests.head.clone().unwrap_or_default();
        let not_run = |why: &str| {
            eprintln!("bug test not run: {issue} round {round}: {why}");
            Outcome::Done {
                events: vec![Event::BugTestRan {
                    issue: issue.clone(),
                    round,
                    run: BugRun::not_run(&command, &base, &head, why),
                }],
                effects: Vec::new(),
            }
        };
        let Some(f) = i.folder.as_ref().and_then(|f| world.folders.get(f)) else {
            return not_run("the issue holds no work folder");
        };
        let checkout = match &f.kind {
            FolderKind::Main => {
                return not_run(
                    "the work folder is the person's own checkout; the bug test runs only in \
                     worktrees and clones",
                );
            }
            FolderKind::Worktree { checkout } => Some(checkout.clone()),
            FolderKind::Clone => None,
        };
        if head.is_empty() {
            return not_run(
                "no head of the first repository's pull request was read for this round",
            );
        }
        let runner = match self.pick(world, &Scope::Task(issue.clone()), Role::Author) {
            Ok(r) => r,
            Err(e) => return not_run(&e),
        };
        let limit = self.bug_test_limit.unwrap_or(bug_test::LIMIT);
        let program = bug_test::run(
            f.work_path(),
            &head,
            (!base.is_empty()).then_some(base.as_str()),
            &command,
            limit,
        );
        self.bug_tests.insert((issue.clone(), round));
        let machine = f.machine.clone();
        let done = BugTested {
            issue: issue.clone(),
            round,
            command,
            base,
            head,
            runner,
            machine: machine.clone(),
            path: f.work_path().to_string(),
            checkout: checkout.clone(),
            result: Ok(String::new()),
        };
        let lost = done.clone();
        let work = self.git_work(
            runner,
            &machine,
            checkout.as_deref(),
            move |held, on| {
                Called::BugTested(BugTested {
                    result: held.exec_within(on, &program, bug_test::WITHIN),
                    ..done
                })
            },
            move |e| {
                Called::BugTested(BugTested {
                    result: Err(e),
                    ..lost
                })
            },
        );
        Outcome::later(work)
    }

    /// Takes in a bug test's run that came back. One whose program ended badly
    /// has its folder put back first ([`bug_test::restore`]) and is reported not run.
    fn after_bug_test(&mut self, tested: BugTested) -> Outcome {
        let said = tested.result.as_deref().ok().and_then(bug_test::said);
        let Some(said) = said else {
            let why = match &tested.result {
                Ok(_) => "its program printed no result".to_string(),
                Err(e) => format!("its program could not run to its end: {e}"),
            };
            let program = bug_test::restore(&tested.path);
            let (done, lost) = (tested.clone(), tested.clone());
            let (why_done, why_lost) = (why.clone(), why);
            let work = self.git_work(
                tested.runner,
                &tested.machine,
                tested.checkout.as_deref(),
                move |held, on| Called::BugRestored {
                    tested: done,
                    why: why_done,
                    result: held.exec_within(on, &program, bug_test::WITHIN),
                },
                move |e| Called::BugRestored {
                    tested: lost,
                    why: why_lost,
                    result: Err(e),
                },
            );
            return Outcome::later(work);
        };
        self.bug_tests.remove(&(tested.issue.clone(), tested.round));
        let run = said.bug_run(&tested.command, &tested.base, &tested.head);
        eprintln!(
            "bug test ran: {} round {} in {}{}: {}",
            tested.issue,
            tested.round,
            tested.path,
            self.reach.place(&tested.machine),
            if run.shows_bug() {
                "it shows the bug"
            } else {
                "it does not show the bug"
            }
        );
        Outcome::Done {
            events: vec![Event::BugTestRan {
                issue: tested.issue,
                round: tested.round,
                run,
            }],
            effects: Vec::new(),
        }
    }

    /// Takes in the putting back of a bug test's folder after its program
    /// ended badly for `why`: the test is reported not run, saying whether the
    /// folder is back on its branch.
    fn after_bug_restore(
        &mut self,
        tested: BugTested,
        why: &str,
        result: Result<String, RunnerError>,
    ) -> Outcome {
        self.bug_tests.remove(&(tested.issue.clone(), tested.round));
        let back = match result {
            Ok(out) => bug_test::said_back(&out)
                .unwrap_or_else(|| Err("the program that puts it back printed no result".into())),
            Err(e) => Err(e.to_string()),
        };
        let why = match back {
            Ok(()) => format!("{why}; the work folder is back on its branch"),
            Err(e) => format!("{why}; the work folder was not put back on its branch: {e}"),
        };
        eprintln!(
            "bug test not run: {} round {}: {why}",
            tested.issue, tested.round
        );
        Outcome::Done {
            events: vec![Event::BugTestRan {
                issue: tested.issue.clone(),
                round: tested.round,
                run: BugRun::not_run(&tested.command, &tested.base, &tested.head, &why),
            }],
            effects: Vec::new(),
        }
    }

    /// Reads the config half of a manifest ([`Effect::ReadConfig`]): the files
    /// `rules` take in `dir` on `machine`, in work. A read that fails still ends in
    /// the half, with the reason in it ([`corpus::read`]).
    fn read_config(
        &mut self,
        world: &World,
        subject: &Subject,
        project: &ProjectId,
        machine: &MachineId,
        dir: &Dir,
        rules: &[Rule],
    ) -> Outcome {
        let runner = match self.pick(world, &Scope::Project(project.clone()), Role::Author) {
            Ok(i) => i,
            Err(e) => {
                let read = corpus::read(dir, &self.reach.place(machine), Err(e), TEXT_BYTES);
                return corpus::done(world, subject.clone(), project, read);
            }
        };
        let program = corpus::program(dir, rules);
        let (s, p, m, d) = (
            subject.clone(),
            project.clone(),
            machine.clone(),
            dir.clone(),
        );
        let (ls, lp, lm, ld) = (s.clone(), p.clone(), m.clone(), d.clone());
        Outcome::later(self.git_work(
            runner,
            machine,
            None,
            move |held, on| Called::Config {
                subject: s,
                project: p,
                machine: m,
                dir: d,
                result: held.exec_within(on, &program, prepare::WITHIN),
            },
            move |e| Called::Config {
                subject: ls,
                project: lp,
                machine: lm,
                dir: ld,
                result: Err(e),
            },
        ))
    }

    /// Takes in a preparation that came back: the folder is reported prepared for
    /// the issue, or the effect fails with the reason, listed under Problems.
    fn after_prepare(&mut self, world: &World, prepared: Prepared, now_ms: u64) -> Outcome {
        let Prepared {
            revision,
            created,
            seen,
            folder,
            issue,
            machine,
            path,
            result,
        } = prepared;
        self.observations.extend(seen);
        let key = (folder.clone(), issue.clone());
        self.branch_holds.remove(&key);
        self.preparing.remove(&folder);
        let place = self.reach.place(&machine);
        let why = match result {
            Ok(Some(prepare::Said::Done { .. }))
                if world
                    .worktree_for(&folder, &issue)
                    .is_some_and(|(now, _)| now != path) =>
            {
                let why = format!(
                    "the stage file now puts {issue}'s worktree elsewhere than {path}{place}"
                );
                eprintln!("not prepared: {folder} for {issue}: {why}");
                remember_failure(&mut self.unprepared, (folder, issue), now_ms, &why);
                return Outcome::Failed(why);
            }
            Ok(Some(prepare::Said::Done { commit })) => {
                eprintln!("prepared: {folder} ({path}{place}) for {issue}");
                self.unprepared.remove(&(folder.clone(), issue.clone()));
                let evidence = created
                    .filter(|_| revision == world.updated.revision(&issue))
                    .and_then(|origin| {
                        tidy::created(world, &folder, &issue, &machine, &path, origin)
                    });
                self.not_switched.remove(&(machine, path.clone()));
                return Outcome::Done {
                    events: evidence
                        .into_iter()
                        .chain([Event::FolderPrepared {
                            folder,
                            issue,
                            commit,
                        }])
                        .collect(),
                    effects: Vec::new(),
                };
            }
            Ok(Some(prepare::Said::Held { branch, holder })) => {
                self.unprepared.remove(&key);
                self.branch_holds.insert(
                    key,
                    HeldBranch {
                        machine,
                        hold: BranchHold { branch, holder },
                        next_ms: now_ms.saturating_add(PREPARE_AGAIN_MS),
                    },
                );
                return Outcome::done();
            }
            Ok(Some(prepare::Said::Waits {
                default,
                branch,
                uncommitted,
            })) => {
                if branch.as_deref() == Some(default.as_str()) {
                    self.not_switched.remove(&(machine.clone(), path.clone()));
                }
                format!(
                    "{issue} waits: {}",
                    prepare::waits_why(&path, &place, &default, branch.as_deref(), uncommitted)
                )
            }
            Ok(Some(
                prepare::Said::Failed { what, last } | prepare::Said::RefLock { what, last },
            )) => prepare::failed_why(&what, &place, &last),
            Ok(None) => format!("cannot prepare {path}{place}: its program printed no verdict"),
            Err(e) => format!("cannot prepare {path}{place}: {e}"),
        };
        eprintln!("not prepared: {folder} for {issue}: {why}");
        remember_failure(&mut self.unprepared, (folder, issue), now_ms, &why);
        Outcome::Failed(why)
    }

    /// Switches the main folder at `path` on `machine` back to its default branch
    /// after its issue merged ([`Effect::SwitchBack`]), in work, when nothing there
    /// is uncommitted.
    fn switch_back(
        &mut self,
        world: &World,
        machine: &MachineId,
        path: &str,
        now_ms: u64,
    ) -> Outcome {
        let key = (machine.clone(), path.to_string());
        let last = self.unswitched.get(&key);
        if self.switching.contains(&key) {
            return last.map_or_else(Outcome::done, |f| Outcome::Failed(f.why.clone()));
        }
        if let Some(f) = last
            && now_ms < f.next(PREPARE_AGAIN_MS)
        {
            return Outcome::Failed(f.why.clone());
        }
        let scope = world
            .folders
            .values()
            .find(|f| f.machine == *machine && f.path == path)
            .map_or(Scope::Global, |f| Scope::Project(f.project.clone()));
        let runner = match self.pick(world, &scope, Role::Author) {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e),
        };
        self.switching.insert(key);
        let program = prepare::switch_back(path);
        let (m, p) = (machine.clone(), path.to_string());
        let (lost_m, lost_p) = (machine.clone(), path.to_string());
        Outcome::later(self.git_work(
            runner,
            machine,
            None,
            move |held, on| Called::SwitchedBack {
                machine: m,
                path: p,
                result: held.exec_within(on, &program, prepare::WITHIN),
            },
            move |e| Called::SwitchedBack {
                machine: lost_m,
                path: lost_p,
                result: Err(e),
            },
        ))
    }

    /// Takes in a switch back that came back. One that ran to its end is reported
    /// finished ([`Event::SwitchBackFinished`]); one that failed makes the effect
    /// fail with its reason, listed under Problems.
    fn after_switch_back(
        &mut self,
        machine: MachineId,
        path: String,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        let key = (machine.clone(), path.clone());
        self.switching.remove(&key);
        let place = self.reach.place(&machine);
        let not = |why: String| {
            format!("{path}{place} was not switched back to its default branch: {why}")
        };
        let finished = Outcome::Done {
            events: vec![Event::SwitchBackFinished {
                machine: machine.clone(),
                path: path.clone(),
            }],
            effects: Vec::new(),
        };
        let why = match result.map(|out| prepare::said(&out)) {
            Ok(Some(prepare::Said::Done { .. })) => {
                self.released_branch(&machine, &path);
                eprintln!("switched back: {path}{place}");
                self.not_switched.remove(&key);
                self.unswitched.remove(&key);
                return finished;
            }
            Ok(Some(prepare::Said::Waits {
                default,
                branch,
                uncommitted,
            })) => {
                let files = if uncommitted == 1 { "file" } else { "files" };
                let on = branch.map_or_else(
                    || "no branch (HEAD detached)".to_string(),
                    |b| format!("branch {b}"),
                );
                let why = format!(
                    "{path}{place} stays on {on}, not {default}: it has {uncommitted} \
                     uncommitted {files}, and only a clean folder is switched back"
                );
                eprintln!("not switched back: {why}");
                self.not_switched.insert(key.clone(), why);
                self.unswitched.remove(&key);
                return finished;
            }
            Ok(Some(
                prepare::Said::Failed { what, last } | prepare::Said::RefLock { what, last },
            )) => not(prepare::failed_why(&what, &place, &last)),
            Ok(_) => not("its program printed no verdict".into()),
            Err(e) => not(e.to_string()),
        };
        eprintln!("not switched back: {why}");
        remember_failure(&mut self.unswitched, key, now_ms, &why);
        Outcome::Failed(why)
    }

    /// Removes the worktree of `folder` at `path` of the checkout at `checkout` on
    /// `machine` ([`Effect::RemoveWorktree`]), keeping uncommitted changes, and
    /// prunes the checkout's list of worktrees.
    #[allow(clippy::too_many_arguments)]
    fn remove_worktree(
        &mut self,
        world: &World,
        folder: &FolderId,
        project: &ProjectId,
        machine: &MachineId,
        checkout: &str,
        path: &str,
        now_ms: u64,
    ) -> Outcome {
        let last = self.unremoved.get(folder);
        if self.removing.contains(folder) {
            return last.map_or_else(Outcome::done, |f| Outcome::Failed(f.why.clone()));
        }
        if let Some(f) = last
            && now_ms < f.next(PREPARE_AGAIN_MS)
        {
            return Outcome::Failed(f.why.clone());
        }
        let runner = match self.pick(world, &Scope::Project(project.clone()), Role::Author) {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e),
        };
        self.removing.insert(folder.clone());
        let pool = worktrees_of(world);
        let root = if !pool.is_empty() && std::path::Path::new(path).starts_with(&pool) {
            pool
        } else {
            world.worktrees_root(project, checkout)
        };
        let program = prepare::remove_author(checkout, path, &root);
        let project = project.clone();
        let lost_project = project.clone();
        let (f, m, p) = (folder.clone(), machine.clone(), path.to_string());
        let (lost_f, lost_m, lost_p) = (folder.clone(), machine.clone(), path.to_string());
        Outcome::later(self.git_work(
            runner,
            machine,
            Some(checkout),
            move |held, on| Called::Removed {
                project,
                folder: f,
                machine: m,
                path: p,
                result: held.exec_within(on, &program, prepare::WITHIN),
            },
            move |e| Called::Removed {
                project: lost_project,
                folder: lost_f,
                machine: lost_m,
                path: lost_p,
                result: Err(e),
            },
        ))
    }

    /// Removes `project`'s readers' worktree at `path` of `checkout` on `machine`
    /// ([`Effect::RemoveReaders`]), in work, or anything else there within the
    /// readers' folder.
    fn remove_readers(
        &mut self,
        world: &World,
        project: &ProjectId,
        machine: &MachineId,
        checkout: &str,
        path: &str,
    ) -> Outcome {
        let runner = match self.pick(world, &Scope::Project(project.clone()), Role::Author) {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e),
        };
        let root = world.worktrees_root(project, checkout);
        let program = prepare::remove_worktree(checkout, path, &root);
        let (m, p) = (machine.clone(), path.to_string());
        let (lost_m, lost_p) = (machine.clone(), path.to_string());
        Outcome::later(self.git_work(
            runner,
            machine,
            Some(checkout),
            move |held, on| Called::ReadersRemoved {
                machine: m,
                path: p,
                result: held.exec_within(on, &program, prepare::WITHIN),
            },
            move |e| Called::ReadersRemoved {
                machine: lost_m,
                path: lost_p,
                result: Err(e),
            },
        ))
    }

    /// Takes in a removal that came back: the worktree is reported removed
    /// ([`Event::WorktreeRemoved`]), or the effect fails with the reason, or, with no
    /// work folder left on its machine, it is reported given up ([`Event::WorktreeLeft`]).
    #[allow(clippy::too_many_arguments)]
    fn after_remove(
        &mut self,
        world: &World,
        project: ProjectId,
        folder: FolderId,
        machine: &MachineId,
        path: &str,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        self.removing.remove(&folder);
        let report = |dirty| Observation::Worktree {
            project,
            machine: machine.clone(),
            folder: folder.clone(),
            path: path.to_string(),
            dirty,
        };
        if result.as_ref().is_ok_and(|out| out.trim() == "dirty") {
            self.observations.push(report(true));
            self.unremoved.remove(&folder);
            return Outcome::Done {
                events: vec![Event::WorktreeLeft { folder }],
                effects: Vec::new(),
            };
        }
        let place = self.reach.place(machine);
        let why = match result.map(|out| prepare::said(&out)) {
            Ok(Some(prepare::Said::Done { .. })) => {
                self.observations.push(report(false));
                self.released_branch(machine, path);
                eprintln!("removed: the worktree {path}{place}");
                self.unremoved.remove(&folder);
                return Outcome::Done {
                    events: vec![Event::WorktreeRemoved { folder }],
                    effects: Vec::new(),
                };
            }
            Ok(Some(
                prepare::Said::Failed { what, last } | prepare::Said::RefLock { what, last },
            )) => prepare::failed_why(&what, &place, &last),
            Ok(_) => format!("cannot remove {path}{place}: its program printed no verdict"),
            Err(e) => format!("cannot remove {path}{place}: {e}"),
        };
        if !world.machine_listed(machine) {
            eprintln!(
                "given up: the worktree {path}{place}, as the configuration lists no work \
                 folder on {machine}: {why}"
            );
            self.unremoved.remove(&folder);
            return Outcome::Done {
                events: vec![Event::WorktreeLeft { folder }],
                effects: Vec::new(),
            };
        }
        eprintln!("not removed: {why}");
        remember_failure(&mut self.unremoved, folder, now_ms, &why);
        Outcome::Failed(why)
    }

    /// The runner of adapter `index` for a request that reads through its call `method`, or
    /// why the read-only run being answered ([`temet_work_world::reading`]) may not make it.
    fn reader(&self, index: usize, method: &str) -> Result<Held, String> {
        let adapter = &self.adapters[index];
        if temet_work_world::reading::read_only() && adapter.acts.contains(method) {
            return Err(format!(
                "the runner {} lists runner.{method} in its acts, the calls that change \
                 something, and this run is read only",
                adapter.id
            ));
        }
        Ok(Arc::clone(&adapter.runner))
    }

    /// What an agent's terminal shows now, read here: for tests, which have
    /// no loop to keep free.
    #[cfg(test)]
    fn screen(&self, agent: &str) -> Result<String, RunnerError> {
        let (i, terminal) = self
            .terminals
            .get(agent)
            .cloned()
            .ok_or_else(|| RunnerError::Unknown(TerminalId(agent.to_string())))?;
        self.adapters[i].runner.screen(&terminal)
    }
}

/// Why a terminal did not start.
struct NotUp {
    why: String,
    /// Whether the start reached the runner, which may then have started the
    /// terminal although the call failed: any refusal of the start but
    /// [`RunnerError::Unreached`], and a start that panicked.
    sent: bool,
}

/// That the messages `hears` of `issue` cannot reach the session resumed to
/// hear them, for the reason `why`.
fn not_heard(issue: &IssueId, hears: &[u32], why: &str) -> Vec<Event> {
    hears
        .iter()
        .map(|n| Event::MessageNotHeard {
            issue: issue.clone(),
            message: *n,
            why: why.to_string(),
        })
        .collect()
}

type StartedTerminal = Result<(TerminalId, Option<String>), NotUp>;

fn start_selected(
    held: &Held,
    agent: &str,
    chosen: Result<Start, NotUp>,
    resumed: bool,
    request: Option<prompt::Request>,
) -> (StartedTerminal, Option<prompt::Prompt>) {
    let mut prompt = None;
    let result = chosen.and_then(|mut start| {
        match request {
            Some(request) if !resumed => prompt = Some(request.prepare(held, &mut start)?),
            Some(request) if request.continues => request.define(held, &mut start)?,
            _ => {}
        }
        let place = start.machine.as_deref().unwrap_or("this machine");
        start_now(
            held,
            agent,
            &start,
            place,
            if resumed { ", resumed" } else { "" },
        )
    });
    if result.is_err() {
        prompt = None;
    }
    (result, prompt)
}

fn original_folder(held: &Held, start: &Start) -> Result<(), String> {
    let program = Program {
        argv: vec![
            "test".into(),
            "-d".into(),
            start.cwd.to_string_lossy().into_owned(),
        ],
        env: Vec::new(),
    };
    held.exec_within(start.machine.as_deref(), &program, Duration::from_secs(10))
        .map(|_| ())
        .map_err(|e| format!("original folder unavailable: {e}"))
}

enum Preparation<'a> {
    Discussion(Option<&'a Program>),
    Ordinary(Option<&'a Program>),
}

impl<'a> Preparation<'a> {
    fn new(discussion: bool, before: Option<&'a Program>) -> Self {
        if discussion {
            Self::Discussion(before)
        } else {
            Self::Ordinary(before)
        }
    }
}

fn select_start(
    held: &Held,
    agent: &str,
    start: &Start,
    before: Preparation<'_>,
    resume: Option<&(Program, Program)>,
    fresh: bool,
    cutting: bool,
) -> (Result<Start, NotUp>, Option<Result<(), String>>) {
    let place = start.machine.as_deref().unwrap_or("this machine");
    if let Preparation::Discussion(trust) = before {
        let mkdir = Program {
            argv: vec![
                "mkdir".into(),
                "-p".into(),
                "--".into(),
                start.cwd.to_string_lossy().into_owned(),
            ],
            env: vec![],
        };
        for (program, why) in [
            (Some(&mkdir), "readers folder creation failed"),
            (trust, "readers folder trust failed"),
        ] {
            if let Some(program) = program
                && held.exec(start.machine.as_deref(), program).is_err()
            {
                return (
                    Err(NotUp {
                        why: why.into(),
                        sent: false,
                    }),
                    None,
                );
            }
        }
    } else if let Preparation::Ordinary(Some(before)) = before {
        if let Err(e) = held.exec(start.machine.as_deref(), before) {
            let why = format!("cannot trust {} on {place}: {e}", start.cwd.display());
            eprintln!("not started: {agent}: {why}");
            return (Err(NotUp { why, sent: false }), None);
        }
        eprintln!("trusted: {} on {place}, for {agent}", start.cwd.display());
    }
    let mut resumed_start = None;
    let verify = |check: &Program| {
        let on = start.machine.as_deref();
        if !cutting {
            return held.exec(on, check);
        }
        let output = held.exec_within(on, check, Duration::from_secs(30))?;
        if output.trim() != "[]" {
            return Err(RunnerError::Other("invalid session copy reply".into()));
        }
        Ok(output)
    };
    let resumed = resume.map(|(check, program)| match verify(check) {
        Ok(_) => {
            resumed_start = Some(Start {
                program: program.clone(),
                ..start.clone()
            });
            Ok(())
        }
        Err(e) => {
            let why = e.to_string();
            eprintln!("not resumed: {agent}: {why}");
            Err(why)
        }
    });
    if let (Some(Err(why)), false) = (&resumed, fresh) {
        let why = format!("cannot resume its session: {why}");
        return (
            Err(NotUp {
                why: why.clone(),
                sent: false,
            }),
            Some(Err(why)),
        );
    }
    (Ok(resumed_start.unwrap_or_else(|| start.clone())), resumed)
}

/// Starts `start`'s terminal for `agent`, on `place`, and says so on standard
/// error, with `how` after the terminal's id.
fn start_now(held: &Held, agent: &str, start: &Start, place: &str, how: &str) -> StartedTerminal {
    match held.start_with_core(start) {
        Ok((terminal, core)) => {
            eprintln!(
                "started: {agent} on {place} in {} (terminal {terminal}){how}",
                start.cwd.display()
            );
            Ok((terminal, core))
        }
        Err(e) => {
            eprintln!("not started: {agent} on {place}: {e}");
            Err(NotUp {
                why: e.to_string(),
                sent: !matches!(e, RunnerError::Unreached(_)),
            })
        }
    }
}

/// Whether `agent`'s turn ended on a usage limit, by the state this `due` has
/// seen for it, else the state on record.
fn on_limit(agent: &temet_work_world::model::Agent, seen: &BTreeMap<AgentId, AgentState>) -> bool {
    seen.get(&agent.id).unwrap_or(&agent.state).on_limit()
}

/// When `agent`, whose turn ended on a usage limit, is sent [`CONTINUE`]: by the
/// record, once the world holds the error, and while this `due` has seen nothing else.
fn continue_due(
    agent: &temet_work_world::model::Agent,
    seen: &BTreeMap<AgentId, AgentState>,
) -> Option<u64> {
    if !on_limit(agent, seen) {
        return None;
    }
    agent.continue_ms()
}

/// What an agent needs to reach the daemon that started it: for a local agent
/// the daemon's programs on `PATH`, `TEMET_WORK_BIN` and its socket, and for an
/// agent on another machine `TEMET_WORK_DAEMON=ssh://HOST`.
fn daemon_env(
    remote_daemon_host: Option<&str>,
    socket: Option<&str>,
    local_socket: Option<&Path>,
    programs: Option<&Path>,
) -> Result<Vec<(String, String)>, String> {
    if let Some(host) = remote_daemon_host {
        let socket = socket.unwrap_or_default();
        if !socket.is_empty() && !socket.starts_with('/') {
            return Err(format!(
                "this daemon's TEMET_WORK_SOCKET is the relative path {socket}: an agent on another \
                 machine cannot find it, so give the daemon an absolute path"
            ));
        }
        return Ok(vec![(
            DAEMON_VAR.to_string(),
            format!("ssh://{host}{socket}"),
        )]);
    }
    let mut env = vec![(DAEMON_VAR.to_string(), String::new())];
    if let Some(dir) = programs {
        let path = std::env::var("PATH").unwrap_or_default();
        env.push(("PATH".to_string(), format!("{}:{path}", dir.display())));
        env.push((
            temet_work_world::launch::BIN_VAR.to_string(),
            dir.join("temet-work").to_string_lossy().into_owned(),
        ));
    }
    if let Some(socket) = local_socket {
        let path = socket
            .to_str()
            .ok_or_else(|| format!("this daemon's socket {} is not UTF-8", socket.display()))?;
        env.push(("TEMET_WORK_SOCKET".to_string(), path.to_string()));
    } else if let Some(socket) = std::env::var_os("TEMET_WORK_SOCKET").filter(|s| !s.is_empty()) {
        env.push((
            "TEMET_WORK_SOCKET".to_string(),
            socket.to_string_lossy().into_owned(),
        ));
    }
    Ok(env)
}

/// The variable that tells `temet-work` how to reach the daemon.
const DAEMON_VAR: &str = "TEMET_WORK_DAEMON";

/// The program that clones `project`'s missing checkout at `checkout` on
/// `machine` and runs `setup` in it, for `who`; refused while the clone address
/// or the project's file is not known.
fn clone_program(
    world: &World,
    project: &ProjectId,
    machine: &MachineId,
    checkout: &str,
    setup: Option<&str>,
    who: &str,
) -> Result<Program, String> {
    let Some(address) = world.clone_addresses.get(project) else {
        return Err(format!(
            "cannot clone {checkout}{}: the code host gives no clone address for {project}",
            world.reached().place(machine),
        ));
    };
    if !world.project_files.contains_key(project) {
        return Err(format!(
            "{who} waits for {project}'s {} to be read before it may clone {checkout}{}",
            temet_work_world::files::File::Project.path(),
            world.reached().place(machine)
        ));
    }
    Ok(prepare::clone(checkout, address, setup))
}

/// The programs that make a reader's folder a fresh worktree of its checkout
/// ([`World::readers_checkout`]), cloning the checkout first when it is to be
/// cloned, run in order under the checkout's lock.
struct ReadersPrep {
    /// The readers' folder.
    path: PathBuf,
    /// The programs, in order.
    steps: Vec<Program>,
    /// The program that removes the old readers' folder in the daemon's own
    /// folder, run after the steps when no other reader runs; a failure does not
    /// stop the reader.
    cleanup: Option<Program>,
    /// The lock of the checkout, which an author's preparation holds too.
    lock: Arc<Mutex<()>>,
    /// The machine and checkout, which a failure holds back.
    key: (MachineId, String),
    /// Whether other readers run in the folder, so a failure starts the reader
    /// in it as it stands and holds nothing back.
    in_use: bool,
}

impl ReadersPrep {
    /// Runs the steps on `machine` (this one when `None`), `place` naming it,
    /// and says why when one did not finish its job. After them it runs the
    /// cleanup, whose result is returned apart: `None` when there is none.
    fn run(
        &self,
        held: &Held,
        machine: Option<&str>,
        place: &str,
    ) -> Result<Option<Result<(), String>>, String> {
        let _one_at_a_time = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        for step in &self.steps {
            let why = match held
                .exec_within(machine, step, prepare::WITHIN)
                .map(|out| prepare::said(&out))
            {
                Ok(Some(prepare::Said::Done { .. })) => continue,
                Ok(Some(
                    prepare::Said::Failed { what, last } | prepare::Said::RefLock { what, last },
                )) => prepare::failed_why(&what, "", &last),
                Ok(_) => "it printed no verdict".into(),
                Err(e) => e.to_string(),
            };
            return Err(format!(
                "cannot prepare the readers' folder {} on {place}: {why}",
                self.path.display()
            ));
        }
        let Some(cleanup) = &self.cleanup else {
            return Ok(None);
        };
        let cleaned = match held
            .exec_within(machine, cleanup, prepare::WITHIN)
            .map(|out| prepare::said(&out))
        {
            Ok(Some(prepare::Said::Done { .. })) => Ok(()),
            Ok(Some(
                prepare::Said::Failed { what, last } | prepare::Said::RefLock { what, last },
            )) => Err(prepare::failed_why(&what, "", &last)),
            Ok(_) => Err("it printed no verdict".into()),
            Err(e) => Err(e.to_string()),
        };
        Ok(Some(cleaned))
    }
}

/// The SHA-256 digest of a secret, the form the log and the core keep.
pub fn digest(secret: &str) -> Digest {
    use sha2::Digest as _;
    Digest::from_bytes(&sha2::Sha256::digest(secret.as_bytes()))
}

fn state_of(status: &Status, doing: Option<&str>) -> Option<AgentState> {
    match status {
        Status::Between => Some(AgentState::Idle),
        Status::Working => Some(AgentState::Working {
            doing: doing.unwrap_or_default().to_string(),
        }),
        Status::Blocked { kind } => Some(AgentState::Blocked {
            reason: doing.map_or_else(|| kind.clone(), String::from),
        }),
        Status::Gone | Status::Lost => Some(AgentState::Ended),
        Status::Error { .. } | Status::Unknown => None,
    }
}

impl Part for Runners {
    fn observations(&mut self) -> Vec<Observation> {
        std::mem::take(&mut self.observations)
    }

    fn set_schedule_builders(&mut self, builders: &temet_work_world::launch::Builders) {
        self.schedules.builders = builders.clone();
    }
    fn set_warm_builders(&mut self, builders: &temet_work_world::launch::WarmBuilders) {
        self.warms.builders = builders.clone();
    }
    fn set_schedule_finders(&mut self, finders: &[temet_work_world::schedule_report::Finder]) {
        self.schedules.finders = finders.to_vec();
    }
    fn schedule_history(&mut self, read: temet_work_world::schedule_run::Read) {
        self.schedules.read = Some(read);
    }
    fn schedule_candidate(
        &mut self,
        w: &World,
        t: &temet_work_world::schedule_run::Target,
        now: u64,
    ) -> Result<(), String> {
        self.check_candidate(w, t, now)
    }

    fn tidy(
        &mut self,
        request: &temet_work_world::tidy::Request,
        checks: &mut Option<temet_work_world::tidy::Checks>,
    ) -> Outcome {
        self.start_tidy(request, checks)
    }
    fn id(&self) -> &'static str {
        "runner"
    }

    fn choices(&self) -> Vec<Choice> {
        vec![Choice {
            key: "runner".into(),
            allowed: self.ids().into_iter().map(String::from).collect(),
            default: self.default_id().map(String::from),
            takes: Default::default(),
            accounts: Vec::new(),
            resumes: Vec::new(),
        }]
    }

    fn wake_with(&mut self, wake: Wake) {
        for a in &self.adapters {
            a.feed.wake_with(wake.clone());
        }
        self.wake = wake;
    }

    fn terminal_changes(&mut self) -> BTreeMap<AgentId, Option<String>> {
        std::mem::take(&mut self.terminals.changes)
    }

    fn read_session(
        &self,
        world: &World,
        source: &temet_work_world::transcript::Source,
        program: &Program,
    ) -> Option<Result<Answer, String>> {
        Some(
            self.pick(world, &Scope::Task(source.step.issue.clone()), source.role)
                .and_then(|index| self.reader(index, "exec"))
                .map(|runner| {
                    let program = program.clone();
                    let host = world.reached().host(&source.machine);
                    Answer::Later(Box::new(move || {
                        let machine = host?;
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            runner.exec_within(
                                machine.as_deref(),
                                &program,
                                Duration::from_secs(10),
                            )
                        }))
                        .map_err(|_| "session read interrupted")?
                        .map_err(|e| e.to_string())
                    }))
                }),
        )
    }

    fn local_documents(
        &self,
        world: &World,
        project: &ProjectId,
    ) -> Option<temet_work_world::project_reads::LocalDocuments> {
        self.documents(world, project)
    }

    fn read(
        &mut self,
        world: &World,
        command: &temet_work_world::Command,
    ) -> Option<Result<Answer, String>> {
        use temet_work_world::Command;
        match command {
            Command::ProjectOf { machine, path } => Some(self.project_of(world, machine, path)),
            Command::Sessions { project } => Some(self.sessions(world, project)),
            Command::Show {
                project,
                path,
                on: Some(machine),
                at: None,
            } => Some(self.show_local(world, project, machine, path)),
            _ => None,
        }
    }

    /// Read away from the loop: the read asks the agent's runner.
    fn screen(&mut self, agent: &AgentId) -> Option<Result<Answer, String>> {
        let Some((i, terminal)) = self.terminals.get(&agent.0).cloned() else {
            return Some(Err(
                RunnerError::Unknown(TerminalId(agent.0.clone())).to_string()
            ));
        };
        let held = match self.reader(i, "screen") {
            Ok(held) => held,
            Err(why) => return Some(Err(why)),
        };
        Some(Ok(Answer::Later(Box::new(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| held.screen(&terminal)))
                .unwrap_or_else(|_| Err(panicked("the screen read panicked".into())))
                .map_err(|e| e.to_string())
        }))))
    }

    fn reloaded(&mut self, _: &World, _: &World) {
        self.schedules.reload();
        self.warms.reload();
        self.tidying = None;
        self.checks.invalidate();
    }

    fn claims_changed(&mut self, world: &World) {
        self.checks.withdraw(world);
    }

    fn readiness_waits(&self) -> Vec<temet_work_world::admission::ReadinessWait> {
        self.checks
            .waits()
            .into_iter()
            .chain(self.plugin_waits.values().cloned())
            .collect()
    }

    fn problem(&self) -> Option<String> {
        self.listed(self.start_problems().collect())
    }

    fn untold_problem(&self) -> Option<String> {
        self.listed(Vec::new())
    }

    /// Takes in what each runner's feed has brought, in memory, and starts as work
    /// every runner call that is due.
    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        self.reach = world.reached();
        self.due_ms = now_ms;
        let mut events = Vec::new();
        let mut work = Vec::new();
        let mut next = Next::after(now_ms);
        self.due_checks(world, &mut next, &mut work);
        let mut seen: BTreeMap<AgentId, AgentState> = BTreeMap::new();
        let mut lists: Vec<(usize, Vec<Update>)> = Vec::new();
        let mut stops: BTreeMap<String, (usize, TerminalId)> = BTreeMap::new();
        for i in 0..self.adapters.len() {
            let feed = Arc::clone(&self.adapters[i].feed);
            let updates = feed.updates();
            let listed = feed.listed();
            self.schedules.observe(
                world,
                self.adapters[i].id,
                &updates,
                listed.as_deref(),
                now_ms,
            );
            let runner = (i, self.adapters[i].id);
            self.warms
                .observe(world, runner, &updates, listed.as_deref());
            if let Some(listed) = listed {
                self.restart_turns(i, now_ms);
                lists.push((i, listed));
            }
            for u in updates {
                let Some(agent) = u.labels.get("agent").cloned() else {
                    continue;
                };
                let other_log = world
                    .log
                    .as_ref()
                    .is_some_and(|log| u.labels.get("log") != Some(log));
                let id = AgentId::new(agent.clone());
                if other_log || !world.agents.contains_key(&id) {
                    continue;
                }
                if let Some(identity) = u.labels.get("first") {
                    if let Some(first) = self.first.get_mut(&agent) {
                        if first.observe(i, &u, identity) {
                            self.terminals
                                .insert(agent.clone(), (i, u.terminal.clone()));
                        } else {
                            continue;
                        }
                    }
                    if world.launch_pending(&id)
                        && !self.starting.contains_key(&agent)
                        && world.agents[&id].state != AgentState::Ended
                    {
                        if world.looks_after(&id)
                            && !self.stopping.contains(&agent)
                            && world.agents[&id]
                                .secret_digest
                                .as_ref()
                                .is_some_and(|d| d.0 == *identity)
                            && !stops.contains_key(&agent)
                        {
                            events.push(Event::AgentNotStarted {
                                agent: id.clone(),
                                why: "interrupted during first prompt delivery".into(),
                            });
                            seen.insert(id, AgentState::Ended);
                            stops.insert(agent, (i, u.terminal.clone()));
                        }
                        continue;
                    }
                }
                *self.heard.entry(agent.clone()).or_default() += 1;
                if matches!(u.status, Status::Between | Status::Error { .. }) {
                    self.send_again.remove(&agent);
                }
                let ended = world
                    .agents
                    .get(&id)
                    .is_some_and(|a| a.state == AgentState::Ended)
                    || seen.get(&id) == Some(&AgentState::Ended);
                if ended {
                    if !self.stopped.contains(&agent)
                        && !self.unstopped.contains_key(&agent)
                        && !self.stopping.contains(&agent)
                    {
                        stops.entry(agent).or_insert((i, u.terminal.clone()));
                    }
                    continue;
                }
                if matches!(u.status, Status::Gone | Status::Lost) {
                    self.terminals.remove(&agent);
                    self.outbox.retain(|m| m.agent != agent);
                    self.reading.remove(&agent);
                    seen.insert(id.clone(), AgentState::Ended);
                    let killed = self.counts.get(&agent).is_some_and(|c| c.may_have_stopped)
                        || self.refused.get(&agent).is_some_and(|r| r.reached)
                        || self.stopping.contains(&agent);
                    let at_once = self.resumed.remove(&agent)
                        && !world.agents.get(&id).is_some_and(|a| a.by_person)
                        && u.status == Status::Gone
                        && !killed
                        && self.begun.get(&agent) != Some(&true);
                    if at_once {
                        let session = world
                            .agents
                            .get(&id)
                            .and_then(|a| a.session_id.clone())
                            .unwrap_or_default();
                        let why = format!(
                            "the resume of session {session} ended at once; a fresh one starts"
                        );
                        eprintln!("not resumed: {agent}: {why}");
                        events.push(Event::AgentNotStarted { agent: id, why });
                    } else {
                        events.push(Event::AgentChanged {
                            agent: id,
                            state: AgentState::Ended,
                            lost: u.status == Status::Lost && !killed,
                        });
                    }
                    if !self.stopping.contains(&agent) {
                        stops.insert(agent, (i, u.terminal.clone()));
                    }
                    continue;
                }
                if !self.starting.contains_key(&agent)
                    && !self.stopping.contains(&agent)
                    && !self.refused.contains_key(&agent)
                    && !self.unstopped.contains_key(&agent)
                    && world.launch_pending(&id)
                {
                    events.push(Event::LaunchSettled {
                        agent: id.clone(),
                        up: true,
                    });
                }
                let first_reply = world.agents[&id].called
                    && self.begun.get(&agent) != Some(&true)
                    && (self.resuming.contains_key(&agent) || self.resumed.contains(&agent));
                if let Some(n) = u.turns {
                    self.turns.insert(agent.clone(), n);
                }
                self.watch_turn(i, &agent, &u, now_ms);
                if let Some(wait) = self.unpushed.get_mut(&agent) {
                    wait.observe(&u.status, u.turns);
                }
                let past = matches!(u.status, Status::Working | Status::Error { .. })
                    || u.turns.is_some_and(|n| n > 0);
                *self.begun.entry(agent.clone()).or_default() |= past;
                if past {
                    self.resumed.remove(&agent);
                }
                if u.status == Status::Working {
                    self.stuck.remove(&agent);
                    self.held.remove(&agent);
                    self.hold_until.remove(&agent);
                }
                self.terminals
                    .insert(agent.clone(), (i, u.terminal.clone()));
                let before = seen
                    .get(&id)
                    .or_else(|| world.agents.get(&id).map(|a| &a.state));
                let state = match &u.status {
                    Status::Error { .. }
                        if matches!(before, Some(AgentState::Errored { .. }))
                            || self.reading.contains_key(&agent) =>
                    {
                        continue;
                    }
                    Status::Error { message } => {
                        match message.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                            Some(line) => AgentState::Errored {
                                line: line.to_string(),
                                limit: errored::names_limit(line),
                            },
                            None => {
                                self.serial += 1;
                                let read = self.serial;
                                self.reading.insert(agent.clone(), read);
                                let held = Arc::clone(&self.adapters[i].runner);
                                let terminal = u.terminal.clone();
                                let lost = agent.clone();
                                work.push(Work::blocking_or(
                                    move || {
                                        let line = held
                                            .screen(&terminal)
                                            .ok()
                                            .and_then(|screen| errored::error_line(&screen))
                                            .unwrap_or_default();
                                        Called::Read {
                                            agent,
                                            read,
                                            seen_ms: now_ms,
                                            line,
                                        }
                                    },
                                    move |_| Called::Read {
                                        agent: lost,
                                        read,
                                        seen_ms: now_ms,
                                        line: String::new(),
                                    },
                                ));
                                continue;
                            }
                        }
                    }
                    Status::Unknown if matches!(before, Some(AgentState::Working { .. })) => {
                        self.reading.remove(&agent);
                        AgentState::Unknown
                    }
                    status => match state_of(status, u.doing.as_deref()) {
                        Some(state) => {
                            self.reading.remove(&agent);
                            state
                        }
                        None => continue,
                    },
                };
                if before == Some(&state) {
                    if state != AgentState::Idle
                        || u.turns.is_none_or(|n| n == 0)
                        || !(first_reply || world.quota_recovering(&id))
                        || seen.contains_key(&id)
                    {
                        continue;
                    }
                    events.push(Event::AgentChanged {
                        agent: id.clone(),
                        state: AgentState::Working {
                            doing: String::new(),
                        },
                        lost: false,
                    });
                }
                seen.insert(id.clone(), state.clone());
                events.push(Event::AgentChanged {
                    agent: id,
                    state,
                    lost: false,
                });
            }
        }
        let listed_any = !lists.is_empty();
        let mut judges: BTreeMap<String, usize> = BTreeMap::new();
        if listed_any {
            for a in world.agents.values() {
                if (a.state == AgentState::Ended && !world.launch_pending(&a.id))
                    || self.terminals.contains_key(&a.id.0)
                    || world.quota_recovering(&a.id)
                {
                    continue;
                }
                let scope = world.agent_scope(&a.group, a.issue.as_ref());
                judges.insert(
                    a.id.0.clone(),
                    self.pick(world, &scope, a.role).unwrap_or(0),
                );
            }
        }
        for (i, listed) in lists {
            let alive: BTreeSet<String> = listed
                .iter()
                .filter(|u| {
                    world
                        .log
                        .as_ref()
                        .is_none_or(|log| u.labels.get("log") == Some(log))
                })
                .filter_map(|u| u.labels.get("agent").cloned())
                .collect();
            for a in world.agents.values() {
                let name = &a.id.0;
                let judged_here = match self.terminals.get(name) {
                    Some((r, _)) => *r == i,
                    None => judges.get(name) == Some(&i),
                };
                if judged_here
                    && !alive.contains(name)
                    && !self.starting.contains_key(name)
                    && !self.started_here.contains(name)
                    && world.launch_pending(&a.id)
                {
                    if a.discussion.is_some()
                        && !a.not_started
                        && a.state != AgentState::Ended
                        && world.looks_after(&a.id)
                    {
                        events.push(Event::AgentNotStarted {
                            agent: a.id.clone(),
                            why: "discussion launch interrupted before a terminal was found".into(),
                        });
                    }
                    events.push(Event::LaunchSettled {
                        agent: a.id.clone(),
                        up: false,
                    });
                    self.unknown.remove(name);
                }
                if judged_here
                    && a.state != AgentState::Ended
                    && !alive.contains(name)
                    && !self.started_here.contains(name)
                    && seen.get(&a.id) != Some(&AgentState::Ended)
                {
                    self.terminals.remove(name);
                    seen.insert(a.id.clone(), AgentState::Ended);
                    events.push(Event::AgentChanged {
                        agent: a.id.clone(),
                        state: AgentState::Ended,
                        lost: false,
                    });
                }
            }
        }
        if listed_any {
            let starting = &self.starting;
            self.started_here.retain(|a| starting.contains_key(a));
        }
        for (agent, (i, terminal)) in stops {
            work.push(self.stop_work(&agent, i, terminal, Stop::Ended));
        }
        self.first_due(world, &mut next, &mut events, &mut work);
        work.extend(self.stop_again(now_ms, &mut next));
        work.extend(self.stop_refused_again(world, &seen, now_ms, &mut next));
        work.extend(self.continue_after_wait(world, &seen, now_ms, &mut next));
        work.extend(self.read_quota_turns(world, now_ms, &mut next));
        work.extend(self.pending_stops(world, &seen, now_ms, &mut next));
        work.extend(self.remind(world, &seen, now_ms, &mut next));
        self.unreadable = self.unreadable_problems(world, &seen, now_ms, &mut next);
        work.extend(self.deliver(world, &seen, None, now_ms));
        work.extend(self.follow(now_ms, &mut next));
        work.extend(self.read_usage(world, &seen, now_ms, &mut next));
        work.extend(self.read_disk(world, now_ms, &mut next));
        work.extend(self.check_sign_ins(world, now_ms, &mut next));
        self.schedules.waiting.clear();
        for f in self.start_failed.values() {
            next.at(f.next(START_AGAIN_MS));
        }
        for at in self.send_again.values().chain(self.hold_until.values()) {
            next.at(*at);
        }
        for at in self.send_failures.values().filter_map(|f| f.again) {
            next.at(at);
        }
        self.run_failures.retain(|key, failure| {
            if stage_run::pending(world, key).is_some() {
                next.at(failure.next(START_AGAIN_MS));
                true
            } else {
                false
            }
        });
        self.stage_failures.retain(|(id, repo, sequence), failure| {
            let due = world.issues.get(id).is_some_and(|i| {
                i.preparation.sequence == *sequence
                    && i.preparing().is_some_and(|j| &j.repo == repo)
            });
            if due {
                next.at(failure.next(PREPARE_AGAIN_MS));
            }
            due
        });
        self.merge_check_failures
            .retain(|(issue, repo, head, execution, attempt), fail| {
                if world
                    .projects
                    .get(repo)
                    .and_then(|p| p.merge_check.as_ref())
                    .is_some_and(|c| {
                        c.issue == *issue
                            && c.head == *head
                            && c.main.is_none()
                            && c.execution == *execution
                            && c.attempt == *attempt
                    })
                {
                    next.at(fail.next(PREPARE_AGAIN_MS));
                    true
                } else {
                    false
                }
            });
        self.branch_holds.retain(|(folder, issue), held| {
            let waiting = world
                .folders
                .get(folder)
                .is_some_and(|f| f.holder.as_ref() == Some(issue) && !f.ready_for(issue));
            if waiting {
                next.at(held.next_ms);
            }
            waiting
        });
        self.unprepared.retain(|(f, i), fail| {
            now_ms < fail.next(PREPARE_AGAIN_MS)
                || world
                    .folders
                    .get(f)
                    .is_some_and(|f| f.holder.as_ref() == Some(i))
        });
        for fail in self.unprepared.values() {
            next.at(fail.next(PREPARE_AGAIN_MS));
        }
        self.unremoved.retain(|f, fail| {
            now_ms < fail.next(PREPARE_AGAIN_MS)
                || world.folders.get(f).is_some_and(|f| f.removing.is_some())
        });
        for fail in self.unremoved.values() {
            next.at(fail.next(PREPARE_AGAIN_MS));
        }
        self.unswitched.retain(|(m, p), fail| {
            now_ms < fail.next(PREPARE_AGAIN_MS)
                || world
                    .folders
                    .values()
                    .any(|f| f.switch_back.is_some() && f.machine == *m && f.path == *p)
        });
        for fail in self.unswitched.values() {
            next.at(fail.next(PREPARE_AGAIN_MS));
        }
        let live = |agent: &String| {
            let id = AgentId::new(agent.clone());
            seen.get(&id) != Some(&AgentState::Ended)
                && world
                    .agents
                    .get(&id)
                    .is_some_and(|a| a.state != AgentState::Ended)
        };
        self.turns.retain(|agent, _| live(agent));
        self.working.retain(|agent, _| live(agent));
        self.begun.retain(|agent, _| live(agent));
        self.resumed.retain(|agent| live(agent));
        self.heard.retain(|agent, _| live(agent));
        self.send_again.retain(|agent, _| live(agent));
        self.send_failures.retain(|agent, _| live(agent));
        self.held.retain(|agent, _| live(agent));
        self.hold_until.retain(|agent, _| live(agent));
        self.stuck.retain(|agent, _| live(agent));
        self.due_schedules(world, now_ms, &mut events, &mut work, &mut next);
        self.due_warms(world, now_ms, &mut events, &mut work, &mut next);
        Due {
            events,
            work,
            next_ms: next.at,
        }
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        self.reach = world.reached();
        let note = match note.downcast::<schedule::Reply>() {
            Ok(answer) => return self.schedule_reply(world, now_ms, *answer),
            Err(note) => note,
        };
        let note = match note.downcast::<warm::Reply>() {
            Ok(answer) => return self.warm_reply(world, now_ms, *answer),
            Err(note) => note,
        };
        let note = match note.downcast::<schedule::Looked>() {
            Ok(looked) => return self.looked(world, *looked),
            Err(note) => note,
        };
        let note = match note.downcast::<tidy::Progress>() {
            Ok(progress) => return self.tidy_progress(world, *progress),
            Err(note) => note,
        };
        let Ok(called) = note.downcast::<Called>() else {
            return Outcome::done();
        };
        match *called {
            Called::Checked(id, result) => self.checked(world, now_ms, id, result),
            Called::Cleaned(agent, ok, failure) => {
                if !ok {
                    self.checks.cleanup_failed.insert(agent);
                }
                failure.map_or_else(Outcome::done, Outcome::Failed)
            }
            Called::StageRun { key, result } => self.stage_ran(world, key, result, now_ms),
            Called::StageWork { key, result } => self.stage_work_ran(world, key, result, now_ms),
            Called::Unpushed { agent, result } => {
                self.checked_author(world, &agent, result, now_ms)
            }
            Called::MergeCheck { key, result } => self.merge_check_ran(world, key, result, now_ms),
            Called::AfterMerge {
                key,
                project,
                commit,
                result,
            } => {
                if !self.after_merges.remove(&(project.clone(), key.clone()))
                    || !world.decides(&temet_work_world::Stream::Project(project.clone()))
                    || world.projects.get(&project).is_none_or(|p| {
                        p.after_merge.execution_key(&project).as_ref() != Some(&key)
                            || p.after_merge
                                .running
                                .as_ref()
                                .is_none_or(|run| run.commit != commit)
                    })
                {
                    return Outcome::done();
                }
                let (passed, tail) = after_merge::result(result);
                Outcome::Done {
                    events: vec![Event::AfterMergeRan {
                        key: Some(key),
                        project,
                        commit,
                        passed,
                        tail,
                    }],
                    effects: Vec::new(),
                }
            }
            Called::Opened {
                mut events,
                reviewer,
                heads,
                result,
            } => {
                let Some(event) = events.iter().find(|e| e.measured_review().is_some()) else {
                    return Outcome::done();
                };
                let (issue, verdict, failed, open, elapsed) = match event {
                    Event::ReviewFinished {
                        issue,
                        verdict,
                        failed,
                        open,
                        took_ms,
                        ..
                    } => (
                        issue,
                        verdict,
                        failed.clone().unwrap_or_default(),
                        open.clone().unwrap_or_default(),
                        *took_ms,
                    ),
                    Event::SeatReviewRecorded {
                        issue,
                        verdict,
                        failed,
                        open,
                        report: Some(report),
                        ..
                    } => (issue, verdict, failed.clone(), open.clone(), report.took_ms),
                    _ => return Outcome::done(),
                };
                let mut verdict = verdict.clone();
                if let temet_work_world::Verdict::Block { points } = &mut verdict {
                    points.truncate(points.len().saturating_sub(open.len()));
                }
                let command = temet_work_world::Command::Review {
                    issue: issue.clone(),
                    verdict,
                    failed,
                    open,
                };
                if world.issues.get(issue).is_none_or(|i| i.heads != heads) {
                    return Outcome::done();
                }
                let given = events.clone();
                for event in &mut events {
                    if let Event::ReviewFinished { opened, .. }
                    | Event::SeatReviewRecorded {
                        report: Some(temet_work_world::event::ReviewReport { opened, .. }),
                        ..
                    } = event
                    {
                        *opened = result
                            .as_ref()
                            .ok()
                            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
                            .and_then(|v| {
                                serde_json::from_value::<Vec<String>>(v.get("opened")?.clone()).ok()
                            })
                            .map(|paths| {
                                let mut seen = BTreeSet::new();
                                paths
                                    .into_iter()
                                    .map(|p| {
                                        p.chars()
                                            .take(temet_work_world::tests_changed::TEXT_CHARS)
                                            .collect::<String>()
                                    })
                                    .filter(|p| !p.is_empty() && seen.insert(p.clone()))
                                    .take(100)
                                    .collect()
                            });
                    }
                }
                Outcome::Finish(temet_work_world::host::Finish::Verdict {
                    by: reviewer,
                    command: Box::new(command),
                    took_ms: elapsed,
                    given,
                    events,
                })
            }
            Called::Followed { runner } => {
                if let Some(a) = self.adapters.get_mut(runner) {
                    a.following = false;
                    a.follow_again_ms = now_ms.saturating_add(a.follow_delay_ms);
                    a.follow_delay_ms = if a.feed.following() {
                        FOLLOW_AGAIN_MS
                    } else {
                        a.follow_delay_ms.saturating_mul(2).min(FOLLOW_AGAIN_MAX_MS)
                    };
                }
                Outcome::done()
            }
            Called::ReadersUnprepared {
                agent,
                checkout,
                why,
            } => {
                self.first.remove(&agent);
                self.starting.remove(&agent);
                self.started_here.remove(&agent);
                self.resuming.remove(&agent);
                self.forking.remove(&agent);
                remember_failure(&mut self.readers_unprepared, checkout, now_ms, &why);
                let id = AgentId::new(agent);
                if world
                    .agents
                    .get(&id)
                    .is_some_and(|a| a.state == AgentState::Ended)
                {
                    return Outcome::done();
                }
                Outcome::Done {
                    events: vec![
                        Event::AgentNotStarted {
                            agent: id.clone(),
                            why,
                        },
                        Event::LaunchSettled {
                            agent: id,
                            up: false,
                        },
                    ],
                    effects: Vec::new(),
                }
            }
            Called::First(agent, terminal, attempt) => {
                self.after_first(agent, terminal, attempt, world, now_ms)
            }
            Called::Started {
                prompt,
                agent,
                runner,
                machine,
                result,
                resumed,
                readers_ready,
                old_readers,
            } => {
                if let Some(key) = readers_ready {
                    self.readers_unprepared.remove(&key);
                    match old_readers {
                        Some(Err(why)) => {
                            eprintln!("old readers' folder not removed: {why}");
                            self.old_readers_kept.insert(key, why);
                        }
                        Some(Ok(())) => {
                            self.old_readers_kept.remove(&key);
                        }
                        None => {}
                    }
                }
                let resuming = self.resuming.remove(&agent);
                let forking = self.forking.remove(&agent).zip(resumed.clone());
                let up = result.is_ok() || self.terminals.contains_key(&agent);
                let ended = world
                    .agents
                    .get(&AgentId::new(agent.clone()))
                    .is_some_and(|a| a.state == AgentState::Ended);
                let outcome = if result.is_err()
                    && let Some(first) = self.first.get_mut(&agent)
                    && let Some(terminal) = first.observed.clone()
                {
                    first.terminal = Some(terminal);
                    self.fail_first(&agent, "first prompt start was not confirmed", now_ms)
                } else if let Some(file) = prompt
                    && let Ok((terminal, core)) = &result
                    && let Some(first) = self.first.get_mut(&agent)
                {
                    first.ready(terminal.clone(), file, now_ms);
                    self.terminals
                        .insert(agent.clone(), (runner, terminal.clone()));
                    let mut outcome = if ended || self.cancelled_starts.contains(&agent) {
                        self.fail_first(&agent, "first prompt cancelled", now_ms)
                    } else {
                        Outcome::done()
                    };
                    if let Some(opened) = self.opened(
                        world,
                        &AgentId::new(agent.clone()),
                        runner,
                        terminal,
                        core.clone(),
                    ) && let Outcome::Done { events, .. } | Outcome::Later { events, .. } =
                        &mut outcome
                    {
                        events.insert(0, opened);
                    }
                    outcome
                } else {
                    self.first.remove(&agent);
                    self.after_start(agent.clone(), runner, machine, result, world, now_ms)
                };
                let outcome = match (forking, outcome) {
                    (Some((warm, forked)), Outcome::Done { events, effects }) if up && !ended => {
                        let id = AgentId::new(agent.clone());
                        let told = match forked {
                            Ok(()) => Event::SessionForked { agent: id, warm },
                            Err(why) => Event::SessionNotForked {
                                agent: id,
                                warm,
                                why: temet_work_world::warm::reason(&why),
                            },
                        };
                        Outcome::Done {
                            events: std::iter::once(told).chain(events).collect(),
                            effects,
                        }
                    }
                    (_, outcome) => outcome,
                };
                let issue = world
                    .agents
                    .get(&AgentId::new(agent.clone()))
                    .and_then(|a| a.issue.clone());
                if let (true, false, Some((from, session_id, hears)), Some(resumed)) =
                    (up, ended, resuming.clone(), resumed.clone())
                    && matches!(&outcome, Outcome::Done { .. })
                {
                    let mut events = vec![match resumed {
                        Ok(()) => {
                            self.resumed.insert(agent.clone());
                            Event::SessionResumed {
                                agent: AgentId::new(agent.clone()),
                                from,
                                session_id,
                            }
                        }
                        Err(why) => Event::SessionNotResumed {
                            agent: AgentId::new(agent.clone()),
                            from,
                            why: format!("cannot resume its session {session_id}: {why}"),
                        },
                    }];
                    if let Some(ref issue) = issue {
                        events.extend(hears.into_iter().map(|n| Event::MessageHeard {
                            issue: issue.clone(),
                            message: n,
                            agent: AgentId::new(agent.clone()),
                            resumed: true,
                        }));
                    }
                    if let Outcome::Done {
                        events: settled,
                        effects,
                    } = outcome
                    {
                        events.extend(settled);
                        return Outcome::Done { events, effects };
                    }
                }
                if let (Some((_, _, hears)), Some(issue)) = (resuming, issue)
                    && !hears.is_empty()
                    && let Outcome::Done {
                        mut events,
                        effects,
                    } = outcome
                {
                    if let Some(why) = events.iter().find_map(|event| match event {
                        Event::AgentNotStarted { why, .. } => Some(why.clone()),
                        _ => None,
                    }) {
                        events.extend(not_heard(&issue, &hears, &why));
                    }
                    return Outcome::Done { events, effects };
                }
                outcome
            }
            Called::Stopped(stopped) => self.after_stop(stopped, world, now_ms),
            Called::Sent(sent) => self.after_send(sent, world, now_ms),
            Called::Read {
                agent,
                read,
                seen_ms,
                line,
            } => self.after_read(agent, read, seen_ms, line, world, now_ms),
            Called::Stalled {
                agent,
                moved,
                screen,
            } => self.after_stalled(agent, moved, screen, world, now_ms),
            Called::QuotaTurn {
                agent,
                read,
                result,
            } => self.quota_turn_read(world, agent, read, result, now_ms),
            Called::Usage {
                agent,
                review,
                result,
            } => {
                self.usage_reads.remove(&agent);
                let id = AgentId::new(agent.clone());
                let known = world.agents.get(&id);
                let live = known.is_some_and(|a| a.state != AgentState::Ended);
                let mut events = Vec::new();
                match result {
                    Err(e) => {
                        if live {
                            remember_failure(&mut self.usage_failed, agent, now_ms, &e.to_string());
                        }
                    }
                    Ok(_) if !live => {
                        self.usage_failed.remove(&agent);
                        self.readings.remove(&agent);
                    }
                    Ok(out) => {
                        self.usage_failed.remove(&agent);
                        let line = out.lines().find(|l| !l.trim().is_empty());
                        match line.and_then(|l| serde_json::from_str::<Reading>(l).ok()) {
                            Some(reading) => {
                                if let (Some(read), Some(requests)) = (&review, reading.requests) {
                                    let previous =
                                        self.readings.get(&agent).and_then(|r| r.requests);
                                    events.extend(world.review_sample(read, previous, requests));
                                }
                                self.readings.insert(agent, reading);
                            }
                            None => {
                                self.readings.remove(&agent);
                            }
                        }
                        let found = line
                            .and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok())
                            .and_then(|v| v.get("session_id")?.as_str().map(String::from))
                            .filter(|s| !s.is_empty());
                        if let Some(session_id) = found
                            && known.is_some_and(|a| a.session_id.is_none())
                        {
                            events.push(Event::SessionFound {
                                agent: id,
                                session_id,
                            });
                        }
                    }
                }
                Outcome::Done {
                    events,
                    effects: Vec::new(),
                }
            }
            Called::SignIn { account, result } => {
                self.sign_in_reads.remove(&account);
                if let Some(check) = self.sign_ins.get_mut(&account)
                    && (account.name.is_none()
                        || world.sign_in_programs.get(&account) == Some(&check.program))
                {
                    let found = sign_in_found(result);
                    check.retry = match &found {
                        Ok(_) => None,
                        Err(why) => Some(Failure {
                            failures: check
                                .retry
                                .as_ref()
                                .map_or(1, |f| f.failures.saturating_add(1)),
                            at_ms: now_ms,
                            why: why.clone(),
                        }),
                    };
                    check.found = Some(found);
                }
                Outcome::done()
            }
            Called::Disk {
                machine,
                trees,
                read_ms,
                result,
            } => {
                self.disk_reads.remove(&machine);
                if !world.disk_machines().contains(&machine) {
                    return Outcome::done();
                }
                let out = match result {
                    Ok(out) => {
                        self.disk_failed.remove(&machine);
                        self.free_only.remove(&machine);
                        out
                    }
                    Err(e) => {
                        if !trees.is_empty() {
                            self.free_only.insert(machine.clone());
                        }
                        remember_failure(&mut self.disk_failed, machine, now_ms, &e.to_string());
                        return Outcome::done();
                    }
                };
                let sizes = disk::sizes(&out, trees.len());
                for (tree, bytes) in trees.into_iter().zip(sizes) {
                    if world.held_tree(&tree.folder).as_ref() == Some(&tree) {
                        self.trees.insert(
                            tree.folder.clone(),
                            TreeSample {
                                tree,
                                bytes,
                                at_ms: read_ms,
                            },
                        );
                    }
                }
                if let Some(free_bytes) = disk::free_bytes(&out).ok()
                    && world.disk_machines().contains(&machine)
                {
                    self.disks.insert(
                        machine,
                        DiskReading {
                            free_bytes,
                            read_ms,
                        },
                    );
                }
                Outcome::done()
            }
            Called::Prepared(prepared) => self.after_prepare(world, prepared, now_ms),
            Called::BugTested(tested) => self.after_bug_test(tested),
            Called::BugRestored {
                tested,
                why,
                result,
            } => self.after_bug_restore(tested, &why, result),
            Called::CaseTested(tested) => self.after_case(tested),
            Called::CaseRestored {
                tested,
                why,
                result,
            } => self.after_case_restore(tested, &why, result),
            Called::Config {
                subject,
                project,
                machine,
                dir,
                result,
            } => {
                let place = self.reach.place(&machine);
                let result = result.map_err(|e| e.to_string());
                let read = corpus::read(
                    &dir,
                    &place,
                    result.as_deref().map_err(Clone::clone),
                    TEXT_BYTES,
                );
                corpus::done(world, subject, &project, read)
            }
            Called::SwitchedBack {
                machine,
                path,
                result,
            } => self.after_switch_back(machine, path, result, now_ms),
            Called::Removed {
                project,
                folder,
                machine,
                path,
                result,
            } => self.after_remove(world, project, folder, &machine, &path, result, now_ms),
            Called::ReadersRemoved {
                machine,
                path,
                result,
            } => {
                let place = self.reach.place(&machine);
                match result.map(|out| prepare::said(&out)) {
                    Ok(Some(prepare::Said::Done { .. })) => {
                        eprintln!("removed: the readers' worktree {path}{place}");
                        Outcome::done()
                    }
                    Ok(Some(
                        prepare::Said::Failed { what, last }
                        | prepare::Said::RefLock { what, last },
                    )) => Outcome::Failed(prepare::failed_why(&what, &place, &last)),
                    Ok(_) => Outcome::Failed(format!(
                        "cannot remove {path}{place}: its program printed no verdict"
                    )),
                    Err(e) => Outcome::Failed(format!("cannot remove {path}{place}: {e}")),
                }
            }
        }
    }

    fn readings(&self) -> BTreeMap<AgentId, Reading> {
        self.readings
            .iter()
            .map(|(a, r)| (AgentId::new(a.clone()), *r))
            .collect()
    }

    fn tree_sizes(&self) -> BTreeMap<FolderId, TreeSample> {
        self.trees.clone()
    }

    fn branch_holds(&self) -> BTreeMap<(FolderId, IssueId), BranchHold> {
        self.branch_holds
            .iter()
            .map(|(key, held)| (key.clone(), held.hold.clone()))
            .collect()
    }

    fn disk_free(&self) -> BTreeMap<MachineId, DiskReading> {
        self.disks.clone()
    }

    fn utc_offset_s(&self, now_ms: u64) -> Option<i32> {
        let at = jiff::Timestamp::from_millisecond(i64::try_from(now_ms).ok()?).ok()?;
        Some(self.zone.0.to_offset(at).seconds())
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        self.reach = world.reached();
        self.due_ms = now_ms;
        if world.waits_for_slot(effect) {
            return Outcome::done();
        }
        match effect {
            Effect::Warm { spec } => self.warm(world, spec, now_ms),
            Effect::RunSchedule { project, run }
                if matches!(
                    run.work.action,
                    temet_work_world::schedule::Action::Run(_)
                        | temet_work_world::schedule::Action::Session { .. }
                ) =>
            {
                self.schedule(world, project, run, now_ms)
            }
            Effect::ReadOpened {
                issue,
                events,
                reviewer,
                since_ms,
            } => {
                let unread = || Outcome::Done {
                    events: events.clone(),
                    effects: Vec::new(),
                };
                let Some(agent) = reviewer.as_ref().and_then(|id| world.agents.get(id)) else {
                    return unread();
                };
                let Some(mut program) = world.usage_programs.get(&agent.id).cloned() else {
                    return unread();
                };
                let Some(since) = since_ms else {
                    return unread();
                };
                let Ok(index) = self.pick(
                    world,
                    &world.agent_scope(&agent.group, agent.issue.as_ref()),
                    Role::Reviewer,
                ) else {
                    return unread();
                };
                program
                    .argv
                    .extend(["--opened".into(), "--since".into(), since.to_string()]);
                let Ok(machine) = self.reach.host(&agent.machine) else {
                    return unread();
                };
                if machine.is_none()
                    && let Ok(env) = daemon_env(None, None, None, self.programs.0.as_deref())
                {
                    program
                        .env
                        .extend(env.into_iter().filter(|(k, _)| k == "PATH"));
                }
                let held = Arc::clone(&self.adapters[index].runner);
                let events = events.clone();
                let lost = events.clone();
                let reviewer = agent.id.clone();
                let prior = reviewer.clone();
                let heads = world
                    .issues
                    .get(issue)
                    .map(|i| i.heads.clone())
                    .unwrap_or_default();
                let prior_heads = heads.clone();
                Outcome::Later {
                    events: Vec::new(),
                    work: Work::blocking_or(
                        move || Called::Opened {
                            events,
                            reviewer,
                            heads,
                            result: held.exec_within(
                                machine.as_deref(),
                                &program,
                                Duration::from_secs(10),
                            ),
                        },
                        move |why| Called::Opened {
                            events: lost,
                            reviewer: prior,
                            heads: prior_heads,
                            result: Err(panicked(why)),
                        },
                    ),
                }
            }
            Effect::Prepare { issue, folder } => self.prepare(world, issue, folder, now_ms),
            Effect::PrepareReview {
                issue,
                repo,
                sequence,
            } => self.prepare_review(world, (issue.clone(), repo.clone(), *sequence), now_ms),
            Effect::RunMergeCheck { issue, repo } => {
                self.run_merge_check(world, issue, repo, now_ms)
            }
            Effect::RunStage { issue, step } => {
                self.run_stage(world, (issue.clone(), *step), now_ms)
            }
            Effect::RunAfterMerge { project } => self.run_after_merge(world, project),
            Effect::RunBugTest { issue, round } => self.run_bug_test(world, issue, *round),
            Effect::RunCase { project, key } => self.run_case(world, project, key),
            Effect::SwitchBack { machine, path } => self.switch_back(world, machine, path, now_ms),
            Effect::RemoveWorktree {
                folder,
                project,
                machine,
                checkout,
                path,
            } => self.remove_worktree(world, folder, project, machine, checkout, path, now_ms),
            Effect::RemoveReaders {
                project,
                machine,
                checkout,
                path,
            } => self.remove_readers(world, project, machine, checkout, path),
            Effect::Run {
                launch,
                runtime,
                program,
                before,
                resume,
            } => self.run(
                world,
                launch,
                runtime,
                program,
                before.as_ref(),
                resume.as_deref(),
            ),
            Effect::RequestFix { issue, points } => {
                let Some(i) = world.issues.get(issue) else {
                    return Outcome::done();
                };
                let target_role = match i.to_tell() {
                    Some(Role::Refiner) => Role::Refiner,
                    Some(Role::Author) | None if i.flow.is_none() || i.fix == *points => {
                        Role::Author
                    }
                    _ => return Outcome::done(),
                };
                let Some(target) = world.running(issue, target_role) else {
                    return Outcome::done();
                };
                let prompt = world.continuation(target, i, None, points);
                if let Some(why) = world.prompt_refusal(issue, &prompt) {
                    return Outcome::Failed(why);
                }
                let text = prompt.text();
                self.outbox.retain(|m| {
                    !(m.agent == target.id.0 && m.tells && !m.sending && m.text != text)
                });
                self.queue_since(
                    Message {
                        id: 0,
                        agent: target.id.0.clone(),
                        issue: Some(issue.clone()),
                        text,
                        tells: true,
                        upto: world.applied,
                        briefs: false,
                        hears: None,
                        sending: false,
                        prompt: Some(Box::new(prompt)),
                        review: None,
                        reminder: false,
                    },
                    i.tells_from,
                );
                self.deliver_to(world, &target.id.0)
            }
            Effect::RequestVerdict { read } => {
                if !world.verdict_due(read) {
                    return Outcome::done();
                }
                self.queue(Message {
                    id: 0,
                    agent: read.agent.0.clone(),
                    issue: Some(read.issue.clone()),
                    text: brief::request_verdict(&read.issue, read.round),
                    tells: false,
                    upto: 0,
                    briefs: false,
                    hears: None,
                    sending: false,
                    prompt: None,
                    review: Some(read.clone()),
                    reminder: false,
                });
                self.deliver_to(world, &read.agent.0)
            }
            Effect::StartReview { issue, round } => {
                let Some(i) = world.issues.get(issue) else {
                    return Outcome::NotMine;
                };
                let reviewer = if i.active_review().is_some() {
                    if i.review_ok {
                        return Outcome::done();
                    }
                    i.active_reviews()
                        .filter(|rev| {
                            rev.round == *round
                                && !rev.arbitrating
                                && (rev.pre_worktree || world.review_open(issue))
                        })
                        .find_map(|rev| {
                            rev.seats
                                .iter()
                                .filter(|s| !rev.seat_done(s) && !rev.seat_told(s))
                                .filter_map(|s| {
                                    world.running_for(
                                        issue,
                                        Role::Reviewer,
                                        Some(&rev.stage),
                                        Some(s),
                                    )
                                })
                                .find(|a| {
                                    !self.outbox.iter().any(|m| {
                                        m.agent == a.id.0 && m.tells && m.upto >= i.tells_from
                                    })
                                })
                        })
                } else if i.flow.is_none() && world.review_open(issue) {
                    world.running(issue, Role::Reviewer)
                } else {
                    return Outcome::done();
                };
                let Some(reviewer) = reviewer else {
                    if i.active_review().is_some()
                        && world.next_unstarted_seat(issue, &[]).is_none()
                    {
                        return Outcome::done();
                    }
                    return Outcome::NotMine;
                };
                if reviewer.awaits_brief() {
                    return self.brief_moved(world, &reviewer.id, issue);
                }
                let prompt = world.continuation(reviewer, i, Some(*round), &i.fix);
                if let Some(why) = world.prompt_refusal(issue, &prompt) {
                    return Outcome::Failed(why);
                }
                let text = prompt.text();
                self.outbox.retain(|m| {
                    !(m.agent == reviewer.id.0
                        && m.tells
                        && (m.text != text || !m.sending && m.upto < i.tells_from))
                });
                self.queue_since(
                    Message {
                        id: 0,
                        agent: reviewer.id.0.clone(),
                        issue: Some(issue.clone()),
                        text,
                        tells: true,
                        upto: world.applied,
                        briefs: false,
                        hears: None,
                        sending: false,
                        prompt: Some(Box::new(prompt)),
                        review: None,
                        reminder: false,
                    },
                    i.tells_from,
                );
                self.deliver_to(world, &reviewer.id.0)
            }
            Effect::Brief { agent, issue } => self.brief_moved(world, agent, issue),
            Effect::Tell {
                agent,
                issue,
                message,
            } => {
                let (Some(m), Some(i)) = (world.message(issue, *message), world.issues.get(issue))
                else {
                    return Outcome::done();
                };
                if !world.may_deliver(m, agent) || self.resuming.contains_key(&agent.0) {
                    return Outcome::done();
                }
                self.queue(Message {
                    id: 0,
                    agent: agent.0.clone(),
                    issue: Some(issue.clone()),
                    text: brief::told_on(i, m),
                    tells: false,
                    upto: 0,
                    briefs: false,
                    hears: Some(*message),
                    sending: false,
                    prompt: None,
                    review: None,
                    reminder: false,
                });
                self.deliver_to(world, &agent.0)
            }
            Effect::StopAgent { agent } => self.stop_asked(world, agent, now_ms),
            Effect::ReadConfig {
                subject,
                project,
                machine,
                dir,
                rules,
            } => self.read_config(world, subject, project, machine, dir, rules),
            _ => Outcome::NotMine,
        }
    }
}

/// The daemon's worktrees folder as the scripts take it: the one path under
/// which they remove a folder, the same on every machine (decision 126). Empty
/// when the world names none, and then they remove no folder.
fn worktrees_of(world: &World) -> String {
    world
        .worktrees
        .as_ref()
        .map(|w| w.to_string_lossy().into_owned())
        .unwrap_or_default()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeRunner;
    use std::sync::Mutex;
    use temet_work_core::Reported;
    use temet_work_core::host::{carry_out_here, due_here};

    /// Offers `effect` to `part` as the host does, running its work here, at
    /// the time `part`'s last `due` ran, as the host does for an effect a
    /// batch leads to.
    fn carry(part: &mut Runners, effect: &Effect, world: &World) -> Outcome {
        let now = part.due_ms;
        carry_out_here(part, effect, world, now)
    }

    use temet_work_core::ids::{FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
    use temet_work_core::launch::Program;

    /// A world with issue ankh#1 and a work folder for it.
    fn world() -> World {
        let mut w = World::default();
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new(LOCAL),
            path: ".".into(),
            kind: Default::default(),
        });
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "1"),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        w
    }

    /// Runs `argv` as an author on ankh#1 and applies what the part reports.
    fn run(part: &mut Runners, w: &mut World, argv: &[&str]) -> AgentId {
        run_events(part, w, argv)
            .into_iter()
            .find_map(|event| match event {
                Event::AgentStarted { agent, .. } => Some(agent),
                _ => None,
            })
            .expect("an agent started")
    }

    /// Runs `argv` as an author on ankh#1, applies what the part reports and
    /// returns it.
    fn run_events(part: &mut Runners, w: &mut World, argv: &[&str]) -> Vec<Event> {
        run_as(part, w, Role::Author, argv)
    }

    /// [`run_events`] for an agent of `role`.
    fn run_as(part: &mut Runners, w: &mut World, role: Role, argv: &[&str]) -> Vec<Event> {
        run_with(part, w, role, "fake", argv)
    }

    /// What starting an agent of `role` on ankh#1 launches.
    fn launch_of(w: &World, role: Role) -> Launch {
        w.launch(
            &GroupId::new("watch"),
            role,
            &IssueId::new("ankh", "1"),
            Some(&FolderId::new("f1")),
        )
        .expect("launch")
    }

    /// [`run_as`] for an agent of `runtime`.
    fn run_with(
        part: &mut Runners,
        w: &mut World,
        role: Role,
        runtime: &str,
        argv: &[&str],
    ) -> Vec<Event> {
        let launch = launch_of(w, role);
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: argv.iter().map(|a| a.to_string()).collect(),
                env: vec![],
            },
            runtime: runtime.into(),
        };
        let Outcome::Done { events, .. } = carry(part, &run, w) else {
            panic!("not started");
        };
        for e in &events {
            w.apply(e);
        }
        events
    }

    fn runners() -> Runners {
        let mut part = Runners::default();
        part.add(Box::new(FakeRunner::default()));
        part
    }

    #[test]
    fn tidy_only_records_a_confirmed_launch_and_stop() {
        let mut w = world();
        let agent = run(&mut runners(), &mut w, &["lamp"]);
        let mut part = Runners::default();
        part.add(Box::new(
            FakeRunner::default().with_cleanup(Default::default()),
        ));
        let terminal = TerminalId("t7".into());
        let failed = NotUp {
            why: "offline".into(),
            sent: false,
        };
        let Outcome::Done { events, .. } =
            part.after_start(agent.0.clone(), 0, None, Err(failed), &w, 0)
        else {
            panic!("failed launch")
        };
        assert!(!events.iter().any(|e| matches!(e, Event::TidyProof { .. })));
        let Outcome::Done { events, .. } = part.after_start(
            agent.0.clone(),
            0,
            None,
            Ok((terminal.clone(), Some("watch".into()))),
            &w,
            0,
        ) else {
            panic!("launch")
        };
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::TidyProof { .. }))
                .count(),
            1
        );
        for e in events {
            w.apply(&e);
        }
        w.apply(&Event::AgentChanged {
            agent: agent.clone(),
            state: AgentState::Ended,
            lost: false,
        });
        for (result, count) in [(Err(RunnerError::Gone), 0), (Ok(()), 1), (Ok(()), 0)] {
            let stopped = Stopped {
                agent: agent.0.clone(),
                runner: 0,
                terminal: terminal.clone(),
                stop: Stop::Ended,
                result,
            };
            let Outcome::Done { events, .. } = part.after_stop(stopped, &w, 1) else {
                panic!("stop")
            };
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, Event::TidyProof { .. }))
                    .count(),
                count
            );
            for e in events {
                w.apply(&e);
            }
        }
        let recorded = w.launch_proof(&agent).unwrap();
        assert!(recorded.closed && recorded.ended);
        assert_eq!(recorded.core.as_deref(), Some("watch"));
    }

    #[test]
    fn an_agent_starts_recorded_with_its_runtime_brief_model_effort_account_and_variant() {
        use temet_work_core::model::AgentAccount;
        use temet_work_core::variants::{Do, Piece, Place, Variant, VariantUsed, digest};
        let secret = "Sam Vimes' rules, which the record never holds";
        let variant = Variant {
            id: "lamp".into(),
            pieces: vec![Piece {
                place: Place::Config,
                path: "rules/vimes.md".into(),
                action: Do::Replace,
                text: Some(secret.into()),
            }],
        };
        let start = |variant: Option<Variant>, account: bool| {
            let w = world();
            let mut part = runners();
            let mut launch = w
                .launch(
                    &GroupId::new("watch"),
                    Role::Author,
                    &IssueId::new("ankh", "1"),
                    Some(&FolderId::new("f1")),
                )
                .expect("launch");
            launch.brief.model = Some("octavo".into());
            launch.brief.effort = Some("xhigh".into());
            launch.variant = variant;
            launch.account = account.then(|| AgentAccount {
                name: "work".into(),
                folder: "/home/vimes/.hex-work".into(),
            });
            let run = Effect::Run {
                launch: Box::new(launch),
                runtime: "hex".into(),
                program: Program {
                    argv: vec!["cat".into()],
                    env: vec![],
                },
                before: None,
                resume: None,
            };
            let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
                panic!("not started");
            };
            (w, events)
        };

        let (mut w, events) = start(Some(variant.clone()), true);
        let [
            Event::AgentStarted { .. },
            Event::AgentAccount { .. },
            Event::AgentVariant { variant: used, .. },
            Event::LaunchPending { .. },
            Event::LaunchSettled { .. },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!(used.id, "lamp");
        assert_eq!(
            used.pieces[0].digest.as_deref(),
            Some(digest(secret).as_str())
        );
        assert!(!format!("{events:?}").contains("Vimes"), "{events:?}");
        for e in &events {
            w.apply(e);
        }
        let agent = w.agents.values().next().expect("started");
        assert_eq!(agent.variant, Some(VariantUsed::of(&variant)));
        assert_eq!(
            agent.account.as_ref().map(|a| a.name.as_str()),
            Some("work")
        );

        let (_, events) = start(None, true);
        assert!(
            events
                .iter()
                .all(|e| !matches!(e, Event::AgentVariant { .. })),
            "{events:?}"
        );

        let (mut w, events) = start(None, false);
        let [
            Event::AgentStarted {
                runtime,
                model,
                effort,
                brief,
                base,
                issue_text,
                ..
            },
            Event::LaunchPending { .. },
            Event::LaunchSettled { .. },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!(
            (runtime.as_deref(), model.as_deref(), effort.as_deref()),
            (Some("hex"), Some("octavo"), Some("xhigh"))
        );
        assert_eq!(
            (brief, base, issue_text),
            (&None, &None, &None),
            "the host fills the rest"
        );
        for e in &events {
            w.apply(e);
        }
        let agent = w.agents.values().next().expect("started");
        assert_eq!(
            (agent.runtime.as_deref(), agent.model.as_deref()),
            (Some("hex"), Some("octavo"))
        );

        let mut w = world();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: [(
                Role::Reviewer,
                temet_work_core::model::AgentSpec {
                    id: "vimes".into(),
                    runtime: "fake".into(),
                    model: "sonnet".into(),
                    effort: Some("low".into()),
                    escalate_to: None,
                },
            )]
            .into(),
        });
        w.apply(&Event::ProjectFileRead {
            project: ProjectId::new("ankh"),
            commit: "c0ffee11111111".into(),
            text: None,
            briefs: [(
                temet_work_core::flow::FILE.into(),
                "[[stage]]\nname = 'build'\ncheckout = 'worktree'\n\
                 [[stage]]\nname = 'review'\nreviewers = ['vimes']\n\
                 model = 'opus'\neffort = 'high'\n"
                    .into(),
            )]
            .into(),
        });
        let fake = FakeRunner::default();
        let mut part = Runners::default();
        part.add(Box::new(fake.clone()));
        let events = run_as(&mut part, &mut w, Role::Reviewer, &["cat"]);
        assert_eq!(fake.starts().lock().unwrap().len(), 1);
        assert!(
            matches!(events.as_slice(), [Event::AgentStarted {
            role: Role::Reviewer, model: Some(model), effort: Some(effort), ..
        }, Event::LaunchPending { .. }, Event::LaunchSettled { .. }] if model == "opus" && effort == "high"),
            "{events:?}"
        );
        assert_eq!(
            w.agents.values().next().unwrap().model.as_deref(),
            Some("opus")
        );
    }

    #[test]
    fn starts_a_labelled_terminal_and_reports_only_changes() {
        let mut w = world();
        let mut part = runners();
        let agent = run(&mut part, &mut w, &["cat"]);
        assert_eq!(agent.0, "author-1");
        assert_eq!(w.agents[&agent].state, AgentState::Idle);
        assert_eq!(due_here(&mut part, &w, 0).events, vec![]);
    }

    #[test]
    fn a_terminal_at_a_prompt_makes_its_agent_blocked() {
        let mut w = world();
        let mut part = runners();
        let agent = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        assert_eq!(
            due_here(&mut part, &w, 0).events,
            vec![Event::AgentChanged {
                agent,
                state: AgentState::Blocked {
                    reason: "question".into()
                },
                lost: false,
            }]
        );
    }

    /// A person's finding on ankh#1, written after `w`'s agents started.
    fn finding(w: &mut World) {
        noted(
            w,
            "0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b",
            "The clock is wound backwards",
        );
    }

    /// A person's finding on ankh#1 with `id` and `text`.
    fn noted(w: &mut World, id: &str, text: &str) {
        w.apply(&Event::NoteWritten {
            note: temet_work_core::model::Note {
                id: id.into(),
                issue: IssueId::new("ankh", "1"),
                kind: temet_work_core::model::NoteKind::Finding,
                by: None,
                stage: None,
                round: None,
                step: None,
                session: None,
                heads: Default::default(),
                replaces: None,
                at: 0,
                at_ms: 0,
                text: text.into(),
            },
        });
    }

    #[test]
    fn a_running_author_hears_a_new_note_with_its_fixes_once_its_turn_ends() {
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test for a stopped clock".into()],
        };
        let mut w = world();
        let mut part = runners();
        let idle = run(&mut part, &mut w, &["cat"]);
        finding(&mut w);
        carry(&mut part, &fix, &w);
        let screen = part.screen(&idle.0).expect("screen");
        assert!(
            screen.contains("Notes written on it since your last message")
                && screen.contains("The clock is wound backwards"),
            "{screen}"
        );

        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let (mut part, handle) = shared();
        let terminals = handle.fake.clone();
        let asking = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        finding(&mut w);
        carry(&mut part, &fix, &w);
        assert_eq!(part.waiting(), 1, "it waits for the turn to end");
        assert!(!screen_of(&terminals).contains("wound backwards"));
        noted(
            &mut w,
            "0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1c",
            "The pendulum is missing",
        );
        carry(&mut part, &fix, &w);
        assert_eq!(part.waiting(), 1, "the fixes wait once");
        noted(
            &mut w,
            "0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1d",
            "The hands are glued on",
        );
        terminals
            .lock()
            .expect("lock")
            .unblock(&TerminalId("t1".into()));
        let polled = step(&mut part, &mut w, 1);
        assert!(
            polled.iter().any(|e| matches!(e, Event::Told { .. })),
            "{polled:?}"
        );
        let screen = screen_of(&terminals);
        assert!(
            screen.contains("Notes written on it since your last message")
                && screen.contains("The clock is wound backwards")
                && screen.contains("The pendulum is missing"),
            "{screen}"
        );
        assert_eq!(
            screen.matches("- no test for a stopped clock").count(),
            1,
            "{screen}"
        );
        assert!(!screen.contains("glued"), "{screen}");
        let unheard: Vec<_> = w.notes_since(&asking).iter().map(|n| &n.text).collect();
        assert_eq!(unheard, ["The hands are glued on"]);
        let again = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test for glued hands".into()],
        };
        carry(&mut part, &again, &w);
        let screen = screen_of(&terminals);
        assert!(screen.contains("The hands are glued on"), "{screen}");
    }

    #[test]
    fn a_message_from_the_reviewer_waits_for_the_authors_turn_to_end() {
        let mut w = world();
        let (mut part, handle) = shared();
        let terminals = handle.fake.clone();
        let author = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        let issue = IssueId::new("ankh", "1");
        w.apply(&Event::MessageSent {
            message: temet_work_core::model::Message {
                n: 1,
                issue: issue.clone(),
                from: AgentId::new("reviewer-9"),
                from_role: Role::Reviewer,
                to: Role::Author,
                text: "Why does the clock skip Hogswatch night?".into(),
                at: 0,
                heard_by: None,
                change: Some(temet_work_core::model::ResultChange {
                    reader: author.clone(),
                    step: 2,
                    session: None,
                    edit: "clock".into(),
                }),
                not_heard: None,
                peer: None,
            },
        });
        let tell = Effect::Tell {
            agent: author.clone(),
            issue: issue.clone(),
            message: 1,
        };
        carry(&mut part, &tell, &w);
        carry(&mut part, &tell, &w);
        assert_eq!(part.waiting(), 1, "it waits once, for the turn to end");
        assert!(!screen_of(&terminals).contains("Hogswatch"));
        w.apply(&Event::MessageSent {
            message: temet_work_core::model::Message {
                n: 2,
                issue: issue.clone(),
                from: AgentId::new("reviewer-9"),
                from_role: Role::Reviewer,
                to: Role::Author,
                text: "Mind the Patrician's clock".into(),
                at: 0,
                heard_by: None,
                change: None,
                not_heard: None,
                peer: None,
            },
        });
        carry(
            &mut part,
            &Effect::Tell {
                agent: author.clone(),
                issue: issue.clone(),
                message: 2,
            },
            &w,
        );
        w.apply(&Event::MessageHeard {
            issue: issue.clone(),
            message: 2,
            agent: author.clone(),
            resumed: false,
        });
        assert_eq!(
            w.events(Some(&author), &temet_work_core::Command::Hear),
            Ok(Vec::new()),
            "a hear that is not confirmed records nothing"
        );
        terminals
            .lock()
            .expect("lock")
            .unblock(&TerminalId("t1".into()));
        let polled = step(&mut part, &mut w, 1);
        assert!(
            !format!("{polled:?}").contains("message: 2")
                && !screen_of(&terminals).contains("Patrician"),
            "a message the world records as heard is not typed: {polled:?}"
        );
        assert!(
            polled.contains(&Event::MessageHeard {
                issue,
                message: 1,
                agent: author,
                resumed: false,
            }),
            "{polled:?}"
        );
        carry(&mut part, &tell, &w);
        assert_eq!(part.waiting(), 0);
        let screen = screen_of(&terminals);
        assert!(
            screen.matches("Result change 1 on ankh#1").count() == 1
                && screen.contains("Why does the clock skip Hogswatch night?")
                && !screen.contains("temet-work tell ankh#1 reviewer -"),
            "{screen}"
        );
    }

    #[test]
    fn fixes_reach_the_author_between_turns_and_wait_while_it_is_at_a_prompt() {
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test for a stopped clock".into()],
        };
        let mut w = world();
        let mut part = runners();
        let idle = run(&mut part, &mut w, &["cat"]);
        assert_eq!(
            carry(&mut part, &fix, &w),
            Outcome::Done {
                events: vec![Event::Told {
                    issue: IssueId::new("ankh", "1"),
                    upto: w.applied,
                }],
                effects: vec![Effect::KeepPrompt {
                    issue: IssueId::new("ankh", "1"),
                    agent: idle.clone(),
                    upto: w.applied,
                    prompt: Box::new(w.continuation(
                        &w.agents[&idle],
                        &w.issues[&IssueId::new("ankh", "1")],
                        None,
                        &["no test for a stopped clock".into()]
                    )),
                }]
            },
            "delivered at once, so the issue's author has been told"
        );
        let screen = part.screen(&idle.0).expect("screen");
        assert!(screen.contains("- no test for a stopped clock"), "{screen}");
        assert!(screen.contains("temet-work ready ankh#1"));

        let mut w = world();
        let (mut part, handle) = shared();
        let id = IssueId::new("ankh", "1");
        let asking = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        at_stage(&mut w, temet_work_core::model::Stage::InReview { round: 1 });
        w.issues
            .get_mut(&id)
            .unwrap()
            .revised_from
            .insert(id.project.clone(), "beef".into());
        let failure = Event::ChecksFinished {
            issue: id.clone(),
            passed: false,
            failing: vec!["stopped clock".into()],
            on_main: vec![],
        };
        let fix = w
            .apply(&failure)
            .into_iter()
            .find(|e| matches!(e, Effect::RequestFix { .. }))
            .unwrap();
        carry(&mut part, &fix, &w);
        carry(&mut part, &fix, &w);
        assert_eq!(part.waiting(), 1, "the same message waits once");
        assert!(!screen_of(&handle.fake).contains("stopped clock"));
        let original = part.outbox[0].text.clone();
        let previous = part.outbox[0].upto;
        assert!(w.apply(&failure).contains(&fix));
        let current = w.issues[&id].tells_from;
        assert!(current > previous);
        assert!(!w.issues[&id].told);
        carry(&mut part, &fix, &w);
        assert_eq!(part.waiting(), 1);
        assert_eq!(part.outbox[0].text, original);
        assert_eq!(part.outbox[0].upto, current);
        w.apply(&Event::Told {
            issue: id.clone(),
            upto: previous,
        });
        assert!(!w.issues[&id].told);
        handle
            .fake
            .lock()
            .unwrap()
            .unblock(&TerminalId("t1".into()));
        let events = still(&mut part, &mut w, 1);
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Told {upto, ..} if *upto == current))
                .count(),
            1,
            "{events:?}"
        );
        assert_eq!(
            screen_of(&handle.fake)
                .matches("CI check stopped clock failed")
                .count(),
            1
        );
        assert_eq!(w.agents[&asking].heard, current);
        assert!(w.issues[&id].told);
        assert_eq!(part.waiting(), 0);
    }

    #[test]
    fn a_running_reviewer_hears_of_the_next_round_and_none_is_not_this_parts() {
        for round in [1, 2] {
            let next = Effect::StartReview {
                issue: IssueId::new("ankh", "1"),
                round,
            };
            let mut w = world();
            w.apply(&Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "ankh-morpork/clock".into(),
                code_host: None,
                repo: None,
            });
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            w.apply(&pull_ready("7"));
            let mut part = runners();
            assert_eq!(carry(&mut part, &next, &w), Outcome::NotMine);
            let launch = w
                .launch(
                    &GroupId::new("watch"),
                    Role::Reviewer,
                    &IssueId::new("ankh", "1"),
                    None,
                )
                .expect("launch");
            let reviewer = launch.agent.clone();
            let run = Effect::Run {
                launch: Box::new(launch),
                before: None,
                resume: None,
                program: Program {
                    argv: vec!["cat".into()],
                    env: vec![],
                },
                runtime: "fake".into(),
            };
            let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
                panic!("not started");
            };
            for e in &events {
                w.apply(e);
            }
            assert_eq!(
                carry(&mut part, &next, &w),
                Outcome::Done {
                    events: vec![Event::Told {
                        issue: IssueId::new("ankh", "1"),
                        upto: w.applied,
                    }],
                    effects: vec![Effect::KeepPrompt {
                        issue: IssueId::new("ankh", "1"),
                        agent: reviewer.clone(),
                        upto: w.applied,
                        prompt: Box::new(w.continuation(
                            &w.agents[&reviewer],
                            &w.issues[&IssueId::new("ankh", "1")],
                            Some(round),
                            &[]
                        )),
                    }]
                }
            );
            let screen = part.screen(&reviewer.0).expect("screen");
            let i = &w.issues[&IssueId::new("ankh", "1")];
            let text = w
                .continuation(&w.agents[&reviewer], i, Some(round), &[])
                .text();
            assert!(screen.contains(&text), "{screen}");
            assert!(
                screen.contains("- ankh (ankh-morpork/clock): pull request 7\n"),
                "{screen}"
            );
        }
        commits_pushed_while_the_reviewer_is_busy_leave_one_message_for_the_newest();
    }

    fn commits_pushed_while_the_reviewer_is_busy_leave_one_message_for_the_newest() {
        let (mut part, handle) = shared();
        let mut w = two_in_review(&mut part);
        let id = IssueId::new("ankh", "1");
        let t1 = TerminalId("t1".into());
        let push = |head: &str| Event::PullHead {
            issue: id.clone(),
            repo: id.project.clone(),
            number: "7".into(),
            head: head.into(),
        };
        let passed = Event::ChecksFinished {
            issue: id.clone(),
            passed: true,
            failing: vec![],
            on_main: vec![],
        };
        let offered = |part: &mut Runners, w: &mut World, event: &Event| {
            let effects = w.apply(event);
            let reviews: Vec<_> = effects
                .iter()
                .filter(|e| matches!(e, Effect::StartReview { .. }))
                .collect();
            for effect in &reviews {
                assert_eq!(carry(part, effect, w), Outcome::done(), "it is busy");
            }
            reviews.len()
        };
        handle.fake.lock().expect("lock").keep_working(&t1);
        carry(
            &mut part,
            &Effect::StartReview {
                issue: id.clone(),
                round: 1,
            },
            &w,
        );
        step(&mut part, &mut w, 0);
        let reviewer = w.running(&id, Role::Reviewer).expect("running").id.clone();
        assert!(matches!(
            w.agents[&reviewer].state,
            AgentState::Working { .. }
        ));
        w.apply(&pull_ready("7"));
        w.apply(&push("c0ffee"));
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: id.clone(),
            round: 1,
            verdict: temet_work_core::Verdict::Block {
                points: vec!["It strikes thirteen.".into()],
            },
            failed: None,
            open: None,
        });
        assert_eq!(offered(&mut part, &mut w, &pull_ready("7")), 1);
        let first = part.outbox[0].text.clone();
        w.apply(&push("feed"));
        for (now, heads) in [(1_000, ["c0ffee", "dead"]), (2_000, ["beef", "fade"])] {
            let mut text = String::new();
            for head in heads {
                assert_eq!(offered(&mut part, &mut w, &push(head)), 1, "{head}");
                assert_eq!(part.waiting(), 1, "{head}");
                let waiting = &part.outbox[0];
                assert!(waiting.upto >= w.issues[&id].tells_from, "{head}");
                text.clone_from(&waiting.text);
                assert_eq!(text == first, head == "c0ffee", "{head}: {text}");
            }
            assert!(text.contains(heads[1]) && !text.contains(heads[0]));
            assert_eq!(offered(&mut part, &mut w, &passed), 1);
            assert_eq!(part.waiting(), 1, "CI passing adds no message");
            handle.fake.lock().expect("lock").unblock(&t1);
            let events = still(&mut part, &mut w, now);
            let told = events.iter().filter(|e| matches!(e, Event::Told { .. }));
            assert_eq!(told.count(), 1, "{events:?}");
            assert_eq!(part.waiting(), 0);
            assert_eq!(screen_of(&handle.fake).matches(&text).count(), 1);
            assert_eq!(offered(&mut part, &mut w, &passed), 0, "told once");
            handle.fake.lock().expect("lock").keep_working(&t1);
            let effects = w.apply(&push("ebb"));
            let Outcome::Done { events, .. } = carry(&mut part, &effects[0], &w) else {
                panic!("sent at once");
            };
            apply(&mut w, &events);
            still(&mut part, &mut w, now + 500);
        }
        let mut failed = passed.clone();
        if let Event::ChecksFinished { passed, .. } = &mut failed {
            *passed = false;
        }
        assert_eq!(offered(&mut part, &mut w, &push("last")), 1);
        w.apply(&failed);
        handle.fake.lock().expect("lock").unblock(&t1);
        let events = still(&mut part, &mut w, 3_000);
        assert!(
            !events.iter().any(|e| matches!(e, Event::Told { .. })) && part.waiting() == 0,
            "its author fixes it, so the reviewer is not told: {events:?}"
        );
    }

    #[test]
    fn a_running_reviewer_in_a_brief_variants_arm_hears_the_variant_in_the_next_round() {
        use temet_work_core::experiment::{
            Arm, Better, Budget, Experiment, Judge, Origin, State, Variant,
        };
        use temet_work_core::ids::ExperimentId;
        use temet_work_core::settings::{Scope, Value};
        const OWN: &str = "Check that the clock chimes thirteen.";
        const VARIANT: &str = "Count the chimes at midnight, and say how many.";
        let issue = IssueId::new("ankh", "1");
        let mut w = world();
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "ankh-morpork/clock".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::SettingSet {
            scope: Scope::Project(ProjectId::new("ankh")),
            role: Some(Role::Reviewer),
            key: "brief".into(),
            value: Value::Text(OWN.into()),
            by: "file".into(),
        });
        w.apply(&Event::ExperimentStarted {
            experiment: Box::new(Experiment {
                id: ExperimentId(1),
                project: ProjectId::new("ankh"),
                variant: Variant::Brief {
                    role: Role::Reviewer,
                    text: VARIANT.into(),
                },
                share: 50,
                judge: Judge {
                    score: "rounds".into(),
                    better: Better::Lower,
                },
                size: 5,
                budget: Budget::default(),
                origin: Origin::Person("Sam Vimes".into()),
                replay: Vec::new(),
                started_ms: 0,
                members: Vec::new(),
                spent_cents: 0,
                state: State::Running,
                result: None,
                decision: None,
                ended_ms: None,
            }),
        });
        w.apply(&Event::ExperimentAssigned {
            experiment: ExperimentId(1),
            issue: issue.clone(),
            arm: Arm::Variant,
        });
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        w.apply(&pull_ready("7"));
        let mut part = runners();
        let launch = w
            .launch(&GroupId::new("watch"), Role::Reviewer, &issue, None)
            .expect("launch");
        assert!(launch.brief.task.contains(VARIANT));
        let reviewer = launch.agent.clone();
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
            panic!("not started");
        };
        for e in &events {
            w.apply(e);
        }
        let next = Effect::StartReview {
            issue: issue.clone(),
            round: 2,
        };
        carry(&mut part, &next, &w);
        let screen = part.screen(&reviewer.0).expect("screen");
        let i = &w.issues[&issue];
        let text = w.continuation(&w.agents[&reviewer], i, Some(2), &[]).text();
        assert!(
            !text.contains(VARIANT),
            "the stage text was in the first brief"
        );
        assert!(screen.contains(&text), "{screen}");
        assert!(!screen.contains(OWN), "never the project's own: {screen}");
    }

    /// The author's ready on ankh#1, naming pull request `number`.
    fn pull_ready(number: &str) -> Event {
        Event::PullRequestReady {
            issue: IssueId::new("ankh", "1"),
            pull: Some(number.into()),
            pulls: Default::default(),
            replies: Vec::new(),
            tests: None,
        }
    }

    #[test]
    fn a_next_round_message_still_waiting_gives_way_to_a_later_one() {
        let next = Effect::StartReview {
            issue: IssueId::new("ankh", "1"),
            round: 1,
        };
        let mut w = world();
        let mut part = runners();
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Reviewer,
                &IssueId::new("ankh", "1"),
                None,
            )
            .expect("launch");
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec![fake::PROMPT_PROGRAM.into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
            panic!("not started");
        };
        for e in &events {
            w.apply(e);
        }
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        for number in ["7", "8"] {
            w.apply(&pull_ready(number));
            carry(&mut part, &next, &w);
        }
        let waiting: Vec<&str> = part.outbox.iter().map(|m| m.text.as_str()).collect();
        let i = &w.issues[&IssueId::new("ankh", "1")];
        assert_eq!(
            waiting,
            [
                w.continuation(w.running(&i.id, Role::Reviewer).unwrap(), i, Some(1), &[])
                    .text()
            ]
        );
        assert!(waiting[0].contains("pull request 8\n"), "{}", waiting[0]);
    }

    #[test]
    fn a_stopped_agent_ends_and_another_logs_terminals_are_ignored() {
        let mut w = world();
        w.apply(&Event::LogStarted { id: "b".into() });
        let mut part = runners();
        let agent = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        let mut other = world();
        other.apply(&Event::LogStarted { id: "a".into() });
        other.apply(&Event::AgentStarted {
            agent: agent.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new(LOCAL),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
        });
        assert_eq!(due_here(&mut part, &other, 0).events, vec![]);
        let stop = Effect::StopAgent {
            agent: agent.clone(),
        };
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Done {
                events: vec![Event::AgentChanged {
                    agent,
                    state: AgentState::Ended,
                    lost: false,
                }],
                effects: vec![]
            }
        );
    }

    /// The fake runner, shared with the test so it can stop terminals behind the
    /// part's back and hand it a full list.
    #[derive(Clone, Default)]
    struct Shared {
        fake: std::sync::Arc<std::sync::Mutex<FakeRunner>>,
        updates: Arc<Mutex<Vec<Update>>>,
        lists: Arc<std::sync::atomic::AtomicUsize>,
        list: std::sync::Arc<std::sync::Mutex<Option<Vec<Update>>>>,
        problem: std::sync::Arc<std::sync::Mutex<Option<String>>>,
        /// A terminal whose program is lost to a shell once the next call to
        /// `updates` has handed back its updates, so the loss lands after the
        /// poll's read.
        lose_after_read: std::sync::Arc<std::sync::Mutex<Option<TerminalId>>>,
        /// A terminal whose program is lost to a shell at the next stop, just
        /// before the fake answers it, as when the stop's call is the first to
        /// reach a herdr-core that restarted.
        lose_on_stop: std::sync::Arc<std::sync::Mutex<Option<TerminalId>>>,
        /// How many screens the part has read.
        reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Runner for Shared {
        fn id(&self) -> &'static str {
            "shared"
        }
        fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
            self.fake.lock().expect("fake").exec(machine, program)
        }
        fn is_default(&self) -> bool {
            true
        }
        fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
            self.fake.lock().expect("fake").start(start)
        }
        fn send(
            &self,
            t: &TerminalId,
            text: &str,
            only_if_idle: bool,
        ) -> Result<Delivery, RunnerError> {
            self.fake.lock().expect("fake").send(t, text, only_if_idle)
        }
        fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
            self.reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.fake.lock().expect("fake").screen(t)
        }
        fn stop(&self, t: &TerminalId) -> Result<(), RunnerError> {
            let mut fake = self.fake.lock().expect("fake");
            if let Some(lost) = self.lose_on_stop.lock().expect("lose").take() {
                fake.lose_to_shell(&lost);
            }
            fake.stop(t)
        }
        fn feed(&self) -> Arc<dyn Feed> {
            Arc::new(self.clone())
        }
    }

    impl Feed for Shared {
        fn updates(&self) -> Vec<Update> {
            let mut fake = self.fake.lock().expect("fake");
            let mut updates = fake.updates();
            updates.append(&mut self.updates.lock().expect("updates"));
            if let Some(t) = self.lose_after_read.lock().expect("lose").take() {
                fake.lose_to_shell(&t);
            }
            updates
        }
        fn listed(&self) -> Option<Vec<Update>> {
            self.lists
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.list.lock().expect("list").take()
        }
        fn latest(&self, t: &TerminalId) -> Option<Status> {
            self.fake.lock().expect("fake").latest(t)
        }
        fn problem(&self) -> Option<String> {
            self.problem.lock().expect("problem").clone()
        }
    }

    fn shared() -> (Runners, Shared) {
        let handle = Shared::default();
        let mut part = Runners::default().zone(jiff::tz::TimeZone::UTC);
        part.add(Box::new(handle.clone()));
        (part, handle)
    }

    fn apply(w: &mut World, events: &[Event]) {
        for e in events {
            w.apply(e);
        }
    }

    /// ankh#1 and ankh#2 of group watch in review round 1, each with its author
    /// in a folder of its own, and a reviewer started on each through `part`:
    /// reviewer-1 on ankh#1 in terminal t1, reviewer-2 on ankh#2 in t2.
    fn two_in_review(part: &mut Runners) -> World {
        two_reviewers(part, |_, _, _| {})
    }

    fn two_reviewers(
        part: &mut Runners,
        configure: impl Fn(&mut World, &str, &mut Launch),
    ) -> World {
        let mut w = world();
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new(LOCAL),
            path: "/srv/ankh/f2".into(),
            kind: Default::default(),
        });
        w.apply(&Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 2,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", "2"),
            title: "Ring the bell".into(),
            milestone: None,
            depends_on: vec![],
            order: 2,
            from_outside: false,
            closed: false,
        });
        for key in ["1", "2"] {
            w.apply(&Event::PlanWritten {
                issue: IssueId::new("ankh", key),
                plan: Default::default(),
            });
        }
        for key in ["1", "2"] {
            w.apply(&Event::PullRequestReady {
                issue: IssueId::new("ankh", key),
                pull: Some(format!("5{key}")),
                pulls: Default::default(),
                replies: Vec::new(),
                tests: None,
            });
            let mut launch = w
                .launch(
                    &GroupId::new("watch"),
                    Role::Reviewer,
                    &IssueId::new("ankh", key),
                    None,
                )
                .expect("launch");
            configure(&mut w, key, &mut launch);
            let run = Effect::Run {
                launch: Box::new(launch),
                before: None,
                resume: None,
                program: Program {
                    argv: vec!["cat".into()],
                    env: vec![],
                },
                runtime: "fake".into(),
            };
            let Outcome::Done { events, .. } = carry(part, &run, &w) else {
                panic!("not started");
            };
            apply(&mut w, &events);
        }
        w
    }

    #[test]
    fn an_assigned_reviewer_hears_its_brief_after_its_turn_ends_and_only_then_may_judge() {
        let (mut part, handle) = shared();
        let mut w = two_in_review(&mut part);
        let t1 = TerminalId("t1".into());
        let moved = AgentId::new("reviewer-1");
        handle.fake.lock().expect("lock").keep_working(&t1);
        let round = Effect::StartReview {
            issue: IssueId::new("ankh", "1"),
            round: 1,
        };
        carry(&mut part, &round, &w);
        step(&mut part, &mut w, 0);
        assert!(matches!(w.agents[&moved].state, AgentState::Working { .. }));

        let assigned = w.apply(&Event::Assigned {
            issue: IssueId::new("ankh", "2"),
            agent: moved.clone(),
            from: IssueId::new("ankh", "1"),
        });
        let brief = Effect::Brief {
            agent: moved.clone(),
            issue: IssueId::new("ankh", "2"),
        };
        assert!(assigned.contains(&brief), "{assigned:?}");
        assert_eq!(
            carry(&mut part, &brief, &w),
            Outcome::Done {
                events: vec![],
                effects: vec![]
            },
            "it waits for the turn to end"
        );
        assert_eq!(part.waiting(), 1);
        let next = Effect::StartReview {
            issue: IssueId::new("ankh", "2"),
            round: 1,
        };
        carry(&mut part, &next, &w);
        assert_eq!(part.waiting(), 1, "one brief waits, no next-round message");
        let approve = temet_work_core::Command::Review {
            issue: IssueId::new("ankh", "2"),
            verdict: temet_work_core::Verdict::Approve,
            failed: Vec::new(),
            open: Vec::new(),
        };
        assert!(w.events(Some(&moved), &approve).is_err(), "no brief yet");

        handle.fake.lock().expect("lock").unblock(&t1);
        let events = step(&mut part, &mut w, 1_000);
        assert!(
            events.contains(&Event::Briefed {
                agent: moved.clone(),
                issue: IssueId::new("ankh", "2"),
            }),
            "{events:?}"
        );
        assert_eq!(part.waiting(), 0);
        let screen = screen_of(&handle.fake);
        let text = w.moved_brief(&moved).expect("a brief");
        assert!(screen.ends_with(&text), "{screen}");
        assert!(text.starts_with("temet-work: A person moved you from ankh#1 to ankh#2"));
        let taken = w.events(Some(&moved), &approve);
        assert!(taken.is_ok(), "taken after it: {taken:?}");
        assert!(!w.missing().start.contains(&brief));
    }

    #[test]
    fn a_message_about_an_issue_an_assigned_or_unassigned_agent_left_is_dropped() {
        let (mut part, handle) = shared();
        let mut w = two_in_review(&mut part);
        let t2 = TerminalId("t2".into());
        handle.fake.lock().expect("lock").keep_working(&t2);
        let round = Effect::StartReview {
            issue: IssueId::new("ankh", "2"),
            round: 1,
        };
        let i = &w.issues[&IssueId::new("ankh", "2")];
        let text = w
            .continuation(w.running(&i.id, Role::Reviewer).unwrap(), i, Some(1), &[])
            .text();
        carry(&mut part, &round, &w);
        carry(&mut part, &round, &w);
        assert_eq!(
            part.waiting(),
            1,
            "a second next-round message waits for reviewer-2"
        );
        w.apply(&Event::Assigned {
            issue: IssueId::new("ankh", "2"),
            agent: AgentId::new("reviewer-1"),
            from: IssueId::new("ankh", "1"),
        });
        assert!(w.agents[&AgentId::new("reviewer-2")].unassigned);
        handle.fake.lock().expect("lock").unblock(&t2);
        let events = step(&mut part, &mut w, 1_000);
        assert!(
            !events.iter().any(|e| matches!(e, Event::Told { .. })),
            "{events:?}"
        );
        assert_eq!(part.waiting(), 0, "dropped, not sent");
        let screen = handle
            .fake
            .lock()
            .expect("fake")
            .screen(&t2)
            .expect("screen");
        assert_eq!(screen.matches(&text).count(), 1, "the first only: {screen}");
    }

    #[test]
    fn terminal_address_follows_runner_feed() {
        use temet_work_core::follow::Snapshot;
        let mut w = world();
        let agent = run(&mut runners(), &mut w, &["cat"]);
        w.apply(&Event::AgentByPerson {
            agent: agent.clone(),
        });
        let (part, handle) = shared();
        let calls = handle.fake.lock().unwrap().calls();
        let mut host = temet_work_core::Host::new(w, vec![Box::new(part)]);
        let mut mirror = Snapshot::of(&host.view(), 0);
        assert!(mirror.view().agents[0].terminal.is_none());
        for (i, expected) in [Some("t9"), Some("t10"), None].into_iter().enumerate() {
            handle.updates.lock().unwrap().push(Update {
                terminal: TerminalId(expected.unwrap_or("t10").into()),
                labels: [("agent".into(), agent.0.clone())].into(),
                status: if expected.is_some() {
                    Status::Between
                } else {
                    Status::Gone
                },
                doing: None,
                turns: None,
            });
            host.advance(i as u64).unwrap();
            let count = || {
                (
                    handle.lists.load(std::sync::atomic::Ordering::Relaxed),
                    screens_read(&handle),
                    calls.lock().unwrap().len(),
                )
            };
            let before = count();
            let view = host.view();
            assert_eq!(view.agents[0].terminal.as_deref(), expected);
            let snapshot = Snapshot::for_followers(&view, host.world(), i as u64 + 1);
            mirror.apply(&mirror.diff(&snapshot));
            assert_eq!(mirror.view().agents[0].terminal.as_deref(), expected);
            assert_eq!(count(), before);
            assert_eq!(before.0, i + 1);
        }
    }

    #[test]
    fn after_a_restart_an_agent_missing_from_the_first_list_has_ended_and_one_on_it_stays() {
        let mut w = world();
        let gone = run(&mut runners(), &mut w, &["cat"]);
        let (mut part, handle) = shared();
        *handle.list.lock().expect("list") = Some(vec![]);
        let fresh = run(&mut part, &mut w, &["cat"]);
        assert_eq!(
            due_here(&mut part, &w, 0).events,
            vec![Event::AgentChanged {
                agent: gone,
                state: AgentState::Ended,
                lost: false,
            }],
            "{fresh} started after the list was taken"
        );

        let mut w = world();
        let live = run(&mut runners(), &mut w, &["cat"]);
        let (mut part, handle) = shared();
        let mut labels = BTreeMap::new();
        labels.insert("agent".to_string(), live.0.clone());
        *handle.list.lock().expect("list") = Some(vec![Update {
            terminal: TerminalId("t9".into()),
            labels,
            status: Status::Between,
            doing: None,
            turns: None,
        }]);
        assert_eq!(
            due_here(&mut part, &w, 0).events,
            vec![],
            "{live} is on the list"
        );
    }

    #[test]
    fn sending_or_continuing_to_a_terminal_that_is_gone_ends_its_agent() {
        let mut w = world();
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["cat"]);
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let terminal = TerminalId("t1".into());
        handle
            .fake
            .lock()
            .expect("fake")
            .stop(&terminal)
            .expect("stop");
        handle.fake.lock().expect("fake").updates();
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test".into()],
        };
        let Outcome::Done { events, .. } = carry(&mut part, &fix, &w) else {
            panic!("not done");
        };
        assert_eq!(
            events,
            vec![Event::AgentChanged {
                agent: author,
                state: AgentState::Ended,
                lost: false,
            }],
            "sent a fix"
        );

        let t1 = TerminalId("t1".into());
        for answer in [RunnerError::Gone, RunnerError::Unknown(t1.clone())] {
            let mut w = world();
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            let (mut part, handle) = shared();
            let author = run(&mut part, &mut w, &["claude"]);
            handle.fake.lock().expect("fake").end_in_error(&t1, LIMIT);
            step(&mut part, &mut w, nov27(16, 50));
            assert!(continue_due(&w.agents[&author], &BTreeMap::new()).is_some());
            handle.fake.lock().expect("fake").fail_sends(answer.clone());
            assert_eq!(
                step(&mut part, &mut w, nov27(17, 5)),
                vec![Event::AgentChanged {
                    agent: author.clone(),
                    state: AgentState::Ended,
                    lost: false,
                }],
                "{answer:?}"
            );
            assert!(w.agents[&author].ended_waited_on, "{answer:?} counts");
        }
    }

    #[test]
    fn a_quick_turn_ends_on_idle() {
        let mut w = world();
        let mut part = runners();
        let author = run(&mut part, &mut w, &["cat"]);
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test".into()],
        };
        carry(&mut part, &fix, &w);
        let states: Vec<AgentState> = due_here(&mut part, &w, 0)
            .events
            .into_iter()
            .filter_map(|e| match e {
                Event::AgentChanged { agent, state, .. } if agent == author => Some(state),
                _ => None,
            })
            .collect();
        assert_eq!(states.last(), Some(&AgentState::Idle), "{states:?}");
    }

    /// The states `due` at `now` reports for `agent`, applied to `w` at `now`.
    fn states_at(part: &mut Runners, w: &mut World, agent: &AgentId, now: u64) -> Vec<AgentState> {
        let events = due_here(part, w, now).events;
        for e in &events {
            w.apply_at(now, e);
        }
        events
            .into_iter()
            .filter_map(|e| match e {
                Event::AgentChanged {
                    agent: a, state, ..
                } if &a == agent => Some(state),
                _ => None,
            })
            .collect()
    }

    fn working_now() -> AgentState {
        AgentState::Working {
            doing: String::new(),
        }
    }

    #[test]
    fn an_agent_seen_working_whose_runner_cannot_tell_is_unknown_and_an_idle_one_stays_idle() {
        for (seen_working, then) in [(true, AgentState::Unknown), (false, AgentState::Idle)] {
            let mut w = world();
            let (mut part, handle) = shared();
            let author = run(&mut part, &mut w, &["cat"]);
            let t1 = TerminalId("t1".into());
            states_at(&mut part, &mut w, &author, 0);
            if seen_working {
                handle.fake.lock().expect("fake").work(&t1);
                assert_eq!(
                    states_at(&mut part, &mut w, &author, 1),
                    vec![working_now()]
                );
            }
            handle.fake.lock().expect("fake").no_status(&t1);
            let reported = states_at(&mut part, &mut w, &author, 2);
            if seen_working {
                assert_eq!(reported, vec![AgentState::Unknown]);
            } else {
                assert_eq!(reported, vec![], "an idle agent stays idle");
            }
            assert_eq!(
                w.agents[&author].state, then,
                "seen working: {seen_working}"
            );
        }
    }

    #[test]
    fn a_fix_waits_while_its_author_is_unknown_and_reaches_it_once_its_runner_reads_it_idle() {
        let issue = IssueId::new("ankh", "1");
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        w.issues.get_mut(&issue).expect("there").told = false;
        let t1 = TerminalId("t1".into());
        handle.fake.lock().expect("fake").work(&t1);
        states_at(&mut part, &mut w, &author, 0);
        handle.fake.lock().expect("fake").no_status(&t1);
        states_at(&mut part, &mut w, &author, 1_000);
        assert_eq!(w.agents[&author].state, AgentState::Unknown);
        let fix = Effect::RequestFix {
            issue: issue.clone(),
            points: vec!["no test for a stopped clock".into()],
        };
        assert_eq!(carry(&mut part, &fix, &w), Outcome::done());
        for minute in [1, 2, 5] {
            let polled = step(&mut part, &mut w, minute * 60_000);
            assert!(
                !polled.iter().any(|e| matches!(e, Event::Told { .. })),
                "at {minute} min: {polled:?}"
            );
        }
        assert!(!screen_of(&handle.fake).contains("stopped clock"));
        assert_eq!(part.waiting(), 1);
        handle.fake.lock().expect("fake").unblock(&t1);
        let polled = step(&mut part, &mut w, 6 * 60_000);
        assert!(
            polled
                .iter()
                .any(|e| matches!(e, Event::Told { issue: i, .. } if *i == issue)),
            "{polled:?}"
        );
        assert!(screen_of(&handle.fake).contains("- no test for a stopped clock"));
        assert_eq!(part.waiting(), 0);
    }

    #[test]
    fn a_working_agent_whose_runner_reports_unknown_after_a_restart_shows_unknown() {
        let mut w = world();
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["cat"]);
        let t1 = TerminalId("t1".into());
        handle.fake.lock().expect("fake").work(&t1);
        assert_eq!(
            states_at(&mut part, &mut w, &author, 0),
            vec![working_now()]
        );
        let mut restarted = Runners::default();
        restarted.add(Box::new(handle.clone()));
        let mut labels = BTreeMap::new();
        labels.insert("agent".to_string(), author.0.clone());
        let listed = Update {
            terminal: t1.clone(),
            labels,
            status: Status::Unknown,
            doing: None,
            turns: None,
        };
        *handle.list.lock().expect("list") = Some(vec![listed]);
        handle.fake.lock().expect("fake").no_status(&t1);
        assert_eq!(
            states_at(&mut restarted, &mut w, &author, 1),
            vec![AgentState::Unknown]
        );
    }

    #[test]
    fn an_agent_unknown_for_three_reminder_periods_is_a_problem_and_is_not_stopped() {
        let mut w = world();
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.stage = temet_work_core::model::Stage::Working;
        }
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["cat"]);
        let t1 = TerminalId("t1".into());
        let set = |f: &dyn Fn(&mut FakeRunner)| f(&mut handle.fake.lock().expect("fake"));
        let unreadable = |part: &Runners| {
            part.problem()
                .is_some_and(|p| p.contains("a state its runner cannot tell"))
        };
        set(&|f| f.work(&t1));
        states_at(&mut part, &mut w, &author, 0);
        set(&|f| f.no_status(&t1));
        assert_eq!(
            states_at(&mut part, &mut w, &author, 1_000),
            vec![AgentState::Unknown]
        );
        let limit = 1_000 + 3 * 600_000;
        assert_eq!(states_at(&mut part, &mut w, &author, limit - 1), vec![]);
        assert!(!unreadable(&part), "{:?}", part.problem());
        assert_eq!(states_at(&mut part, &mut w, &author, limit), vec![]);
        assert!(unreadable(&part), "{:?}", part.problem());
        assert_eq!(w.agents[&author].state, AgentState::Unknown);
        set(&|f| f.work(&t1));
        assert_eq!(
            states_at(&mut part, &mut w, &author, limit + 1),
            vec![working_now()]
        );
        assert!(!unreadable(&part), "{:?}", part.problem());
        set(&|f| f.no_status(&t1));
        assert_eq!(
            states_at(&mut part, &mut w, &author, limit + 2),
            vec![AgentState::Unknown]
        );
        assert_eq!(states_at(&mut part, &mut w, &author, limit + 3), vec![]);
        assert!(!unreadable(&part), "{:?}", part.problem());
        assert_eq!(
            states_at(&mut part, &mut w, &author, limit + 2 + 3 * 600_000),
            vec![]
        );
        assert!(unreadable(&part), "{:?}", part.problem());
    }

    #[test]
    fn an_idle_agent_its_issue_waits_on_is_reminded_twice_then_stopped() {
        let mut w = world();
        let mut part = runners();
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.stage = temet_work_core::model::Stage::Working;
        }
        let author = run(&mut part, &mut w, &["cat"]);
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let at = |n: u64| n * 600_000;
        move_on(&mut w, at(1));
        let polled = due_here(&mut part, &w, at(1)).events;
        apply(&mut w, &polled);
        let screen = part.screen(&author.0).expect("screen");
        assert!(
            screen.contains("ankh#1 is still waiting on you"),
            "{screen}"
        );
        move_on(&mut w, at(2));
        let polled = due_here(&mut part, &w, at(2)).events;
        apply(&mut w, &polled);
        let ended = due_here(&mut part, &w, at(3)).events;
        assert!(ended.contains(&Event::AgentChanged {
            agent: author,
            state: AgentState::Ended,
            lost: false,
        }));
    }

    /// An agent another daemon started, on an issue that daemon holds, is
    /// that daemon's to remind and stop, though this one sees it waiting.
    #[test]
    fn an_idle_agent_of_another_daemons_issue_is_neither_reminded_nor_stopped() {
        let mut w = world();
        let mut part = runners();
        let issue = IssueId::new("ankh", "1");
        if let Some(i) = w.issues.get_mut(&issue) {
            i.stage = temet_work_core::model::Stage::Working;
        }
        let author = run(&mut part, &mut w, &["cat"]);
        w.claims = Some(temet_work_core::Claims {
            daemon: "lancre".into(),
            global: true,
            others: [(temet_work_core::Stream::Issue(issue), "ankh".into())].into(),
            ..Default::default()
        });
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        for n in 1..=3 {
            let polled = due_here(&mut part, &w, n * 600_000).events;
            assert!(
                !polled.iter().any(|e| matches!(
                    e,
                    Event::AgentChanged {
                        state: AgentState::Ended,
                        ..
                    }
                )),
                "{polled:?}"
            );
            apply(&mut w, &polled);
        }
        let screen = part.screen(&author.0).expect("screen");
        assert!(!screen.contains("still waiting on you"), "{screen}");
    }

    #[test]
    fn an_idle_investigator_is_reminded_then_stopped() {
        let mut w = world();
        let watch = GroupId::new("watch");
        for e in [
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::GroupCreated {
                group: watch.clone(),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: vec![],
                milestones: vec![],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            Event::SettingSet {
                scope: temet_work_core::settings::Scope::Project(ProjectId::new("ankh")),
                role: Some(Role::Investigator),
                key: "reminders".into(),
                value: temet_work_core::settings::Value::Number(1),
                by: "person".into(),
            },
            Event::SettingSet {
                scope: temet_work_core::settings::Scope::Project(ProjectId::new("ankh")),
                role: None,
                key: "remind_after".into(),
                value: temet_work_core::settings::Value::Number(1),
                by: "person".into(),
            },
            Event::InvestigationStarted {
                group: watch.clone(),
                agent: AgentId::new("investigator-1"),
                at_ms: 0,
            },
        ] {
            w.apply(&e);
        }
        let mut part = runners();
        let launch = w.launch_investigator(&watch).expect("launch");
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
            panic!("not started");
        };
        let [
            Event::AgentStarted {
                agent, issue: None, ..
            },
            Event::LaunchPending { .. },
            Event::LaunchSettled { .. },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        let agent = agent.clone();
        apply(&mut w, &events);
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let minute = 60_000;
        let polled = due_here(&mut part, &w, minute).events;
        apply(&mut w, &polled);
        let screen = part.screen(&agent.0).expect("screen");
        assert!(
            screen.contains(
                "The investigation for watch is still running. If you have filed every issue you \
                 found, run: temet-work investigated watch."
            ),
            "{screen}"
        );
        assert!(!polled.iter().any(|e| matches!(e, Event::Told { .. })));
        let ended = due_here(&mut part, &w, 2 * minute).events;
        assert!(
            ended.ends_with(&[Event::AgentChanged {
                agent: agent.clone(),
                state: AgentState::Ended,
                lost: false,
            }]),
            "stopped a minute after its one reminder: {ended:?}"
        );
        apply(&mut w, &ended);
        assert_eq!(
            w.investigation_events(2 * minute, false),
            [Event::InvestigationEnded {
                group: watch,
                at_ms: 2 * minute,
                filed: 0,
            }],
            "so it cannot hold its group for ever"
        );
    }

    fn plan_review(w: &mut World, id: &IssueId) {
        use temet_work_core::model::{FlowState, ReviewState, Stage};
        let item = w.issues.get_mut(id).unwrap();
        item.stage = Stage::InReview { round: 1 };
        item.round = 1;
        item.flow = Some(FlowState {
            stage: "plan-review".into(),
            generation: 2,
            review: Some(ReviewState {
                stage: "plan-review".into(),
                generation: 2,
                round: 1,
                pre_worktree: true,
                seats: vec!["plan-architect".into(), "plan-specialist".into()],
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    #[test]
    fn stage_model_reaches_the_runner_once_per_seat_each_round() {
        let mut w = world();
        let fake = FakeRunner::default();
        let starts = fake.starts();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let id = IssueId::new("ankh", "1");
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        let flow = "[[stage]]\nname='plan-review'\nreviewers=['plan-architect','plan-specialist']\n\
            model='opus'\nreviewer_models={plan-specialist='sonnet'}\nrounds=2";
        w.apply(&Event::ProjectFileRead {
            project: ProjectId::new("ankh"),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(temet_work_core::flow::FILE.into(), flow.into())].into(),
        });
        for round in [1, 2] {
            plan_review(&mut w, &id);
            let item = w.issues.get_mut(&id).unwrap();
            item.stage = temet_work_core::model::Stage::InReview { round };
            item.round = round;
            item.flow.as_mut().unwrap().review.as_mut().unwrap().round = round;
            let mut agents = Vec::new();
            for (name, expected) in [("plan-architect", "opus"), ("plan-specialist", "sonnet")] {
                let events = run_as(&mut part, &mut w, Role::Reviewer, &["cat"]);
                let recorded: Vec<_> = events
                    .iter()
                    .filter_map(|e| match e {
                        Event::AgentStarted { agent, model, .. } => {
                            Some((agent.clone(), model.as_deref()))
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(recorded.len(), 1);
                let (agent, model) = &recorded[0];
                assert_eq!(w.agents[agent].seat.as_deref(), Some(name));
                assert_eq!(*model, Some(expected));
                agents.push(agent.clone());
            }
            let polled = due_here(&mut part, &w, u64::from(round)).events;
            apply(&mut w, &polled);
            assert_eq!(starts.lock().unwrap().len(), usize::from(round) * 2);
            for agent in agents {
                w.apply(&Event::AgentChanged {
                    agent,
                    state: AgentState::Ended,
                    lost: false,
                });
            }
        }
    }

    #[test]
    fn an_idle_reviewer_that_approved_is_neither_reminded_nor_stopped() {
        let mut w = world();
        let mut part = runners();
        let id = IssueId::new("ankh", "1");
        w.issues.get_mut(&id).expect("there").stage =
            temet_work_core::model::Stage::InReview { round: 1 };
        let launch = w
            .launch(&GroupId::new("watch"), Role::Reviewer, &id, None)
            .expect("launch");
        let reviewer = launch.agent.clone();
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
            panic!("not started");
        };
        apply(&mut w, &events);
        w.issues.get_mut(&id).expect("there").review_ok = true;
        for n in 0..=4 {
            let polled = due_here(&mut part, &w, n * 600_000).events;
            let ended = Event::AgentChanged {
                agent: reviewer.clone(),
                state: AgentState::Ended,
                lost: false,
            };
            assert!(!polled.contains(&ended), "stopped at {n}0 minutes");
            apply(&mut w, &polled);
            let screen = part.screen(&reviewer.0).expect("screen");
            assert!(!screen.contains("is still waiting on you"), "{screen}");
        }

        let mut sw = world();
        let mut spart = runners();
        plan_review(&mut sw, &id);
        let mut reviewer = || {
            run_as(&mut spart, &mut sw, Role::Reviewer, &["cat"])
                .into_iter()
                .find_map(|e| match e {
                    Event::AgentStarted { agent, .. } => Some(agent),
                    _ => None,
                })
                .unwrap()
        };
        let seat1 = reviewer();
        let seat2 = reviewer();
        for e in sw
            .events(
                Some(&seat1),
                &temet_work_core::Command::Review {
                    issue: id.clone(),
                    verdict: temet_work_core::event::Verdict::Approve,
                    failed: Vec::new(),
                    open: Vec::new(),
                },
            )
            .expect("seat 1 approves")
        {
            sw.apply(&e);
        }

        sw.claims = Some(temet_work_core::Claims {
            daemon: "lancre".into(),
            global: true,
            others: [(temet_work_core::Stream::Issue(id.clone()), "ankh".into())].into(),
            ..Default::default()
        });
        let held_by_other = due_here(&mut spart, &sw, 0).events;
        apply(&mut sw, &held_by_other);
        let held_10m = due_here(&mut spart, &sw, 600_000).events;
        assert!(held_10m.is_empty(), "non-holder does not remind or stop");

        sw.claims = Some(temet_work_core::Claims {
            daemon: "ankh".into(),
            global: true,
            issues: [id.clone()].into(),
            ..Default::default()
        });
        let baseline = due_here(&mut spart, &sw, 600_000).events;
        apply(&mut sw, &baseline);
        let at_10m = due_here(&mut spart, &sw, 1_200_000).events;
        apply(&mut sw, &at_10m);
        let progress = temet_work_core::Command::Note {
            id: "01950000-0000-7000-8000-000000000701".into(),
            issue: id.clone(),
            kind: "finding".into(),
            text: "The dusk check uses the Watch clock.".into(),
            replaces: None,
            step: None,
        };
        let events = sw.events(Some(&seat2), &progress).unwrap();
        assert_eq!(events.len(), 1);
        apply(&mut sw, &events);
        assert!(sw.events(Some(&seat2), &progress).unwrap().is_empty());
        assert_eq!(
            spart
                .screen(&seat2.0)
                .unwrap()
                .matches("is still waiting on you")
                .count(),
            1
        );
        let at_20m = due_here(&mut spart, &sw, 1_800_000).events;
        apply(&mut sw, &at_20m);
        let s1_screen = spart.screen(&seat1.0).expect("seat 1 screen");
        assert!(
            !s1_screen.contains("is still waiting on you"),
            "approved seat 1 must not be reminded: {s1_screen}"
        );
        let s2_screen = spart.screen(&seat2.0).expect("seat 2 screen");
        assert_eq!(
            s2_screen.matches("is still waiting on you").count(),
            2,
            "undecided seat 2 gets reminders at 10m and 20m: {s2_screen}"
        );
        let at_30m = due_here(&mut spart, &sw, 2_400_000).events;
        assert!(
            at_30m.contains(&Event::AgentChanged {
                agent: seat2.clone(),
                state: AgentState::Ended,
                lost: false,
            }),
            "undecided seat 2 stops at 30m: {at_30m:?}"
        );
        assert!(
            !at_30m.contains(&Event::AgentChanged {
                agent: seat1.clone(),
                state: AgentState::Ended,
                lost: false,
            }),
            "approved seat 1 is not stopped: {at_30m:?}"
        );
    }

    #[test]
    fn parallel_reviews_deliver_once_and_stop_invalidated_seats() {
        use temet_work_core::{Command, Verdict};
        let id = IssueId::new("ankh", "1");
        for passed in [true, false] {
            let mut w = world();
            let mut part = runners();
            w.apply(&Event::ProjectAdded {
                project: id.project.clone(),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            });
            let file = "[[stage]]\nname='implement'\ncheckout='worktree'\n\
                [[stage]]\nname='security'\nreviewers=['vimes']\nreviewer_models={vimes='brass'}\nbrief='Test the lock.'\nrounds=2\n\
                [[stage]]\nname='review'\nreviewers=[{agent='vimes',model='copper'}]\nbrief='Test the lamp.'\nafter='implement'\n\
                [[stage]]\nname='merge'\nmerge=true\nafter=['security','review']";
            w.apply(&Event::ProjectFileRead {
                project: id.project.clone(),
                commit: "c0".into(),
                text: None,
                briefs: [(temet_work_core::flow::FILE.into(), file.into())].into(),
            });
            w.issues.get_mut(&id).unwrap().stage = temet_work_core::model::Stage::Working;
            w.apply(&Event::StageEntered {
                issue: id.clone(),
                stage: "implement".into(),
                source_note: None,
            });
            w.apply(&pull_ready("7"));
            w.issues.get_mut(&id).unwrap().checks_ok = Some(false);
            for (stage, expected) in [("security", "brass"), ("review", "copper")] {
                let events = run_as(&mut part, &mut w, Role::Reviewer, &["cat"]);
                assert!(
                    events.iter().any(|e| matches!(e,
                        Event::AgentStarted { agent, model, .. }
                            if model.as_deref() == Some(expected)
                                && w.agents[agent].stage.as_deref() == Some(stage)
                                && w.agents[agent].seat.as_deref() == Some("vimes")
                    )),
                    "{stage}: {events:?}"
                );
            }
            w.issues.get_mut(&id).unwrap().checks_ok = None;
            let next = Effect::StartReview {
                issue: id.clone(),
                round: 1,
            };
            let mut agents = Vec::new();
            for stage in ["security", "review"] {
                let agent = w
                    .running_for(&id, Role::Reviewer, Some(stage), Some("vimes"))
                    .unwrap()
                    .id
                    .clone();
                let Outcome::Done { events, .. } = carry(&mut part, &next, &w) else {
                    panic!("delivery")
                };
                assert!(
                    matches!(&events[..], [Event::StageTold { stage: name, .. }] if name == stage),
                    "{events:?}"
                );
                apply(&mut w, &events);
                assert_eq!(
                    part.screen(&agent.0)
                        .unwrap()
                        .matches("this is review round 1")
                        .count(),
                    1,
                    "{stage}"
                );
                agents.push(agent);
            }
            assert_eq!(carry(&mut part, &next, &w), Outcome::done());
            let verdict = |approve| Command::Review {
                issue: id.clone(),
                verdict: if approve {
                    Verdict::Approve
                } else {
                    Verdict::Block {
                        points: vec!["Oil the lock.".into()],
                    }
                },
                failed: vec![],
                open: vec![],
            };
            if passed {
                let events = w.events(Some(&agents[1]), &verdict(true)).unwrap();
                apply(&mut w, &events);
                for at in [0, 600_000] {
                    let events = due_here(&mut part, &w, at).events;
                    apply(&mut w, &events);
                }
                for (n, agent) in agents.iter().enumerate() {
                    assert_eq!(
                        part.screen(&agent.0)
                            .unwrap()
                            .matches("is still waiting on you")
                            .count(),
                        usize::from(n == 0)
                    );
                }
            } else {
                let effects: Vec<_> = w
                    .events(Some(&agents[0]), &verdict(false))
                    .unwrap()
                    .iter()
                    .flat_map(|e| w.apply(e))
                    .collect();
                for agent in agents {
                    let stop = Effect::StopAgent {
                        agent: agent.clone(),
                    };
                    assert_eq!(effects.iter().filter(|e| **e == stop).count(), 1);
                    let Outcome::Later { work, .. } = part.carry_out(&stop, &w, 0) else {
                        panic!("stop")
                    };
                    assert_eq!(part.carry_out(&stop, &w, 0), Outcome::done());
                    let Outcome::Done { events, .. } = part.settled(work.wait(), &w, 0) else {
                        panic!("stopped")
                    };
                    assert!(
                        matches!(&events[..], [Event::AgentChanged { agent: a, state: AgentState::Ended, .. }] if a == &agent)
                    );
                    apply(&mut w, &events);
                }
            }
        }
    }

    #[test]
    fn a_fix_with_no_author_running_is_left_to_the_next_authors_brief() {
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec![],
        };
        let mut part = runners();
        assert_eq!(carry(&mut part, &fix, &world()), Outcome::done());
        assert_eq!(part.waiting(), 0);

        let mut w = world();
        let id = IssueId::new("ankh", "1");
        w.issues.get_mut(&id).expect("issue").stage = temet_work_core::model::Stage::Refining;
        w.issues.get_mut(&id).expect("issue").fix = vec!["add the missing dusk check".into()];
        let launch = w
            .launch(&GroupId::new("watch"), Role::Refiner, &id, None)
            .expect("refiner launch");
        let refiner = launch.agent.clone();
        let Outcome::Done { events, .. } = carry(
            &mut part,
            &Effect::Run {
                launch: Box::new(launch),
                before: None,
                resume: None,
                program: Program {
                    argv: vec!["cat".into()],
                    env: vec![],
                },
                runtime: "fake".into(),
            },
            &w,
        ) else {
            panic!("refiner not started");
        };
        apply(&mut w, &events);
        let delivered = carry(
            &mut part,
            &Effect::RequestFix {
                issue: id.clone(),
                points: vec!["add the missing dusk check".into()],
            },
            &w,
        );
        assert!(
            matches!(&delivered, Outcome::Done { events, .. } if !events.is_empty()),
            "fix delivered to running refiner: {delivered:?}"
        );
        let screen = part.screen(&refiner.0).expect("refiner screen");
        assert!(screen.contains("add the missing dusk check"), "{screen}");
    }

    fn two() -> Runners {
        let mut part = Runners::default();
        part.add(Box::new(FakeRunner::named("first")));
        part.add(Box::new(FakeRunner::named("second")));
        part
    }

    /// Which runner holds the agent, by its id.
    fn held_by(part: &Runners, agent: &AgentId) -> &'static str {
        part.adapters[part.terminals[&agent.0].0].id
    }

    /// The setting `runner` set to `name` for every agent, from the file.
    fn global_runner(w: &mut World, name: &str) {
        w.apply(&Event::SettingSet {
            scope: temet_work_core::settings::Scope::Global,
            role: None,
            key: "runner".into(),
            value: temet_work_core::settings::Value::Text(name.into()),
            by: "file".into(),
        });
    }

    #[test]
    fn two_adapters_kept_in_order_the_default_runs_until_a_setting_names_the_other_which_must_exist()
     {
        let part = two();
        assert_eq!(part.ids(), ["first", "second"]);
        assert_eq!(part.id(), "runner");

        let mut w = world();
        let mut part = two();
        let first = run(&mut part, &mut w, &["cat"]);
        assert_eq!(held_by(&part, &first), "first");
        w.apply(&Event::SettingSet {
            scope: temet_work_core::settings::Scope::Task(IssueId::new("ankh", "1")),
            role: Some(Role::Author),
            key: "runner".into(),
            value: temet_work_core::settings::Value::Text("second".into()),
            by: "person".into(),
        });
        let second = run(&mut part, &mut w, &["cat"]);
        assert_eq!(held_by(&part, &second), "second");
        assert!(part.screen(&second.0).is_ok());
        assert!(part.screen(&first.0).is_ok());

        let mut w = world();
        let mut part = two();
        let first = run(&mut part, &mut w, &["cat"]);
        global_runner(&mut w, "second");
        let second = run(&mut part, &mut w, &["cat"]);
        assert_eq!(
            due_here(&mut part, &w, 0).events,
            vec![],
            "each judges only the agents it holds"
        );
        assert_eq!(w.agents[&first].state, AgentState::Idle);
        assert_eq!(w.agents[&second].state, AgentState::Idle);

        let mut w = world();
        let mut part = two();
        global_runner(&mut w, "nonesuch");
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f1")),
            )
            .expect("launch");
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        assert!(matches!(
            carry(&mut part, &run, &w),
            Outcome::Failed(e) if e.contains("nonesuch") && e.contains("first, second")
        ));
    }

    /// After a restart the part holds no terminal: an agent on the second
    /// runner, as its settings name, is judged by that runner's list only. The
    /// first runner's list, which cannot hold its terminal, ends nothing.
    #[test]
    fn after_a_restart_each_agent_is_judged_only_by_the_list_of_the_runner_its_settings_name() {
        let mut w = world();
        let (first, second) = (Lists::named("first"), Lists::named("second"));
        let both = || {
            let mut part = Runners::default();
            part.add(Box::new(first.clone()));
            part.add(Box::new(second.clone()));
            part
        };
        global_runner(&mut w, "second");
        let mut before = both();
        let agent = run(&mut before, &mut w, &["cat"]);
        step(&mut before, &mut w, 0);
        drop(before);
        let mut part = both();
        first.list(vec![]);
        let polled = step(&mut part, &mut w, 60_000);
        assert!(
            !ended(&polled, &agent),
            "the first runner's list: {polled:?}"
        );
        second.list(vec![agent.0.as_str()]);
        let polled = step(&mut part, &mut w, 61_000);
        assert!(
            !ended(&polled, &agent),
            "its own runner lists it: {polled:?}"
        );
        let mut part = both();
        second.list(vec![]);
        let polled = step(&mut part, &mut w, 62_000);
        assert!(ended(&polled, &agent), "{polled:?}");
    }

    #[test]
    fn another_runners_list_cannot_end_a_sent_quota_probe_after_restart() {
        use temet_work_core::model::AgentAccount;
        use temet_work_core::{Claims, Host};

        let mut first = Lists::named("first");
        let mut second = Lists::named("second");
        let mut part = Runners::default();
        part.add(Box::new(first.clone()));
        part.add(Box::new(second.clone()));
        let mut w = two_reviewers(&mut part, |w, key, launch| {
            w.daemon_host = Some("watch.invalid".into());
            let (runner, machine) = match key {
                "1" => ("first", "ankh.invalid"),
                _ => ("second", "lancre.invalid"),
            };
            global_runner(w, runner);
            launch.machine = MachineId::new(machine);
            launch.account = Some(AgentAccount {
                name: "night".into(),
                folder: "/home/vimes/night".into(),
            });
        });
        for key in ["1", "2"] {
            w.apply(&Event::Told {
                issue: IssueId::new("ankh", key),
                upto: 0,
            });
        }
        let a = TerminalId("ankh.invalid/t1".into());
        let b = TerminalId("lancre.invalid/t1".into());
        first.fake.end_in_error(&a, LIMIT);
        second.fake.end_in_error(&b, LIMIT);
        first.fake.keep_working(&a);
        still(&mut part, &mut w, nov27(16, 40));
        still(&mut part, &mut w, nov27(16, 55));
        assert_eq!(first.fake.typed().lock().unwrap().len(), 1);
        assert!(second.fake.typed().lock().unwrap().is_empty());
        still(&mut part, &mut w, nov27(16, 55) + 2_000);
        assert!(matches!(
            w.agents[&AgentId::new("reviewer-1")].state,
            AgentState::Working { .. }
        ));
        drop(part);

        let mut w = World::from_loaded(w.objects(), w.catalog.clone());
        w.claims = Some(Claims {
            global: true,
            issues: w.issues.keys().cloned().collect(),
            ..Claims::default()
        });
        let mut part = Runners::default();
        part.add(Box::new(second.clone()));
        second.fake.reconnect();
        second.list(vec!["reviewer-2"]);
        let mut host = Host::new(w, vec![Box::new(part)]);
        for at in [nov27(17, 0), nov27(20, 0)] {
            host.advance(at).unwrap();
            let status = temet_work_core::text::text(host.world(), host.problems());
            assert!(status.contains("quota fake account night"), "{status}");
            assert!(
                status.contains("probe outcome unknown for reviewer-1 on ankh.invalid"),
                "{status}"
            );
            assert!(!status.contains("sends continue"), "{status}");
            assert!(second.fake.typed().lock().unwrap().is_empty());
        }

        first.fake.end_program(&a);
        let mut part = Runners::default();
        part.add(Box::new(first.clone()));
        part.add(Box::new(second.clone()));
        second.fake.reconnect();
        let mut host = Host::new(host.world().clone(), vec![Box::new(part)]);
        host.advance(nov27(20, 1)).unwrap();
        assert!(second.fake.typed().lock().unwrap().is_empty());
        host.advance(nov27(20, 31)).unwrap();
        host.advance(nov27(20, 32)).unwrap();
        assert_eq!(first.fake.typed().lock().unwrap().len(), 1);
        assert_eq!(
            *second.fake.typed().lock().unwrap(),
            [fake::Keyed::Send(b, CONTINUE.into())]
        );
        assert!(host.world().quotas.is_empty());
    }

    /// A named fake runner whose feed hands the part the full list a test sets,
    /// as a runner does on connecting.
    #[derive(Clone)]
    struct Lists {
        fake: FakeRunner,
        list: std::sync::Arc<std::sync::Mutex<Option<Vec<Update>>>>,
    }

    impl Lists {
        fn named(id: &'static str) -> Self {
            Self {
                fake: FakeRunner::named(id),
                list: Default::default(),
            }
        }

        /// The next full list: a live terminal for each agent named.
        fn list(&self, agents: Vec<&str>) {
            let list = agents
                .into_iter()
                .enumerate()
                .map(|(n, a)| Update {
                    terminal: TerminalId(format!("t{}", n + 1)),
                    labels: BTreeMap::from([("agent".to_string(), a.to_string())]),
                    status: Status::Between,
                    doing: None,
                    turns: Some(1),
                })
                .collect();
            *self.list.lock().expect("list") = Some(list);
        }
    }

    impl Runner for Lists {
        fn id(&self) -> &'static str {
            self.fake.id()
        }
        fn is_default(&self) -> bool {
            self.fake.id() == "first"
        }
        fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
            self.fake.start(start)
        }
        fn send(
            &self,
            t: &TerminalId,
            text: &str,
            only_if_idle: bool,
        ) -> Result<Delivery, RunnerError> {
            self.fake.send(t, text, only_if_idle)
        }
        fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
            self.fake.screen(t)
        }
        fn stop(&self, t: &TerminalId) -> Result<(), RunnerError> {
            self.fake.stop(t)
        }
        fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
            self.fake.exec(machine, program)
        }
        fn feed(&self) -> Arc<dyn Feed> {
            Arc::new(ListsFeed(self.fake.feed(), Arc::clone(&self.list)))
        }
    }

    struct ListsFeed(
        Arc<dyn Feed>,
        std::sync::Arc<std::sync::Mutex<Option<Vec<Update>>>>,
    );

    impl Feed for ListsFeed {
        fn updates(&self) -> Vec<Update> {
            self.0.updates()
        }
        fn listed(&self) -> Option<Vec<Update>> {
            self.1.lock().expect("list").take()
        }
    }

    #[test]
    fn a_reminder_follows_the_settings_of_its_agents_issue() {
        let mut w = world();
        let mut part = runners();
        let agent = run(&mut part, &mut w, &["cat"]);
        w.apply(&Event::Told {
            issue: IssueId::new("ankh", "1"),
            upto: 0,
        });
        for (key, n) in [("remind_after", 1), ("reminders", 0)] {
            w.apply(&Event::SettingSet {
                scope: temet_work_core::settings::Scope::Task(IssueId::new("ankh", "1")),
                role: None,
                key: key.into(),
                value: temet_work_core::settings::Value::Number(n),
                by: "person".into(),
            });
        }
        w.issues
            .get_mut(&IssueId::new("ankh", "1"))
            .expect("there")
            .stage = temet_work_core::model::Stage::Working;
        assert_eq!(due_here(&mut part, &w, 0).events, vec![]);
        assert_eq!(
            due_here(&mut part, &w, 60_000).events,
            vec![
                Event::StoppedAfterReminders {
                    agent: agent.clone(),
                },
                Event::AgentChanged {
                    agent,
                    state: AgentState::Ended,
                    lost: false,
                },
            ]
        );
    }

    /// Starts the `run` helper's author on a work folder on `machine`.
    fn start_on(machine: &str, daemon_host: Option<&str>) -> (Vec<Start>, Option<String>) {
        let mut w = world();
        w.daemon_host = daemon_host.map(String::from);
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new(machine),
            path: "/work".into(),
            kind: Default::default(),
        });
        let fake = FakeRunner::default();
        let starts = fake.starts();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f2")),
            )
            .expect("launch");
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let problem = match carry(&mut part, &run, &w) {
            Outcome::Failed(why) => Some(why),
            _ => None,
        };
        let got = starts.lock().expect("starts").clone();
        (got, problem)
    }

    /// The program that trusts the `run` helper's folder on its machine.
    fn trust_far() -> Program {
        Program {
            argv: ["temet-work", "trust-folder", "fake", "/work"]
                .map(String::from)
                .to_vec(),
            env: vec![],
        }
    }

    /// Asks `part` to start an author on ankh#1 in a work folder `/work` on
    /// `machine`, with `before` run first.
    fn run_on(part: &mut Runners, machine: &str, before: Option<Program>) -> Outcome {
        let mut w = world();
        w.daemon_host = Some("omit".into());
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new(machine),
            path: "/work".into(),
            kind: Default::default(),
        });
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f2")),
            )
            .expect("launch");
        let run = Effect::Run {
            launch: Box::new(launch),
            before,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        carry(part, &run, &w)
    }

    /// The calls a fake was given, in a few words each.
    fn calls_of(calls: &fake::Calls) -> Vec<String> {
        calls
            .lock()
            .expect("calls")
            .iter()
            .map(|c| match c {
                fake::Call::Exec { machine, program } => format!(
                    "exec on {}: {}",
                    machine.as_deref().unwrap_or("here"),
                    program.argv.join(" ")
                ),
                fake::Call::Start(s) => {
                    format!("start on {}", s.machine.as_deref().unwrap_or("here"))
                }
                fake::Call::Stop(t) => format!("stop {t}"),
            })
            .collect()
    }

    #[test]
    fn a_folder_is_trusted_on_its_machine_before_every_start_and_a_start_with_nothing_first_runs_nothing()
     {
        let fake = FakeRunner::default();
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        for round in 1..=2 {
            let outcome = run_on(&mut part, "far", Some(trust_far()));
            assert!(
                matches!(&outcome, Outcome::Done { events, .. }
                    if matches!(events.as_slice(), [Event::AgentStarted { .. }, Event::LaunchPending { .. }, Event::LaunchSettled { .. }])),
                "start {round}: {outcome:?}"
            );
        }
        let trust = "exec on far: temet-work trust-folder fake /work";
        assert_eq!(
            calls_of(&calls),
            [trust, "start on far", trust, "start on far"]
        );

        run_on(&mut part, "far", None);
        run_on(&mut part, LOCAL, None);
        assert_eq!(calls_of(&calls)[4..], ["start on far", "start on here"]);

        let outcome = run_on(&mut part, LOCAL, Some(trust_far()));
        assert!(matches!(outcome, Outcome::Done { .. }), "{outcome:?}");
        assert_eq!(
            calls_of(&calls)[6..],
            [
                "exec on here: temet-work trust-folder fake /work",
                "start on here"
            ]
        );
        let calls = calls.lock().expect("calls");
        let fake::Call::Exec { program, .. } = &calls[6] else {
            panic!("{calls:?}");
        };
        let bin = std::env::current_exe().expect("exe");
        let bin = bin.parent().expect("folder").display().to_string();
        assert!(
            program
                .env
                .iter()
                .any(|(k, v)| k == "PATH" && v.starts_with(&format!("{bin}:"))),
            "the folder of the daemon's programs comes first: {:?}",
            program.env
        );
    }

    /// The session author-1 ran under before its program was lost.
    const LOST_SESSION: &str = "1b4e28ba-2fa1-41d2-883f-0016d3cca427";

    /// Asks `part` to start an author on ankh#1 in `f1` in place of author-1,
    /// whose program was lost, as `resume` says, with `fresh-agent` as the fresh
    /// program; applies and returns what it reports.
    fn start_in_place(part: &mut Runners, w: &mut World, resume: ResumeRun) -> Vec<Event> {
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f1")),
            )
            .expect("launch");
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: Some(Box::new(resume)),
            program: Program {
                argv: vec!["fresh-agent".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let Outcome::Done { events, .. } = carry(part, &run, w) else {
            panic!("not started");
        };
        apply(w, &events);
        events
    }

    /// A resume of [`LOST_SESSION`] in `f1`.
    fn resume_lost() -> ResumeRun {
        ResumeRun::Try {
            from: AgentId::new("author-1"),
            session_id: LOST_SESSION.into(),
            check: Program {
                argv: ["temet-work", "has-session", "fake", ".", LOST_SESSION]
                    .map(String::from)
                    .to_vec(),
                env: vec![],
            },
            program: Program {
                argv: vec!["resumed-agent".into(), LOST_SESSION.into()],
                env: vec![],
            },
        }
    }

    #[test]
    fn a_resume_whose_check_passes_starts_the_resumed_session_as_the_new_agent() {
        let fake = FakeRunner::default();
        let (calls, starts) = (fake.calls(), fake.starts());
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let events = start_in_place(&mut part, &mut w, resume_lost());
        let [
            Event::AgentStarted { agent, .. },
            Event::LaunchPending { .. },
            Event::SessionResumed {
                agent: resumed,
                from,
                session_id,
            },
            Event::LaunchSettled { .. },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!((resumed, from), (agent, &AgentId::new("author-1")));
        assert_eq!(session_id, LOST_SESSION);
        assert_eq!(
            calls_of(&calls),
            [
                format!("exec on here: temet-work has-session fake . {LOST_SESSION}"),
                "start on here".to_string()
            ]
        );
        let started = &starts.lock().expect("starts")[0].program;
        assert_eq!(started.argv, ["resumed-agent", LOST_SESSION]);
        assert!(
            started
                .env
                .iter()
                .any(|(k, v)| k == AGENT_VAR && *v == agent.0),
            "the resumed session runs as the new agent: {started:?}"
        );
        assert!(started.env.iter().any(|(k, _)| k == SECRET_VAR));
        assert!(
            started
                .env
                .iter()
                .any(|(k, v)| k == PERSON_VAR && v.is_empty()),
            "the resumed session's shell is an agent's: {started:?}"
        );
        let a = &w.agents[agent];
        assert_eq!(a.resumed_from, Some(AgentId::new("author-1")));
        assert_eq!(a.session_id.as_deref(), Some(LOST_SESSION));
    }

    /// A message-only resume whose first prompt carries message 1.
    fn message_run(w: &mut World) -> Effect {
        let issue = IssueId::new("ankh", "1");
        w.apply(&Event::MessageSent {
            message: temet_work_core::model::Message {
                n: 1,
                issue: issue.clone(),
                from: AgentId::new("reviewer-9"),
                from_role: Role::Reviewer,
                to: Role::Author,
                text: "Why does the clock skip Hogswatch night?".into(),
                at: 0,
                heard_by: None,
                change: None,
                not_heard: None,
                peer: Some(temet_work_core::model::PeerMessage::Question(1)),
            },
        });
        let mut launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &issue,
                Some(&FolderId::new("f1")),
            )
            .expect("launch");
        launch.resume = Some(temet_work_core::launch::Resume {
            by_person: false,
            from: AgentId::new("author-1"),
            session_id: LOST_SESSION.into(),
            message: "Why does the clock skip Hogswatch night?".into(),
            messages: vec![1],
        });
        Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: Some(Box::new(resume_lost())),
            program: Program {
                argv: vec!["fresh-agent".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        }
    }

    #[test]
    fn point_resume_cuts_once_on_the_source_machine_and_never_falls_back() {
        use temet_work_core::transcript::{Location, Source};
        let copy = "1b4e28ba-2fa1-41d2-883f-0016d3cca429";
        for fails in [true, false] {
            let mut w = world();
            w.daemon_host = Some("ankh".into());
            let machine = MachineId::new("pseudopolis");
            w.folders.get_mut(&FolderId::new("f1")).unwrap().machine = machine.clone();
            let mut effect = message_run(&mut w);
            let Effect::Run {
                launch,
                resume: Some(run),
                ..
            } = &mut effect
            else {
                panic!()
            };
            launch.agent = AgentId::new("author-2");
            launch.machine = machine.clone();
            let old = launch.resume.as_mut().unwrap();
            old.by_person = true;
            old.messages.clear();
            launch.cut = Some(Box::new((
                Source {
                    step: "ankh#1:2".parse().unwrap(),
                    machine,
                    role: Role::Author,
                    runtime: "fake".into(),
                    session: LOST_SESSION.into(),
                    location: Location {
                        cwd: ".".into(),
                        home: None,
                    },
                    alternatives: vec![],
                    started_ms: 1,
                    ended_ms: Some(2),
                },
                "point".into(),
            )));
            let ResumeRun::Try {
                check,
                session_id,
                program,
                ..
            } = run.as_mut()
            else {
                panic!()
            };
            check.argv = vec!["temet-work".into(), "step-session".into(), copy.into()];
            *session_id = copy.into();
            program.argv[1] = copy.into();
            let fake = FakeRunner::default().prints("step-session", "[]");
            if fails {
                check.argv[0] = fake::FAIL_PROGRAM.into();
            }
            let calls = fake.calls();
            let starts = fake.starts();
            let mut part = Runners::default();
            part.add(Box::new(fake));
            let mut missing = w.clone();
            require_watch_plugin(&mut missing);
            assert!(
                matches!(part.carry_out(&effect, &missing, 0), Outcome::Failed(why) if why.contains("guild@watch"))
            );
            assert!(part.readiness_waits().is_empty());
            assert!(calls.lock().unwrap().is_empty());
            assert!(starts.lock().unwrap().is_empty());
            let Outcome::Later { events, work } = part.carry_out(&effect, &w, 0) else {
                panic!("start")
            };
            assert!(matches!(part.carry_out(&effect, &w, 0), Outcome::Failed(_)));
            apply(&mut w, &events);
            let Outcome::Done { events, .. } = part.settled(work.wait(), &w, 1) else {
                panic!("settlement")
            };
            apply(&mut w, &events);
            if !fails {
                let a = &w.agents[&AgentId::new("author-2")];
                assert_eq!(a.session_id.as_deref(), Some(copy));
                assert_eq!(a.resumed_from, Some(AgentId::new("author-1")));
            }
            let _ = due_here(&mut part, &w, 2);
            let calls = calls.lock().unwrap();
            let cuts: Vec<_> = calls
                .iter()
                .filter_map(|c| match c {
                    fake::Call::Exec { machine, program }
                        if program.argv.get(1).is_some_and(|a| a == "step-session") =>
                    {
                        Some(machine.as_deref())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(cuts, [Some("pseudopolis")]);
            let starts = starts.lock().unwrap();
            assert_eq!(starts.len(), usize::from(!fails));
            if !fails {
                assert_eq!(starts[0].program.argv, ["resumed-agent", copy]);
                assert_eq!(starts[0].labels["agent"], "author-2");
                assert_eq!(starts[0].machine.as_deref(), Some("pseudopolis"));
            }
        }
    }

    #[test]
    fn peer_question_delivery_counts_sends_and_failures_on_resume() {
        for check_fails in [true, false] {
            let why = "the octarine fuse blew";
            let mut fake = FakeRunner::default();
            if check_fails {
                fake = fake.exec_fails(RunnerError::Other(why.into()));
            } else {
                fake.fail_next_start(RunnerError::Other(why.into()));
            }
            let mut part = Runners::default();
            let starts = fake.starts();
            part.add(Box::new(fake));
            let mut w = world();
            let issue = IssueId::new("ankh", "1");
            let run = message_run(&mut w);
            let Outcome::Later { events, work } = part.carry_out(&run, &w, 0) else {
                panic!("the start is work");
            };
            apply(&mut w, &events);
            let Outcome::Done { events, .. } = part.settled(work.wait(), &w, 0) else {
                panic!("the failed resume is reported");
            };
            assert!(
                events.iter().any(|e| matches!(e,
                    Event::MessageNotHeard { message: 1, why: reason, .. }
                        if reason.contains(why)
                )),
                "{events:?}"
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|e| matches!(e, Event::MessageNotHeard { .. }))
                    .count(),
                1
            );
            assert_eq!(starts.lock().unwrap().len(), usize::from(!check_fails));
            apply(&mut w, &events);
            assert!(temet_work_core::text::questions(&w.issues[&issue], None).contains(why));
            assert!(w.unheard(&issue, Role::Author).is_empty());
            assert_eq!(w.message(&issue, 1).expect("message").heard_by, None);
        }
    }

    #[test]
    fn a_message_only_resume_reported_by_the_feed_is_heard_once() {
        use temet_work_core::model::PeerMessage;
        let issue = IssueId::new("ankh", "1");
        for case in ["feed first", "receipt first", "zero then one"] {
            let mut part = Runners::default();
            let mut fake = FakeRunner::default();
            if case == "zero then one" {
                fake.miss_launch_turns();
            }
            if case == "feed first" {
                part.add(Box::new(Unanswered(fake.clone())));
            } else {
                part.add(Box::new(fake.clone()));
            }
            let mut w = world();
            let run = message_run(&mut w);
            let Outcome::Later { events, work } = part.carry_out(&run, &w, 0) else {
                panic!("{case}: the start is work");
            };
            apply(&mut w, &events);
            let note = work.wait();
            if case == "feed first" {
                step(&mut part, &mut w, 0);
                assert_eq!(w.unheard(&issue, Role::Author).len(), 1, "{case}");
            }
            let Outcome::Done { events, .. } = part.settled(note, &w, 0) else {
                panic!("{case}: the start settled");
            };
            assert!(
                matches!(
                    events.as_slice(),
                    [
                        Event::SessionResumed { .. },
                        Event::MessageHeard {
                            message: 1,
                            resumed: true,
                            ..
                        },
                        Event::LaunchSettled { .. },
                    ]
                ),
                "{case}: {events:?}"
            );
            apply(&mut w, &events);
            let author = w.message(&issue, 1).unwrap().heard_by.clone().unwrap();
            assert!(w.unheard(&issue, Role::Author).is_empty(), "{case}");
            let waiting = |w: &World| w.issues[&issue].peers.waits_for(Role::Reviewer);
            if case != "feed first" {
                assert!(waiting(&w), "{case}");
                step(&mut part, &mut w, 1);
            }
            if case == "zero then one" {
                assert!(waiting(&w));
                assert!(!w.call_over(&w.agents[&author]));
                let t = TerminalId("t1".into());
                fake.work(&t);
                fake.updates();
                fake.unblock(&t);
                step(&mut part, &mut w, 2);
            }
            assert!(!waiting(&w), "{case}");
            assert!(w.call_over(&w.agents[&author]), "{case}");
            assert!(
                temet_work_core::text::questions(&w.issues[&issue], None)
                    .contains("without answering"),
                "{case}"
            );
            let first = w.message(&issue, 1).unwrap().clone();
            w.apply(&Event::MessageSent {
                message: temet_work_core::model::Message {
                    n: 2,
                    peer: Some(PeerMessage::Question(2)),
                    heard_by: None,
                    ..first
                },
            });
            w.apply(&Event::MessageHeard {
                issue: issue.clone(),
                message: 2,
                agent: author.clone(),
                resumed: false,
            });
            fake.reconnect();
            let events = step(&mut part, &mut w, 3);
            assert!(waiting(&w), "{case}: stale turn");
            assert!(!w.call_over(&w.agents[&author]), "{case}");
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, Event::MessageHeard { .. })),
                "{case}"
            );
            assert_eq!(fake.starts().lock().unwrap().len(), 1, "{case}");
            assert_eq!(fake.send_attempts(), 0, "{case}");
        }
    }

    #[test]
    fn a_resume_whose_check_fails_starts_fresh_in_the_same_work_and_says_why() {
        let manual_fake =
            FakeRunner::default().exec_fails(RunnerError::Other("missing transcript".into()));
        let manual_starts = manual_fake.starts();
        let mut manual_part = Runners::default();
        manual_part.add(Box::new(manual_fake));
        let mut manual_world = world();
        let mut run = message_run(&mut manual_world);
        if let Effect::Run { launch, .. } = &mut run {
            let resume = launch.resume.as_mut().unwrap();
            resume.by_person = true;
            resume.messages.clear();
        }
        let Outcome::Done { events, .. } = carry(&mut manual_part, &run, &manual_world) else {
            panic!("manual failure reported");
        };
        assert!(
            manual_starts.lock().unwrap().is_empty(),
            "manual resume starts no fresh terminal"
        );
        assert!(events.iter().any(|e| matches!(e, Event::AgentNotStarted { why, .. } if why.contains("missing transcript"))), "{events:?}");

        let fake =
            FakeRunner::default().exec_fails(RunnerError::Other("no transcript at /x".into()));
        let starts = fake.starts();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let events = start_in_place(&mut part, &mut w, resume_lost());
        let [
            Event::AgentStarted { agent, .. },
            Event::LaunchPending { .. },
            Event::SessionNotResumed { from, why, .. },
            Event::LaunchSettled { .. },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!(from, &AgentId::new("author-1"));
        assert!(
            why.starts_with(&format!("cannot resume its session {LOST_SESSION}: "))
                && why.contains("no transcript at /x"),
            "{why}"
        );
        assert_eq!(
            starts.lock().expect("starts")[0].program.argv,
            ["fresh-agent"]
        );
        assert_eq!(w.agents[agent].resumed_from, None);
    }

    #[test]
    fn a_skipped_resume_starts_fresh_and_says_why() {
        let fake = FakeRunner::default();
        let (calls, starts) = (fake.calls(), fake.starts());
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let events = start_in_place(
            &mut part,
            &mut w,
            ResumeRun::Skipped {
                from: AgentId::new("author-1"),
                why: "gemini resumes no session".into(),
            },
        );
        assert!(
            matches!(events.as_slice(), [
                Event::AgentStarted { .. },
                Event::SessionNotResumed { why, .. },
                Event::LaunchPending { .. },
                Event::LaunchSettled { .. },
            ] if why == "gemini resumes no session"),
            "{events:?}"
        );
        assert_eq!(calls_of(&calls), ["start on here"], "no check");
        assert_eq!(
            starts.lock().expect("starts")[0].program.argv,
            ["fresh-agent"]
        );
    }

    #[test]
    fn a_resumed_program_that_ends_at_once_is_not_started_and_a_fresh_one_follows() {
        for by_person in [false, true] {
            let t1 = TerminalId("t1".into());
            let mut fake = FakeRunner::default();
            fake.miss_launch_turns();
            let starts = fake.starts();
            let mut handle = fake.clone();
            let mut part = Runners::default();
            part.add(Box::new(fake));
            let mut w = world();
            let events = start_in_place(&mut part, &mut w, resume_lost());
            let [
                Event::AgentStarted { agent, .. },
                Event::LaunchPending { .. },
                Event::SessionResumed { .. },
                Event::LaunchSettled { .. },
            ] = events.as_slice()
            else {
                panic!("{events:?}");
            };
            if by_person {
                w.apply(&Event::AgentByPerson {
                    agent: agent.clone(),
                });
            }
            handle.end_program(&t1);
            let ended = step(&mut part, &mut w, 1_000);
            if by_person {
                assert_eq!(
                    ended,
                    [Event::AgentChanged {
                        agent: agent.clone(),
                        state: AgentState::Ended,
                        lost: false,
                    }]
                );
                assert!(!w.agents[agent].not_started);
            } else {
                assert_eq!(
                    ended,
                    [Event::AgentNotStarted {
                        agent: agent.clone(),
                        why: format!(
                            "the resume of session {LOST_SESSION} ended at once; a fresh one starts"
                        ),
                    }]
                );
                let a = &w.agents[agent];
                assert!(a.not_started && !a.lost_waited_on && !a.ended_waited_on);
            }
            assert_eq!(starts.lock().unwrap().len(), 1, "by_person={by_person}");
        }
    }

    #[test]
    fn a_resumed_program_that_worked_and_then_ended_is_an_ordinary_end() {
        let t1 = TerminalId("t1".into());
        let fake = FakeRunner::default();
        let mut handle = fake.clone();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let events = start_in_place(&mut part, &mut w, resume_lost());
        let Event::AgentStarted { agent, .. } = &events[0] else {
            panic!("{events:?}");
        };
        step(&mut part, &mut w, 1_000);
        handle.end_program(&t1);
        let ended = step(&mut part, &mut w, 2_000);
        assert!(
            ended.contains(&Event::AgentChanged {
                agent: agent.clone(),
                state: AgentState::Ended,
                lost: false,
            }),
            "{ended:?}"
        );
        assert!(!w.agents[agent].not_started);
    }

    #[test]
    fn a_session_id_the_reader_finds_is_logged_once() {
        let fake = FakeRunner::default().prints(
            "agent-usage",
            "{\"context_tokens\":1,\"total_tokens\":2,\"session_id\":\"019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55\"}\n",
        );
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let agent = run(&mut part, &mut w, &["cat"]);
        w.usage_programs = [(agent.clone(), usage_program(&agent.0))].into();
        let found = step(&mut part, &mut w, 1_000);
        assert_eq!(
            found,
            [Event::SessionFound {
                agent: agent.clone(),
                session_id: "019ad3c2-5b3c-7d10-9a1e-3f0c2b7a6d55".into(),
            }]
        );
        assert_eq!(part.readings()[&agent].total_tokens, 2);
        assert_eq!(step(&mut part, &mut w, 61_000), [], "once it is known");
    }

    /// Marks the read of each machine's disk in `w` as running, for a test
    /// that counts the other work `due` hands out.
    fn disks_read(part: &mut Runners, w: &World) {
        part.disk_reads = w.disk_machines().into_iter().collect();
    }

    /// What `df -Pk` prints, header left out, for a disk with 4,902,208 KiB free.
    const DF: &str = "/dev/sda1        490691512 485789304   4902208      99% /\n";

    /// The disk reads among `calls`, each as `exec on MACHINE: sh -c ...`.
    fn disk_reads(calls: &fake::Calls) -> Vec<String> {
        calls_of(calls)
            .into_iter()
            .filter(|c| c.contains(": sh -c "))
            .collect()
    }

    /// [`world`], with a second work folder on the Mac and the daemon's
    /// worktrees folder.
    fn two_machines() -> World {
        let mut w = world();
        w.worktrees = Some("/srv/state/worktrees".into());
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("mac"),
            path: "/srv/state/worktrees/ankh/2".into(),
            kind: Default::default(),
        });
        w
    }

    #[test]
    fn every_machine_is_read_once_a_minute_at_once_when_its_limit_changes_and_kept_until_it_leaves()
    {
        reads_only_held_worktrees_on_the_disk_cadence();
        nothing_runs_on_a_machine_another_daemon_looks_after();
        assert_eq!(READ_DISK_EVERY_MS, 60_000);
        let fake = FakeRunner::default().prints("-c", DF);
        let calls = fake.calls();
        let handle = fake.clone();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = two_machines();
        due_here(&mut part, &w, 1_000);
        let reads = disk_reads(&calls);
        assert_eq!(reads.len(), 2, "{reads:?}");
        assert!(reads[0].starts_with("exec on here: sh -c "), "{reads:?}");
        assert!(
            reads[0].ends_with(" sh . /srv/state/worktrees"),
            "{reads:?}"
        );
        assert!(reads[1].starts_with("exec on mac: sh -c "), "{reads:?}");
        assert!(
            reads[1].ends_with(" sh /srv/state/worktrees/ankh/2 /srv/state/worktrees"),
            "{reads:?}"
        );
        let free = part.disk_free();
        assert_eq!(free[&MachineId::new(LOCAL)].free_bytes, 4_902_208 * 1024);
        assert_eq!(free[&MachineId::new("mac")].read_ms, 1_000);
        due_here(&mut part, &w, 60_999);
        assert_eq!(disk_reads(&calls).len(), 2, "not before a minute");
        due_here(&mut part, &w, 61_000);
        assert_eq!(disk_reads(&calls).len(), 4);

        w.disk_limits.insert(MachineId::new("mac"), 20);
        due_here(&mut part, &w, 62_000);
        let reads = disk_reads(&calls);
        assert_eq!(reads.len(), 5, "a changed limit is read at once: {reads:?}");
        assert!(reads[4].starts_with("exec on mac: "), "{reads:?}");

        assert_eq!(part.disk_free().len(), 2);
        let handle = handle.exec_fails(RunnerError::Unreached("no route to the mac".into()));
        due_here(&mut part, &w, 122_000);
        let free = part.disk_free();
        assert_eq!(free.len(), 2, "a failed read keeps the last one");
        assert_eq!(free[&MachineId::new("mac")].read_ms, 62_000);
        let _ = handle.exec_works().prints("-c", "df: no such file\n");
        due_here(&mut part, &w, 182_000);
        assert_eq!(part.disk_free().len(), 2, "no figure: the last one stays");
        w.apply(&Event::FolderRemoved {
            folder: FolderId::new("f2"),
        });
        due_here(&mut part, &w, 183_000);
        assert_eq!(
            part.disk_free().keys().collect::<Vec<_>>(),
            [&MachineId::new(LOCAL)]
        );
    }

    /// Ankh's daemon with folders on its own machine, on one its file reaches over SSH
    /// and on quirm, whose own daemon lists that one.
    fn nothing_runs_on_a_machine_another_daemon_looks_after() {
        let [ankh, quirm, mac] = ["ankh", "quirm", "mac"].map(MachineId::new);
        let fake = FakeRunner::default().prints("-c", DF);
        let calls = fake.calls();
        let replies = fake.clone();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        w.here = Some(ankh.clone());
        w.worktrees = Some("/srv/state/worktrees".into());
        w.readers = Some("/srv/state/readers".into());
        for (id, machine) in [("f1", &ankh), ("f2", &mac), ("f3", &quirm)] {
            w.apply(&Event::FolderAdded {
                folder: FolderId::new(id),
                project: ProjectId::new("ankh"),
                machine: machine.clone(),
                path: format!("/srv/{machine}/ankh"),
                kind: FolderKind::Worktree {
                    checkout: format!("/srv/{machine}/checkout"),
                },
            });
            if machine != &mac {
                w.listings.insert(machine.clone(), Default::default());
            }
        }
        w.apply(&Event::FolderKept {
            folder: FolderId::new("f2"),
            keeper: ankh.clone(),
        });
        let on = |calls: &fake::Calls| -> BTreeSet<String> {
            calls_of(calls)
                .iter()
                .filter_map(|c| c.strip_prefix("exec on ")?.split(':').next())
                .map(String::from)
                .collect()
        };
        due_here(&mut part, &w, 1_000);
        assert_eq!(on(&calls), ["here", "mac"].map(String::from).into());
        for (folder, runs) in [("f1", "here"), ("f2", "mac"), ("f3", "quirm")] {
            calls.lock().expect("calls").clear();
            let machine = w.folders[&FolderId::new(folder)].machine.clone();
            for effect in [
                Effect::RemoveWorktree {
                    folder: FolderId::new(folder),
                    project: ProjectId::new("ankh"),
                    machine: machine.clone(),
                    checkout: format!("/srv/{machine}/checkout"),
                    path: format!("/srv/{machine}/ankh"),
                },
                Effect::SwitchBack {
                    machine: machine.clone(),
                    path: format!("/srv/{machine}/checkout"),
                },
            ] {
                let outcome = carry_out_here(&mut part, &effect, &w, 2_000);
                if machine == quirm {
                    let Outcome::Failed(why) = &outcome else {
                        panic!("{effect:?} went on: {outcome:?}");
                    };
                    assert!(why.contains("not a machine ankh looks after"), "{why}");
                }
            }
            let ran = on(&calls);
            let want = (machine != quirm).then(|| runs.to_string());
            assert_eq!(ran, want.into_iter().collect(), "{folder}");
        }
        calls.lock().expect("calls").clear();
        let history = serde_json::to_string(&temet_work_core::project_reads::History::default())
            .expect("a history");
        for _ in 0..2 {
            replies.print_next(&format!("{{\"Ok\":{{\"Sessions\":{history}}}}}"));
        }
        let read = part
            .read(
                &w,
                &temet_work_core::Command::Sessions {
                    project: ProjectId::new("ankh"),
                },
            )
            .expect("read here")
            .expect("a read");
        let temet_work_core::Answer::Later(later) = read else {
            panic!("sessions are read away from the loop");
        };
        later().expect("sessions");
        assert_eq!(on(&calls), ["here", "mac"].map(String::from).into());
    }

    /// What `temet-work agent-usage` prints for Sam Vimes's session.
    const READING: &str =
        "{\"context_tokens\":84000,\"context_window\":200000,\"total_tokens\":1250000}\n";

    fn reads_only_held_worktrees_on_the_disk_cadence() {
        let mut w = two_machines();
        let folder = FolderId::new("f1");
        let issue = IssueId::new("ankh", "1");
        let path = "/srv/work/night watch; date";
        w.issues.get_mut(&issue).unwrap().folder = Some(folder.clone());
        let f = w.folders.get_mut(&folder).unwrap();
        f.holder = Some(issue.clone());
        f.prepared = Some(issue);
        f.work = Some(path.into());
        assert!(w.held_tree(&folder).is_none());
        w.folders.get_mut(&folder).unwrap().kind = FolderKind::Worktree {
            checkout: "/srv/watch".into(),
        };
        let tree = w.held_tree(&folder).unwrap();
        let program = disk::program(&["/srv/watch".into()], std::slice::from_ref(&tree));
        assert!(!program.argv[2].contains(path));
        assert_eq!(program.argv.last().unwrap(), path);
        let fake = FakeRunner::default().prints("-c", &format!("{DF}tree-size 0 123\n"));
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake.clone()));
        for minute in 0..60 {
            let t = 1000 + 60_000 * minute;
            due_here(&mut part, &w, t);
            due_here(&mut part, &w, t + 59_999);
        }
        let reads = disk_reads(&calls);
        assert_eq!(reads.len(), 120);
        for (machine, has_tree) in [("here", true), ("mac", false)] {
            let reads: Vec<_> = reads
                .iter()
                .filter(|r| r.starts_with(&format!("exec on {machine}:")))
                .collect();
            assert_eq!(reads.len(), 60, "{machine}");
            assert!(
                reads
                    .iter()
                    .all(|r| r.contains("df -Pk") && r.contains("du -skx") == has_tree),
                "{machine}"
            );
        }
        assert_eq!(part.tree_sizes()[&folder].bytes, Some(123 * 1024));
        assert_eq!(part.tree_sizes()[&folder].at_ms, 3_541_000);
        let fake = fake.exec_fails(RunnerError::Other("deadline expired".into()));
        due_here(&mut part, &w, 3_601_000);
        let _ = fake
            .exec_works()
            .prints("-c", &format!("{DF}tree-size 0 -\n"));
        assert_eq!(part.tree_sizes()[&folder].bytes, Some(123 * 1024));
        due_here(&mut part, &w, 3_661_000);
        let reads = disk_reads(&calls);
        assert!(
            !reads
                .iter()
                .rfind(|r| r.starts_with("exec on here:"))
                .unwrap()
                .contains("du -skx")
        );
        assert_eq!(part.disk_free()[&tree.machine].read_ms, 3_661_000);
        due_here(&mut part, &w, 3_721_000);
        assert_eq!(part.tree_sizes()[&folder].bytes, None);
        assert_eq!(part.disk_free()[&tree.machine].read_ms, 3_721_000);
        w.tree_sizes = part.tree_sizes();
        assert_eq!(w.work_problems(3_721_000).len(), 1);
        for (n, over) in [(0, false), (50_000_000_000, false), (50_000_000_001, true)] {
            w.tree_sizes.get_mut(&folder).unwrap().bytes = Some(n);
            let problems = w.work_problems(3_721_000);
            assert_eq!(!problems.is_empty(), over);
            if over {
                let line = problems.values().next().unwrap();
                assert!(
                    line.contains("ankh#1") && line.contains(LOCAL) && line.contains("50 GB"),
                    "{line}"
                );
            }
        }
        w.claims = Some(temet_work_core::Claims::default());
        assert!(w.held_tree(&folder).is_none());
        assert!(w.work_problems(3_721_000).is_empty());
        w.claims = None;
        let mut next = Next::after(3_781_000);
        let jobs = part.read_disk(&w, 3_781_000, &mut next);
        assert_eq!(jobs.len(), 2);
        w.folders.get_mut(&folder).unwrap().work = Some("/srv/work/other".into());
        assert_ne!(w.held_tree(&folder).unwrap(), tree);
        assert!(w.work_problems(3_781_000).is_empty());
        for job in jobs {
            part.settled(job.wait(), &w, 3_781_001);
        }
        assert_eq!(part.tree_sizes()[&folder].at_ms, 3_721_000);
        due_here(&mut part, &w, 3_781_005);
        assert!(part.tree_sizes().is_empty());
        assert_eq!(disk_reads(&calls).len(), 128);
    }

    /// The program that reads `agent`'s session, as the harness part gives it.
    fn usage_program(agent: &str) -> Program {
        Program {
            argv: vec![
                "temet-work".into(),
                "agent-usage".into(),
                "fake".into(),
                "--session-id".into(),
                agent.into(),
            ],
            env: vec![],
        }
    }

    /// How many reads of a session `calls` holds.
    fn reads(calls: &fake::Calls) -> usize {
        calls_of(calls)
            .iter()
            .filter(|c| c.contains("agent-usage"))
            .count()
    }

    #[test]
    fn failed_periodic_reads_back_off_show_the_reason_and_recover() {
        for operation in ["usage", "disk", "sign-in"] {
            let fake = FakeRunner::default()
                .prints("-c", DF)
                .prints("agent-usage", READING)
                .prints("signed-in", "{\"signed_in\":true}\n");
            let mut part = Runners::default();
            part.add(Box::new(fake.clone()));
            let mut w = world();
            let agent = run(&mut part, &mut w, &["cat"]);
            w.usage_programs = [(agent.clone(), usage_program(&agent.0))].into();
            w.sign_in_programs = [(work_account(), sign_in_program("/home/vimes/.fake"))].into();
            let poll = |part: &mut Runners, at| {
                let mut next = Next::after(at);
                match operation {
                    "usage" => part.read_usage(&w, &BTreeMap::new(), at, &mut next),
                    "disk" => part.read_disk(&w, at, &mut next),
                    _ => part.check_sign_ins(&w, at, &mut next),
                }
            };
            let fake = fake.exec_fails(RunnerError::Unreached("connection refused".into()));
            let delays = if operation == "sign-in" {
                [
                    600_000, 1_200_000, 1_800_000, 1_800_000, 1_800_000, 1_800_000, 1_800_000,
                ]
            } else {
                [
                    60_000, 120_000, 240_000, 480_000, 960_000, 1_800_000, 1_800_000,
                ]
            };
            let mut at = AT_1640;
            for (n, delay) in delays.into_iter().enumerate() {
                let jobs = poll(&mut part, at);
                assert_eq!(jobs.len(), 1, "{operation} at {at}");
                for job in jobs {
                    part.settled(job.wait(), &w, at);
                }
                let problem = part.problem().expect("read failure is visible");
                assert!(
                    problem.contains("connection refused"),
                    "{operation}: {problem}"
                );
                assert!(
                    problem.contains(&format!("failed {} time(s)", n + 1)),
                    "{problem}"
                );
                assert!(
                    problem.contains(&format!("next attempt at {} ms", at + delay)),
                    "{problem}"
                );
                assert!(
                    poll(&mut part, at + delay - 1).is_empty(),
                    "{operation}: too soon"
                );
                at += delay;
            }
            let fake = fake.exec_works();
            let jobs = poll(&mut part, at);
            assert_eq!(jobs.len(), 1);
            for job in jobs {
                part.settled(job.wait(), &w, at);
            }
            assert!(
                part.problem().is_none(),
                "{operation}: recovered: {:?}",
                part.problem()
            );
            let base = if operation == "sign-in" {
                CHECK_SIGN_IN_EVERY_MS
            } else {
                READ_USAGE_EVERY_MS
            };
            assert!(poll(&mut part, at + base - 1).is_empty());
            let _ = fake.exec_fails(RunnerError::Unreached("connection refused again".into()));
            let jobs = poll(&mut part, at + base);
            assert_eq!(jobs.len(), 1, "{operation}: normal interval restored");
            for job in jobs {
                part.settled(job.wait(), &w, at + base);
            }
            assert!(
                part.problem()
                    .expect("new failure")
                    .contains("failed 1 time(s)")
            );
        }
    }

    #[test]
    fn reviewer_request_budget_delivers_only_to_the_current_round() {
        for (expire, paused) in [(true, false), (false, false), (false, true)] {
            let (mut part, handle) = shared();
            let mut w = world();
            w.apply(&Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "ankh-morpork/watch".into(),
                code_host: None,
                repo: None,
            });
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            w.apply(&pull_ready("7"));
            run_as(&mut part, &mut w, Role::Reviewer, &["cat"]);
            let issue = IssueId::new("ankh", "1");
            let agent = AgentId::new("reviewer-1");
            assert!(
                w.review_read(&agent).is_some(),
                "{:?}",
                w.issues[&issue].stage
            );
            let terminal = TerminalId("t1".into());
            let mut fake = handle
                .fake
                .lock()
                .expect("fake")
                .clone()
                .prints("agent-usage", READING);
            let calls = fake.calls();
            let typed = fake.typed();
            let tells = || {
                typed.lock().expect("typed").iter().filter(|key| {
                    matches!(key, fake::Keyed::Send(t, text) if t == &terminal && text.contains("Give your verdict now"))
                }).count()
            };
            w.usage_programs = [(agent.clone(), usage_program(&agent.0))].into();
            w.apply(&Event::SettingSet {
                scope: Scope::Project(ProjectId::new("ankh")),
                role: Some(Role::Reviewer),
                key: "review_requests".into(),
                value: temet_work_core::settings::Value::Number(2),
                by: "person".into(),
            });
            let events = still(&mut part, &mut w, 1_000);
            assert!(
                !events
                    .iter()
                    .any(|e| matches!(e, Event::ReviewMetered { .. }))
            );
            assert_eq!(reads(&calls), 1);
            let report = |total: u64, at_ms: u64, step: Option<u64>| {
                let mut json: serde_json::Value = serde_json::from_str(READING).expect("reading");
                json["requests"] = serde_json::json!({"total":total,"at_ms":at_ms,"step":step});
                let _ = handle
                    .fake
                    .lock()
                    .expect("fake")
                    .clone()
                    .prints("agent-usage", &json.to_string());
            };
            let poll = |part: &mut Runners, w: &mut World, at_ms, total, step| {
                report(total, at_ms, step);
                let mut sends = 0;
                for event in due_here(part, w, at_ms).events {
                    for effect in w.apply_at(at_ms, &event) {
                        if matches!(effect, Effect::RequestVerdict { .. }) {
                            sends += 1;
                            assert_eq!(carry(part, &effect, w), Outcome::done());
                        }
                    }
                }
                sends
            };
            assert_eq!(poll(&mut part, &mut w, 61_000, 2, None), 0);
            assert!(w.issues[&issue].review_meters.is_empty());
            fake.work(&terminal);
            assert_eq!(poll(&mut part, &mut w, 121_000, 3, None), 1);
            assert_eq!(tells(), 0);
            assert_eq!(part.waiting(), 1);
            if expire {
                w.issues.get_mut(&issue).expect("issue").review_ok = true;
            }
            fake.unblock(&terminal);
            let events = still(&mut part, &mut w, 125_000);
            assert!(!events.iter().any(|e| matches!(
                e,
                Event::Told { .. } | Event::MessageHeard { .. } | Event::Briefed { .. }
            )));
            assert_eq!(part.waiting(), 0);
            assert_eq!(tells(), usize::from(!expire));
            report(8, 181_000, None);
            let later = still(&mut part, &mut w, 181_000);
            assert!(
                !later
                    .iter()
                    .any(|e| matches!(e, Event::ReviewMetered { .. }))
            );
            assert_eq!(reads(&calls), 4);
            assert_eq!(tells(), usize::from(!expire));
            if !expire {
                w.apply_at(
                    182_000,
                    &Event::ReviewFinished {
                        issue: issue.clone(),
                        round: 1,
                        verdict: temet_work_core::Verdict::Block {
                            points: vec!["mend the clock".into()],
                        },
                        failed: None,
                        open: None,
                        size: None,
                        opened: None,
                        took_ms: None,
                    },
                );
                w.apply_at(183_000, &pull_ready("7"));
                w.apply_at(
                    184_000,
                    &Event::ChecksFinished {
                        issue: issue.clone(),
                        passed: true,
                        failing: vec![],
                        on_main: vec![],
                    },
                );
                assert_eq!(w.review_read(&agent).expect("continued review").round, 2);
                if paused {
                    w.apply_at(185_000, &Event::Held);
                }
                let in_round = if paused { 3 } else { 0 };
                assert_eq!(
                    poll(&mut part, &mut w, 241_000, 11, Some(in_round)),
                    0,
                    "paused={paused}"
                );
                assert_eq!(tells(), 1, "paused={paused}");
                if paused {
                    w.apply_at(242_000, &Event::Resumed);
                }
                let total = if paused { 11 } else { 14 };
                assert_eq!(
                    poll(&mut part, &mut w, 301_000, total, Some(3)),
                    1,
                    "paused={paused}"
                );
                assert_eq!(tells(), 2, "paused={paused}");
                assert_eq!(
                    poll(&mut part, &mut w, 361_000, total + 1, Some(4)),
                    0,
                    "paused={paused}"
                );
                assert_eq!(tells(), 2, "paused={paused}");
                assert_eq!(reads(&calls), 7);
                let starts: Vec<_> = calls
                    .lock()
                    .expect("calls")
                    .iter()
                    .filter_map(|call| {
                        let fake::Call::Exec { program, .. } = call else {
                            return None;
                        };
                        program
                            .env
                            .iter()
                            .find(|(key, _)| key == "TEMET_WORK_REVIEW_STARTED_MS")
                            .map(|(_, value)| value.clone())
                    })
                    .collect();
                assert_eq!(starts, ["183000"; 3], "paused={paused}");
            }
        }
    }

    #[test]
    fn a_live_agents_session_is_read_once_a_minute_and_an_ended_agents_not_at_all() {
        assert_eq!(READ_USAGE_EVERY_MS, 60_000);
        let fake = FakeRunner::default().prints("agent-usage", READING);
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let agent = run(&mut part, &mut w, &["cat"]);
        due_here(&mut part, &w, 1_000);
        assert_eq!(reads(&calls), 0);
        w.usage_programs = [(agent.clone(), usage_program(&agent.0))].into();
        due_here(&mut part, &w, 1_000);
        assert_eq!(reads(&calls), 1);
        assert_eq!(
            part.readings()[&agent],
            Reading {
                context_tokens: 84_000,
                context_window: Some(200_000),
                total_tokens: 1_250_000,
                cost_cents: None,
                requests: None,
            }
        );
        for now in [1_001, 30_000, 60_999] {
            let Due { next_ms, .. } = part.due(&w, now);
            assert!(next_ms.is_some_and(|t| t <= 61_000), "{next_ms:?}");
            due_here(&mut part, &w, now);
        }
        assert_eq!(reads(&calls), 1);
        due_here(&mut part, &w, 61_000);
        assert_eq!(reads(&calls), 2);
        w.apply(&Event::AgentChanged {
            agent: agent.clone(),
            state: AgentState::Ended,
            lost: false,
        });
        due_here(&mut part, &w, 200_000);
        assert_eq!(reads(&calls), 2);
        assert!(part.readings().is_empty());
    }

    /// 27 November 2026 at 16:40 UTC, in milliseconds since 1970.
    const AT_1640: u64 = 1_795_797_600_000;

    fn work_account() -> Account {
        Account {
            runtime: "fake".into(),
            machine: MachineId::new(LOCAL),
            name: Some("work".into()),
        }
    }

    fn sign_in_program(folder: &str) -> Program {
        Program {
            argv: vec!["temet-work".into(), "signed-in".into(), "fake".into()],
            env: vec![("FAKE_HOME".into(), folder.into())],
        }
    }

    fn sign_in_checks(calls: &fake::Calls) -> usize {
        calls_of(calls)
            .iter()
            .filter(|c| c.contains("signed-in"))
            .count()
    }

    fn require_watch_plugin(w: &mut World) {
        w.apply(&Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        });
        w.apply(&Event::ProjectFileRead {
            project: ProjectId::new("ankh"),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(
                temet_work_core::flow::FILE.into(),
                "[[stage]]\nname='build'\ncheckout='worktree'\nplugins=['guild@watch']".into(),
            )]
            .into(),
        });
    }

    #[test]
    fn an_account_not_signed_in_is_a_problem_until_a_check_finds_it_signed_in_and_a_failed_check_never_says_so()
     {
        let fake = FakeRunner::default().prints(
            "signed-in",
            "{\"signed_in\":false,\"why\":\"fake says loggedIn is not true\"}\n",
        );
        let (calls, handle) = (fake.calls(), fake.clone());
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        run(&mut part, &mut w, &["cat"]);
        w.sign_in_programs = [(work_account(), sign_in_program("/home/vimes/.fake-work"))].into();
        due_here(&mut part, &w, AT_1640);
        assert_eq!(sign_in_checks(&calls), 1);
        assert_eq!(
            part.problem(),
            Some(format!(
                "account work (fake on local): not signed in: fake says loggedIn is not true; failed 1 time(s), next attempt at {} ms",
                AT_1640 + CHECK_SIGN_IN_EVERY_MS
            ))
        );
        let _ = handle.clone().prints("signed-in", "{\"signed_in\":true}\n");
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS - 1);
        assert_eq!(sign_in_checks(&calls), 1);
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS);
        assert_eq!(sign_in_checks(&calls), 2);
        assert_eq!(part.problem(), None);
        let _ = handle.prints("signed-in", "{\"signed_in\":false}\n");
        w.sign_in_programs = [(work_account(), sign_in_program("/home/vimes/.fake-new"))].into();
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS + 1);
        assert_eq!(sign_in_checks(&calls), 3);
        assert!(part.problem().is_some());
        w.sign_in_programs.clear();
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS + 2);
        assert_eq!(part.problem(), None);

        let fake = FakeRunner::default();
        let mut part = Runners::default();
        part.add(Box::new(fake.clone()));
        let mut w = world();
        require_watch_plugin(&mut w);
        let stage = w.flow_of(&ProjectId::new("ankh")).0;
        assert_eq!(stage.stages[0].plugins(), ["guild@watch"]);
        assert!(run_events(&mut part, &mut w, &["cat"]).is_empty());
        assert_eq!(part.plugin_waits.len(), 1);
        assert_eq!(sign_in_checks(&fake.calls()), 0);
        for (i, reply) in [
            r#"{"signed_in":true}"#,
            r#"{"signed_in":true,"plugins":[]}"#,
            r#"{"signed_in":true,"plugins":["guild@watch"]}"#,
        ]
        .into_iter()
        .enumerate()
        {
            let _ = fake.clone().prints("signed-in", reply);
            let now = AT_1640 + (i as u64) * CHECK_SIGN_IN_EVERY_MS;
            due_here(&mut part, &w, now);
            due_here(&mut part, &w, now + 1);
            assert_eq!(sign_in_checks(&fake.calls()), i + 1, "{reply}");
            let started = run_events(&mut part, &mut w, &["cat"])
                .iter()
                .filter(|e| matches!(e, Event::AgentStarted { .. }))
                .count();
            assert_eq!(started, usize::from(i == 2), "{reply}");
            assert_eq!(fake.starts().lock().unwrap().len(), started);
        }
        assert!(part.plugin_waits.is_empty());
        let mut launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f1")),
            )
            .unwrap();
        let folder = "/home/vimes/.fake-work";
        launch.account = Some(temet_work_core::model::AgentAccount {
            name: "work".into(),
            folder: folder.into(),
        });
        w.sign_in_programs
            .insert(work_account(), sign_in_program(folder));
        assert!(part.plugins_missing(&w, &launch, "fake"));
        due_here(&mut part, &w, AT_1640 + 2 * CHECK_SIGN_IN_EVERY_MS + 2);
        assert_eq!(sign_in_checks(&fake.calls()), 4);
        assert!(!part.plugins_missing(&w, &launch, "fake"));
        assert!(part.plugins_missing(&w, &launch, "hex"));
        launch.machine = MachineId::new("sto-lat");
        assert!(part.plugins_missing(&w, &launch, "fake"));
        launch.machine = MachineId::new(LOCAL);
        w.sign_in_programs
            .insert(work_account(), sign_in_program("/home/vimes/.fake-new"));
        assert!(part.plugins_missing(&w, &launch, "fake"));
        assert_eq!(fake.starts().lock().unwrap().len(), 1);

        let unreached = sign_in_found(Err(RunnerError::Unreached("no route to lancre".into())));
        let why = unreached.expect_err("a line");
        assert!(why.starts_with("cannot check the sign-in: "), "{why}");
        assert!(why.contains("lancre"), "{why}");
        let garbled = sign_in_found(Ok("usage: temet-work COMMAND\n".into())).expect_err("a line");
        assert!(
            garbled.starts_with("cannot check the sign-in: "),
            "{garbled}"
        );
        assert_eq!(sign_in_found(Ok("{\"signed_in\":true}\n".into())), Ok(None));
        assert_eq!(
            sign_in_found(Ok("{\"signed_in\":false}".into())),
            Err("not signed in".into())
        );
    }

    #[test]
    fn a_read_that_prints_nothing_drops_the_reading_and_one_that_fails_keeps_it() {
        let fake = FakeRunner::default().prints("agent-usage", READING);
        let handle = fake.clone();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let agent = run(&mut part, &mut w, &["cat"]);
        w.usage_programs = [(agent.clone(), usage_program(&agent.0))].into();
        due_here(&mut part, &w, 1_000);
        assert_eq!(part.readings().len(), 1);
        let handle = handle.exec_fails(RunnerError::Unreached("no route to lancre".into()));
        due_here(&mut part, &w, 61_000);
        assert_eq!(part.readings().len(), 1, "a failed read keeps the last one");
        let _ = handle.exec_works().prints("agent-usage", "");
        due_here(&mut part, &w, 121_000);
        assert!(part.readings().is_empty(), "nothing printed: no reading");
    }

    #[test]
    fn an_agent_on_another_machine_is_read_there_and_its_reading_reaches_the_view() {
        use temet_work_core::{Host, View};
        let fake = FakeRunner::default().prints("agent-usage", READING);
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        w.daemon_host = Some("omit".into());
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("lancre"),
            path: "/srv/lancre/ankh".into(),
            kind: Default::default(),
        });
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f2")),
            )
            .expect("launch");
        let agent = launch.agent.clone();
        let run = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
            panic!("not started");
        };
        for e in &events {
            w.apply(e);
        }
        /// Gives the program that reads each live agent's session, as the
        /// harness part does.
        struct Gives;
        impl Part for Gives {
            fn id(&self) -> &'static str {
                "gives"
            }
            fn usage_programs(&self, world: &World) -> BTreeMap<AgentId, Program> {
                world
                    .agents
                    .keys()
                    .map(|a| (a.clone(), usage_program(&a.0)))
                    .collect()
            }
        }
        let mut host = Host::new(w, vec![Box::new(part), Box::new(Gives)]);
        host.advance(1_000).expect("advance");
        host.advance(1_001).expect("advance");
        assert_eq!(
            calls_of(&calls)
                .iter()
                .filter(|c| c.contains("agent-usage"))
                .collect::<Vec<_>>(),
            [&format!(
                "exec on lancre: temet-work agent-usage fake --session-id {agent}"
            )]
        );
        let view = View::new(host.world(), host.problems());
        let shown = view
            .agents
            .iter()
            .find(|a| a.id == agent)
            .expect("the agent");
        assert_eq!(shown.machine.0, "lancre");
        assert_eq!(
            shown.context,
            Some(temet_work_core::view::Context {
                tokens: 84_000,
                window: Some(200_000)
            })
        );
        assert_eq!(shown.usage.map(|u| u.tokens), Some(1_250_000));
    }

    #[test]
    fn a_trust_that_fails_on_the_other_machine_fails_the_start_and_opens_no_terminal() {
        let fake = FakeRunner::default().exec_fails(RunnerError::Other(
            "temet-work exited 1: /Users/vimes/.claude.json is not a JSON object".into(),
        ));
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let why = "cannot trust /work on far: temet-work exited 1: /Users/vimes/.claude.json is \
                   not a JSON object";
        let outcome = run_on(&mut part, "far", Some(trust_far()));
        let Outcome::Done { events, .. } = &outcome else {
            panic!("{outcome:?}");
        };
        assert!(
            matches!(events.as_slice(), [
                Event::AgentStarted { agent, .. },
                Event::LaunchPending { .. },
                Event::AgentNotStarted { agent: not, why: said },
                Event::LaunchSettled { .. },
            ] if agent == not && said == why),
            "recorded as it was decided, then as not started: {events:?}"
        );
        assert_eq!(
            calls_of(&calls),
            ["exec on far: temet-work trust-folder fake /work"],
            "no terminal is started"
        );
    }

    /// The readers' folder of ankh on `far` in [`reader_on`]'s world: a worktree
    /// in its checkout.
    const ANKHS_READERS: &str = "/home/vimes/ankh/.claude/worktrees/readers";

    /// The worktrees folder of that checkout.
    const ANKHS_WORKTREES: &str = "/home/vimes/ankh/.claude/worktrees";

    /// The readers' folder of ankh on a machine with no checkout of it, and the
    /// folder the daemon kept readers' folders in before they went in checkouts.
    const EMPTY_READERS: &str = "/srv/readers/ankh";

    /// Asks `part` to start a reviewer of ankh#1 on `machine`, its folder trusted
    /// first, with readers in `/srv/readers` and a checkout of ankh,
    /// `/home/vimes/ankh`, on the machine `far` only.
    fn reader_on(part: &mut Runners, machine: &str) -> Outcome {
        reader_beside(part, machine, false)
    }

    /// [`reader_on`], with a first reviewer of ankh still running on `far` in
    /// its readers' folder when `live`.
    fn reader_beside(part: &mut Runners, machine: &str, live: bool) -> Outcome {
        let mut w = world();
        if live {
            w.apply(&Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: AgentId::new("reviewer-7"),
                group: GroupId::new("watch"),
                role: Role::Reviewer,
                issue: Some(IssueId::new("ankh", "1")),
                machine: MachineId::new("far"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            });
        }
        w.daemon_host = Some("omit".into());
        w.readers = Some("/srv/readers".into());
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new("far"),
            path: "/srv/worktrees/ankh/1".into(),
            kind: FolderKind::Worktree {
                checkout: "/home/vimes/ankh".into(),
            },
        });
        w.apply(&Event::SettingSet {
            scope: temet_work_core::settings::Scope::Task(IssueId::new("ankh", "1")),
            role: Some(Role::Reviewer),
            key: "machine".into(),
            value: temet_work_core::settings::Value::Text(machine.into()),
            by: "person".into(),
        });
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Reviewer,
                &IssueId::new("ankh", "1"),
                None,
            )
            .expect("launch");
        let folder = if machine == "far" {
            ANKHS_READERS
        } else {
            EMPTY_READERS
        };
        assert_eq!(launch.brief.folder, Some(PathBuf::from(folder)));
        let run = Effect::Run {
            launch: Box::new(launch),
            before: Some(Program {
                argv: ["temet-work", "trust-folder", "fake", folder]
                    .map(String::from)
                    .to_vec(),
                env: vec![],
            }),
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        carry(part, &run, &w)
    }

    /// The `sh -c` programs a fake was given: each one's machine, script and
    /// arguments.
    fn scripts_of(calls: &fake::Calls) -> Vec<(Option<String>, String, Vec<String>)> {
        calls
            .lock()
            .expect("calls")
            .iter()
            .filter_map(|c| match c {
                fake::Call::Exec { machine, program }
                    if program.argv.get(1).is_some_and(|a| a == "-c") =>
                {
                    Some((
                        machine.clone(),
                        program.argv[2].clone(),
                        program.argv[4..].to_vec(),
                    ))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_reader_on_a_machine_with_a_checkout_makes_the_readers_folder_its_worktree_and_elsewhere_uses_it_as_it_is()
     {
        let fake =
            FakeRunner::default().prints("-c", "done 0123456789abcdef0123456789abcdef01234567\n");
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = reader_on(&mut part, "far");
        assert!(
            matches!(&outcome, Outcome::Done { events, .. }
                if matches!(events.as_slice(), [Event::AgentStarted { .. }, Event::LaunchPending { .. }, Event::LaunchSettled { .. }])),
            "{outcome:?}"
        );
        let scripts = scripts_of(&calls);
        let [(machine, script, args), (cleaner, cleanup, cleaned)] = scripts.as_slice() else {
            panic!("{scripts:?}");
        };
        assert_eq!(machine.as_deref(), Some("far"));
        assert_eq!(
            args,
            &["/home/vimes/ankh", ANKHS_READERS, ANKHS_WORKTREES],
            "the readers' worktree, in the checkout's worktrees folder"
        );
        assert_eq!(cleaner.as_deref(), Some("far"));
        assert_eq!(
            cleaned,
            &["/home/vimes/ankh", EMPTY_READERS, "/srv/readers"],
            "with no other reader running, the old folder is removed"
        );
        assert!(cleanup.contains("worktree remove --force"), "{cleanup}");
        for step in [
            r#"git -C "$checkout" worktree add --detach "$path""#,
            r#"fetch_origin "$path""#,
            r#"git -C "$1" fetch --quiet origin"#,
            r#"git -C "$path" reset --quiet --hard "origin/$default""#,
            r#"git -C "$path" clean -fdq"#,
            r#"copy_instructions "$checkout" "$path""#,
        ] {
            assert!(script.contains(step), "{step} in {script}");
        }
        let said = calls_of(&calls);
        assert_eq!(said.len(), 4, "{said:?}");
        assert!(said[0].starts_with("exec on far: sh -c"), "{said:?}");
        assert!(said[1].starts_with("exec on far: sh -c"), "{said:?}");
        assert_eq!(
            said[2..],
            [
                format!("exec on far: temet-work trust-folder fake {ANKHS_READERS}"),
                "start on far".to_string()
            ]
        );
        assert!(part.old_readers_kept.is_empty());

        let fake = FakeRunner::default();
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = reader_on(&mut part, "uberwald");
        assert!(
            matches!(outcome, Outcome::Done { .. }),
            "with no checkout it runs in the folder as it is: {outcome:?}"
        );
        assert_eq!(
            calls_of(&calls),
            [
                format!("exec on uberwald: temet-work trust-folder fake {EMPTY_READERS}"),
                "start on uberwald".to_string()
            ]
        );
    }

    #[test]
    fn a_readers_folder_that_cannot_be_made_ready_starts_no_terminal_and_says_why() {
        let fake = FakeRunner::default().prints(
            "-c",
            "failed git fetch origin in /srv/readers/ankh exited 128\nfatal: no route to Uberwald\n",
        );
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = reader_on(&mut part, "far");
        let why = format!(
            "cannot prepare the readers' folder {ANKHS_READERS} on far: git fetch origin \
             in /srv/readers/ankh exited 128; its last lines: fatal: no route to Uberwald"
        );
        let why = why.as_str();
        assert!(
            matches!(&outcome, Outcome::Done { events, .. } if matches!(events.as_slice(), [
                Event::AgentStarted { .. },
                Event::LaunchPending { .. },
                Event::AgentNotStarted { why: said, .. },
                Event::LaunchSettled { .. },
            ] if said == why)),
            "{outcome:?}"
        );
        let said = calls_of(&calls);
        assert_eq!(said.len(), 1, "no trust and no terminal: {said:?}");
        assert_eq!(reader_on(&mut part, "far"), Outcome::Failed(why.into()));
        assert_eq!(calls_of(&calls).len(), 1);
        let outcome = run_on(&mut part, "far", None);
        assert!(
            matches!(&outcome, Outcome::Done { events, .. }
                if matches!(events.as_slice(), [Event::AgentStarted { .. }, Event::LaunchPending { .. }, Event::LaunchSettled { .. }])),
            "{outcome:?}"
        );
        assert_eq!(
            calls_of(&calls).last().map(String::as_str),
            Some("start on far")
        );
    }

    #[test]
    fn a_readers_worktree_is_removed_with_the_worktree_removal_script_on_its_machine() {
        let fake = FakeRunner::default().prints("-c", "done\n");
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        w.readers = Some("/srv/readers".into());
        let effect = Effect::RemoveReaders {
            project: ProjectId::new("ankh"),
            machine: MachineId::new("far"),
            checkout: "/home/vimes/ankh".into(),
            path: ANKHS_READERS.into(),
        };
        assert_eq!(carry(&mut part, &effect, &w), Outcome::done());
        let scripts = scripts_of(&calls);
        let [(machine, script, args)] = scripts.as_slice() else {
            panic!("{scripts:?}");
        };
        assert_eq!(machine.as_deref(), Some("far"));
        assert_eq!(args, &["/home/vimes/ankh", ANKHS_READERS, ANKHS_WORKTREES]);
        assert!(
            script.contains(r#"git -C "$checkout" worktree remove --force "$path""#),
            "{script}"
        );
    }

    #[test]
    fn a_second_reader_beside_a_live_one_refreshes_the_folder_and_removes_nothing() {
        let fake = FakeRunner::default().prints("-c", "done\n");
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = reader_beside(&mut part, "far", true);
        assert!(
            matches!(&outcome, Outcome::Done { events, .. }
                if matches!(events.as_slice(), [Event::AgentStarted { .. }, Event::LaunchPending { .. }, Event::LaunchSettled { .. }])),
            "{outcome:?}"
        );
        let scripts = scripts_of(&calls);
        let [(machine, script, args)] = scripts.as_slice() else {
            panic!("{scripts:?}");
        };
        assert_eq!(machine.as_deref(), Some("far"));
        assert_eq!(args, &["/home/vimes/ankh", ANKHS_READERS, ANKHS_WORKTREES]);
        assert!(
            script.contains(r#"&& ! worktree_of "$2" "$1"; then"#),
            "{script}"
        );
        let said = calls_of(&calls);
        assert_eq!(
            said[1..],
            [
                format!("exec on far: temet-work trust-folder fake {ANKHS_READERS}"),
                "start on far".to_string()
            ]
        );
    }

    #[test]
    fn a_refresh_that_fails_beside_a_live_reader_starts_it_as_the_folder_stands_and_holds_nothing_back()
     {
        let fake = FakeRunner::default().prints(
            "-c",
            "failed git fetch origin in /srv/readers/ankh exited 128\nfatal: index.lock exists\n",
        );
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = reader_beside(&mut part, "far", true);
        assert!(
            matches!(&outcome, Outcome::Done { events, .. }
                if matches!(events.as_slice(), [Event::AgentStarted { .. }, Event::LaunchPending { .. }, Event::LaunchSettled { .. }])),
            "{outcome:?}"
        );
        assert_eq!(
            calls_of(&calls).last().map(String::as_str),
            Some("start on far")
        );
        assert!(part.readers_unprepared.is_empty());
        let before = calls_of(&calls).len();
        let outcome = reader_on(&mut part, "far");
        assert!(
            !matches!(outcome, Outcome::Failed(_)),
            "no delay: {outcome:?}"
        );
        assert!(calls_of(&calls).len() > before);
    }

    fn env_of(start: &Start) -> BTreeMap<&str, &str> {
        start
            .program
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    #[test]
    fn an_agent_elsewhere_uses_ssh_and_a_local_one_overrides_the_runners_daemon_address() {
        let (starts, problem) = start_on("mac", Some("omit"));
        assert_eq!(problem, None);
        let env = env_of(&starts[0]);
        assert_eq!(starts[0].machine.as_deref(), Some("mac"));
        let socket = std::env::var("TEMET_WORK_SOCKET").unwrap_or_default();
        let address = format!("ssh://omit{socket}");
        assert_eq!(env.get("TEMET_WORK_DAEMON"), Some(&address.as_str()));
        assert!(!env.contains_key("TEMET_WORK_SOCKET"), "{env:?}");
        assert!(!env.contains_key("PATH"), "{env:?}");
        assert!(env.contains_key("TEMET_WORK_AGENT"));

        let (starts, problem) = start_on(LOCAL, Some("omit"));
        assert_eq!(problem, None);
        let env = env_of(&starts[0]);
        assert_eq!(starts[0].machine, None);
        assert_eq!(env.get("TEMET_WORK_DAEMON"), Some(&""), "{env:?}");
        assert!(env["PATH"].contains(':'), "{env:?}");
        assert!(env.contains_key("TEMET_WORK_AGENT"));

        let (starts, problem) = start_on("mac", None);
        assert!(starts.is_empty(), "no daemon_host, no start elsewhere");
        let why = problem.expect("a problem");
        assert!(
            why.contains("daemon_host") && why.contains("machine"),
            "{why}"
        );
    }

    #[test]
    fn each_secret_is_new_and_made_without_reading_a_file_and_its_digest_is_sha256_hex() {
        assert_eq!(
            digest("abc").0,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut secrets = Secrets {
            seed: Ok([7; 32]),
            made: 0,
        };
        let a = secrets.next().expect("secret");
        let b = secrets.next().expect("secret");
        assert_ne!(a, b);
        assert_eq!(a.len(), 64, "{a}");
        let mut other = Secrets {
            seed: Ok([8; 32]),
            made: 0,
        };
        assert_ne!(
            other.next().expect("secret"),
            a,
            "another seed, other secrets"
        );
        let mut broken = Secrets {
            seed: Err("/dev/urandom: gone".to_string()),
            made: 0,
        };
        assert_eq!(broken.next(), Err("/dev/urandom: gone".to_string()));
    }

    #[test]
    fn the_daemon_address_carries_its_socket_a_local_agent_its_path_and_a_relative_socket_is_refused()
     {
        assert_eq!(
            daemon_env(
                Some("omit"),
                Some("/run/user/1000/temet-work/daemon.sock"),
                None,
                None
            ),
            Ok(vec![(
                "TEMET_WORK_DAEMON".to_string(),
                "ssh://omit/run/user/1000/temet-work/daemon.sock".to_string()
            )])
        );
        let socket = Path::new("/run/user/1000/temet-work/daemon.sock");
        let env =
            daemon_env(None, None, Some(socket), Some(Path::new("/opt/watch/bin"))).expect("env");
        assert!(env.contains(&(DAEMON_VAR.to_string(), String::new())));
        let inherited = BTreeMap::from([
            (
                DAEMON_VAR.to_string(),
                "ssh://ankh/run/watch/daemon.sock".to_string(),
            ),
            (
                "TEMET_WORK_SOCKET".to_string(),
                "/run/stale.sock".to_string(),
            ),
        ]);
        for programs in [None, Some(Path::new("/opt/watch/bin"))] {
            let mut child = inherited.clone();
            child.extend(daemon_env(None, None, Some(socket), programs).expect("local"));
            assert_eq!(child[DAEMON_VAR], "", "programs={programs:?}");
            assert_eq!(child["TEMET_WORK_SOCKET"], socket.to_str().expect("path"));
        }
        assert!(
            env.contains(&(
                "TEMET_WORK_BIN".to_string(),
                "/opt/watch/bin/temet-work".to_string()
            )),
            "{env:?}"
        );
        assert!(
            env.iter()
                .any(|(k, v)| k == "PATH" && v.starts_with("/opt/watch/bin:")),
            "{env:?}"
        );
        let remote = daemon_env(
            Some("omit"),
            None,
            Some(socket),
            Some(Path::new("/opt/watch/bin")),
        )
        .expect("env");
        assert_eq!(
            remote,
            vec![(DAEMON_VAR.to_string(), "ssh://omit".to_string())]
        );
        assert!(
            remote.iter().all(|(k, _)| k != "TEMET_WORK_BIN"),
            "{remote:?}"
        );
        let why =
            daemon_env(Some("omit"), Some("daemon.sock"), Some(socket), None).expect_err("refused");
        assert!(
            why.contains("TEMET_WORK_SOCKET") && why.contains("absolute"),
            "{why}"
        );
        assert_eq!(
            daemon_env(None, Some("daemon.sock"), Some(socket), None).expect("local"),
            env.into_iter()
                .filter(|(k, _)| k != "PATH" && k != "TEMET_WORK_BIN")
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn every_agent_gets_a_secret_of_its_own_and_only_its_digest_is_recorded() {
        let mut w = world();
        w.daemon_host = Some("omit".into());
        let fake = FakeRunner::default();
        let starts = fake.starts();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let first = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f1")),
            )
            .expect("launch");
        let mut events = Vec::new();
        for (id, machine) in [
            ("author-1", LOCAL),
            ("reviewer-1", LOCAL),
            ("arbiter-1", "mac"),
        ] {
            let mut launch = first.clone();
            launch.agent = AgentId::new(id);
            launch.machine = MachineId::new(machine);
            let run = Effect::Run {
                launch: Box::new(launch),
                before: None,
                resume: None,
                program: Program {
                    argv: vec!["cat".into()],
                    env: vec![],
                },
                runtime: "fake".into(),
            };
            match carry(&mut part, &run, &w) {
                Outcome::Done { events: e, .. } => events.extend(e),
                other => panic!("{other:?}"),
            }
        }
        let starts = starts.lock().expect("starts").clone();
        let secrets: Vec<String> = starts
            .iter()
            .map(|s| env_of(s)[SECRET_VAR].to_string())
            .collect();
        for s in &starts {
            assert_eq!(env_of(s).get(PERSON_VAR), Some(&""), "{s:?}");
        }
        assert_eq!(starts[2].machine.as_deref(), Some("mac"));
        assert!(
            secrets
                .iter()
                .all(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())),
            "256 bits each"
        );
        let mut distinct = secrets.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 3, "three different secrets");
        let digests: Vec<Option<Digest>> = events
            .iter()
            .filter_map(|e| match e {
                Event::AgentStarted { secret_digest, .. } => Some(secret_digest.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            digests,
            secrets.iter().map(|s| Some(digest(s))).collect::<Vec<_>>()
        );
        let shown = format!("{events:?} {starts:?}");
        for secret in &secrets {
            assert!(!shown.contains(secret.as_str()), "{shown}");
        }
        assert!(shown.contains("<hidden>"), "{shown}");
    }

    /// The problem left once the author of ankh#1, which is being worked on,
    /// has ended: the issue needs a new one, and these tests build no part
    /// that starts one.
    const NEXT_AUTHOR: &str = "start a author on ankh#1";

    #[test]
    fn an_agent_at_a_prompt_is_a_problem_naming_agent_folder_and_prompt_until_it_goes() {
        use temet_work_core::Host;
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let agent = run(&mut part, &mut w, &["cat"]);
        let mut host = Host::new(w, vec![Box::new(part)]);
        host.advance(1).expect("advance");
        assert!(host.problems().is_empty(), "{:?}", host.problems());

        fake.lock()
            .expect("lock")
            .block(&TerminalId("t1".into()), "trust this folder");
        host.advance(2).expect("advance");
        let said = host.problems().values().cloned().collect::<Vec<_>>();
        assert_eq!(
            said,
            ["author-1 in . is blocked: trust this folder; the daemon cannot answer it"]
        );
        let text = temet_work_core::text::text(host.world(), host.problems());
        assert!(text.contains(&said[0]), "{text}");
        assert_eq!(agent.0, "author-1");

        fake.lock().expect("lock").unblock(&TerminalId("t1".into()));
        host.advance(3).expect("advance");
        assert!(host.problems().is_empty(), "{:?}", host.problems());

        fake.lock()
            .expect("lock")
            .block(&TerminalId("t1".into()), "trust this folder");
        host.advance(4).expect("advance");
        assert_eq!(host.problems().len(), 1);
        fake.lock()
            .expect("lock")
            .stop(&TerminalId("t1".into()))
            .expect("stop");
        host.advance(5).expect("advance");
        assert_eq!(
            host.problems().keys().collect::<Vec<_>>(),
            [NEXT_AUTHOR],
            "ended: its line goes"
        );
    }

    /// The line a Claude session's turn ended on at its usage limit, as the
    /// issue saw it.
    const LIMIT: &str = "You've hit your 5-hour limit · resets 5:40pm";

    /// 27 November 2026 at `hh:mm` in UTC, the zone tests run in, in
    /// milliseconds since 1970.
    fn nov27(hh: i8, mm: i8) -> u64 {
        let ms = jiff::tz::TimeZone::UTC
            .to_zoned_datetime(jiff::civil::date(2026, 11, 27).at(hh, mm, 0, 0))
            .expect("a time")
            .timestamp()
            .as_millisecond();
        u64::try_from(ms).expect("after 1970")
    }

    /// Puts ankh#1 in `stage` for the group `watch`, so its author is waited on.
    fn at_stage(w: &mut World, stage: temet_work_core::model::Stage) {
        let i = w.issues.get_mut(&IssueId::new("ankh", "1")).expect("there");
        i.stage = stage;
        i.group = Some(GroupId::new("watch"));
    }

    /// Moves ankh#1 on: its pull request has a new head at `now_ms`.
    fn move_on(w: &mut World, now_ms: u64) {
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.heads
                .insert(ProjectId::new("ankh"), format!("head-{now_ms}"));
        }
    }

    /// Polls at `now_ms`, with ankh#1 having moved on since the last poll, and applies what the
    /// part reports, which it returns.
    fn step(part: &mut Runners, w: &mut World, now_ms: u64) -> Vec<Event> {
        move_on(w, now_ms);
        still(part, w, now_ms)
    }

    /// Polls at `now_ms`, with nothing of ankh#1 moved, and applies what the part reports, which
    /// it returns.
    fn still(part: &mut Runners, w: &mut World, now_ms: u64) -> Vec<Event> {
        for e in w.quota_events(now_ms) {
            w.apply_at(now_ms, &e);
        }
        let events = due_here(part, w, now_ms).events;
        for e in &events {
            w.apply_at(now_ms, e);
        }
        events
    }

    fn screen_of(fake: &std::sync::Arc<std::sync::Mutex<FakeRunner>>) -> String {
        fake.lock()
            .expect("fake")
            .screen(&TerminalId("t1".into()))
            .expect("screen")
    }

    /// The lines of the first terminal that are exactly `continue`.
    fn continues(fake: &std::sync::Arc<std::sync::Mutex<FakeRunner>>) -> usize {
        screen_of(fake).lines().filter(|l| *l == CONTINUE).count()
    }

    /// Every event `host` applied since it was made: none of these tests ends
    /// a batch, so the host still holds them all.
    fn logged(host: &temet_work_core::Host) -> Vec<Event> {
        host.logged().iter().map(|(_, e)| e.clone()).collect()
    }

    #[test]
    fn an_agent_whose_turn_ends_in_an_error_is_a_problem_naming_agent_folder_and_line() {
        use temet_work_core::Host;
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let t1 = TerminalId("t1".into());
        run(&mut part, &mut w, &["claude"]);
        let mut host = Host::new(w, vec![Box::new(part)]);
        host.advance(nov27(16, 49)).expect("advance");
        assert!(host.problems().is_empty(), "{:?}", host.problems());

        fake.lock().expect("lock").end_in_error(&t1, LIMIT);
        host.advance(nov27(16, 50)).expect("advance");
        let said = host.problems().values().cloned().collect::<Vec<_>>();
        assert_eq!(
            said,
            [
                "author-1 in . stopped on an error: You've hit your 5-hour limit · resets 5:40pm; \
                 the daemon sends continue 15 min after it"
                    .to_string(),
                format!(
                    "{LIMIT}; retry after {} ms; recovery agent: none",
                    nov27(17, 5)
                )
            ]
        );
        let text = temet_work_core::text::text(host.world(), host.problems());
        assert!(
            text.contains(
                "author-1 on ankh#1: error: You've hit your 5-hour limit · resets 5:40pm (on local)"
            ),
            "{text}"
        );
        assert!(text.contains(&said[0]), "{text}");

        host.advance(nov27(17, 5)).expect("recovery");
        host.advance(nov27(17, 5) + 2_000).expect("working");
        fake.lock().expect("lock").unblock(&t1);
        host.advance(nov27(17, 6)).expect("advance");
        assert!(host.problems().is_empty(), "{:?}", host.problems());

        fake.lock()
            .expect("lock")
            .end_in_error(&t1, "API Error: 529 overloaded");
        host.advance(nov27(17, 7)).expect("advance");
        assert_eq!(
            host.problems().values().cloned().collect::<Vec<_>>(),
            [
                "author-1 in . stopped on an error: API Error: 529 overloaded; the daemon reminds \
                 it and stops it as it does an idle agent"
            ]
        );
        fake.lock().expect("lock").stop(&t1).expect("stop");
        host.advance(nov27(17, 8)).expect("advance");
        assert_eq!(
            host.problems().keys().collect::<Vec<_>>(),
            [NEXT_AUTHOR],
            "ended: its line goes"
        );
    }

    #[test]
    fn a_usage_limit_error_is_continued_15_minutes_later_without_a_new_start() {
        paused_then_continued("limit on the screen", "fake", LIMIT, |fake, t1| {
            fake.end_in_error(t1, LIMIT);
        });
    }

    #[test]
    fn an_agy_quota_error_pauses_its_account_and_is_continued_15_minutes_later() {
        for (name, line) in [
            (
                "individual quota",
                "Individual quota reached. Please upgrade your subscription to increase your \
                 limits. Resets in 70h8m33s.",
            ),
            (
                "model quota",
                "You have exhausted your quota on this model.",
            ),
        ] {
            paused_then_continued(&format!("{name} in the status"), "agy", line, |fake, t1| {
                fake.end_in_reported_error(t1, line);
            });
            paused_then_continued(&format!("{name} on the screen"), "agy", line, |fake, t1| {
                fake.end_in_error(t1, &format!("⚠ {line}\nError ID: 0000-1"));
            });
        }
    }

    /// Ends the turn of an author on `runtime` with `end`, and checks that the
    /// error `line` pauses the runtime's default account, and that the author is
    /// sent `continue` once, 15 minutes later. A failure names `case`.
    fn paused_then_continued(
        case: &str,
        runtime: &str,
        line: &str,
        end: impl FnOnce(&mut FakeRunner, &TerminalId),
    ) {
        use temet_work_core::Host;
        use temet_work_core::quota::Key;
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let author = run_with(&mut part, &mut w, Role::Author, runtime, &["lamp"])
            .into_iter()
            .find_map(|e| match e {
                Event::AgentStarted { agent, .. } => Some(agent),
                _ => None,
            })
            .expect("an agent started");
        let mut host = Host::new(w, vec![Box::new(part)]);
        end(&mut fake.lock().expect("lock"), &TerminalId("t1".into()));
        host.advance(nov27(16, 50)).expect("advance");
        assert_eq!(
            host.world().agents[&author].state,
            AgentState::Errored {
                line: line.into(),
                limit: true
            },
            "{case}"
        );
        let limited = screen_of(&fake);
        for minute in 51..=64 {
            host.advance(nov27(16, 0) + minute * 60_000)
                .expect("advance");
            assert_eq!(
                screen_of(&fake),
                limited,
                "{case}: typed at 16:00 + {minute} min"
            );
        }
        let account = Key::new(runtime, None);
        assert_eq!(
            host.world().quotas.keys().collect::<Vec<_>>(),
            [&account],
            "{case}"
        );
        let other = launch_of(host.world(), Role::Reviewer);
        let wait = |runtime: &str| host.world().launch_wait(&other, runtime, nov27(17, 4));
        let refused = wait(runtime).expect(case).reason;
        assert!(
            refused.starts_with(&format!("{account}: quota exhausted")),
            "{case}: {refused}"
        );
        assert_eq!(wait("another"), None, "{case}");
        host.advance(nov27(17, 5)).expect("advance");
        assert_eq!(screen_of(&fake), format!("{limited}\ncontinue"), "{case}");
        assert_eq!(
            host.world().agents[&author].state,
            AgentState::Working {
                doing: String::new()
            },
            "{case}"
        );
        assert!(
            host.problems().keys().all(|key| key.starts_with("quota ")),
            "{case}: {:?}",
            host.problems()
        );
        for minute in [6, 7, 9, 14] {
            host.advance(nov27(17, minute)).expect("advance");
        }
        assert_eq!(continues(&fake), 1, "{case}: once");
        let events = logged(&host);
        assert!(
            !events.iter().any(|e| matches!(
                e,
                Event::AgentStarted { .. }
                    | Event::AgentChanged {
                        state: AgentState::Ended,
                        ..
                    }
            )),
            "{case}: {events:?}"
        );
        assert!(
            events.contains(&Event::Continued {
                agent: author.clone(),
                due_ms: nov27(17, 5)
            }),
            "{case}: {events:?}"
        );
        let authors: Vec<&temet_work_core::model::Agent> = host
            .world()
            .agents
            .values()
            .filter(|a| a.role == Role::Author)
            .collect();
        assert_eq!(authors.len(), 1, "{case}");
        assert_eq!(authors[0].id, author, "{case}");
        assert_ne!(authors[0].state, AgentState::Ended, "{case}");
    }

    /// Marks ankh#1 as moved back to ready by a person now, after every agent
    /// started so far.
    fn moved_back(w: &mut World) {
        let at = w.applied + 1;
        let i = w.issues.get_mut(&IssueId::new("ankh", "1")).expect("there");
        i.moved = Some(temet_work_core::model::Moved {
            at,
            to: temet_work_core::model::Stage::Ready,
        });
    }

    #[test]
    fn a_fix_queued_for_an_author_before_a_move_is_dropped_not_typed() {
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test for a stopped clock".into()],
        };
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let mut part = runners();
        let asking = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        carry(&mut part, &fix, &w);
        assert_eq!(
            part.waiting(),
            1,
            "it waits while the author is at a prompt"
        );
        moved_back(&mut w);
        step(&mut part, &mut w, 0);
        assert_eq!(part.waiting(), 0, "dropped once the issue is moved");
        assert!(
            !part
                .screen(&asking.0)
                .expect("screen")
                .contains("stopped clock")
        );
    }

    #[test]
    fn an_author_started_before_a_move_is_not_continued_after_its_limit() {
        use temet_work_core::Host;
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        run(&mut part, &mut w, &["claude"]);
        moved_back(&mut w);
        let mut host = Host::new(w, vec![Box::new(part)]);
        fake.lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), LIMIT);
        host.advance(nov27(16, 50)).expect("advance");
        host.advance(nov27(17, 41)).expect("advance");
        host.advance(nov27(17, 45)).expect("advance");
        assert_eq!(continues(&fake), 0);
    }

    #[test]
    fn a_limit_whose_reset_is_days_ahead_is_continued_after_15_minutes_not_reminded() {
        use temet_work_core::Host;
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake.clone();
        run(&mut part, &mut w, &["claude"]);
        let mut host = Host::new(w, vec![Box::new(part)]);
        fake.lock().expect("lock").end_in_error(
            &TerminalId("t1".into()),
            "You've hit your weekly limit · resets Dec 14, 9am",
        );
        host.advance(nov27(11, 0)).expect("advance");
        assert_eq!(
            host.problems().values().cloned().collect::<Vec<_>>(),
            [
                "author-1 in . stopped on an error: You've hit your weekly limit · resets Dec 14, \
                 9am; the daemon sends continue 15 min after it"
                    .to_string(),
                format!(
                    "You\'ve hit your weekly limit · resets Dec 14, 9am; retry after {} ms; recovery agent: none",
                    nov27(11, 15)
                )
            ]
        );
        host.advance(nov27(11, 10)).expect("advance");
        assert_eq!((reminders(&handle), continues(&fake)), (0, 0));
        host.advance(nov27(11, 15)).expect("advance");
        assert_eq!((reminders(&handle), continues(&fake)), (0, 1));
    }

    #[test]
    fn an_error_that_is_not_a_limit_is_reminded_twice_then_stopped() {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let author = run(&mut part, &mut w, &["claude"]);
        fake.lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), "API Error: 529 overloaded");
        assert_eq!(
            step(&mut part, &mut w, 0),
            vec![Event::AgentChanged {
                agent: author.clone(),
                state: AgentState::Errored {
                    line: "API Error: 529 overloaded".into(),
                    limit: false
                },
                lost: false,
            }]
        );
        let minute = |n: u64| n * 60_000;
        let reminders = || screen_of(&fake).matches("still waiting on you").count();
        step(&mut part, &mut w, minute(9));
        assert_eq!(reminders(), 0, "not before remind_after");
        step(&mut part, &mut w, minute(10));
        assert_eq!(reminders(), 1);
        step(&mut part, &mut w, minute(20));
        assert_eq!(reminders(), 2);
        let ended = step(&mut part, &mut w, minute(30));
        assert!(
            ended.contains(&Event::AgentChanged {
                agent: author,
                state: AgentState::Ended,
                lost: false,
            }),
            "{ended:?}"
        );
        assert!(
            w.missing().start.iter().any(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
            )),
            "{:?}",
            w.missing()
        );
    }

    /// An idle author on ankh#1, waited on, reminded at 10 and 20 minutes, with
    /// a fix waiting for its busy input box, independently of stop failures.
    fn reminded_twice_with_a_fix_waiting() -> (World, Runners, Shared, AgentId) {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run_and_remind_twice(&mut part, &mut w, 0);
        assert_eq!(reminders(&handle), 2);
        handle
            .fake
            .lock()
            .expect("lock")
            .fail_sends(RunnerError::Busy);
        request_fix(&mut part, &mut w);
        assert_eq!(part.waiting(), 1);
        (w, part, handle, author)
    }

    /// Starts an idle author on ankh#1 and polls at `from_ms` and 10 and 20
    /// minutes later, so it is reminded twice, its stop due at 30 minutes.
    fn run_and_remind_twice(part: &mut Runners, w: &mut World, from_ms: u64) -> AgentId {
        let author = run(part, w, &["claude"]);
        for minute in [0, 10, 20] {
            step(part, w, from_ms + minute * 60_000);
        }
        author
    }

    /// The reminders the fake runner has typed so far.
    fn typed_reminders(handle: &Shared) -> usize {
        let typed = handle.fake.lock().expect("fake").typed();
        let typed = typed.lock().expect("typed");
        typed
            .iter()
            .filter(|k| {
                matches!(k, crate::fake::Keyed::Send(_, text) if text.contains("still waiting on you"))
            })
            .count()
    }

    /// The screens the part has read so far.
    fn screens_read(handle: &Shared) -> usize {
        handle.reads.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[test]
    fn peer_questions_pause_reminders_until_settled() {
        use temet_work_core::{Command, model::Stage};
        let issue = IssueId::new("ankh", "1");
        for case in [
            "answer",
            "failure",
            "no answer",
            "end before receipt",
            "busy",
        ] {
            let mut w = world();
            at_stage(&mut w, Stage::Working);
            let (mut part, handle) = shared();
            let author = run(&mut part, &mut w, &["cat"]);
            run_as(&mut part, &mut w, Role::Refiner, &["cat"]);
            let recipient = w.running(&issue, Role::Refiner).unwrap().id.clone();
            let calls = || {
                (
                    typed_reminders(&handle),
                    screens_read(&handle),
                    stops(&handle),
                )
            };
            let send = |w: &mut World, by: &AgentId, cmd| {
                let events = w.events(Some(by), &cmd).unwrap();
                assert_eq!(events.len(), 1);
                apply(w, &events);
            };
            let reply = |question| Command::Answer {
                issue: issue.clone(),
                question,
                text: "The first bell.".into(),
            };
            let minute = 60_000;
            let attempts = || handle.fake.lock().unwrap().send_attempts();
            let terminal = TerminalId("t1".into());
            let busy = case == "busy";
            still(&mut part, &mut w, 0);
            if busy {
                let due = part.due(&w, 10 * minute);
                apply(&mut w, &due.events);
                handle.fake.lock().unwrap().work(&terminal);
                for work in due.work {
                    let events = settle_all(&mut part, &w, 10 * minute, work);
                    apply(&mut w, &events);
                }
                assert_eq!(
                    (attempts(), typed_reminders(&handle), part.waiting()),
                    (1, 0, 1)
                );
            }
            for text in ["Which bell?", "Which shift?"] {
                send(
                    &mut w,
                    &author,
                    Command::Ask {
                        issue: issue.clone(),
                        role: "refiner".into(),
                        text: text.into(),
                    },
                );
            }
            if busy {
                handle.fake.lock().unwrap().unblock(&terminal);
            }
            for t in [11, 20, 30] {
                still(&mut part, &mut w, t * minute);
                assert_eq!(calls(), (0, 0, 0), "{case} at {t}");
                assert_eq!(
                    (attempts(), part.waiting()),
                    (usize::from(busy), 0),
                    "{case} at {t}"
                );
            }
            send(&mut w, &recipient, reply(1));
            still(&mut part, &mut w, 40 * minute);
            assert_eq!(calls(), (0, 0, 0), "{case}");
            let change = |state| Event::AgentChanged {
                agent: recipient.clone(),
                state,
                lost: false,
            };
            let failure = Event::MessageNotHeard {
                issue: issue.clone(),
                message: 2,
                why: "the clacks is down".into(),
            };
            match case {
                "answer" | "busy" => send(&mut w, &recipient, reply(2)),
                "failure" => {
                    w.apply(&failure);
                }
                "no answer" => {
                    w.apply(&Event::MessageHeard {
                        issue: issue.clone(),
                        message: 2,
                        agent: recipient.clone(),
                        resumed: false,
                    });
                    w.apply(&change(AgentState::Idle));
                    assert!(!w.reminds(&w.agents[&author]));
                    w.apply(&change(AgentState::Working {
                        doing: String::new(),
                    }));
                    w.apply(&change(AgentState::Idle));
                    assert!(
                        temet_work_core::text::questions(&w.issues[&issue], None)
                            .contains("without answering")
                    );
                }
                _ => {
                    w.apply(&change(AgentState::Ended));
                    assert_eq!(w.unheard(&issue, Role::Refiner).len(), 1);
                    assert!(!w.reminds(&w.agents[&author]));
                    w.apply(&failure);
                }
            }
            assert!(w.reminds(&w.agents[&author]), "{case}");
            for t in [41 * minute, 51 * minute - 1] {
                still(&mut part, &mut w, t);
                assert_eq!(calls(), (0, 0, 0), "{case} at {t}");
                assert_eq!(attempts(), usize::from(busy), "{case} at {t}");
            }
            still(&mut part, &mut w, 51 * minute);
            assert_eq!(calls(), (1, 0, 0), "{case}");
            assert_eq!(attempts(), 1 + usize::from(busy), "{case}");
        }
    }

    /// The questions to the arbiter among `events`.
    fn questions(events: &[Event]) -> Vec<&temet_work_core::model::Question> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::QuestionAsked { question, .. } => Some(question),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_agent_reminded_with_no_movement_since_its_last_reminder_has_its_last_reply_raised_as_a_question()
     {
        let minute = |n: u64| n * 60_000;
        let working = || {
            let mut w = world();
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            w
        };
        {
            let mut w = working();
            let (mut part, handle) = shared();
            let author = run(&mut part, &mut w, &["claude"]);
            still(&mut part, &mut w, 0);
            assert!(questions(&still(&mut part, &mut w, minute(10))).is_empty());
            assert_eq!((typed_reminders(&handle), screens_read(&handle)), (1, 0));
            let events = still(&mut part, &mut w, minute(20));
            let [question] = questions(&events)[..] else {
                panic!("not one question: {events:?}");
            };
            assert_eq!(
                (
                    question.n,
                    question.from.clone(),
                    question.from_role,
                    question.stall
                ),
                (1, author.clone(), Role::Author, true)
            );
            assert!(
                question
                    .text
                    .contains("author author-1 of ankh#1 has not moved it since its last reminder"),
                "{}",
                question.text
            );
            assert_eq!((typed_reminders(&handle), screens_read(&handle)), (1, 1));
            for at in [30, 31, 90] {
                let events = still(&mut part, &mut w, minute(at));
                assert!(
                    questions(&events).is_empty() && !ended(&events, &author),
                    "{events:?}"
                );
            }
            assert_eq!(
                (typed_reminders(&handle), screens_read(&handle)),
                (1, 1),
                "no reminder, stop or read while the question waits"
            );

            let ruling = temet_work_core::Command::Rule {
                issue: IssueId::new("ankh", "1"),
                approve: false,
                reason: "Go on with the plan.".into(),
                question: Some(1),
            };
            for e in w.events(None, &ruling).expect("ruled") {
                w.apply_at(minute(91), &e);
            }
            still(&mut part, &mut w, minute(92));
            let events = still(&mut part, &mut w, minute(102));
            assert!(questions(&events).is_empty(), "{events:?}");
            assert_eq!(
                (typed_reminders(&handle), screens_read(&handle)),
                (2, 1),
                "a stretch that raised its question once is then reminded as before"
            );
            still(&mut part, &mut w, minute(112));
            let stopped = still(&mut part, &mut w, minute(122));
            assert!(ended(&stopped, &author), "{stopped:?}");
            assert_eq!(typed_reminders(&handle), 3);
        }
        {
            let mut w = working();
            let (mut part, handle) = shared();
            run(&mut part, &mut w, &["claude"]);
            for at in [0, 10, 20] {
                assert!(questions(&step(&mut part, &mut w, minute(at))).is_empty());
            }
            assert_eq!(
                (typed_reminders(&handle), screens_read(&handle)),
                (2, 0),
                "a head pushed between reminders is movement"
            );
        }
        {
            let mut w = working();
            w.apply(&Event::QuestionAsked {
                issue: IssueId::new("ankh", "1"),
                question: temet_work_core::model::Question {
                    n: 1,
                    from: AgentId::new("author-9"),
                    from_role: Role::Author,
                    text: "May schema/ join my folders?".into(),
                    options: Vec::new(),
                    stall: false,
                    moved: 0,
                    ruled: None,
                },
            });
            let (mut part, handle) = shared();
            let events = run_as(&mut part, &mut w, Role::Arbiter, &["claude"]);
            assert!(
                matches!(
                    events.as_slice(),
                    [
                        Event::AgentStarted { .. },
                        Event::LaunchPending { .. },
                        Event::LaunchSettled { .. }
                    ]
                ),
                "{events:?}"
            );
            for at in [0, 10, 20] {
                assert!(questions(&still(&mut part, &mut w, minute(at))).is_empty());
            }
            assert_eq!(
                (typed_reminders(&handle), screens_read(&handle)),
                (2, 0),
                "the arbiter is reminded, never asked about"
            );
        }
        {
            let mut w = working();
            let (mut part, handle) = shared();
            let author = run(&mut part, &mut w, &["claude"]);
            handle
                .fake
                .lock()
                .expect("fake")
                .fail_screens(RunnerError::Other("no screen".into()), false);
            for at in [0, 10, 20] {
                assert!(questions(&still(&mut part, &mut w, minute(at))).is_empty());
            }
            assert_eq!(
                (typed_reminders(&handle), screens_read(&handle)),
                (2, 1),
                "a read that failed leaves the reminder"
            );
            let stopped = still(&mut part, &mut w, minute(30));
            assert!(ended(&stopped, &author), "{stopped:?}");
            assert_eq!(screens_read(&handle), 1);
        }
    }

    /// When the stop after the last reminder comes due for the agent of
    /// [`reminded_twice_with_a_fix_waiting`].
    const STOP_DUE: u64 = 30 * 60_000;

    /// What herdr-core's service answers when it cannot open its socket.
    const REFUSED: &str = "cannot reach herdr-core at /run/user/1000/herdr-core/default.sock: \
                           Connection refused (os error 111)";

    /// Makes the next stop fail without reaching the runner.
    fn refuse_stop_unreached(handle: &Shared) {
        handle
            .fake
            .lock()
            .expect("lock")
            .fail_next_stop(RunnerError::Unreached(REFUSED.into()));
    }

    const TIMED_OUT: &str = "the request timed out";
    const STILL_LIVE: &str = "t1 is still live after kill";

    /// Makes the next stop fail with `why`.
    fn refuse_stop(handle: &Shared, why: &str) {
        handle
            .fake
            .lock()
            .expect("lock")
            .fail_next_stop(RunnerError::Other(why.into()));
    }

    /// Polls `after_ms` after [`STOP_DUE`] and applies the events it returns.
    fn poll_after_due(part: &mut Runners, w: &mut World, after_ms: u64) -> Reported {
        let polled = due_here(part, w, STOP_DUE + after_ms);
        apply(w, &polled.events);
        polled
    }

    /// The problem line for a stop of `agent`'s terminal that failed with `why`.
    fn cannot_stop(agent: &AgentId, terminal: &str, why: &str) -> String {
        format!("cannot stop {agent}'s terminal {terminal}: {why}")
    }

    #[test]
    fn a_failed_stop_after_the_last_reminder_is_tried_once_a_minute_later_and_not_sooner() {
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        refuse_stop(&handle, TIMED_OUT);

        let polled = poll_after_due(&mut part, &mut w, 1_000);
        assert_eq!(stops(&handle), 1);
        assert!(!ended(&polled.events, &author), "{polled:?}");
        for after in (2..=60).step_by(2).map(|s| s * 1_000).chain([60_999]) {
            let polled = poll_after_due(&mut part, &mut w, after);
            assert_eq!(stops(&handle), 1, "tried again at {after} ms");
            assert!(!ended(&polled.events, &author), "at {after} ms: {polled:?}");
            assert!(part.screen(&author.0).is_ok(), "at {after} ms");
            assert_eq!(part.waiting(), 1, "at {after} ms");
            assert!(!starts_an_author(&w), "at {after} ms: {:?}", w.missing());
        }

        let polled = poll_after_due(&mut part, &mut w, 61_000);
        assert_eq!(stops(&handle), 2, "a minute after the first");
        assert_eq!(reminders(&handle), 2);
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert!(matches!(
            part.screen(&author.0),
            Err(RunnerError::Unknown(_))
        ));
        assert_eq!(part.waiting(), 0);
        assert!(starts_an_author(&w), "{:?}", w.missing());
    }

    #[test]
    fn a_failed_stop_after_the_last_reminder_backs_off_after_each_refusal() {
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        for why in [TIMED_OUT, STILL_LIVE, STILL_LIVE] {
            refuse_stop(&handle, why);
        }
        let tries = [1_000, 61_000, 181_000, 421_000];
        for after in (1..=541).step_by(2).map(|s| s * 1_000) {
            let polled = poll_after_due(&mut part, &mut w, after);
            let tried = tries.iter().filter(|t| after >= **t).count();
            assert_eq!(stops(&handle), tried, "at {after} ms");
            assert_eq!(
                ended(&polled.events, &author),
                after == 421_000,
                "at {after} ms: {polled:?}"
            );
            let why = match after {
                ..61_000 => Some(TIMED_OUT),
                61_000..421_000 => Some(STILL_LIVE),
                _ => None,
            };
            assert_eq!(
                polled.problem,
                why.map(|why| cannot_stop(&author, "t1", why)),
                "at {after} ms"
            );
        }
        assert!(starts_an_author(&w), "{:?}", w.missing());
    }

    #[test]
    fn a_failed_stop_after_the_last_reminder_is_a_runner_problem_until_the_stop_works() {
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        refuse_stop(&handle, TIMED_OUT);
        for after in [1_000]
            .into_iter()
            .chain((2..=60).step_by(2).map(|s| s * 1_000))
        {
            let polled = poll_after_due(&mut part, &mut w, after);
            assert_eq!(
                polled.problem,
                Some(cannot_stop(&author, "t1", TIMED_OUT)),
                "at {after} ms"
            );
        }
        let polled = poll_after_due(&mut part, &mut w, 61_000);
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert_eq!(polled.problem, None);

        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let first = run(&mut part, &mut w, &["claude"]);
        let second = run(&mut part, &mut w, &["claude"]);
        for minute in [0, 10, 20] {
            step(&mut part, &mut w, minute * 60_000);
        }
        refuse_stop(&handle, TIMED_OUT);
        refuse_stop(&handle, "t2 is still live after kill");
        *handle.problem.lock().expect("problem") = Some("cannot reach the core".into());
        assert_eq!(
            poll_after_due(&mut part, &mut w, 0).problem,
            Some(format!(
                "cannot reach the core; {}; {}",
                cannot_stop(&first, "t1", TIMED_OUT),
                cannot_stop(&second, "t2", "t2 is still live after kill")
            ))
        );
    }

    #[test]
    fn a_failed_stops_problem_clears_when_its_count_is_dropped() {
        use temet_work_core::model::Stage;
        let failed = || {
            let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
            refuse_stop(&handle, TIMED_OUT);
            let polled = poll_after_due(&mut part, &mut w, 1_000);
            assert_eq!(polled.problem, Some(cannot_stop(&author, "t1", TIMED_OUT)));
            (w, part, handle, author)
        };

        let (mut w, mut part, handle, _) = failed();
        at_stage(&mut w, Stage::InReview { round: 1 });
        assert_eq!(poll_after_due(&mut part, &mut w, 3_000).problem, None);
        assert_eq!(poll_after_due(&mut part, &mut w, 61_000).problem, None);
        assert_eq!(stops(&handle), 1);

        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = failed();
        handle.fake.lock().expect("lock").end_program(&t1);
        let polled = poll_after_due(&mut part, &mut w, 3_000);
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert_eq!(polled.problem, None);

        let (mut w, mut part, handle, author) = failed();
        handle.fake.lock().expect("lock").lose_to_shell(&t1);
        let polled = poll_after_due(&mut part, &mut w, 3_000);
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert!(!ended_lost(&polled.events, &author), "{polled:?}");
        assert!(w.agents[&author].ended_waited_on, "it uses a start");
        assert_eq!(polled.problem, None);

        let (mut w, mut part, handle, author) = failed();
        handle
            .fake
            .lock()
            .expect("lock")
            .fail_sends(RunnerError::Gone);
        let polled = poll_after_due(&mut part, &mut w, 3_000);
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert_eq!(polled.problem, None);
    }

    #[test]
    fn a_stop_after_the_last_reminder_answered_gone_or_unknown_ends_the_agent() {
        let t1 = TerminalId("t1".into());
        for answer in [RunnerError::Gone, RunnerError::Unknown(t1)] {
            let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
            handle
                .fake
                .lock()
                .expect("lock")
                .fail_next_stop(answer.clone());
            let polled = step(&mut part, &mut w, 30 * 60_000);
            assert!(ended(&polled, &author), "{answer:?}: {polled:?}");
            assert!(
                !ended_lost(&polled, &author),
                "{answer:?}: no loss was reported, so lost is false"
            );
            assert!(w.agents[&author].ended_waited_on, "{answer:?} uses a start");
            assert!(
                matches!(part.screen(&author.0), Err(RunnerError::Unknown(_))),
                "{answer:?}"
            );
            assert_eq!(part.waiting(), 0, "{answer:?}");
        }
    }

    /// An author on ankh#1, which does not wait on it, polled once at 0, and
    /// the loop's stop of it, which the runner fails with each of `refusals`
    /// in turn: the first try is made at once and answered with the first.
    fn stop_refused(refusals: &[RunnerError]) -> (World, Runners, Shared, AgentId, Effect) {
        let mut w = world();
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        step(&mut part, &mut w, 0);
        for why in refusals {
            handle
                .fake
                .lock()
                .expect("lock")
                .fail_next_stop(why.clone());
        }
        let stop = Effect::StopAgent {
            agent: author.clone(),
        };
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(refusals[0].to_string())
        );
        assert_eq!(stops(&handle), 1);
        (w, part, handle, author, stop)
    }

    fn timed_out() -> RunnerError {
        RunnerError::Other(TIMED_OUT.into())
    }

    #[test]
    fn stop_agent_that_fails_is_tried_again_after_a_minute() {
        let (mut w, mut part, handle, author, stop) = stop_refused(&[timed_out()]);
        assert!(!ended(&step(&mut part, &mut w, 30_000), &author));
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(TIMED_OUT.into())
        );
        assert!(!ended(&step(&mut part, &mut w, 59_999), &author));
        assert_eq!(stops(&handle), 1, "not tried again within the minute");
        assert!(part.screen(&author.0).is_ok(), "it keeps its terminal");

        let events = step(&mut part, &mut w, 60_000);
        assert_eq!(stops(&handle), 2);
        assert_eq!(
            events,
            [Event::AgentChanged {
                agent: author.clone(),
                state: AgentState::Ended,
                lost: false,
            }]
        );
        assert_eq!(w.agents[&author].state, AgentState::Ended);
        for at in [62_000, 120_000, 180_000, 240_000] {
            assert_eq!(step(&mut part, &mut w, at), [], "at {at} ms");
        }
        assert_eq!(stops(&handle), 2);
    }

    /// An author on ankh#1 while it is worked on, so the issue waits on it,
    /// stopped by a person at 0 ms: the stop the loop asks for at once fails
    /// with each of `refusals` in turn.
    fn persons_stop_refused(refusals: &[RunnerError]) -> (World, Runners, Shared, AgentId) {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        step(&mut part, &mut w, 0);
        assert!(w.waiting_on(&w.agents[&author]), "before the stop");
        for why in refusals {
            handle
                .fake
                .lock()
                .expect("lock")
                .fail_next_stop(why.clone());
        }
        let asked = w.apply(&Event::AgentStoppedByPerson {
            agent: author.clone(),
        });
        let stop = Effect::StopAgent {
            agent: author.clone(),
        };
        assert_eq!(asked, std::slice::from_ref(&stop));
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(refusals[0].to_string())
        );
        (w, part, handle, author)
    }

    #[test]
    fn persons_failed_stop_backs_off_until_it_works() {
        let (mut w, mut part, handle, author) = persons_stop_refused(&[timed_out(), timed_out()]);
        let stop = Effect::StopAgent {
            agent: author.clone(),
        };
        assert_eq!(w.missing().start, std::slice::from_ref(&stop));
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(TIMED_OUT.into())
        );
        assert_eq!(stop.describe(), "stop author-1");
        assert!(!ended(&step(&mut part, &mut w, 59_999), &author));
        assert_eq!(stops(&handle), 1, "not tried again within the minute");
        assert!(!ended(&step(&mut part, &mut w, 60_000), &author));
        assert_eq!(stops(&handle), 2, "tried at the minute, and refused");
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(TIMED_OUT.into())
        );
        assert!(!ended(&step(&mut part, &mut w, 179_999), &author));
        assert_eq!(stops(&handle), 2);
        let events = step(&mut part, &mut w, 180_000);
        assert_eq!(stops(&handle), 3);
        assert!(ended(&events, &author), "{events:?}");
        assert!(
            matches!(part.screen(&author.0), Err(RunnerError::Unknown(_))),
            "its terminal is stopped and removed"
        );
        let a = &w.agents[&author];
        assert!(!a.ended_waited_on, "it did not give up: no start is used");
        for at in [180_000, 240_000] {
            assert_eq!(step(&mut part, &mut w, at), [], "at {at} ms");
        }
        assert_eq!(stops(&handle), 3);
    }

    fn preservation_counts(handle: &Shared) -> (usize, usize, usize) {
        let fake = handle.fake.lock().expect("fake").clone();
        let reads = fake
            .calls()
            .lock()
            .expect("calls")
            .iter()
            .filter(|call| {
                matches!(call, fake::Call::Exec { program, .. }
                if program.argv.get(3).is_some_and(|s| s == unpushed::SCRIPT_NAME))
            })
            .count();
        let tells = fake
            .typed()
            .lock()
            .expect("typed")
            .iter()
            .filter(|key| {
                matches!(key,
                    fake::Keyed::Send(_,text) if text.contains("Commit and push your changes")
                )
            })
            .count();
        (reads, tells, stops(handle))
    }

    #[test]
    fn unpushed_work_gets_one_tell_and_no_timer_reads_before_a_push_or_the_deadline() {
        let minute = 60_000;
        for case in [
            "clean",
            "pushed",
            "timeout",
            "dirty",
            "early push",
            "reminder lost claim",
            "still dirty",
            "person",
            "failed stop",
        ] {
            let mut w = world();
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            let (mut part, handle) = shared();
            if case == "reminder lost claim" {
                claim_issues(&mut w);
            }
            let author = run_and_remind_twice(&mut part, &mut w, 0);
            let terminal = TerminalId("t1".into());
            let report = match case {
                "clean" => "unpushed 0 0 0 0 old",
                "dirty" | "early push" | "still dirty" => "unpushed 0 2 0 1 old",
                _ => "unpushed 0 0 1 0 head-2400000",
            };
            let mut fake = handle
                .fake
                .lock()
                .expect("fake")
                .clone()
                .prints(unpushed::SCRIPT_NAME, report);
            if matches!(case, "early push" | "reminder lost claim") {
                let at = 30 * minute;
                move_on(&mut w, at);
                let due = part.due(&w, at);
                apply(&mut w, &due.events);
                let mut work = due.work.into_iter();
                let read = work.next().expect("checkout read");
                for other in work {
                    let events = settle_all(&mut part, &w, at, other);
                    apply(&mut w, &events);
                }
                if case == "reminder lost claim" {
                    transfer_claim(&mut w);
                    assert!(!w.let_go().is_empty());
                    assert!(settle_all(&mut part, &w, at, read).is_empty());
                    assert!(part.unpushed.is_empty());
                    assert_eq!(preservation_counts(&handle), (1, 0, 0));
                    continue;
                }
                let Outcome::Later { work, .. } = part.settled(read.wait(), &w, at) else {
                    panic!("send the push request")
                };
                let sent = work.wait();
                let _ = fake.prints(unpushed::SCRIPT_NAME, "unpushed 0 0 0 0 new");
                let turn = still(&mut part, &mut w, at + 1);
                assert!(turn.iter().any(|e| matches!(e, Event::AgentChanged {
                    agent, state: AgentState::Idle, ..
                } if agent == &author)));
                assert_eq!(preservation_counts(&handle), (1, 1, 0));
                assert_eq!(part.settled(sent, &w, at + 2), Outcome::done());
                assert!(ended(&still(&mut part, &mut w, at + 3), &author));
                assert_eq!(preservation_counts(&handle), (2, 1, 1));
                continue;
            }
            fake.keep_working(&terminal);
            let events = step(&mut part, &mut w, 30 * minute);
            if case == "clean" {
                assert!(ended(&events, &author));
                assert_eq!(preservation_counts(&handle), (1, 0, 1), "{case}");
                continue;
            }
            assert_eq!(preservation_counts(&handle), (1, 1, 0), "{case}");
            assert!(screen_of(&handle.fake).contains("30 minutes"));
            if case.starts_with("dirty") || case == "still dirty" {
                assert!(screen_of(&handle.fake).contains("2 uncommitted files"));
            }
            for t in [31, 33, 37, 39] {
                still(&mut part, &mut w, t * minute);
                assert_eq!(preservation_counts(&handle), (1, 1, 0), "{case} at {t}");
            }
            let (events, counts) = match case {
                "pushed" => (step(&mut part, &mut w, 40 * minute), (1, 1, 1)),
                "person" => {
                    let effects = w.apply(&Event::AgentStoppedByPerson {
                        agent: author.clone(),
                    });
                    let Outcome::Done { events, .. } = carry(&mut part, &effects[0], &w) else {
                        panic!("person's stop")
                    };
                    (events, (1, 1, 1))
                }
                "dirty" | "still dirty" => {
                    if case == "dirty" {
                        w.issues
                            .get_mut(&IssueId::new("ankh", "1"))
                            .unwrap()
                            .branches
                            .insert(ProjectId::new("ankh"), "lanterns".into());
                        let _ = fake
                            .clone()
                            .prints(unpushed::SCRIPT_NAME, "unpushed 0 0 0 0 new");
                    }
                    fake.unblock(&terminal);
                    if case == "still dirty" {
                        let mut between = fake.updates().pop().expect("turn ended");
                        assert_eq!(between.status, Status::Between);
                        between.turns = Some(part.turns[&author.0]);
                        handle.updates.lock().unwrap().push(between);
                    }
                    let turn = step(&mut part, &mut w, 40 * minute);
                    if case == "dirty" {
                        (turn, (2, 1, 1))
                    } else {
                        assert_eq!(preservation_counts(&handle), (2, 1, 0));
                        fake.unblock(&terminal);
                        still(&mut part, &mut w, 40 * minute + 1);
                        assert_eq!(preservation_counts(&handle), (2, 1, 0));
                        still(&mut part, &mut w, 60 * minute - 1);
                        assert_eq!(preservation_counts(&handle), (2, 1, 0));
                        (still(&mut part, &mut w, 60 * minute), (2, 1, 1))
                    }
                }
                "failed stop" => {
                    fake.fail_next_stop(RunnerError::Unreached("no clacks".into()));
                    still(&mut part, &mut w, 60 * minute);
                    assert_eq!(preservation_counts(&handle), (1, 1, 1));
                    still(&mut part, &mut w, 61 * minute - 1);
                    assert_eq!(preservation_counts(&handle), (1, 1, 1));
                    (still(&mut part, &mut w, 61 * minute), (1, 1, 2))
                }
                _ => {
                    still(&mut part, &mut w, 60 * minute - 1);
                    assert_eq!(preservation_counts(&handle), (1, 1, 0));
                    (still(&mut part, &mut w, 60 * minute), (1, 1, 1))
                }
            };
            assert!(ended(&events, &author), "{case}: {events:?}");
            assert_eq!(preservation_counts(&handle), counts, "{case}");
            assert!(part.unpushed.is_empty());
        }
    }

    fn claim_issues(w: &mut World) {
        w.claims = Some(temet_work_core::Claims {
            daemon: "lancre".into(),
            issues: w.issues.keys().cloned().collect(),
            ..Default::default()
        });
    }

    fn transfer_claim(w: &mut World) {
        let claims = w.claims.as_mut().unwrap();
        let issue = claims.issues.pop_first().unwrap();
        claims
            .others
            .insert(temet_work_core::Stream::Issue(issue), "ankh".into());
    }

    #[test]
    fn unpushed_work_delays_loop_stops_but_a_person_or_zero_wait_skips_the_read() {
        for case in [
            "clean",
            "person",
            "disabled",
            "waiting",
            "interrupted",
            "transfer clean",
            "transfer dirty",
        ] {
            let mut w = world();
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            let (mut part, handle) = shared();
            let issue = IssueId::new("ankh", "1");
            let transfer = case.starts_with("transfer");
            if transfer {
                claim_issues(&mut w);
            }
            let author = run(&mut part, &mut w, &["cat"]);
            let stop = Effect::StopAgent {
                agent: author.clone(),
            };
            let mut fake = handle.fake.lock().expect("fake").clone().prints(
                unpushed::SCRIPT_NAME,
                match case {
                    "clean" | "transfer clean" => "unpushed 0 0 0 0 old",
                    "transfer dirty" => "unpushed 0 1 0 0 old",
                    _ => "unpushed 0 0 1 0 next",
                },
            );
            w.apply(&Event::SettingSet {
                scope: Scope::Task(issue),
                role: None,
                key: "unpushed_wait".into(),
                value: temet_work_core::settings::Value::Number(if case == "disabled" {
                    0
                } else {
                    1
                }),
                by: "person".into(),
            });
            if transfer {
                transfer_claim(&mut w);
                assert!(!w.looks_after(&author));
                assert_eq!(w.let_go(), std::slice::from_ref(&stop));
                fake.keep_working(&TerminalId("t1".into()));
                let Outcome::Later { work, .. } = part.carry_out(&stop, &w, 0) else {
                    panic!("initial read")
                };
                still(&mut part, &mut w, 10_000);
                assert_eq!(carry(&mut part, &w.let_go()[0], &w), Outcome::done());
                let events = settle_all(&mut part, &w, 10_000, work);
                if case == "transfer clean" {
                    assert!(ended(&events, &author));
                    assert_eq!(preservation_counts(&handle), (1, 0, 1));
                } else {
                    assert!(!ended(&events, &author));
                    for at in [20_000, 59_999] {
                        still(&mut part, &mut w, at);
                        assert_eq!(carry(&mut part, &w.let_go()[0], &w), Outcome::done());
                        assert_eq!(preservation_counts(&handle), (1, 1, 0), "at {at}");
                    }
                    assert!(ended(&still(&mut part, &mut w, 60_000), &author));
                    assert_eq!(preservation_counts(&handle), (1, 1, 1));
                }
                assert!(part.unpushed.is_empty());
                continue;
            }
            if case == "waiting" {
                moved_back(&mut w);
                w.apply(&Event::Held);
            }
            let mut pending = None;
            if case == "interrupted" {
                let Outcome::Later { work, .. } = part.carry_out(&stop, &w, 0) else {
                    panic!("read")
                };
                pending = Some(work);
            }
            if matches!(case, "person" | "interrupted") {
                w.apply(&Event::AgentStoppedByPerson {
                    agent: author.clone(),
                });
            }
            let Outcome::Done { events, .. } = carry(&mut part, &stop, &w) else {
                panic!("stop")
            };
            if case == "waiting" {
                assert!(!ended(&events, &author));
                assert!(screen_of(&handle.fake).contains("in 1 minute."));
                assert!(matches!(carry(&mut part, &stop, &w), Outcome::Done { .. }));
                assert_eq!(preservation_counts(&handle), (1, 1, 0));
                let due = still(&mut part, &mut w, 60_000);
                assert!(ended(&due, &author));
                assert_eq!(preservation_counts(&handle), (1, 1, 1));
            } else {
                assert!(ended(&events, &author), "{case}: {events:?}");
                if let Some(work) = pending {
                    assert!(settle_all(&mut part, &w, 1, work).is_empty());
                }
                let reads = usize::from(matches!(case, "clean" | "interrupted"));
                assert_eq!(preservation_counts(&handle), (reads, 0, 1), "{case}");
            }
            assert!(part.unpushed.is_empty());
        }
    }

    #[test]
    fn persons_stop_that_works_ends_the_agent_and_removes_its_terminal() {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        let asked = w.apply(&Event::AgentStoppedByPerson {
            agent: author.clone(),
        });
        let [stop] = asked.as_slice() else {
            panic!("{asked:?}");
        };
        let Outcome::Done { events, .. } = carry(&mut part, stop, &w) else {
            panic!("not stopped");
        };
        assert!(ended(&events, &author), "{events:?}");
        assert_eq!(stops(&handle), 1);
        assert!(matches!(
            part.screen(&author.0),
            Err(RunnerError::Unknown(_))
        ));
    }

    #[test]
    fn persons_stop_types_nothing_more_into_the_agent_while_its_stop_keeps_failing() {
        let issue = IssueId::new("ankh", "1");
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let (mut part, handle) = shared();
        let terminals = handle.fake.clone();
        let author = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        w.issues.get_mut(&issue).expect("there").told = false;
        let fix = Effect::RequestFix {
            issue: issue.clone(),
            points: vec!["no test for a stopped clock".into()],
        };
        carry(&mut part, &fix, &w);
        assert_eq!(
            part.waiting(),
            1,
            "it waits while the author is at a prompt"
        );
        handle
            .fake
            .lock()
            .expect("lock")
            .fail_next_stop(timed_out());
        w.apply(&Event::AgentStoppedByPerson {
            agent: author.clone(),
        });
        let stop = Effect::StopAgent {
            agent: author.clone(),
        };
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(TIMED_OUT.into())
        );
        assert!(!w.missing().start.contains(&fix), "{:?}", w.missing());
        terminals
            .lock()
            .expect("lock")
            .unblock(&TerminalId("t1".into()));
        for (minutes, refuse) in [(0, false), (11, true), (21, true), (31, true)] {
            if refuse {
                handle
                    .fake
                    .lock()
                    .expect("lock")
                    .fail_next_stop(timed_out());
            }
            let polled = step(&mut part, &mut w, minutes * 60_000);
            assert!(
                !polled.iter().any(|e| matches!(e, Event::Told { .. })),
                "{polled:?}"
            );
        }
        let screen = screen_of(&terminals);
        assert!(!screen.contains("stopped clock"), "{screen}");
        assert!(!screen.contains("still waiting on you"), "{screen}");
        assert_eq!(continues(&terminals), 0);
        assert_eq!(part.waiting(), 0, "what waited for it is dropped");
    }

    #[test]
    fn a_refused_stop_of_the_loops_or_a_persons_answered_gone_or_unknown_at_the_minute_ends_the_agent()
     {
        for person in [false, true] {
            for answer in [
                RunnerError::Gone,
                RunnerError::Unknown(TerminalId("t1".into())),
            ] {
                let case = format!(
                    "{} stop, {answer:?}",
                    if person { "a person's" } else { "the loop's" }
                );
                let refusals = [timed_out(), answer];
                let (mut w, mut part, handle, author) = if person {
                    persons_stop_refused(&refusals)
                } else {
                    let (w, part, handle, author, _) = stop_refused(&refusals);
                    (w, part, handle, author)
                };
                let events = step(&mut part, &mut w, 60_000);
                assert_eq!(stops(&handle), 2, "{case}");
                assert!(ended(&events, &author), "{case}: {events:?}");
                assert!(
                    matches!(part.screen(&author.0), Err(RunnerError::Unknown(_))),
                    "{case}: its terminal is dropped"
                );
                for at in [62_000, 120_000, 180_000] {
                    assert_eq!(step(&mut part, &mut w, at), [], "{case} at {at} ms");
                }
                assert_eq!(stops(&handle), 2, "{case}: no more tries");
            }
        }
    }

    #[test]
    fn stop_agent_retry_is_dropped_once_the_issue_waits_on_the_agent_again() {
        let (mut w, mut part, handle, author, _) = stop_refused(&[timed_out()]);
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        for at in [60_000, 120_000, 180_000] {
            assert!(!ended(&step(&mut part, &mut w, at), &author), "at {at} ms");
        }
        assert_eq!(stops(&handle), 1, "no retry");
        assert!(part.screen(&author.0).is_ok());
    }

    #[test]
    fn stop_agent_loss_after_a_refused_try_is_lost_only_when_the_try_reached_nothing() {
        let t1 = TerminalId("t1".into());
        for (refusal, lost) in [
            (timed_out(), false),
            (RunnerError::Unreached(REFUSED.into()), true),
        ] {
            let (mut w, mut part, handle, author, _) = stop_refused(std::slice::from_ref(&refusal));
            handle.fake.lock().expect("lock").lose_to_shell(&t1);
            let events = step(&mut part, &mut w, 2_000);
            let end = Event::AgentChanged {
                agent: author.clone(),
                state: AgentState::Ended,
                lost,
            };
            assert!(events.contains(&end), "{refusal:?}: {events:?}");
        }
    }

    #[test]
    fn stop_agent_of_an_old_author_whose_issue_works_in_another_folder_is_tried_once_a_minute() {
        let mut w = world();
        w.apply(&Event::FolderAdded {
            folder: FolderId::new("f2"),
            project: ProjectId::new("ankh"),
            machine: MachineId::new(LOCAL),
            path: "./f2".into(),
            kind: Default::default(),
        });
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.folder = Some(FolderId::new("f2"));
        }
        assert!(!w.waiting_on(&w.agents[&author]));
        step(&mut part, &mut w, 0);
        refuse_stop(&handle, TIMED_OUT);
        let stop = Effect::StopAgent {
            agent: author.clone(),
        };
        let asked = |w: &World| w.missing().start.contains(&stop);
        for at in (0..=58).step_by(2).map(|s| s * 1_000) {
            if at > 0 {
                assert!(!ended(&step(&mut part, &mut w, at), &author), "at {at} ms");
            }
            assert!(asked(&w), "at {at} ms");
            assert_eq!(
                carry(&mut part, &stop, &w),
                Outcome::Failed(TIMED_OUT.into()),
                "at {at} ms"
            );
        }
        assert_eq!(stops(&handle), 1, "tried once in the minute");
        assert!(ended(&step(&mut part, &mut w, 60_000), &author));
        assert_eq!(stops(&handle), 2);
        assert!(!asked(&w));
    }

    #[test]
    fn stop_agent_retry_that_fails_again_doubles_its_wait() {
        let still_live = RunnerError::Other(STILL_LIVE.into());
        let (mut w, mut part, handle, author, stop) =
            stop_refused(&[timed_out(), still_live.clone()]);
        assert!(!ended(&step(&mut part, &mut w, 60_000), &author));
        assert_eq!(stops(&handle), 2);
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(STILL_LIVE.into())
        );
        step(&mut part, &mut w, 90_000);
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(STILL_LIVE.into())
        );
        assert!(!ended(&step(&mut part, &mut w, 179_999), &author));
        assert_eq!(stops(&handle), 2);
        assert!(ended(&step(&mut part, &mut w, 180_000), &author));
        assert_eq!(stops(&handle), 3);
    }

    #[test]
    fn a_loss_after_the_polls_update_read_ends_the_agent_lost_at_its_last_reminder_stop() {
        let t1 = TerminalId("t1".into());
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        for minute in [0, 10, 20] {
            step(&mut part, &mut w, minute * 60_000);
        }
        assert_eq!(reminders(&handle), 2);
        *handle.lose_after_read.lock().expect("lock") = Some(t1.clone());
        let polled = step(&mut part, &mut w, STOP_DUE);
        assert!(ended_lost(&polled, &author), "{polled:?}");
        let calls = handle.fake.lock().expect("fake").calls();
        assert_eq!(
            calls
                .lock()
                .expect("calls")
                .iter()
                .find(|call| matches!(call, fake::Call::Stop(_))),
            Some(&fake::Call::Stop(t1)),
            "its terminal, the shell, is stopped"
        );
        assert_eq!(stops(&handle), 1);
        let a = &w.agents[&author];
        assert!(!a.ended_waited_on, "it does not use up a start");
        assert!(a.lost_waited_on, "it counts toward the lost limit");
        assert!(starts_an_author(&w), "{:?}", w.missing());
        assert_eq!(step(&mut part, &mut w, STOP_DUE + 2_000), vec![]);
        assert_eq!(stops(&handle), 1, "stopped once");
    }

    /// Whether `agent` has ended as an ordinary end that uses a start: by
    /// `events`, and as the world records it.
    fn ended_using_a_start(w: &World, events: &[Event], agent: &AgentId) -> bool {
        let a = &w.agents[agent];
        ended(events, agent) && !ended_lost(events, agent) && a.ended_waited_on && !a.lost_waited_on
    }

    /// Whether `agent` has ended as lost, using no start.
    fn ended_lost_using_no_start(w: &World, events: &[Event], agent: &AgentId) -> bool {
        let a = &w.agents[agent];
        ended_lost(events, agent) && !ended(events, agent) && !a.ended_waited_on && a.lost_waited_on
    }

    #[test]
    fn an_author_lost_after_its_refused_last_reminder_stop_three_times_leaves_no_fourth_to_start() {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        for n in 1..=3_u64 {
            let at = (n - 1) * 3_600_000;
            let author = run_and_remind_twice(&mut part, &mut w, at);
            let terminal = TerminalId(format!("t{n}"));
            let why = if n == 2 {
                format!("{terminal} is still live after kill")
            } else {
                TIMED_OUT.to_string()
            };
            refuse_stop(&handle, &why);
            let polled = due_here(&mut part, &w, at + STOP_DUE + 1_000);
            apply(&mut w, &polled.events);
            assert!(!ended(&polled.events, &author), "{polled:?}");
            assert_eq!(
                polled.problem,
                Some(cannot_stop(&author, &terminal.0, &why))
            );
            handle.fake.lock().expect("lock").lose_to_shell(&terminal);
            let polled = due_here(&mut part, &w, at + STOP_DUE + 3_000);
            apply(&mut w, &polled.events);
            assert!(
                ended_using_a_start(&w, &polled.events, &author),
                "author {n}: {polled:?}"
            );
            assert_eq!(polled.problem, None);
            assert_eq!(
                starts_an_author(&w),
                n < 3,
                "after author {n}: {:?}",
                w.missing()
            );
        }
        assert_eq!(
            w.missing().given_up,
            ["ankh#1: 3 authors ended before it moved on; no more are started"]
        );
    }

    #[test]
    fn a_loss_read_through_latest_at_the_retry_of_a_refused_stop_uses_a_start() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        refuse_stop(&handle, TIMED_OUT);
        let polled = poll_after_due(&mut part, &mut w, 1_000);
        assert!(!ended(&polled.events, &author), "{polled:?}");
        *handle.lose_after_read.lock().expect("lock") = Some(t1.clone());
        let polled = poll_after_due(&mut part, &mut w, 61_000);
        assert!(
            ended_using_a_start(&w, &polled.events, &author),
            "{polled:?}"
        );
        assert_eq!(stops(&handle), 2);
        assert_eq!(polled.problem, None);
        assert_eq!(poll_after_due(&mut part, &mut w, 63_000).events, vec![]);
        assert_eq!(stops(&handle), 2, "stopped once more, not again");
    }

    #[test]
    fn a_loss_after_a_stop_refused_unreached_ends_the_agent_lost() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        refuse_stop_unreached(&handle);
        let polled = poll_after_due(&mut part, &mut w, 1_000);
        assert!(!ended(&polled.events, &author), "{polled:?}");
        assert_eq!(polled.problem, Some(cannot_stop(&author, "t1", REFUSED)));
        handle.fake.lock().expect("lock").lose_to_shell(&t1);
        let polled = poll_after_due(&mut part, &mut w, 3_000);
        assert!(
            ended_lost_using_no_start(&w, &polled.events, &author),
            "nothing reached the runner, so the loss is not the daemon's: {polled:?}"
        );
        assert!(starts_an_author(&w), "{:?}", w.missing());
    }

    #[test]
    fn a_stop_refusal_that_may_have_reached_the_runner_is_not_undone_by_an_unreached_retry() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        refuse_stop(&handle, TIMED_OUT);
        refuse_stop_unreached(&handle);
        poll_after_due(&mut part, &mut w, 1_000);
        let polled = poll_after_due(&mut part, &mut w, 61_000);
        assert_eq!(stops(&handle), 2);
        assert_eq!(polled.problem, Some(cannot_stop(&author, "t1", REFUSED)));
        handle.fake.lock().expect("lock").lose_to_shell(&t1);
        let polled = poll_after_due(&mut part, &mut w, 63_000);
        assert!(
            ended_using_a_start(&w, &polled.events, &author),
            "{polled:?}"
        );
    }

    #[test]
    fn a_stop_answered_unknown_after_its_call_brought_a_loss_in_ends_the_agent_lost() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        *handle.lose_on_stop.lock().expect("lock") = Some(t1.clone());
        handle
            .fake
            .lock()
            .expect("lock")
            .fail_next_stop(RunnerError::Unknown(t1.clone()));
        let polled = poll_after_due(&mut part, &mut w, 0);
        assert!(
            ended_lost_using_no_start(&w, &polled.events, &author),
            "{polled:?}"
        );
        assert_eq!(stops(&handle), 1);
        assert_eq!(polled.problem, None);
        assert_eq!(poll_after_due(&mut part, &mut w, 2_000).events, vec![]);
        assert_eq!(stops(&handle), 1, "stopped once");

        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        *handle.lose_on_stop.lock().expect("lock") = Some(t1.clone());
        let polled = poll_after_due(&mut part, &mut w, 0);
        assert!(
            ended_using_a_start(&w, &polled.events, &author),
            "{polled:?}"
        );

        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        refuse_stop(&handle, TIMED_OUT);
        poll_after_due(&mut part, &mut w, 1_000);
        *handle.lose_on_stop.lock().expect("lock") = Some(t1.clone());
        handle
            .fake
            .lock()
            .expect("lock")
            .fail_next_stop(RunnerError::Unknown(t1.clone()));
        let polled = poll_after_due(&mut part, &mut w, 61_000);
        assert!(
            ended_using_a_start(&w, &polled.events, &author),
            "{polled:?}"
        );
    }

    #[test]
    fn after_a_restart_an_agent_whose_terminal_is_not_reported_yet_is_not_ended() {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut before, handle) = shared();
        let author = run(&mut before, &mut w, &["claude"]);
        step(&mut before, &mut w, 0);
        drop(before);
        let mut part = Runners::default();
        part.add(Box::new(handle.clone()));
        for minute in [0, 10, 20, 30, 40] {
            let polled = step(&mut part, &mut w, minute * 60_000);
            assert!(!ended(&polled, &author), "at {minute} min: {polled:?}");
        }
        assert!(!starts_an_author(&w), "{:?}", w.missing());
        handle.fake.lock().expect("lock").reconnect();
        let polled = step(&mut part, &mut w, 41 * 60_000);
        assert!(ended(&polled, &author), "{polled:?}");
        assert_eq!(stops(&handle), 1);
        assert_eq!(part.waiting(), 0);
    }

    #[test]
    fn each_turn_in_a_row_on_a_limit_waits_longer_15_30_60_then_every_2_hours() {
        let t1 = TerminalId("t1".into());
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let author = run(&mut part, &mut w, &["claude"]);
        fake.lock().expect("lock").end_in_error(&t1, LIMIT);
        fake.lock().expect("lock").keep_failing(&t1);
        let reminders = || screen_of(&fake).matches("still waiting on you").count();
        let mut at = nov27(16, 50);
        step(&mut part, &mut w, at);
        let mut waits = Vec::new();
        for n in 1..=5 {
            assert!(w.agents[&author].state.on_limit(), "turn {n}");
            let due = w.agents[&author].continue_ms().expect("a wait");
            assert!(
                step(&mut part, &mut w, due - 1).is_empty(),
                "nothing before the wait is over, turn {n}"
            );
            assert_eq!(
                step(&mut part, &mut w, due),
                vec![Event::Continued {
                    agent: author.clone(),
                    due_ms: due
                }],
                "turn {n}"
            );
            waits.push((due - at) / 60_000);
            at = due + 60_000;
            step(&mut part, &mut w, at - 30_000);
            step(&mut part, &mut w, at);
        }
        assert_eq!(waits, [15, 30, 60, 120, 120]);
        assert_eq!((continues(&fake), reminders()), (5, 0));
        assert!(w.agents[&author].state.on_limit());
        assert_ne!(w.agents[&author].state, AgentState::Ended);
    }

    #[test]
    fn a_held_daemon_types_nothing_into_an_agent_of_a_paused_issue_until_the_resume() {
        let issue = IssueId::new("ankh", "1");
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let (mut part, handle) = shared();
        let terminals = handle.fake;
        run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        w.issues.get_mut(&issue).expect("there").told = false;
        let fix = Effect::RequestFix {
            issue: issue.clone(),
            points: vec!["no test for a stopped clock".into()],
        };
        carry(&mut part, &fix, &w);
        assert_eq!(
            part.waiting(),
            1,
            "it waits while the author is at a prompt"
        );
        w.apply(&Event::Held);
        terminals
            .lock()
            .expect("lock")
            .unblock(&TerminalId("t1".into()));
        for minutes in [0, 11, 21, 31] {
            let polled = step(&mut part, &mut w, minutes * 60_000);
            assert!(
                !polled.iter().any(|e| matches!(
                    e,
                    Event::Told { .. }
                        | Event::AgentChanged {
                            state: AgentState::Ended,
                            ..
                        }
                )),
                "{polled:?}"
            );
        }
        let screen = screen_of(&terminals);
        assert!(!screen.contains("stopped clock"), "{screen}");
        assert!(!screen.contains("still waiting on you"), "{screen}");
        assert_eq!(part.waiting(), 1);
        w.apply(&Event::Resumed);
        let polled = step(&mut part, &mut w, 32 * 60_000);
        assert!(
            polled
                .iter()
                .any(|e| matches!(e, Event::Told { issue: i, .. } if *i == issue)),
            "{polled:?}"
        );
        assert!(screen_of(&terminals).contains("- no test for a stopped clock"));
    }

    #[test]
    fn fixes_wait_while_the_author_waits_to_be_continued() {
        let issue = IssueId::new("ankh", "1");
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let (mut part, handle) = shared();
        let fake = handle.fake;
        run(&mut part, &mut w, &["claude"]);
        w.issues.get_mut(&issue).expect("there").told = false;
        fake.lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), LIMIT);
        step(&mut part, &mut w, nov27(16, 50));
        let fix = Effect::RequestFix {
            issue: issue.clone(),
            points: vec!["no test for a stopped clock".into()],
        };
        assert_eq!(carry(&mut part, &fix, &w), Outcome::done(), "nobody told");
        assert_eq!(part.waiting(), 1);
        for (hh, mm) in [(16, 55), (17, 4)] {
            let polled = step(&mut part, &mut w, nov27(hh, mm));
            assert!(
                !polled.iter().any(|e| matches!(e, Event::Told { .. })),
                "{polled:?}"
            );
        }
        assert!(!screen_of(&fake).contains("stopped clock"));
        assert!(!w.issues[&issue].told);

        let polled = step(&mut part, &mut w, nov27(17, 5));
        assert!(polled.iter().any(|e| matches!(e, Event::Continued { .. })));
        assert!(!polled.iter().any(|e| matches!(e, Event::Told { .. })));
        step(&mut part, &mut w, nov27(17, 5) + 2_000);
        fake.lock().expect("lock").unblock(&TerminalId("t1".into()));
        let mut polled = step(&mut part, &mut w, nov27(17, 5) + 4_000);
        polled.extend(step(&mut part, &mut w, nov27(17, 5) + 6_000));
        assert!(
            polled.iter().any(|e| matches!(e, Event::Told { .. })),
            "{polled:?}"
        );
        let screen = screen_of(&fake);
        let at = |text: &str| screen.find(text).unwrap_or(usize::MAX);
        assert!(
            at("\ncontinue\n") < at("- no test for a stopped clock"),
            "{screen}"
        );
        assert!(w.issues[&issue].told);
        assert_eq!(part.waiting(), 0);
    }

    #[test]
    fn after_a_restart_an_agent_waiting_on_its_limit_is_still_continued() {
        discussion_at_limit();
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let base = w.clone();
        let (mut part, handle) = shared();
        let started = run_events(&mut part, &mut w, &["claude"]);
        handle
            .fake
            .lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), LIMIT);
        let errored = still(&mut part, &mut w, nov27(16, 50));
        drop(part);

        let mut again = base;
        apply(&mut again, &started);
        for e in &errored {
            again.apply_at(nov27(16, 50), e);
        }
        assert_eq!(again, w, "replaying the log gives the same state");
        let author = AgentId::new("author-1");
        assert_eq!(again.agents[&author].continue_ms(), Some(nov27(17, 5)));
        let mut part = Runners::default();
        part.add(Box::new(handle.clone()));
        handle.fake.lock().expect("lock").reconnect();
        let limited = screen_of(&handle.fake);
        for (hh, mm) in [(17, 0), (17, 4)] {
            assert_eq!(due_here(&mut part, &again, nov27(hh, mm)).events, vec![]);
        }
        assert_eq!(
            screen_of(&handle.fake),
            limited,
            "nothing typed before 17:05"
        );
        assert_eq!(
            still(&mut part, &mut again, nov27(17, 5)),
            vec![Event::Continued {
                agent: author,
                due_ms: nov27(17, 5)
            }]
        );
        assert_eq!(screen_of(&handle.fake), format!("{limited}\ncontinue"));
    }

    const OVERLOADED: &str = "API Error: 529 overloaded";

    /// An author on ankh#1, waited on, whose turn ended on [`OVERLOADED`] and was
    /// seen at `now_ms`.
    fn overloaded_author(now_ms: u64) -> (World, Runners, Shared, AgentId) {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        handle
            .fake
            .lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), OVERLOADED);
        step(&mut part, &mut w, now_ms);
        (w, part, handle, author)
    }

    fn reminders(handle: &Shared) -> usize {
        screen_of(&handle.fake)
            .matches("still waiting on you")
            .count()
    }

    fn ended(events: &[Event], agent: &AgentId) -> bool {
        events.contains(&Event::AgentChanged {
            agent: agent.clone(),
            state: AgentState::Ended,
            lost: false,
        })
    }

    /// Whether `events` end `agent` as one whose program was lost.
    fn ended_lost(events: &[Event], agent: &AgentId) -> bool {
        events.contains(&Event::AgentChanged {
            agent: agent.clone(),
            state: AgentState::Ended,
            lost: true,
        })
    }

    fn working(state: &AgentState) -> bool {
        matches!(state, AgentState::Working { .. })
    }

    #[test]
    fn a_fake_terminal_that_keeps_failing_is_working_for_one_call_to_updates() {
        let t1 = TerminalId("t1".into());
        let mut fake = FakeRunner::default();
        fake.start(&Start::default()).expect("start");
        fake.end_in_error(&t1, OVERLOADED);
        fake.updates();
        let statuses = |fake: &mut FakeRunner| -> Vec<Status> {
            fake.updates().into_iter().map(|u| u.status).collect()
        };
        fake.send(&t1, "again", true).expect("send");
        assert_eq!(statuses(&mut fake), [Status::Working, Status::Between]);

        fake.end_in_error(&t1, OVERLOADED);
        fake.keep_failing(&t1);
        fake.updates();
        for text in ["once", "twice"] {
            fake.send(&t1, text, true).expect("send");
            assert_eq!(statuses(&mut fake), [Status::Working]);
            let screen = fake.screen(&t1).expect("screen");
            assert!(screen.ends_with(text), "{screen}");
            assert_eq!(fake.send(&t1, "more", true), Err(RunnerError::Busy));
            assert_eq!(statuses(&mut fake), [Status::Error { message: None }]);
            let screen = fake.screen(&t1).expect("screen");
            assert!(screen.ends_with(OVERLOADED), "{screen}");
            assert_eq!(statuses(&mut fake), []);
        }
    }

    #[test]
    fn a_fake_terminal_that_keeps_working_stays_in_its_turn_until_ended() {
        let t1 = TerminalId("t1".into());
        let mut fake = FakeRunner::default();
        fake.start(&Start::default()).expect("start");
        fake.keep_working(&t1);
        fake.updates();
        let statuses = |fake: &mut FakeRunner| -> Vec<Status> {
            fake.updates().into_iter().map(|u| u.status).collect()
        };
        fake.send(&t1, "once", true).expect("send");
        assert_eq!(statuses(&mut fake), [Status::Working]);
        assert_eq!(statuses(&mut fake), []);
        assert_eq!(statuses(&mut fake), []);
        assert_eq!(fake.send(&t1, "more", true), Err(RunnerError::Busy));
        fake.end_in_error(&t1, OVERLOADED);
        assert_eq!(statuses(&mut fake), [Status::Error { message: None }]);
        fake.unblock(&t1);
        fake.updates();
        fake.send(&t1, "again", true).expect("send");
        assert_eq!(statuses(&mut fake), [Status::Working, Status::Between]);
    }

    #[test]
    fn an_error_that_comes_back_after_each_reminder_is_still_stopped() {
        let (mut w, mut part, handle, author) = overloaded_author(0);
        handle
            .fake
            .lock()
            .expect("lock")
            .keep_failing(&TerminalId("t1".into()));
        let minute = |n: u64| n * 60_000;
        for (n, at) in [(1, minute(10)), (2, minute(20))] {
            step(&mut part, &mut w, at - 1);
            assert_eq!(reminders(&handle), n - 1, "not before {at}");
            step(&mut part, &mut w, at);
            assert_eq!(reminders(&handle), n);
            step(&mut part, &mut w, at + 2_000);
            assert!(working(&w.agents[&author].state), "{:?}", w.agents[&author]);
            step(&mut part, &mut w, at + 30_000);
            assert_eq!(
                w.agents[&author].state,
                AgentState::Errored {
                    line: OVERLOADED.into(),
                    limit: false
                }
            );
        }
        let before = step(&mut part, &mut w, minute(30) - 1);
        assert!(!ended(&before, &author), "{before:?}");
        let stopped = step(&mut part, &mut w, minute(30));
        assert!(ended(&stopped, &author), "{stopped:?}");
        assert_eq!(reminders(&handle), 2);
        assert!(
            w.missing().start.iter().any(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Author,
                    ..
                }
            )),
            "{:?}",
            w.missing()
        );
    }

    #[test]
    fn an_errored_agent_whose_reminder_works_an_hour_then_errors_is_reminded_afresh() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = overloaded_author(0);
        handle.fake.lock().expect("lock").keep_failing(&t1);
        let minute = |n: u64| n * 60_000;
        step(&mut part, &mut w, minute(10));
        assert_eq!(reminders(&handle), 1);
        step(&mut part, &mut w, minute(10) + 2_000);
        step(&mut part, &mut w, minute(10) + 30_000);
        assert!(matches!(
            w.agents[&author].state,
            AgentState::Errored { .. }
        ));
        handle.fake.lock().expect("lock").keep_working(&t1);
        step(&mut part, &mut w, minute(20));
        assert_eq!(reminders(&handle), 2);
        for at in [minute(20) + 2_000, minute(30), minute(50), minute(80) - 1] {
            let polled = step(&mut part, &mut w, at);
            assert!(!ended(&polled, &author), "stopped at {at} ms");
            assert!(working(&w.agents[&author].state), "at {at} ms");
        }
        {
            let mut fake = handle.fake.lock().expect("lock");
            fake.end_in_error(&t1, OVERLOADED);
            fake.keep_failing(&t1);
        }
        let polled = step(&mut part, &mut w, minute(80));
        assert!(!ended(&polled, &author), "{polled:?}");
        assert_eq!(reminders(&handle), 2, "no reminder on the error itself");
        for (n, at) in [(3, minute(90)), (4, minute(100))] {
            step(&mut part, &mut w, at - 1);
            assert_eq!(reminders(&handle), n - 1, "not before {at}");
            let polled = step(&mut part, &mut w, at);
            assert!(!ended(&polled, &author), "{polled:?}");
            assert_eq!(reminders(&handle), n);
            step(&mut part, &mut w, at + 2_000);
            step(&mut part, &mut w, at + 30_000);
        }
        let before = step(&mut part, &mut w, minute(110) - 1_000);
        assert!(!ended(&before, &author), "{before:?}");
        let stopped = step(&mut part, &mut w, minute(110));
        assert!(ended(&stopped, &author), "{stopped:?}");
        assert_eq!(reminders(&handle), 4);
    }

    #[test]
    fn a_reminders_turn_counts_as_recovery_after_remind_after() {
        use temet_work_core::settings::{Scope, Value};
        let t1 = TerminalId("t1".into());
        let minute = |n: u64| n * 60_000;
        for (set, worked, recovers) in [
            (None, minute(10) - 1_000, false),
            (None, minute(10), true),
            (Some(30), minute(30) - 1_000, false),
            (Some(30), minute(30), true),
        ] {
            let case = format!("remind_after {set:?}, worked {worked} ms");
            let (mut w, mut part, handle, author) = overloaded_author(0);
            if let Some(minutes) = set {
                w.apply(&Event::SettingSet {
                    scope: Scope::Task(IssueId::new("ankh", "1")),
                    role: Some(Role::Author),
                    key: "remind_after".into(),
                    value: Value::Number(minutes),
                    by: "person".into(),
                });
            }
            let after = minute(set.unwrap_or(10));
            handle.fake.lock().expect("lock").keep_failing(&t1);
            step(&mut part, &mut w, after);
            step(&mut part, &mut w, after + 2_000);
            step(&mut part, &mut w, after + 30_000);
            handle.fake.lock().expect("lock").keep_working(&t1);
            step(&mut part, &mut w, 2 * after);
            assert_eq!(reminders(&handle), 2, "{case}");
            let first_seen = 2 * after + 1_000;
            step(&mut part, &mut w, first_seen);
            assert!(working(&w.agents[&author].state), "{case}");
            handle
                .fake
                .lock()
                .expect("lock")
                .end_in_error(&t1, OVERLOADED);
            let error = first_seen + worked;
            let polled = step(&mut part, &mut w, error);
            assert_eq!(ended(&polled, &author), !recovers, "{case}: {polled:?}");
            if recovers {
                step(&mut part, &mut w, error + after - 1);
                assert_eq!(reminders(&handle), 2, "{case}");
                step(&mut part, &mut w, error + after);
                assert_eq!(reminders(&handle), 3, "{case}");
            }
        }
    }

    #[test]
    fn an_errored_agent_whose_reminder_ends_between_turns_starts_the_count_again() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = overloaded_author(0);
        handle.fake.lock().expect("lock").keep_failing(&t1);
        let minute = |n: u64| n * 60_000;
        step(&mut part, &mut w, minute(10));
        step(&mut part, &mut w, minute(11));
        assert!(working(&w.agents[&author].state));
        handle.fake.lock().expect("lock").unblock(&t1);
        step(&mut part, &mut w, minute(15));
        assert_eq!(w.agents[&author].state, AgentState::Idle);
        for (at, n) in [(24, 1), (25, 2), (30, 2), (34, 2), (35, 3)] {
            let polled = step(&mut part, &mut w, minute(at));
            assert!(!ended(&polled, &author), "stopped at {at} min");
            assert_eq!(reminders(&handle), n, "at {at} min");
        }
        let polled = step(&mut part, &mut w, minute(44));
        assert!(!ended(&polled, &author), "{polled:?}");
        let stopped = step(&mut part, &mut w, minute(45));
        assert!(ended(&stopped, &author), "{stopped:?}");
    }

    #[test]
    fn an_errored_agent_whose_reminder_ends_on_a_limit_waits_15_minutes() {
        let t1 = TerminalId("t1".into());
        let at = |hh, mm| nov27(hh, mm);
        let (mut w, mut part, handle, author) = overloaded_author(at(16, 0));
        handle.fake.lock().expect("lock").keep_failing(&t1);
        step(&mut part, &mut w, at(16, 10));
        assert_eq!(reminders(&handle), 1);
        step(&mut part, &mut w, at(16, 11));
        assert!(working(&w.agents[&author].state));
        handle.fake.lock().expect("lock").end_in_error(&t1, LIMIT);
        step(&mut part, &mut w, at(16, 12));
        for (hh, mm) in [(16, 20), (16, 22), (16, 26)] {
            assert_eq!(step(&mut part, &mut w, at(hh, mm)), vec![], "{hh}:{mm:02}");
        }
        assert_eq!((continues(&handle.fake), reminders(&handle)), (0, 1));
        assert_eq!(
            step(&mut part, &mut w, at(16, 27)),
            vec![Event::Continued {
                agent: author.clone(),
                due_ms: at(16, 27)
            }]
        );
        step(&mut part, &mut w, at(16, 27) + 2_000);
        handle
            .fake
            .lock()
            .expect("lock")
            .end_in_error(&t1, OVERLOADED);
        step(&mut part, &mut w, at(16, 28));
        for (hh, mm) in [(16, 37), (16, 38), (16, 42)] {
            let polled = step(&mut part, &mut w, at(hh, mm));
            assert!(!ended(&polled, &author), "stopped at {hh}:{mm:02}");
            assert_eq!(
                reminders(&handle),
                1,
                "quota remains paused at {hh}:{mm:02}"
            );
        }
        assert_eq!(continues(&handle.fake), 1);
        step(&mut part, &mut w, at(16, 43));
        assert_eq!(
            continues(&handle.fake),
            2,
            "an error that names no limit does not lengthen the wait"
        );
    }

    #[test]
    fn an_errored_agent_that_stops_at_a_prompt_starts_the_count_again() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = overloaded_author(0);
        handle.fake.lock().expect("lock").keep_failing(&t1);
        let minute = |n: u64| n * 60_000;
        step(&mut part, &mut w, minute(10));
        step(&mut part, &mut w, minute(11));
        assert!(working(&w.agents[&author].state));
        handle.fake.lock().expect("lock").block(&t1, "permission");
        step(&mut part, &mut w, minute(12));
        assert!(matches!(
            w.agents[&author].state,
            AgentState::Blocked { .. }
        ));
        handle
            .fake
            .lock()
            .expect("lock")
            .end_in_error(&t1, OVERLOADED);
        step(&mut part, &mut w, minute(15));
        for (at, n) in [(20, 1), (24, 1), (25, 2), (35, 3), (44, 3)] {
            let polled = step(&mut part, &mut w, minute(at));
            assert!(!ended(&polled, &author), "stopped at {at} min");
            assert_eq!(reminders(&handle), n, "at {at} min");
            step(&mut part, &mut w, minute(at) + 2_000);
            step(&mut part, &mut w, minute(at) + 4_000);
        }
        let stopped = step(&mut part, &mut w, minute(45));
        assert!(ended(&stopped, &author), "{stopped:?}");
    }

    #[test]
    fn an_errored_agent_its_issue_stops_waiting_on_starts_the_count_again() {
        use temet_work_core::model::Stage;
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = overloaded_author(0);
        handle.fake.lock().expect("lock").keep_failing(&t1);
        let minute = |n: u64| n * 60_000;
        step(&mut part, &mut w, minute(10));
        step(&mut part, &mut w, minute(11));
        assert!(working(&w.agents[&author].state));
        at_stage(&mut w, Stage::InReview { round: 1 });
        step(&mut part, &mut w, minute(12));
        at_stage(&mut w, Stage::Fixing { round: 1 });
        w.issues
            .get_mut(&IssueId::new("ankh", "1"))
            .expect("there")
            .told = true;
        assert!(w.waiting_on(&w.agents[&author]));
        step(&mut part, &mut w, minute(15));
        step(&mut part, &mut w, minute(20));
        assert_eq!(reminders(&handle), 1, "not on the old count");
        step(&mut part, &mut w, minute(25));
        assert_eq!(reminders(&handle), 2);
    }

    /// The stops the shared fake was given, failed or not.
    fn stops(handle: &Shared) -> usize {
        let calls = handle.fake.lock().expect("fake").calls();
        calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|c| matches!(c, fake::Call::Stop(_)))
            .count()
    }

    /// An author on ankh#1, waited on, started at `now_ms` and seen working on
    /// its brief, in a turn that stays working.
    fn working_author(now_ms: u64) -> (World, Runners, Shared, AgentId) {
        let t1 = TerminalId("t1".into());
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        {
            let mut fake = handle.fake.lock().expect("lock");
            fake.keep_working(&t1);
            fake.send(&t1, "Mend the clock", false).expect("send");
        }
        step(&mut part, &mut w, now_ms);
        assert!(working(&w.agents[&author].state));
        (w, part, handle, author)
    }

    const FIX: &str = "the clock still stops at midnight";

    /// Asks for a fix to ankh#1 and applies what the part reports.
    fn request_fix(part: &mut Runners, w: &mut World) {
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec![FIX.into()],
        };
        let Outcome::Done { events, .. } = carry(part, &fix, w) else {
            panic!("not done");
        };
        apply(w, &events);
    }

    /// Whether the loop now starts a new author on ankh#1.
    fn starts_an_author(w: &World) -> bool {
        w.missing().start.iter().any(|e| {
            matches!(e, Effect::StartAgent { role: Role::Author, issue, .. }
                     if *issue == IssueId::new("ankh", "1"))
        })
    }

    #[test]
    fn a_working_agent_whose_terminal_reports_no_status_is_unknown_and_keeps_its_terminal() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = working_author(0);
        handle.fake.lock().expect("lock").no_status(&t1);
        for minute in 1..=40 {
            let polled = step(&mut part, &mut w, minute * 60_000);
            let expected = if minute == 1 {
                vec![Event::AgentChanged {
                    agent: author.clone(),
                    state: AgentState::Unknown,
                    lost: false,
                }]
            } else {
                vec![]
            };
            assert_eq!(polled, expected, "at {minute} min");
        }
        assert_eq!(w.agents[&author].state, AgentState::Unknown);
        assert_eq!(stops(&handle), 0);
        assert!(!starts_an_author(&w), "{:?}", w.missing());
    }

    /// Loses `author`'s terminal t1 to a shell, polls at `at_ms` and then every
    /// minute for 70 minutes, and checks the author ended once, a new author is due,
    /// the terminal was stopped once and nothing was typed into the shell.
    fn lose_to_a_shell_and_watch(
        mut w: World,
        mut part: Runners,
        handle: &Shared,
        author: &AgentId,
        at_ms: u64,
    ) {
        let t1 = TerminalId("t1".into());
        let before = screen_of(&handle.fake);
        handle.fake.lock().expect("lock").lose_to_shell(&t1);
        let polled = step(&mut part, &mut w, at_ms);
        assert_eq!(
            polled,
            vec![Event::AgentChanged {
                agent: author.clone(),
                state: AgentState::Ended,
                lost: true,
            }]
        );
        assert!(starts_an_author(&w), "{:?}", w.missing());
        assert_eq!(stops(handle), 1);
        assert_eq!(
            part.waiting(),
            0,
            "a new author hears the fixes in its brief"
        );
        for minute in 1..=70 {
            step(&mut part, &mut w, at_ms + minute * 60_000);
        }
        assert_eq!(stops(handle), 1, "stopped once");
        assert_eq!(screen_of(&handle.fake), before, "typed into the shell");
    }

    #[test]
    fn an_author_working_whose_terminal_comes_back_as_a_shell_is_ended_replaced_and_removed() {
        let (mut w, mut part, handle, author) = working_author(0);
        request_fix(&mut part, &mut w);
        assert_eq!(part.waiting(), 1, "the fix waits for the turn to end");
        lose_to_a_shell_and_watch(w, part, &handle, &author, 60_000);
    }

    #[test]
    fn an_idle_or_limited_author_whose_terminal_comes_back_as_a_shell_is_neither_reminded_nor_continued()
     {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        step(&mut part, &mut w, 0);
        assert_eq!(w.agents[&author].state, AgentState::Idle);
        lose_to_a_shell_and_watch(w, part, &handle, &author, 60_000);

        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        handle
            .fake
            .lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), LIMIT);
        step(&mut part, &mut w, nov27(16, 50));
        assert!(continue_due(&w.agents[&author], &BTreeMap::new()).is_some());
        lose_to_a_shell_and_watch(w, part, &handle, &author, nov27(16, 51));
    }

    #[test]
    fn the_shell_removal_is_tried_a_minute_after_a_refusal_and_backs_off_after_each_one() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = working_author(0);
        let before = screen_of(&handle.fake);
        {
            let mut fake = handle.fake.lock().expect("lock");
            fake.lose_to_shell(&t1);
            for _ in 0..3 {
                fake.fail_next_stop(RunnerError::Other("t1 is still live after kill".into()));
            }
        }
        let tries = [1_000, 61_000, 181_000, 421_000];
        assert!(
            tries
                .windows(2)
                .enumerate()
                .all(|(n, pair)| pair[1] - pair[0] == STOP_AGAIN_MS * (1 << n))
        );
        let mut polls: Vec<u64> = (0..60).map(|k| 1_000 + k * 10_000).collect();
        polls.extend(tries[1..].iter().map(|t| t - 1));
        polls.sort_unstable();
        for at in polls {
            let polled = step(&mut part, &mut w, at);
            if at == tries[0] {
                assert!(ended_lost(&polled, &author), "{polled:?}");
            } else {
                assert_eq!(polled, vec![], "at {at} ms");
            }
            let tried = tries.iter().filter(|t| at >= **t).count();
            assert_eq!(stops(&handle), tried, "at {at} ms");
        }
        assert_eq!(screen_of(&handle.fake), before, "typed into the shell");
    }

    #[test]
    fn the_shell_is_removed_once_a_stop_is_answered_with_the_terminal_gone_or_unknown() {
        let t1 = TerminalId("t1".into());
        for answer in [RunnerError::Gone, RunnerError::Unknown(t1.clone())] {
            let (mut w, mut part, handle, _) = working_author(0);
            {
                let mut fake = handle.fake.lock().expect("lock");
                fake.lose_to_shell(&t1);
                fake.fail_next_stop(answer.clone());
            }
            for at in [1_000, 30_000, 61_000, 121_000, 600_000] {
                step(&mut part, &mut w, at);
            }
            assert_eq!(stops(&handle), 1, "{answer:?} is not tried again");
        }
    }

    #[test]
    fn the_shell_is_removed_once_for_an_author_that_ended_before_a_restart() {
        let t1 = TerminalId("t1".into());
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut before, handle) = shared();
        let author = run(&mut before, &mut w, &["claude"]);
        handle.fake.lock().expect("lock").lose_to_shell(&t1);
        handle.fake.lock().expect("lock").updates();
        w.apply(&Event::AgentChanged {
            agent: author.clone(),
            state: AgentState::Ended,
            lost: true,
        });
        drop(before);
        let mut part = Runners::default();
        part.add(Box::new(handle.clone()));
        handle.fake.lock().expect("lock").reconnect();
        assert_eq!(step(&mut part, &mut w, 0), vec![], "it has ended already");
        assert_eq!(stops(&handle), 1);
        for minute in 1..=5 {
            handle.fake.lock().expect("lock").reconnect();
            assert_eq!(step(&mut part, &mut w, minute * 60_000), vec![]);
        }
        assert_eq!(stops(&handle), 1, "stopped once");
    }

    #[test]
    fn an_author_whose_program_ends_by_itself_is_ended_not_lost_and_its_terminal_removed() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = working_author(0);
        handle.fake.lock().expect("lock").end_program(&t1);
        assert_eq!(
            step(&mut part, &mut w, 60_000),
            vec![Event::AgentChanged {
                agent: author.clone(),
                state: AgentState::Ended,
                lost: false,
            }]
        );
        assert!(w.agents[&author].ended_waited_on, "it counts");
        assert!(starts_an_author(&w), "{:?}", w.missing());
        assert_eq!(stops(&handle), 1);
    }

    #[test]
    fn an_author_lost_to_a_shell_three_times_still_leaves_a_fourth_to_start() {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        for n in 1..=3 {
            let author = run(&mut part, &mut w, &["claude"]);
            step(&mut part, &mut w, n * 60_000);
            let terminal = TerminalId(format!("t{n}"));
            handle.fake.lock().expect("lock").lose_to_shell(&terminal);
            let polled = step(&mut part, &mut w, n * 60_000 + 1_000);
            assert!(ended_lost(&polled, &author), "{polled:?}");
        }
        assert!(starts_an_author(&w), "{:?}", w.missing());
        assert_eq!(w.missing().given_up, Vec::<String>::new());
    }

    #[test]
    fn an_author_lost_to_a_shell_three_times_with_the_daemon_restarting_each_time_leaves_a_fourth()
    {
        let mut log = vec![
            Event::GroupCreated {
                group: GroupId::new("watch"),
                name: "Night watch".into(),
                projects: vec![ProjectId::new("ankh")],
                areas: vec![],
                milestones: vec![MilestoneId::new("m1")],
                refining_at_once: 1,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ProjectId::new("ankh"),
                machine: MachineId::new(LOCAL),
                path: ".".into(),
                kind: Default::default(),
            },
            Event::IssueSynced {
                labels: None,
                issue: IssueId::new("ankh", "1"),
                title: "Mend the clock".into(),
                milestone: Some(MilestoneId::new("m1")),
                depends_on: vec![],
                order: 1,
                from_outside: false,
                closed: false,
            },
            Event::PlanWritten {
                issue: IssueId::new("ankh", "1"),
                plan: temet_work_core::model::Plan::default(),
            },
        ];
        let handle = Shared::default();
        let daemon = || {
            let mut part = Runners::default();
            part.add(Box::new(handle.clone()));
            part
        };
        for n in 1..=3 {
            let mut w = World::replay(&log).0;
            let mut part = daemon();
            log.extend(run_events(&mut part, &mut w, &["claude"]));
            log.extend(step(&mut part, &mut w, 0));
            drop(part);
            let author = AgentId::new(format!("author-{n}"));
            {
                let mut fake = handle.fake.lock().expect("lock");
                fake.lose_to_shell(&TerminalId(format!("t{n}")));
                fake.updates();
                fake.reconnect();
            }
            let mut w = World::replay(&log).0;
            assert!(w.waiting_on(&w.agents[&author]), "running in the log");
            let polled = step(&mut daemon(), &mut w, 0);
            assert_eq!(
                polled,
                vec![Event::AgentChanged {
                    agent: author,
                    state: AgentState::Ended,
                    lost: true,
                }]
            );
            log.extend(polled);
        }
        let w = World::replay(&log).0;
        assert!(starts_an_author(&w), "{:?}", w.missing());
        assert_eq!(w.missing().given_up, Vec::<String>::new());
    }

    /// An author on ankh#1, waited on, whose terminal t1 reports idle at turn
    /// 0 from its start and never reports working, as herdr-core did on 28
    /// November for refiners working on their launch turn.
    fn unseen_author() -> (World, Runners, Shared, AgentId) {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        handle.fake.lock().expect("lock").miss_launch_turns();
        let author = run(&mut part, &mut w, &["claude"]);
        (w, part, handle, author)
    }

    /// Polls at `now_ms`, applies the events, and returns the poll.
    fn step_polled(part: &mut Runners, w: &mut World, now_ms: u64) -> Reported {
        let polled = due_here(part, w, now_ms);
        apply(w, &polled.events);
        polled
    }

    /// Whether the poll's problem lists an agent as never reported working.
    fn never_worked(polled: &Reported) -> bool {
        polled
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("never reported working"))
    }

    #[test]
    fn an_agent_idle_at_turn_0_that_never_reported_working_is_held_as_starting_then_listed() {
        let (mut w, mut part, handle, author) = unseen_author();
        let minute = |n: u64| n * 60_000;
        for n in [0, 10, 20, 29] {
            let polled = step_polled(&mut part, &mut w, minute(n));
            assert!(!ended(&polled.events, &author), "at {n} min: {polled:?}");
            assert!(!never_worked(&polled), "at {n} min: {polled:?}");
            let screen = screen_of(&handle.fake);
            assert!(!screen.contains("is still waiting on you"), "{screen}");
        }
        for n in [30, 40] {
            let polled = step_polled(&mut part, &mut w, minute(n));
            assert!(!ended(&polled.events, &author), "at {n} min: {polled:?}");
            assert_eq!(
                polled.problem.as_deref(),
                Some(
                    "author-1's terminal t1 is idle and never reported working: it may be \
                     working unseen or stuck, so it is neither reminded nor stopped; read it \
                     with temet-work screen author-1"
                ),
                "at {n} min"
            );
            assert_eq!(reminders(&handle), 0, "at {n} min");
        }
        assert_eq!(stops(&handle), 0);
        assert_eq!(
            w.agents[&author].state,
            AgentState::Idle,
            "status shows it idle"
        );
        assert!(!starts_an_author(&w), "{:?}", w.missing());
    }

    #[test]
    fn an_agent_listed_as_never_reported_working_that_works_then_idles_is_reminded_after_remind_after()
     {
        let t1 = TerminalId("t1".into());
        let minute = |n: u64| n * 60_000;
        for separate in [true, false] {
            let (mut w, mut part, handle, author) = unseen_author();
            step(&mut part, &mut w, 0);
            assert!(never_worked(&step_polled(&mut part, &mut w, minute(30))));
            {
                let mut fake = handle.fake.lock().expect("lock");
                if separate {
                    fake.keep_working(&t1);
                }
                fake.send(&t1, "Mend the clock", false).expect("send");
            }
            if separate {
                let polled = step_polled(&mut part, &mut w, minute(31));
                assert!(working(&w.agents[&author].state), "{polled:?}");
                assert!(!never_worked(&polled), "{polled:?}");
                handle.fake.lock().expect("lock").unblock(&t1);
            }
            let idle_at = 32;
            let polled = step_polled(&mut part, &mut w, minute(idle_at));
            assert_eq!(w.agents[&author].state, AgentState::Idle);
            assert!(!never_worked(&polled), "separate {separate}: {polled:?}");
            step(&mut part, &mut w, minute(idle_at + 9));
            assert_eq!(reminders(&handle), 0, "separate {separate}");
            let polled = step_polled(&mut part, &mut w, minute(idle_at + 10));
            assert_eq!(reminders(&handle), 1, "separate {separate}");
            assert!(!never_worked(&polled), "separate {separate}: {polled:?}");
        }
    }

    #[test]
    fn a_never_reported_working_line_goes_when_the_agent_ends_or_its_issue_stops_waiting() {
        let t1 = TerminalId("t1".into());
        let minute = |n: u64| n * 60_000;
        let (mut w, mut part, _handle, _author) = unseen_author();
        step(&mut part, &mut w, 0);
        assert!(never_worked(&step_polled(&mut part, &mut w, minute(30))));
        at_stage(&mut w, temet_work_core::model::Stage::InReview { round: 1 });
        assert!(!never_worked(&step_polled(&mut part, &mut w, minute(31))));

        let (mut w, mut part, handle, author) = unseen_author();
        step(&mut part, &mut w, 0);
        assert!(never_worked(&step_polled(&mut part, &mut w, minute(30))));
        handle.fake.lock().expect("lock").end_program(&t1);
        let polled = step_polled(&mut part, &mut w, minute(31));
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert!(!never_worked(&polled), "{polled:?}");
    }

    #[test]
    fn an_agent_that_worked_then_went_idle_at_turn_1_is_reminded_twice_then_stopped() {
        let t1 = TerminalId("t1".into());
        let minute = |n: u64| n * 60_000;
        let (mut w, mut part, handle, author) = unseen_author();
        {
            let mut fake = handle.fake.lock().expect("lock");
            fake.keep_working(&t1);
            fake.send(&t1, "Mend the clock", false).expect("send");
        }
        step(&mut part, &mut w, 0);
        assert!(working(&w.agents[&author].state));
        handle.fake.lock().expect("lock").unblock(&t1);
        step(&mut part, &mut w, 0);
        assert_eq!(w.agents[&author].state, AgentState::Idle);
        for (n, reminded) in [(9, 0), (10, 1), (19, 1), (20, 2)] {
            let polled = step(&mut part, &mut w, minute(n));
            assert_eq!(reminders(&handle), reminded, "at {n} min");
            assert!(!ended(&polled, &author), "at {n} min: {polled:?}");
        }
        let polled = step(&mut part, &mut w, minute(30));
        assert!(ended(&polled, &author), "{polled:?}");
    }

    #[test]
    fn after_a_restart_an_agent_idle_at_turn_1_never_seen_working_is_reminded_at_remind_after() {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut before, handle) = shared();
        let author = run(&mut before, &mut w, &["claude"]);
        drop(before);
        handle.fake.lock().expect("lock").updates();
        let mut part = Runners::default();
        part.add(Box::new(handle.clone()));
        handle.fake.lock().expect("lock").reconnect();
        let minute = |n: u64| n * 60_000;
        for (n, reminded) in [(0, 0), (9, 0), (10, 1)] {
            let polled = step_polled(&mut part, &mut w, minute(n));
            assert_eq!(reminders(&handle), reminded, "at {n} min");
            assert!(!never_worked(&polled), "at {n} min: {polled:?}");
            assert!(!ended(&polled.events, &author), "at {n} min: {polled:?}");
        }
    }

    #[test]
    fn the_fake_counts_a_finished_launch_turn_and_each_turn_that_leaves_working() {
        let t1 = TerminalId("t1".into());
        let turns = |updates: Vec<Update>| -> Vec<(Status, Option<u64>)> {
            updates.into_iter().map(|u| (u.status, u.turns)).collect()
        };
        let start = Start {
            program: Program {
                argv: vec!["claude".into()],
                env: vec![],
            },
            ..Start::default()
        };
        let mut fake = FakeRunner::default();
        fake.start(&start).expect("start");
        assert_eq!(turns(fake.updates()), [(Status::Between, Some(1))]);
        fake.send(&t1, "Mend the clock", false).expect("send");
        assert_eq!(
            turns(fake.updates()),
            [(Status::Working, Some(1)), (Status::Between, Some(2))]
        );

        let mut fake = FakeRunner::default();
        fake.miss_launch_turns();
        fake.start(&start).expect("start");
        assert_eq!(turns(fake.updates()), [(Status::Between, Some(0))]);
    }

    /// Two ends that hold a send: it says on the first that it has begun, and
    /// waits for a message on the second before it goes.
    type Gate = Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>;

    /// A fake runner that counts every call made of it, can hold a send until
    /// the test lets it go, and has a feed that follows as the test says.
    #[derive(Clone, Default)]
    struct Watched {
        fake: FakeRunner,
        /// Every start, send, screen read, stop, exec and follow.
        calls: Arc<std::sync::atomic::AtomicUsize>,
        /// While set, a send waits at it.
        held: Arc<Mutex<Gate>>,
        /// Whether its feed says its updates are coming in; `follow` leaves it.
        stopped_following: Arc<std::sync::atomic::AtomicBool>,
        follows: Arc<std::sync::atomic::AtomicUsize>,
        /// The call at which the program's startup ends and its input box empties.
        started_up_at: Arc<std::sync::atomic::AtomicUsize>,
        /// Every status read.
        statuses: Arc<std::sync::atomic::AtomicUsize>,
        /// What a status read answers, in place of the fake.
        answer: Arc<Mutex<Option<Result<Seen, RunnerError>>>>,
        /// Whether its updates leave out what the agent is doing.
        says_no_more: Arc<std::sync::atomic::AtomicBool>,
        /// The next full list its feed gives.
        list: Arc<Mutex<Option<Vec<Update>>>>,
    }

    impl Watched {
        fn count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn called(&self) {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl Runner for Watched {
        fn id(&self) -> &'static str {
            "watched"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
            self.called();
            self.fake.start(start)
        }
        fn send(
            &self,
            t: &TerminalId,
            text: &str,
            only_if_idle: bool,
        ) -> Result<Delivery, RunnerError> {
            self.called();
            if let Some((begun, go)) = self.held.lock().expect("held").as_ref() {
                let _ = begun.send(());
                let _ = go.recv();
            }
            self.fake.send(t, text, only_if_idle)
        }
        fn enter(&self, t: &TerminalId) -> Result<(), RunnerError> {
            self.called();
            self.fake.enter(t)
        }
        fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
            self.called();
            if self.count() == self.started_up_at.load(std::sync::atomic::Ordering::SeqCst) {
                self.fake.clone().show_input(t, Some(""));
            }
            self.fake.screen(t)
        }
        fn status(&self, t: &TerminalId) -> Result<Seen, RunnerError> {
            self.called();
            self.statuses
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let answer = self.answer.lock().expect("answer").clone();
            answer.unwrap_or_else(|| self.fake.status(t))
        }
        fn stop(&self, t: &TerminalId) -> Result<(), RunnerError> {
            self.called();
            self.fake.stop(t)
        }
        fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
            self.called();
            self.fake.exec(machine, program)
        }
        fn follow(&self) -> Result<(), RunnerError> {
            self.called();
            self.follows
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(RunnerError::Unreached(
                "the stand-in follows nothing".into(),
            ))
        }
        fn feed(&self) -> Arc<dyn Feed> {
            Arc::new(self.clone())
        }
    }

    impl Feed for Watched {
        fn updates(&self) -> Vec<Update> {
            let mut updates = self.fake.clone().updates();
            if self.says_no_more.load(std::sync::atomic::Ordering::SeqCst) {
                for u in &mut updates {
                    u.doing = None;
                }
            }
            updates
        }
        fn listed(&self) -> Option<Vec<Update>> {
            self.list.lock().expect("list").take()
        }
        fn latest(&self, t: &TerminalId) -> Option<Status> {
            self.fake.latest(t)
        }
        fn following(&self) -> bool {
            !self
                .stopped_following
                .load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    /// Settles what `work` brings back, and the work it leads to, here: the
    /// events it all led to.
    fn settle_all(part: &mut Runners, w: &World, now_ms: u64, work: Work) -> Vec<Event> {
        let mut events = Vec::new();
        let mut outcome = part.settled(work.wait(), w, now_ms);
        loop {
            match outcome {
                Outcome::Later { events: more, work } => {
                    events.extend(more);
                    outcome = part.settled(work.wait(), w, now_ms);
                }
                Outcome::Done { events: more, .. } => {
                    events.extend(more);
                    return events;
                }
                other => panic!("{other:?}"),
            }
        }
    }

    include!("startup_tests.rs");
    include!("quota_turn_tests.rs");

    #[test]
    fn due_makes_no_runner_call_and_the_work_it_hands_out_makes_every_one() {
        let watched = Watched::default();
        let mut part = Runners::default();
        part.add(Box::new(watched.clone()));
        let mut w = two_in_review(&mut part);
        step(&mut part, &mut w, 0);
        let mut fake = watched.fake.clone();
        fake.end_in_error(&TerminalId("t1".into()), OVERLOADED);
        fake.end_program(&TerminalId("t2".into()));
        watched
            .stopped_following
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let before = watched.count();
        let due = part.due(&w, 1);
        assert_eq!(watched.count(), before, "no call from due");
        assert_eq!(due.work.len(), 3, "the read, the stop and the follow");
        let mut events = due.events;
        for work in due.work {
            events.extend(settle_all(&mut part, &w, 1, work));
        }
        assert_eq!(watched.count(), before + 3, "each call from its work");
        assert!(
            events.contains(&Event::AgentChanged {
                agent: AgentId::new("reviewer-1"),
                state: AgentState::Errored {
                    line: OVERLOADED.into(),
                    limit: false
                },
                lost: false,
            }),
            "{events:?}"
        );
        assert!(ended(&events, &AgentId::new("reviewer-2")), "{events:?}");
    }

    #[test]
    fn a_runner_call_that_waits_holds_up_nothing_on_the_loop() {
        let watched = Watched::default();
        let mut part = Runners::default();
        part.add(Box::new(watched.clone()));
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let author = run(&mut part, &mut w, &["claude"]);
        step(&mut part, &mut w, 0);
        let (begun, has_begun) = std::sync::mpsc::channel();
        let (go, gate) = std::sync::mpsc::channel();
        *watched.held.lock().expect("held") = Some((begun, gate));
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test for a stopped clock".into()],
        };
        let Outcome::Later { work, .. } = part.carry_out(&fix, &w, 0) else {
            panic!("the fix is sent as work");
        };
        let sending = std::thread::spawn(move || work.wait());
        has_begun
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the send holds its runner");
        let (answered, answers) = std::sync::mpsc::channel();
        let loop_world = w.clone();
        let stopped = author.clone();
        let looping = std::thread::spawn(move || {
            let w = loop_world;
            let due = part.due(&w, 1);
            let stop = part.carry_out(
                &Effect::StopAgent {
                    agent: stopped.clone(),
                },
                &w,
                0,
            );
            let screen = Part::screen(&mut part, &stopped);
            let _ = answered.send((
                due.work.len(),
                matches!(stop, Outcome::Later { .. }),
                matches!(screen, Some(Ok(Answer::Later(_)))),
                part.problem(),
            ));
            part
        });
        let answer = answers.recv_timeout(std::time::Duration::from_secs(5));
        go.send(()).expect("the send goes");
        let note = sending.join().expect("the send ends");
        let mut part = looping.join().expect("the loop ends");
        let (work, stop_is_work, screen_is_work, problem) =
            answer.expect("the loop answered while the send held its runner");
        assert_eq!(work, 0, "nothing more is sent to an agent being sent to");
        assert!(stop_is_work, "the stop is work");
        assert!(screen_is_work, "the screen read is work");
        assert_eq!(problem, None);
        assert_eq!(
            part.settled(note, &w, 2),
            Outcome::Done {
                events: vec![Event::Told {
                    issue: IssueId::new("ankh", "1"),
                    upto: w.applied,
                }],
                effects: vec![Effect::KeepPrompt {
                    issue: IssueId::new("ankh", "1"),
                    agent: author.clone(),
                    upto: w.applied,
                    prompt: Box::new(w.continuation(
                        &w.agents[&author],
                        &w.issues[&IssueId::new("ankh", "1")],
                        None,
                        &["no test for a stopped clock".into()]
                    )),
                }]
            }
        );
    }

    #[test]
    fn a_feed_not_following_is_opened_one_try_at_a_time_less_often_while_closed_and_afresh_once_open()
     {
        let watched = Watched::default();
        watched
            .stopped_following
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut part = Runners::default();
        part.add(Box::new(watched.clone()));
        let w = world();
        disks_read(&mut part, &w);
        let first = part.due(&w, 0);
        assert_eq!(first.work.len(), 1, "the first try");
        assert!(part.due(&w, 1).work.is_empty(), "one try at a time");
        for work in first.work {
            assert_eq!(settle_all(&mut part, &w, 10, work), [], "the first try");
        }
        assert_eq!(watched.follows.load(std::sync::atomic::Ordering::SeqCst), 1);
        let due = part.due(&w, 20);
        assert!(due.work.is_empty(), "a few seconds apart");
        assert_eq!(
            due.next_ms,
            Some(10 + FOLLOW_AGAIN_MS),
            "a few seconds apart"
        );
        assert_eq!(
            part.due(&w, 10 + FOLLOW_AGAIN_MS).work.len(),
            1,
            "the second try"
        );

        use std::sync::atomic::Ordering::SeqCst;
        let watched = Watched::default();
        watched.stopped_following.store(true, SeqCst);
        let mut part = Runners::default();
        part.add(Box::new(watched.clone()));
        disks_read(&mut part, &w);
        let mut now = 0;
        let mut waits = Vec::new();
        for _ in 0..7 {
            let due = part.due(&w, now);
            assert_eq!(due.work.len(), 1, "tried at {now}");
            for work in due.work {
                assert_eq!(settle_all(&mut part, &w, now, work), []);
            }
            let next = part.due(&w, now).next_ms.expect("the next try");
            waits.push(next - now);
            now = next;
        }
        assert_eq!(
            waits,
            [5_000, 10_000, 20_000, 40_000, 60_000, 60_000, 60_000],
            "tried less often while it stays closed"
        );
        watched.stopped_following.store(false, SeqCst);
        assert!(part.due(&w, now).work.is_empty(), "open: no try");
        watched.stopped_following.store(true, SeqCst);
        let due = part.due(&w, now);
        assert_eq!(due.work.len(), 1, "closed again");
        for work in due.work {
            assert_eq!(settle_all(&mut part, &w, now, work), [], "closed again");
        }
        assert_eq!(
            part.due(&w, now).next_ms,
            Some(now + FOLLOW_AGAIN_MS),
            "the wait starts over"
        );
    }

    #[test]
    fn a_stop_runs_as_work_and_asking_again_while_it_runs_starts_nothing() {
        let (mut part, handle) = shared();
        let mut w = world();
        disks_read(&mut part, &w);
        let agent = run(&mut part, &mut w, &["cat"]);
        let stop = Effect::StopAgent {
            agent: agent.clone(),
        };
        let Outcome::Later { events, work } = part.carry_out(&stop, &w, 0) else {
            panic!("the stop is work");
        };
        assert_eq!(events, []);
        assert_eq!(stops(&handle), 0, "nothing stopped before the work runs");
        assert_eq!(part.carry_out(&stop, &w, 0), Outcome::done(), "asked again");
        assert!(part.due(&w, 0).work.is_empty(), "nor does due start one");
        assert_eq!(
            settle_all(&mut part, &w, 0, work),
            [Event::AgentChanged {
                agent,
                state: AgentState::Ended,
                lost: false,
            }]
        );
        assert_eq!(stops(&handle), 1);
    }

    /// Turns each agent the loop starts into a program, as the harness part
    /// does.
    struct Programs;

    impl Part for Programs {
        fn id(&self) -> &'static str {
            "programs"
        }
        fn carry_out(&mut self, effect: &Effect, world: &World, _now_ms: u64) -> Outcome {
            let launch = match effect {
                Effect::StartAgent {
                    group,
                    role,
                    issue,
                    folder,
                } => world.launch(group, *role, issue, folder.as_ref()),
                Effect::Discuss { issue, request, .. } => {
                    world.launch_discussion(issue, *request).ok()
                }
                _ => return Outcome::NotMine,
            };
            let Some(launch) = launch else {
                return Outcome::Failed("unknown issue".into());
            };
            Outcome::Done {
                events: vec![],
                effects: vec![Effect::Run {
                    launch: Box::new(launch),
                    runtime: "fake".into(),
                    program: Program {
                        argv: vec!["cat".into()],
                        env: vec![],
                    },
                    before: None,
                    resume: None,
                }],
            }
        }
    }

    /// The project ankh with its folder, the group watch refining
    /// `refining_at_once` of its issues at once, and the issues `keys`.
    fn group_of(refining_at_once: usize, keys: &[&str]) -> Vec<Event> {
        let mut events = vec![
            Event::ProjectAdded {
                project: ProjectId::new("ankh"),
                tracker: "fake".into(),
                name: "city/ankh".into(),
                code_host: None,
                repo: None,
            },
            Event::FolderAdded {
                folder: FolderId::new("f1"),
                project: ProjectId::new("ankh"),
                machine: MachineId::new(LOCAL),
                path: ".".into(),
                kind: Default::default(),
            },
        ];
        events.extend(keys.iter().map(|key| Event::IssueSynced {
            labels: None,
            issue: IssueId::new("ankh", *key),
            title: format!("Mend clock {key}"),
            milestone: None,
            depends_on: vec![],
            order: key.parse().unwrap_or(0),
            from_outside: false,
            closed: false,
        }));
        events.push(Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ProjectId::new("ankh")],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        });
        events
    }

    struct DiscussionPrograms {
        trust: &'static str,
        calls: Arc<Mutex<Vec<&'static str>>>,
    }

    impl Part for DiscussionPrograms {
        fn id(&self) -> &'static str {
            "discussion"
        }
        fn carry_out(&mut self, effect: &Effect, world: &World, now: u64) -> Outcome {
            let call = match effect {
                Effect::Discuss { .. } => "build",
                Effect::Run { .. } => "run",
                Effect::StartAgent { .. }
                | Effect::Prepare { .. }
                | Effect::RequestFix { .. }
                | Effect::StartReview { .. }
                | Effect::RunStage { .. }
                | Effect::PrepareReview { .. }
                | Effect::RunMergeCheck { .. }
                | Effect::Merge { .. }
                | Effect::RunAfterMerge { .. }
                | Effect::Reopen { .. }
                | Effect::Close { .. }
                | Effect::Retitle { .. }
                | Effect::File { .. }
                | Effect::BlockedBy { .. }
                | Effect::ResumeAgent { .. } => "workflow or tracker",
                _ => return Outcome::NotMine,
            };
            self.calls.lock().unwrap().push(call);
            let mut outcome = CheckedPrograms.carry_out(effect, world, now);
            if let Outcome::Done { effects, .. } = &mut outcome
                && let [Effect::Run { before, .. }] = effects.as_mut_slice()
            {
                *before = Some(Program {
                    argv: vec![self.trust.into()],
                    env: vec![],
                });
            }
            outcome
        }
    }

    fn checked_discussions(world: &World, request: &Event) {
        for case in ["checkout", "creation", "trust", "terminal", "success"] {
            let mut w = world.clone();
            let mut fake = FakeRunner::default().prints("1", "ready");
            if matches!(case, "checkout" | "success") {
                w.folders.get_mut(&FolderId::new("f1")).unwrap().kind =
                    temet_work_core::model::FolderKind::Main;
                if case == "success" {
                    fake = fake.prints("-c", "done 0123456789abcdef0123456789abcdef01234567\n");
                }
            }
            if case == "creation" {
                fake = fake.exec_fails(RunnerError::Other("private detail".into()));
            }
            if case == "terminal" {
                fake.fail_next_start(RunnerError::Unreached("terminal unavailable".into()));
            }
            let trust = if case == "trust" {
                fake::FAIL_PROGRAM
            } else {
                "trust"
            };
            let calls = Arc::new(Mutex::new(Vec::new()));
            let mut runners = Runners::default();
            runners.add(Box::new(fake.clone()));
            let programs = DiscussionPrograms {
                trust,
                calls: calls.clone(),
            };
            let mut h = temet_work_core::Host::new(w, vec![Box::new(programs), Box::new(runners)]);
            h.handle(1, request.clone()).unwrap();
            for now in [2, 60_002, 1_000_000] {
                h.flush(now).unwrap();
            }
            let problem = "discuss ankh#1 at implement";
            if case == "success" {
                assert!(!h.problems().contains_key(problem), "{:?}", h.problems());
                assert_eq!(
                    scripts_of(&fake.calls())
                        .iter()
                        .filter(|(_, script, _)| script.contains("worktree add"))
                        .count(),
                    1
                );
            } else {
                let why = h
                    .problems()
                    .get(problem)
                    .unwrap_or_else(|| panic!("{case}: {:?}", h.problems()));
                assert!(
                    why.contains(case)
                        && !why.contains("private detail")
                        && !why.contains("exited 1"),
                    "{case}: {why}"
                );
            }
            assert_eq!(*calls.lock().unwrap(), ["build", "run"], "{case}");
            let execs = calls_of(&fake.calls());
            let count = |prefix: &str| execs.iter().filter(|s| s.starts_with(prefix)).count();
            assert_eq!(
                count("exec on here: mkdir "),
                usize::from(case != "checkout"),
                "{case}"
            );
            assert_eq!(
                count(&format!("exec on here: {trust}")),
                usize::from(!matches!(case, "checkout" | "creation")),
                "{case}"
            );
            assert_eq!(
                fake.starts().lock().unwrap().len(),
                usize::from(matches!(case, "success" | "terminal")),
                "{case}"
            );
            assert_eq!(fake.send_attempts(), 0);
            assert!(h.world().readiness_waits.is_empty());
            assert!(
                matches!(h.world().launch_discussion(&IssueId::new("ankh","1"),1),Err(why) if why=="discussion request expired")
            );
        }
    }

    fn discussion_at_limit() {
        let mut w = World::replay(&group_of(1, &["1"])).0;
        at_stage(&mut w, temet_work_core::model::Stage::Done);
        w.readers = Some("/srv/readers".into());
        let issue = IssueId::new("ankh", "1");
        let command = temet_work_core::Command::StartStage {
            issue: issue.clone(),
            stage: "implement".into(),
            guard: temet_work_core::version::Guard::FORCE,
        };
        let request = w.events(None, &command).unwrap().remove(0);
        checked_discussions(&w, &request);
        w.apply(&request);
        let launch = w.launch_discussion(&issue, 1).unwrap();
        let agent = launch.agent.clone();
        let cwd = launch.brief.folder.clone().unwrap();
        let run = Effect::Run {
            launch: Box::new(launch),
            runtime: "fake".into(),
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            before: Some(Program {
                argv: vec!["trust".into()],
                env: vec![],
            }),
            resume: None,
        };
        let mut fake = FakeRunner::default();
        let mut part = Runners::default();
        part.add(Box::new(fake.clone()));
        let Outcome::Done { events, .. } = carry(&mut part, &run, &w) else {
            panic!("discussion start")
        };
        assert!(matches!(
            events.as_slice(),
            [
                Event::AgentStarted { folder: None, .. },
                Event::AgentByPerson { .. },
                Event::LaunchPending { .. },
                Event::LaunchSettled { .. }
            ]
        ));
        let mut interrupted = w.clone();
        apply(&mut interrupted, &events[..3]);
        let (mut recovered, inventory) = shared();
        *inventory.list.lock().unwrap() = Some(vec![]);
        let failure = still(&mut recovered, &mut interrupted, 1);
        assert!(
            failure
                .iter()
                .any(|e| matches!(e,Event::AgentNotStarted{why,..} if why.contains("interrupted")))
        );
        assert!(interrupted.agents[&agent].not_started && !interrupted.launch_pending(&agent));
        assert!(
            inventory
                .fake
                .lock()
                .unwrap()
                .starts()
                .lock()
                .unwrap()
                .is_empty()
        );
        apply(&mut w, &events);
        assert_eq!(fake.starts().lock().unwrap()[0].cwd, cwd);
        let t = TerminalId("t1".into());
        for now in [1, 60_001] {
            still(&mut part, &mut w, now);
        }
        fake.work(&t);
        still(&mut part, &mut w, 120_001);
        fake.end_in_error(&t, LIMIT);
        still(&mut part, &mut w, nov27(16, 50));
        drop(part);
        let mut again = Runners::default();
        again.add(Box::new(fake.clone()));
        fake.reconnect();
        for now in [nov27(17, 5), nov27(18, 5)] {
            still(&mut again, &mut w, now);
            assert!(w.missing().start.is_empty());
        }
        assert_eq!(fake.send_attempts(), 0);
        assert!(fake.typed().lock().unwrap().is_empty());
        let (samples, actions): (Vec<_>, Vec<_>) = calls_of(&fake.calls())
            .into_iter()
            .partition(|call| call.contains("df -Pk"));
        assert_eq!(samples.len(), 6);
        assert_eq!(
            actions,
            [
                format!("exec on here: mkdir -p -- {}", cwd.display()),
                "exec on here: trust".into(),
                "start on here".into()
            ]
        );
        fake.end_program(&t);
        for now in [nov27(18, 6), nov27(18, 7)] {
            still(&mut again, &mut w, now);
        }
        assert_eq!(w.agents[&agent].state, AgentState::Ended);
        assert_eq!(w.issues[&issue].stage, temet_work_core::model::Stage::Done);
        assert_eq!(fake.starts().lock().unwrap().len(), 1);
        assert_eq!(
            calls_of(&fake.calls())
                .iter()
                .filter(|s| s.starts_with("stop "))
                .count(),
            1
        );
        assert!(w.missing().start.is_empty());
    }

    struct CheckedPrograms;

    impl Part for CheckedPrograms {
        fn id(&self) -> &'static str {
            "checked"
        }
        fn carry_out(&mut self, effect: &Effect, world: &World, now: u64) -> Outcome {
            let mut result = Programs.carry_out(effect, world, now);
            if let Outcome::Done { effects, .. } = &mut result
                && let [
                    Effect::Run {
                        launch,
                        program,
                        resume,
                        ..
                    },
                ] = effects.as_mut_slice()
            {
                if launch.resume.is_some() {
                    *resume = Some(Box::new(resume_lost()));
                }
                let key = launch.brief.issue.as_ref().unwrap().key.clone();
                program.env.push(("WATCH".into(), key.clone()));
                let cleanup = (key == "3").then(|| Program {
                    argv: vec!["clean".into(), key.clone()],
                    env: vec![],
                });
                launch.check = Some(Box::new(temet_work_core::launch::Readiness {
                    program: Program {
                        argv: vec!["check".into(), key],
                        env: vec![],
                    },
                    resuming: None,
                    cleanup,
                    session: None,
                }));
            }
            result
        }
    }

    fn checked_host(fake: &FakeRunner, keys: &[&str], deferred: bool) -> temet_work_core::Host {
        let mut runners = Runners::default();
        runners.add(Box::new(fake.clone()));
        let mut world = World::default();
        world.health.insert(
            Account {
                runtime: "fake".into(),
                machine: MachineId::new(LOCAL),
                name: None,
            },
            temet_work_core::outage::Health {
                failures: 1,
                ..Default::default()
            },
        );
        let mut h =
            temet_work_core::Host::new(world, vec![Box::new(CheckedPrograms), Box::new(runners)]);
        if deferred {
            h = h.defer();
        }
        h.handle(
            0,
            Event::SettingSet {
                scope: Scope::Global,
                role: None,
                key: "remind_after".into(),
                value: temet_work_core::settings::Value::Number(200),
                by: "person".into(),
            },
        )
        .unwrap();
        h.handle(
            0,
            Event::SettingSet {
                scope: Scope::Task(IssueId::new("ankh", "1")),
                role: None,
                key: "starts".into(),
                value: temet_work_core::settings::Value::Number(1),
                by: "person".into(),
            },
        )
        .unwrap();
        for event in group_of(keys.len(), keys) {
            h.handle(0, event).unwrap();
        }
        h
    }

    fn renamed_clock() -> Event {
        let mut sync = group_of(1, &["1"])
            .into_iter()
            .find(|e| matches!(e, Event::IssueSynced { .. }))
            .unwrap();
        if let Event::IssueSynced { title, .. } = &mut sync {
            *title = "Mend the city clock".into();
        }
        sync
    }

    #[test]
    fn readiness_holds_only_the_affected_launch() {
        let fake = FakeRunner::default()
            .prints("1", "wait endpoint watch.invalid:443 did not answer")
            .prints("2", "ready")
            .prints("3", "wait server ask timed out");
        let mut h = checked_host(&fake, &["1", "2", "3"], false);
        let starts = |key: &str| {
            fake.starts()
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.labels["issue"] == format!("ankh#{key}"))
                .count()
        };
        let checks = |key: &str| {
            fake.calls().lock().unwrap().iter().filter(|call|matches!(call,fake::Call::Exec{program,..} if program.argv == ["check",key])).count()
        };
        let health = h.world().health.clone();
        for (n, minute) in [0, 1, 3, 7, 15, 31, 61, 91].into_iter().enumerate() {
            let now = minute * 60_000;
            if n > 0 {
                h.flush(now - 1).unwrap();
                assert_eq!(checks("3"), n, "before {minute}");
                assert_eq!(checks("1"), n.min(4), "before {minute}");
            }
            if minute == 3 {
                h.handle(now - 1, renamed_clock()).unwrap();
                h.flush(now - 1).unwrap();
                assert_eq!((checks("1"), starts("1")), (2, 0));
                assert!(
                    h.world()
                        .readiness_waits
                        .iter()
                        .any(|w| w.reason.contains("watch.invalid") && w.until_ms == now)
                );
            }
            if minute == 7 {
                let _ = fake.clone().prints("1", "ready");
            }
            h.flush(now).unwrap();
            h.flush(now).unwrap();
            assert_eq!(checks("1"), (n + 1).min(4), "minute {minute}");
            assert_eq!(starts("1"), usize::from(minute >= 7), "minute {minute}");
            assert_eq!((checks("2"), starts("2")), (1, 1));
            assert_eq!((checks("3"), starts("3")), (n + 1, 0), "minute {minute}");
            assert_eq!(h.world().health, health);
            let cleaned = fake
                .calls()
                .lock()
                .unwrap()
                .iter()
                .filter(
                    |c| matches!(c,fake::Call::Exec{program,..} if program.argv == ["clean","3"]),
                )
                .count();
            assert_eq!(cleaned, n + 1, "cleanup at {minute}");
            let view = h.view();
            let waits = |id: &str, word: &str| {
                view.issues
                    .iter()
                    .find(|i| i.id == id)
                    .unwrap()
                    .waits
                    .iter()
                    .any(|w| {
                        w.kind == temet_work_core::view::WaitKind::Readiness
                            && w.words.contains(word)
                    })
            };
            assert_eq!(waits("ankh#1", "watch.invalid"), minute < 7);
            assert!(waits("ankh#3", "server ask"));
            assert!(h.problems().values().any(|s| s.contains("server ask")));
            assert_eq!(
                h.world().launches.values().flatten().count(),
                1 + usize::from(minute >= 7)
            );
        }
        for call in fake.calls().lock().unwrap().iter() {
            if let fake::Call::Exec { program, .. } = call
                && program.argv.first().is_some_and(|s| s == "check")
            {
                assert!(
                    program
                        .env
                        .contains(&("WATCH".into(), program.argv[1].clone()))
                );
                assert!(
                    !program.env.iter().any(
                        |(k, v)| matches!(k.as_str(), SECRET_VAR | PERSON_VAR) && !v.is_empty()
                    )
                );
            }
        }
    }

    fn failed_point_probe_cleans_private_files(w: &World, from: &AgentId) {
        struct Cut(Effect);
        impl Part for Cut {
            fn id(&self) -> &'static str {
                "cut"
            }
            fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
                if matches!(effect, Effect::ResumeAgent { .. }) {
                    return Outcome::Done {
                        events: vec![],
                        effects: vec![self.0.clone()],
                    };
                }
                Outcome::NotMine
            }
        }
        let mut launch = w.launch_resume(from).unwrap();
        let step = w
            .steps
            .values()
            .find(|s| s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) == Some(from))
            .unwrap();
        let point = format!("{}-{}", step.step, "b".repeat(64));
        launch.cut = Some(Box::new((
            w.point_source(from, &point).unwrap(),
            point.clone(),
        )));
        let program = |name: &str, id: &str| Program {
            argv: vec!["temet-work".into(), name.into(), id.into()],
            env: vec![],
        };
        let copy = "1b4e28ba-2fa1-41d2-883f-0016d3cca429";
        launch.brief.session_id = Some(copy.into());
        launch.check = Some(Box::new(temet_work_core::launch::Readiness {
            program: program("readiness", "fake"),
            resuming: None,
            cleanup: Some(program("discard-session", "private-watch")),
            session: None,
        }));
        let cut = Cut(Effect::Run {
            launch: Box::new(launch),
            runtime: "fake".into(),
            program: program("fresh", "watch"),
            before: None,
            resume: Some(Box::new(ResumeRun::Try {
                from: from.clone(),
                check: program("step-session", copy),
                program: program("resume", copy),
                session_id: copy.into(),
            })),
        });
        let fake = FakeRunner::default()
            .prints("step-session", "[]")
            .prints("readiness", "wait watch unavailable");
        let mut runners = Runners::default();
        runners.add(Box::new(fake.clone()));
        let mut host =
            temet_work_core::Host::new(w.clone(), vec![Box::new(cut), Box::new(runners)]);
        host.handle(
            0,
            Event::AgentResumeAsked {
                agent: from.clone(),
                at: Some(point),
            },
        )
        .unwrap();
        for now in [1, START_AGAIN_MS + 1] {
            host.advance(now).unwrap();
            assert!(
                host.problems().values().any(|v| v == "watch unavailable"),
                "{:?}",
                host.problems()
            );
            assert!(host.world().readiness_waits.is_empty());
        }
        assert!(fake.starts().lock().unwrap().is_empty());
        let calls = fake.calls();
        let calls = calls.lock().unwrap();
        let programs = calls
            .iter()
            .filter_map(|c| match c {
                fake::Call::Exec { program, .. }
                    if program.argv.first().is_some_and(|s| s == "temet-work") =>
                {
                    Some(program.argv.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            programs,
            [
                program("step-session", copy).argv,
                program("readiness", "fake").argv,
                program("discard-session", "private-watch").argv
            ]
        );
    }

    #[test]
    fn checked_launches_start_once_while_still_wanted() {
        let fake = FakeRunner::default()
            .prints("1", "ready")
            .prints("2", "ready")
            .prints("3", "ready");
        let mut h = checked_host(&fake, &["1", "2", "3"], true);
        assert_eq!(h.world().checking.len(), 3);
        assert!(h.world().agents.is_empty());
        let mut jobs = h.flush(0).unwrap().jobs;
        assert!(h.flush(1).unwrap().jobs.is_empty());
        let first = jobs.remove(0);
        for job in jobs.into_iter().rev() {
            h.settle(2, job.run()).unwrap();
        }
        assert_eq!(h.world().agents.len(), 2);
        assert!(fake.starts().lock().unwrap().is_empty());
        let launches = h.flush(2).unwrap();
        assert_eq!(launches.jobs.len(), 2);
        for job in launches.jobs {
            h.settle(3, job.run()).unwrap();
        }
        h.set_claims(Some(temet_work_core::Claims::default()));
        h.set_claims(None);
        h.settle(4, first.run()).unwrap();
        assert!(h.world().checking.is_empty());
        assert_eq!(h.world().agents.len(), 2);
        assert_eq!(fake.starts().lock().unwrap().len(), 2);
        assert_eq!(
            fake.calls()
                .lock()
                .unwrap()
                .iter()
                .filter(|c| matches!(c,fake::Call::Exec{program,..} if program.argv[0]=="check"))
                .count(),
            3
        );

        for change in [Some(Event::Held), Some(renamed_clock()), None] {
            let stale = change.is_some();
            let fake = FakeRunner::default().prints("1", "ready");
            let mut h = checked_host(&fake, &["1"], true);
            let jobs = h.flush(0).unwrap().jobs;
            if let Some(event) = change {
                h.handle(1, event).unwrap();
            }
            for job in jobs {
                h.settle(2, job.run()).unwrap();
            }
            let start = h.flush(3).unwrap();
            for job in start.jobs {
                h.settle(4, job.run()).unwrap();
            }
            assert_eq!(fake.starts().lock().unwrap().len(), usize::from(!stale));
        }
        let fake = FakeRunner::default().prints("1", "ready");
        let mut w = world();
        let mut prior = Runners::default();
        prior.add(Box::new(FakeRunner::default()));
        let from = run(&mut prior, &mut w, &["cat"]);
        w.apply(&Event::AgentChanged {
            agent: from.clone(),
            state: AgentState::Ended,
            lost: false,
        });
        w.agents.get_mut(&from).unwrap().session_id = Some(LOST_SESSION.into());
        let id = IssueId::new("ankh", "1");
        let issue = w.issues.get_mut(&id).unwrap();
        issue.group = Some(GroupId::new("watch"));
        issue.folder = Some(FolderId::new("f1"));
        failed_point_probe_cleans_private_files(&w, &from);
        message_run(&mut w);
        let effect = Effect::StartAgent {
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: id.clone(),
            folder: Some(FolderId::new("f1")),
        };
        let mut runners = Runners::default();
        runners.add(Box::new(fake.clone()));
        let mut h = temet_work_core::Host::new(
            w.clone(),
            vec![Box::new(CheckedPrograms), Box::new(runners)],
        )
        .defer();
        h.perform(0, &effect).unwrap();
        let old = h.flush(0).unwrap().jobs;
        let original = h.world().checking.keys().next().unwrap().clone();
        assert!(h.reload(w).is_empty());
        assert_eq!(h.world().checking[&original], None);
        h.perform(1, &effect).unwrap();
        let replacement = h.flush(1).unwrap().jobs;
        assert_eq!(h.world().checking.len(), 2);
        assert_eq!(h.world().checking.values().flatten().count(), 1);
        for job in old {
            h.settle(2, job.run()).unwrap();
        }
        assert_eq!(h.world().checking.len(), 1);
        assert!(!h.world().checking.contains_key(&original));
        assert!(fake.starts().lock().unwrap().is_empty());
        let agent = h.world().checking.keys().next().unwrap().clone();
        for job in replacement {
            h.settle(3, job.run()).unwrap();
        }
        assert!(h.world().checking.is_empty());
        let started = h.flush(4).unwrap();
        assert_eq!(
            started
                .batch
                .events
                .iter()
                .filter(|(_, e)| matches!(e, Event::AgentStarted { .. }))
                .count(),
            1
        );
        for job in started.jobs {
            h.settle(5, job.run()).unwrap();
        }
        assert_eq!(fake.starts().lock().unwrap().len(), 1);
        assert_eq!(
            fake.calls()
                .lock()
                .unwrap()
                .iter()
                .filter(
                    |c| matches!(c, fake::Call::Exec{program,..} if program.argv == ["check","1"])
                )
                .count(),
            2
        );
        let events = h.logged();
        assert_eq!(events.iter().filter(|(_,e)| matches!(e, Event::SessionResumed{agent:a,from:f,..} if a == &agent && f == &from)).count(), 1, "{events:?}");
        assert_eq!(events.iter().filter(|(_,e)| matches!(e, Event::MessageHeard{agent:a, message:1, resumed:true,..} if a == &agent)).count(), 1);
        assert!(h.world().unheard(&id, Role::Author).is_empty());

        for fallback in [false, true] {
            let fake = FakeRunner::default();
            let prompt_dir =
                std::env::temp_dir().join(format!("watch-checked-{}", std::process::id()));
            let mut part = Runners::default().prompt_dir(prompt_dir.clone());
            part.add(Box::new(fake.clone()));
            let mut w = world();
            let id = IssueId::new("ankh", "1");
            let issue = w.issues.get_mut(&id).unwrap();
            issue.stage = temet_work_core::model::Stage::Refining;
            issue.group = Some(GroupId::new("watch"));
            w.daemon_host = Some("ankh".into());
            w.apply(&Event::SettingSet {
                scope: Scope::Task(id.clone()),
                role: Some(Role::Refiner),
                key: "machine".into(),
                value: temet_work_core::settings::Value::Text("morpork".into()),
                by: "person".into(),
            });
            let mut launch = w
                .launch(&GroupId::new("watch"), Role::Refiner, &id, None)
                .unwrap();
            launch.initial = Some(temet_work_core::launch::InitialInput {
                check: fake::CHECK,
                definition: None,
            });
            launch.check = Some(Box::new(temet_work_core::launch::Readiness {
                program: Program {
                    argv: vec!["test".into(), "readiness".into()],
                    env: vec![],
                },
                resuming: None,
                cleanup: None,
                session: None,
            }));
            let mut resume = resume_lost();
            if fallback && let ResumeRun::Try { check, .. } = &mut resume {
                check.argv[0] = fake::FAIL_PROGRAM.into();
            }
            let run = Effect::Run {
                launch: Box::new(launch),
                before: None,
                resume: Some(Box::new(resume)),
                runtime: "fake".into(),
                program: Program {
                    argv: vec!["fresh".into()],
                    env: vec![],
                },
            };
            prompt::CALLS.with_borrow_mut(Vec::clear);
            let _ = carry(&mut part, &run, &w);
            let calls = prompt::CALLS.with_borrow_mut(std::mem::take);
            assert_eq!(
                calls.iter().filter(|&&c| c == "write").count(),
                usize::from(fallback)
            );
            assert_eq!(
                fake.starts().lock().unwrap()[0]
                    .labels
                    .contains_key("first"),
                fallback
            );
            drop(part);
            if prompt_dir.exists() {
                std::fs::remove_dir(prompt_dir).unwrap();
            }
            assert_eq!(fake.calls().lock().unwrap().iter().filter(|c|matches!(c,fake::Call::Exec{machine:Some(m),program} if m=="morpork" && program.argv[1]=="readiness")).count(),1);
            assert_eq!(
                fake.starts().lock().unwrap()[0].program.argv[0],
                if fallback { "fresh" } else { "resumed-agent" }
            );
        }
    }

    #[test]
    fn five_starts_one_event_leads_to_get_five_ids_and_hand_out_five_jobs_in_one_batch() {
        let fake = FakeRunner::default();
        let starts = fake.starts();
        let mut runners = Runners::default();
        runners.add(Box::new(fake));
        let mut h = temet_work_core::Host::new(
            World::default(),
            vec![Box::new(Programs), Box::new(runners)],
        )
        .defer();
        let mut events = group_of(5, &["1", "2", "3", "4", "5"]);
        let created = events.pop().expect("the group");
        for e in events {
            h.handle(0, e).expect("setup");
        }
        assert!(h.world().agents.is_empty());
        h.handle(1, created).expect("the group");
        let started: Vec<String> = h
            .logged()
            .iter()
            .filter_map(|(_, e)| match e {
                Event::AgentStarted { agent, .. } => Some(agent.0.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            started,
            [
                "refiner-1",
                "refiner-2",
                "refiner-3",
                "refiner-4",
                "refiner-5"
            ],
            "each start is logged as it is decided, so the next is numbered after it"
        );
        assert!(starts.lock().expect("starts").is_empty(), "no terminal yet");
        let flushed = h.flush(1).expect("flush");
        assert_eq!(
            flushed
                .batch
                .events
                .iter()
                .filter(|(_, e)| matches!(e, Event::AgentStarted { .. }))
                .count(),
            5,
            "the five starts are in the one batch the writer commits before any runs"
        );
        assert_eq!(
            flushed.jobs.len(),
            6,
            "five starts handed out at once, with the read of this machine's disk"
        );
        assert!(starts.lock().expect("starts").is_empty(), "none run yet");
        for job in flushed.jobs {
            let finished = job.run();
            h.settle(2, finished).expect("settle");
        }
        let mut labelled: Vec<String> = starts
            .lock()
            .expect("starts")
            .iter()
            .filter_map(|s| s.labels.get("agent").cloned())
            .collect();
        labelled.sort();
        assert_eq!(labelled, started, "each terminal carries its own agent");
        assert!(
            h.world()
                .agents
                .values()
                .all(|a| a.state != AgentState::Ended),
            "{:?}",
            h.world().agents
        );
    }

    #[test]
    fn a_start_that_fails_ends_its_agent_as_not_started_and_the_runner_rests_a_minute() {
        failed_starts_obey_the_launch_budget_without_spending_the_work_retry_budget();
        let mut w = world();
        let fake = FakeRunner::default();
        let calls = fake.calls();
        fake.clone().fail_next_start(RunnerError::Unreached(
            "cannot reach herdr-core at /run/hc.sock".into(),
        ));
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let events = run_events(&mut part, &mut w, &["cat"]);
        assert!(
            matches!(events.as_slice(), [
                Event::AgentStarted { agent: a, .. },
                Event::LaunchPending { .. },
                Event::AgentNotStarted { agent: b, why },
                Event::LaunchSettled { .. },
            ] if a == b && why == "cannot reach herdr-core at /run/hc.sock"),
            "{events:?}"
        );
        assert_eq!(w.agents[&AgentId::new("author-1")].state, AgentState::Ended);
        let starts = || {
            calls
                .lock()
                .expect("calls")
                .iter()
                .filter(|c| matches!(c, fake::Call::Start(_)))
                .count()
        };
        assert_eq!(starts(), 1);
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f1")),
            )
            .expect("launch");
        let again = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let due = part.due(&w, 30_000);
        assert_eq!(due.next_ms, Some(START_AGAIN_MS), "the end of its rest");
        let Outcome::Failed(why) = carry(&mut part, &again, &w) else {
            panic!("refused");
        };
        assert!(
            why.starts_with("cannot reach herdr-core at /run/hc.sock;") && why.contains("minute"),
            "{why}"
        );
        assert_eq!(starts(), 1, "not asked again");
        part.due(&w, START_AGAIN_MS);
        let Outcome::Done { events, .. } = carry(&mut part, &again, &w) else {
            panic!("started");
        };
        assert!(
            matches!(events.as_slice(), [Event::AgentStarted { agent, .. }, Event::LaunchPending { .. }, Event::LaunchSettled { .. }] if agent.0 == "author-2"),
            "{events:?}"
        );
        assert_eq!(starts(), 2);

        let mut w = world();
        let id = IssueId::new("ankh", "1");
        plan_review(&mut w, &id);
        let fake = FakeRunner::default();
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake.clone()));
        let group = GroupId::new("watch");
        let launch = |w: &World, seat| Effect::Run {
            launch: Box::new(
                w.launch_for(
                    &group,
                    Role::Reviewer,
                    &id,
                    None,
                    Some("plan-review"),
                    Some(seat),
                    0,
                )
                .unwrap(),
            ),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let mut now = 0;
        for (index, delay) in [1, 2, 4, 8, 16, 30, 30].into_iter().enumerate() {
            part.due_ms = now;
            fake.clone()
                .fail_next_start(RunnerError::Unreached("clacks down".into()));
            let effect = launch(&w, "plan-architect");
            let Outcome::Done { events, .. } = carry(&mut part, &effect, &w) else {
                panic!("attempt {index}")
            };
            for e in events {
                w.apply_at(now, &e);
            }
            assert!(
                part.problem()
                    .unwrap()
                    .contains("plan-review/plan-architect")
            );
            if index == 0 {
                let Outcome::Done { events, .. } =
                    carry(&mut part, &launch(&w, "plan-specialist"), &w)
                else {
                    panic!("other seat")
                };
                for e in events {
                    w.apply_at(now, &e);
                }
            }
            now += delay * START_AGAIN_MS;
            part.due_ms = now - 1;
            assert!(matches!(
                carry(&mut part, &launch(&w, "plan-architect"), &w),
                Outcome::Failed(_)
            ));
            assert_eq!(
                calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|c| matches!(c, fake::Call::Start(_)))
                    .count(),
                index + 2
            );
            now += temet_work_core::admission::WINDOW_MS;
        }
    }

    fn failed_starts_obey_the_launch_budget_without_spending_the_work_retry_budget() {
        use temet_work_core::notice::{Change, Kind};
        let fake = FakeRunner::default();
        let calls = fake.calls();
        for _ in 0..4 {
            fake.clone()
                .fail_next_start(RunnerError::Unreached("herdr-core is down".into()));
        }
        let mut runners = Runners::default();
        runners.add(Box::new(fake));
        let mut h = temet_work_core::Host::new(
            World::default(),
            vec![Box::new(Programs), Box::new(runners)],
        );
        for e in group_of(1, &["1"]) {
            h.handle(0, e).expect("setup");
        }
        let starts = || {
            calls
                .lock()
                .expect("calls")
                .iter()
                .filter(|c| matches!(c, fake::Call::Start(_)))
                .count()
        };
        let mut told = Vec::new();
        let mut tell = |flushed: temet_work_core::host::Flushed| {
            let events = flushed.batch.events.into_iter();
            told.extend(events.filter_map(|(_, e)| match e {
                Event::NoticeChanged { owner, change }
                    if owner == temet_work_core::Stream::Issue(IssueId::new("ankh", "1")) =>
                {
                    Some(*change)
                }
                _ => None,
            }));
        };
        for (n, minute) in [0, 1, 3, 15, 23].into_iter().enumerate() {
            let at = minute * START_AGAIN_MS;
            tell(h.flush(at).expect("flush"));
            assert_eq!(starts(), n + 1, "one start at {at}");
            tell(h.flush(at + 30_000).expect("resting"));
            assert_eq!(starts(), n + 1, "none while the runner rests");
            if n == 2 {
                for at in [7 * START_AGAIN_MS, 15 * START_AGAIN_MS - 1] {
                    let waiting = h.flush(at).expect("rate limited");
                    assert_eq!(starts(), 3);
                    assert!(
                        waiting
                            .next_ms
                            .is_some_and(|next| next <= 15 * START_AGAIN_MS)
                    );
                }
                let loaded = World::from_loaded(h.world().objects(), BTreeMap::new());
                assert_eq!(loaded.launches, h.world().launches);
            }
        }
        assert!(
            !h.problems().keys().any(|k| k.starts_with("gave up")),
            "{:?}",
            h.problems()
        );
        let running: Vec<&str> = h
            .world()
            .agents
            .values()
            .filter(|a| a.state != AgentState::Ended)
            .map(|a| a.id.0.as_str())
            .collect();
        assert_eq!(running, ["refiner-5"]);
        assert!(
            matches!(&told[..], [Change::Began { notice, .. }, Change::Ended { id, at_ms }]
                if notice.kind == Kind::StartFailed && notice.id == *id
                    && notice.text.ends_with("did not start: herdr-core is down")
                    && *at_ms == 23 * START_AGAIN_MS),
            "four failures and a start that worked are one notice: {told:?}"
        );
    }

    #[test]
    fn a_start_send_or_stop_that_comes_back_for_an_agent_that_ended_meanwhile_changes_nothing() {
        let (mut part, handle) = shared();
        let mut w = world();
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f1")),
            )
            .expect("launch");
        let agent = launch.agent.clone();
        let start = Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["cat".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        };
        let Outcome::Later { events, work } = part.carry_out(&start, &w, 0) else {
            panic!("the start is work");
        };
        apply(&mut w, &events);
        let stop = Effect::StopAgent {
            agent: agent.clone(),
        };
        let Outcome::Done { events, .. } = part.carry_out(&stop, &w, 0) else {
            panic!("ended at once");
        };
        assert!(events.is_empty(), "start: {events:?}");
        assert!(w.launch_pending(&agent));
        assert_ne!(w.agents[&agent].state, AgentState::Ended);
        assert!(matches!(part.carry_out(&start, &w, 1), Outcome::Failed(_)));
        handle
            .fake
            .lock()
            .unwrap()
            .fail_next_stop(RunnerError::Unreached("the clacks is down".into()));
        let Outcome::Later {
            work: stop_work, ..
        } = part.settled(work.wait(), &w, 2)
        else {
            panic!("cancelled launch must stop");
        };
        assert!(matches!(
            part.settled(stop_work.wait(), &w, 2),
            Outcome::Failed(_)
        ));
        assert!(w.launch_pending(&agent));
        assert_eq!(stops(&handle), 1);
        step(&mut part, &mut w, 3);
        assert!(
            w.launch_pending(&agent),
            "a live report does not release a failed cancellation"
        );
        let reloaded = World::from_loaded(w.objects(), BTreeMap::new());
        assert!(matches!(
            part.carry_out(&author_run(&reloaded), &reloaded, 3),
            Outcome::Failed(_)
        ));
        let stopped = step(&mut part, &mut w, 2 + STOP_AGAIN_MS);
        assert!(ended(&stopped, &agent), "{stopped:?}");
        assert!(!w.launch_pending(&agent));
        assert_eq!(stops(&handle), 2, "one retry stops the terminal");
        assert!(part.terminals.is_empty(), "start");

        let (mut part, _handle) = shared();
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let author = run(&mut part, &mut w, &["claude"]);
        let fix = Effect::RequestFix {
            issue: IssueId::new("ankh", "1"),
            points: vec!["no test for a stopped clock".into()],
        };
        let Outcome::Later { work, .. } = part.carry_out(&fix, &w, 0) else {
            panic!("the fix is sent as work");
        };
        w.apply(&Event::AgentChanged {
            agent: author,
            state: AgentState::Ended,
            lost: false,
        });
        assert_eq!(settle_all(&mut part, &w, 0, work), [], "send: no told");
        assert_eq!(part.waiting(), 0, "send");

        let (mut part, handle) = shared();
        let mut w = world();
        disks_read(&mut part, &w);
        let agent = run(&mut part, &mut w, &["cat"]);
        let Outcome::Later { work, .. } = part.carry_out(
            &Effect::StopAgent {
                agent: agent.clone(),
            },
            &w,
            0,
        ) else {
            panic!("the check is work");
        };
        let Outcome::Later { work, .. } = part.settled(work.wait(), &w, 0) else {
            panic!("the clean checkout can stop");
        };
        w.apply(&Event::AgentChanged {
            agent,
            state: AgentState::Ended,
            lost: false,
        });
        assert_eq!(
            settle_all(&mut part, &w, 0, work),
            [],
            "stop: taken quietly"
        );
        assert_eq!(stops(&handle), 1, "stop");
        assert!(part.terminals.is_empty(), "stop");
        assert!(
            part.due(&w, STOP_AGAIN_MS).work.is_empty(),
            "stop: nothing tried again"
        );
    }

    #[test]
    fn an_error_line_read_after_the_agent_reported_another_state_changes_nothing() {
        let (mut part, handle) = shared();
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let author = run(&mut part, &mut w, &["claude"]);
        step(&mut part, &mut w, 0);
        let t1 = TerminalId("t1".into());
        handle
            .fake
            .lock()
            .expect("fake")
            .end_in_error(&t1, OVERLOADED);
        let due = part.due(&w, 1);
        let [read] = <[Work; 1]>::try_from(due.work).expect("one read");
        handle.fake.lock().expect("fake").unblock(&t1);
        handle.fake.lock().expect("fake").keep_working(&t1);
        let _ = handle
            .fake
            .lock()
            .expect("fake")
            .send(&t1, "carry on", false);
        let polled = step(&mut part, &mut w, 2);
        assert!(working(&w.agents[&author].state), "{polled:?}");
        assert_eq!(settle_all(&mut part, &w, 3, read), [], "out of date");
    }

    /// A fake runner whose start reaches it and starts the terminal, then fails
    /// as a request herdr-core never answered does.
    #[derive(Clone, Default)]
    struct Unanswered(FakeRunner);

    impl Runner for Unanswered {
        fn id(&self) -> &'static str {
            "unanswered"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
            self.0.start(start)?;
            Err(RunnerError::Other(
                "herdr-core: no answer to terminal.run within 10 s (io)".into(),
            ))
        }
        fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
            self.0.exec(machine, program)
        }
        fn send(
            &self,
            t: &TerminalId,
            text: &str,
            only_if_idle: bool,
        ) -> Result<Delivery, RunnerError> {
            self.0.send(t, text, only_if_idle)
        }
        fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
            self.0.screen(t)
        }
        fn stop(&self, t: &TerminalId) -> Result<(), RunnerError> {
            self.0.stop(t)
        }
        fn feed(&self) -> Arc<dyn Feed> {
            self.0.feed()
        }
    }

    /// `run_events`'s start of author-1 on ankh#1, as an effect.
    fn author_run(w: &World) -> Effect {
        let launch = w
            .launch(
                &GroupId::new("watch"),
                Role::Author,
                &IssueId::new("ankh", "1"),
                Some(&FolderId::new("f1")),
            )
            .expect("launch");
        Effect::Run {
            launch: Box::new(launch),
            before: None,
            resume: None,
            program: Program {
                argv: vec!["claude".into()],
                env: vec![],
            },
            runtime: "fake".into(),
        }
    }

    #[test]
    fn a_terminal_that_comes_up_after_its_start_went_unanswered_is_stopped() {
        let runner = Unanswered::default();
        let calls = runner.0.calls();
        let mut part = Runners::default();
        part.add(Box::new(runner));
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let events = run_events(&mut part, &mut w, &["claude"]);
        let author = AgentId::new("author-1");
        assert!(
            matches!(events.as_slice(), [
                Event::AgentStarted { .. },
                Event::LaunchPending { .. },
                Event::AgentNotStarted { agent, why },
            ] if *agent == author && why.contains("no answer")),
            "{events:?}"
        );
        let polled = step(&mut part, &mut w, 0);
        assert_eq!(
            polled,
            [Event::LaunchSettled {
                agent: author.clone(),
                up: false,
            }]
        );
        assert!(!w.launch_pending(&author));
        let stopped: Vec<fake::Call> = calls
            .lock()
            .expect("calls")
            .iter()
            .filter(|c| matches!(c, fake::Call::Stop(_)))
            .cloned()
            .collect();
        assert_eq!(stopped, [fake::Call::Stop(TerminalId("t1".into()))]);
        assert!(!part.unknown.contains("author-1"), "forgotten once stopped");
        assert!(step(&mut part, &mut w, 1).is_empty());
    }

    #[test]
    fn a_start_that_went_unanswered_uses_its_reported_terminal_and_honours_cancellation() {
        for cancel in [false, true] {
            let runner = Unanswered::default();
            let calls = runner.0.calls();
            let mut part = Runners::default();
            part.add(Box::new(runner));
            let mut w = world();
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            let run = author_run(&w);
            let agent = AgentId::new("author-1");
            let Outcome::Later { events, work } = part.carry_out(&run, &w, 0) else {
                panic!("the start is work");
            };
            apply(&mut w, &events);
            let note = work.wait();
            step(&mut part, &mut w, 0);
            if cancel {
                assert_eq!(
                    part.carry_out(
                        &Effect::StopAgent {
                            agent: agent.clone()
                        },
                        &w,
                        0
                    ),
                    Outcome::done()
                );
                assert!(w.launch_pending(&agent));
            }
            let events = match part.settled(note, &w, 0) {
                Outcome::Done { events, .. } if !cancel => events,
                Outcome::Later { work, .. } if cancel => settle_all(&mut part, &w, 0, work),
                other => panic!("cancel {cancel}: {other:?}"),
            };
            assert!(events.contains(&Event::LaunchSettled {
                agent: agent.clone(),
                up: !cancel,
            }));
            apply(&mut w, &events);
            assert!(!w.launch_pending(&agent));
            assert_eq!(part.terminals.contains_key("author-1"), !cancel);
            assert!(part.unknown.is_empty());
            assert_eq!(
                w.agents[&agent].state,
                if cancel {
                    AgentState::Ended
                } else {
                    AgentState::Idle
                }
            );
            let calls = calls.lock().unwrap();
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c, fake::Call::Start(_)))
                    .count(),
                1
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|c| matches!(c, fake::Call::Stop(_)))
                    .count(),
                usize::from(cancel)
            );
        }
    }

    /// A fake runner whose next stop and next start panic, as code that fails
    /// in the middle of a call does.
    #[derive(Clone, Default)]
    struct Panics {
        fake: FakeRunner,
        stop: Arc<std::sync::atomic::AtomicBool>,
        start: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Runner for Panics {
        fn id(&self) -> &'static str {
            "panics"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
            if self.start.swap(false, std::sync::atomic::Ordering::SeqCst) {
                panic!("the octarine fuse blew mid-start");
            }
            self.fake.start(start)
        }
        fn send(
            &self,
            t: &TerminalId,
            text: &str,
            only_if_idle: bool,
        ) -> Result<Delivery, RunnerError> {
            self.fake.send(t, text, only_if_idle)
        }
        fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
            self.fake.screen(t)
        }
        fn stop(&self, t: &TerminalId) -> Result<(), RunnerError> {
            if self.stop.swap(false, std::sync::atomic::Ordering::SeqCst) {
                panic!("the octarine fuse blew mid-stop");
            }
            self.fake.stop(t)
        }
        fn feed(&self) -> Arc<dyn Feed> {
            self.fake.feed()
        }
    }

    #[test]
    fn a_runner_call_that_panics_clears_what_its_work_held() {
        let runner = Panics::default();
        let mut part = Runners::default();
        part.add(Box::new(runner.clone()));
        let mut w = world();
        disks_read(&mut part, &w);
        let agent = run(&mut part, &mut w, &["cat"]);
        runner.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let stop = Effect::StopAgent {
            agent: agent.clone(),
        };
        let Outcome::Failed(why) = carry(&mut part, &stop, &w) else {
            panic!("the stop fails");
        };
        assert!(why.contains("the octarine fuse blew mid-stop"), "{why}");
        assert!(part.stopping.is_empty());
        let again = part.due(&w, STOP_AGAIN_MS);
        let [work] = <[Work; 1]>::try_from(again.work).expect("the stop again");
        assert!(
            ended(&settle_all(&mut part, &w, STOP_AGAIN_MS, work), &agent),
            "the second try ends it"
        );
        runner
            .start
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut w = world();
        let events = run_events(&mut part, &mut w, &["cat"]);
        assert!(
            matches!(events.as_slice(), [
                Event::AgentStarted { .. },
                Event::LaunchPending { .. },
                Event::AgentNotStarted { why, .. },
            ] if why.contains("the octarine fuse blew mid-start")),
            "{events:?}"
        );
        assert!(part.starting.is_empty());
        assert!(part.unknown.contains("author-1"));
    }

    /// A fake runner whose starts each wait until `of` starts have arrived,
    /// for a few seconds at most: starts made one after another fail.
    #[derive(Clone)]
    struct Gathering {
        fake: FakeRunner,
        of: usize,
        arrived: Arc<(Mutex<usize>, std::sync::Condvar)>,
    }

    impl Runner for Gathering {
        fn id(&self) -> &'static str {
            "gathering"
        }
        fn is_default(&self) -> bool {
            true
        }
        fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
            let (count, all_in) = &*self.arrived;
            let mut n = count.lock().expect("count");
            *n += 1;
            all_in.notify_all();
            let (n, waited) = all_in
                .wait_timeout_while(n, std::time::Duration::from_secs(5), |n| *n < self.of)
                .expect("count");
            if waited.timed_out() {
                return Err(RunnerError::Other(format!(
                    "only {} of {} starts arrived together",
                    *n, self.of
                )));
            }
            drop(n);
            self.fake.start(start)
        }
        fn send(
            &self,
            t: &TerminalId,
            text: &str,
            only_if_idle: bool,
        ) -> Result<Delivery, RunnerError> {
            self.fake.send(t, text, only_if_idle)
        }
        fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
            self.fake.screen(t)
        }
        fn stop(&self, t: &TerminalId) -> Result<(), RunnerError> {
            self.fake.stop(t)
        }
        fn feed(&self) -> Arc<dyn Feed> {
            self.fake.feed()
        }
    }

    #[test]
    fn five_starts_handed_out_together_run_at_the_same_time() {
        let runner = Gathering {
            fake: FakeRunner::default(),
            of: 5,
            arrived: Arc::default(),
        };
        let starts = runner.fake.starts();
        let mut runners = Runners::default();
        runners.add(Box::new(runner));
        let mut h = temet_work_core::Host::new(
            World::default(),
            vec![Box::new(Programs), Box::new(runners)],
        )
        .defer();
        for e in group_of(5, &["1", "2", "3", "4", "5"]) {
            h.handle(0, e).expect("setup");
        }
        let jobs = h.flush(0).expect("flush").jobs;
        assert_eq!(
            jobs.len(),
            6,
            "five starts and the read of this machine's disk"
        );
        let running: Vec<_> = jobs
            .into_iter()
            .map(|job| std::thread::spawn(move || job.run()))
            .collect();
        for finished in running {
            h.settle(1, finished.join().expect("a start"))
                .expect("settle");
        }
        assert_eq!(starts.lock().expect("starts").len(), 5);
        assert!(
            h.world()
                .agents
                .values()
                .all(|a| a.state != AgentState::Ended),
            "each start came back with its terminal: {:?}",
            h.world().agents
        );
    }
}

#[cfg(test)]
mod deliver_tests;
