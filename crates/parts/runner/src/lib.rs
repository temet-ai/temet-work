//! Runners: where agent sessions run. A runner starts a labelled terminal, sends
//! it text, reads its screen, stops it, and reports how each terminal's status
//! changes through its [`Feed`].
//!
//! This crate holds the [`Runner`] contract, its [`wire`] types and the schema
//! made from them, and a deterministic [`fake::FakeRunner`]. The checks every
//! runner runs are in the `temet-work-conformance` crate. A service depends on
//! the parts it serves only.
//!
//! The part decides on the daemon's loop and calls a runner only from
//! [`Work`], which the daemon runs away from the loop. A runner takes its
//! calls on `&self` and keeps them apart itself, so several run at once, as
//! five agents' starts do; what it has seen comes in through its feed, which
//! the loop reads without waiting on any call. A call that waits on a
//! terminal service holds up nothing on the loop.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use temet_work_core::brief;
use temet_work_core::corpus::{Dir, Rule, Subject};
use temet_work_core::ids::{AgentId, FolderId, IssueId, MachineId, ProjectId};
use temet_work_core::launch::{AGENT_VAR, InputCheck, Launch, PERSON_VAR, ResumeRun, SECRET_VAR};
use temet_work_core::model::{Account, AgentState, DiskReading, FolderKind, Reading, Role};
use temet_work_core::records::TEXT_BYTES;
use temet_work_core::sender::Digest;
use temet_work_core::settings::{Choice, Scope};
use temet_work_core::tests_changed::BugRun;
use temet_work_core::world::LOCAL;
use temet_work_core::{Answer, Due, Effect, Event, Note, Outcome, Part, Work, World};

/// The core types this contract uses, re-exported so services need no other crate.
pub use temet_work_core::launch::Program;
pub use temet_work_core::work::Wake;

pub mod bug_test;
pub mod corpus;
pub mod deliver;
pub mod disk;
pub mod fake;
pub mod prepare;
pub mod reset;
pub mod wire;

/// What the daemon types into an agent whose limit has reset.
pub const CONTINUE: &str = "continue";

/// How long after the reset time an error line gives the daemon sends
/// [`CONTINUE`]. The line gives minutes only and clocks drift, and a continue
/// sent too early comes straight back with the same error. New agents start on
/// the limited account after the same time ([`temet_work_core::limit`]).
pub const CONTINUE_AFTER_MS: u64 = temet_work_core::limit::RESET_GRACE_MS;

/// How long the runner part waits after a failed stop before it tries again:
/// a stop the loop asked for ([`Effect::StopAgent`]), the stop after an agent's
/// last reminder, or the stop of an ended agent's terminal. It tries once this
/// long (a minute) has passed after the first failure, doubling the delay
/// after each consecutive failure up to thirty minutes. A stop of an agent that has not
/// ended is listed under Problems while it keeps failing.
pub const STOP_AGAIN_MS: u64 = 60_000;

/// Consecutive operation failures double their wait, up to thirty minutes.
const RETRY_MAX_MS: u64 = 30 * 60_000;

fn retry_delay(base: u64, failures: u32) -> u64 {
    base.saturating_mul(1u64 << failures.saturating_sub(1).min(31))
        .min(RETRY_MAX_MS)
}

/// How long the runner part waits after a terminal failed to start on a
/// runner and machine before it starts another there: initially a minute,
/// doubling after each failure up to thirty minutes. A start asked
/// for before then is refused with the reason the last one failed, so a runner
/// that cannot be reached is not asked again at every batch.
pub const START_AGAIN_MS: u64 = 60_000;

/// How long the runner part waits after a work folder's preparation for an
/// issue failed, or found a main folder not clean on its default branch,
/// before it prepares that folder for that issue again: initially a minute,
/// doubling after each failure up to thirty minutes. The loop
/// asks after every batch; an ask before then is answered with the last
/// reason. Starts of terminals on the folder's machine are not held back.
pub const PREPARE_AGAIN_MS: u64 = 60_000;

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
/// try waits, while the feed says its updates are not coming in. Each try that
/// fails doubles the wait, up to [`FOLLOW_AGAIN_MAX_MS`]; one that opens the
/// feed, or a feed found open, brings it back to this.
pub const FOLLOW_AGAIN_MS: u64 = 5_000;

/// The longest the part waits between tries to open a feed that stays closed.
pub const FOLLOW_AGAIN_MAX_MS: u64 = 60_000;

/// How long after the runner part asked for a live agent's reading it asks
/// again: a minute. The read runs the program the world holds for the agent
/// ([`World::usage_programs`]) on the agent's machine, which starts a process
/// there, and a reading moves once per turn, so a minute loses nothing a
/// person would see and is never asked at every batch.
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
    /// How many turns the terminal has finished, as its runner counts them;
    /// `None` from a runner that does not count them. herdr-core's `turn` goes
    /// up each time the status leaves working. One or more says a turn has
    /// ended even when no update said working, as after a daemon restart: the
    /// count is the runner's, so it outlives the daemon's memory of what it saw.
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
    /// The runner could not be reached, so nothing was sent and the call
    /// changed nothing; the text says why. A call that may have reached the
    /// runner before it failed is [`RunnerError::Other`]. Callers treat it as
    /// they treat `Other`, except a stop ([`Runners`]), which needs to know
    /// whether its kill may have landed, and a start, whose terminal may have
    /// come up.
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

/// One runner, added by a service. Its calls may wait on a terminal
/// service: the part makes them from work only, and several at once, so a
/// runner keeps what its calls share safe itself, and lets a call that waits
/// hold up no other.
pub trait Runner: Send + Sync {
    /// A short, stable id: the name of the service that adds it (`herdr`).
    fn id(&self) -> &'static str;

    /// Whether this is the runner used when no setting names one. The build's
    /// first default one wins.
    fn is_default(&self) -> bool {
        false
    }

    /// Starts a program in a new labelled terminal. A start that fails after
    /// it may have reached the runner, as one that got no answer, is
    /// [`RunnerError::Other`]: the part ends the agent and stops a terminal
    /// that reports for it later.
    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError>;

    /// Runs `program` to its end on `machine` (this one when `None`), with no
    /// terminal, its arguments as given and no shell, and returns what it wrote
    /// to standard output. A program that cannot be started, ends with a
    /// nonzero exit or runs out of time is an error that says why in one line:
    /// what happened, with the first line it wrote to standard error, or what to
    /// do about it.
    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        let _ = (machine, program);
        Err(RunnerError::NotBuilt(
            "running a program to its end without a terminal".into(),
        ))
    }

    /// Runs `program` as [`Runner::exec`] does, giving it up to `limit` to
    /// finish: for a program that may take longer than the runner's own limit
    /// on `exec`, such as a worktree's fetch and the project's setup
    /// ([`prepare::WITHIN`]). A runner whose `exec` has no limit of its own
    /// runs it with `exec`.
    fn exec_within(
        &self,
        machine: Option<&str>,
        program: &Program,
        limit: Duration,
    ) -> Result<String, RunnerError> {
        let _ = limit;
        self.exec(machine, program)
    }

    /// Types `text` and presses Enter, and says whether the program started a
    /// turn ([`Delivery`]). With `only_if_idle`, a terminal in a turn refuses
    /// with [`RunnerError::Busy`]; otherwise the text waits for the next turn.
    /// A terminal at a prompt always refuses with [`RunnerError::Blocked`]. A
    /// refusal types nothing.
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

    /// Ends the terminal's program and removes the terminal.
    fn stop(&self, terminal: &TerminalId) -> Result<(), RunnerError>;

    /// Opens what brings this runner's updates into its feed when it is not
    /// open, such as an event subscription. The part calls it from work when
    /// the feed says its updates are not coming in ([`Feed::following`]), and
    /// again after each try while it still says so, after [`FOLLOW_AGAIN_MS`] and
    /// then twice as long each time, up to [`FOLLOW_AGAIN_MAX_MS`]. A
    /// runner whose updates need nothing opened does nothing.
    fn follow(&self) -> Result<(), RunnerError> {
        Ok(())
    }

    /// Where this runner's updates come in. The part takes it once, when the
    /// runner is added, and reads it on the daemon's loop while a call of this
    /// runner's may be running, so it touches only what the runner's own
    /// thread fills, never what a call holds.
    fn feed(&self) -> Arc<dyn Feed>;
}

/// What a runner has seen, read without its calls ([`Runner::feed`]): every
/// method returns at once and waits on nothing a runner call holds.
pub trait Feed: Send + Sync {
    /// The updates since the last call, oldest first.
    fn updates(&self) -> Vec<Update>;

    /// The terminals it has listed in full since the last call, each with its
    /// labels, if it has: on connecting, a runner lists every terminal it holds,
    /// and one that is not on the list is gone. The list stands on its own, so it
    /// does not matter which call to `updates` its terminals' states arrive in.
    fn listed(&self) -> Option<Vec<Update>> {
        None
    }

    /// The latest status of `terminal` among the updates it holds that
    /// `updates` has not handed back yet, read without taking them: the next
    /// call to `updates` still returns them. As [`latest_of`] picks it: the
    /// first that ends the terminal, gone or lost, else the newest. `None` when
    /// it holds none for the terminal, and for a feed that does not keep
    /// updates between calls.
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
/// first: the first that ends the terminal, gone or lost, as the next `due`
/// ends its agent with that one; else the newest. `None` when none is
/// `terminal`'s.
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
}

/// The count of reminders to an agent its issue waits on. A reminder's turn
/// that ends in an error after it was seen working for at least `remind_after`
/// (ten minutes by default) has recovered: a new count starts at that error. A
/// shorter one counts toward the stop, timed from the last reminder.
#[derive(Clone)]
struct Count {
    /// When its clock last started: when the count began (at the error, after
    /// a retry that recovered), or the last reminder.
    since: u64,
    /// The reminders sent.
    nudges: u32,
    /// What the latest `due` saw the agent doing.
    saw: Saw,
    /// Whether the agent is held as starting: idle, and neither seen working
    /// by this daemon nor reported by its runner to have finished a turn. Such
    /// a count is never reminded or stopped, and gives way to a fresh one once
    /// the agent is past starting.
    starting: bool,
    /// Whether it has been held as starting for `remind_after` ×
    /// [`STARTING_FOR`] or longer, so it is listed under Problems as never
    /// reported working.
    never_worked: bool,
    /// When the stop after the last reminder last failed. It is tried again
    /// after a growing delay beginning at [`STOP_AGAIN_MS`].
    last_try_ms: Option<u64>,
    stop_failures: u32,
    /// Why that try failed.
    refusal: Option<RunnerError>,
    /// Whether a refused try of that stop may have reached the runner, which
    /// may then have carried it out: any refusal but
    /// [`RunnerError::Unreached`]. A loss of the agent reported after it is
    /// the daemon's own doing, so it ends the agent as an ordinary end. Once
    /// set it stays set, whatever later tries answer.
    may_have_stopped: bool,
}

/// A stop the loop asked for ([`Effect::StopAgent`]) whose last try failed.
struct Refused {
    failures: u32,
    /// When that try came back.
    at_ms: u64,
    /// Why it failed.
    why: String,
    /// Whether any refused try of it may have reached the runner, which may
    /// then have carried it out: any refusal but [`RunnerError::Unreached`].
    /// As with [`Count::may_have_stopped`], a loss reported after it is the
    /// daemon's own doing and ends the agent as an ordinary end.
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
    /// Stopped on an error, with no limit reset to wait for.
    Errored,
    /// In a turn that followed a reminder and an error, first seen working by
    /// the `due` at `from`. The count is kept until the turn shows how it
    /// ends. It has recovered if it ends between turns, or in an error
    /// `remind_after` or more after `from`; an earlier error counts toward the
    /// stop, timed from the last reminder.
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
    /// [`CONTINUE`], for the limit that reset at `at`.
    Continue { at: u64 },
}

/// What a runner call brought back, for [`Part::settled`].
enum Called {
    /// What the program that checks an account's sign-in printed, or why it
    /// could not run.
    SignIn {
        account: Account,
        result: Result<String, RunnerError>,
    },
    /// A try to open the runner's feed has ended.
    Followed { runner: usize },
    /// An agent's terminal started, or why not.
    Started {
        agent: String,
        runner: usize,
        machine: Option<String>,
        result: Result<TerminalId, NotUp>,
        /// For a start that was to resume a session: whether it did, or why
        /// the fresh program started instead.
        resumed: Option<Result<(), String>>,
        /// The machine and checkout whose readers' folder was made ready first.
        readers_ready: Option<(MachineId, String)>,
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
    /// What the program that reads an agent's session printed, or why it
    /// could not run.
    Usage {
        agent: String,
        result: Result<String, RunnerError>,
    },
    /// What the program that reads a machine's work disk printed, asked at
    /// `read_ms`, or why it could not run.
    Disk {
        machine: MachineId,
        read_ms: u64,
        result: Result<String, RunnerError>,
    },
    /// What the program that reads an account's usage windows printed, or why
    /// it could not run.
    Limits {
        account: Account,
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
    found: Option<Result<(), String>>,
    retry: Option<Failure>,
}

/// What an account's sign-in check found, from what its program printed: one
/// [`temet_work_core::launch::SignIn`] as JSON. Only that answer saying no is
/// "not signed in"; a program that could not run, as on a machine that cannot
/// be reached or with a `temet-work` older than this daemon, or that printed
/// anything else, is a check that could not be made.
fn sign_in_found(result: Result<String, RunnerError>) -> Result<(), String> {
    let out = result.map_err(|e| format!("cannot check the sign-in: {e}"))?;
    let line = out
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    match serde_json::from_str::<temet_work_core::launch::SignIn>(line.trim()) {
        Ok(s) if s.signed_in => Ok(()),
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

/// The runner part: the runners compiled into this build, in the order they were added.
///
/// It starts each agent's program in a labelled terminal with the runner its `runner`
/// setting names (the build's default when none does), turns runner updates into agent events, and delivers text to an
/// agent between its turns, holding it while the agent is working. A terminal
/// reported gone or lost ends its agent, and is stopped so nothing stays under
/// the agent's labels, such as the shell herdr-core puts in place of a lost
/// program. Only the end of a lost one says its program was lost, so that it
/// uses up no start, and only when the daemon did not cause the loss: a loss
/// reported after the daemon asked for the agent's stop, and the runner may
/// have carried it out, is an ordinary end ([`Runners::remind`]). A stop the
/// loop asks for that fails is tried again with increasing delays, until
/// it works or the runner says the terminal is gone or unknown, and the agent
/// is then reported ended.
///
/// Every runner call is work: a start, a stop, a send and a screen read. An
/// agent is recorded as started when the part decides to start it, before
/// its terminal is up, so the next start in the same batch is numbered after
/// it; one whose terminal then fails to start is recorded as not started
/// ([`Event::AgentNotStarted`]). While an agent's stop or send runs, asking
/// for another starts nothing; a result that comes back after its agent has
/// ended reports nothing.
#[derive(Default)]
pub struct Runners {
    adapters: Vec<Adapter>,
    /// Each agent's terminal: the runner that holds it and its id there.
    terminals: BTreeMap<String, (usize, TerminalId)>,
    /// Text waiting for its agent to finish a turn.
    outbox: Vec<Message>,
    /// Agents started since the runner last listed its terminals: a list taken
    /// before they started does not have them.
    started_here: BTreeSet<String>,
    /// The reminder count of each idle or errored agent its issue waits on.
    counts: BTreeMap<String, Count>,
    /// Whether each agent whose terminal has reported to this daemon is past
    /// starting: the terminal has reported working or an error, or its runner
    /// a finished turn. One that is not is held as starting while idle
    /// ([`Runners::remind`]). An agent missing here has had no report since
    /// this daemon started, as just after a restart before its runner
    /// connects, and is timed by its state on record.
    begun: BTreeMap<String, bool>,
    /// Agents whose terminal this daemon has stopped, so the update saying
    /// it is gone is not taken for a terminal left behind.
    stopped: BTreeSet<String>,
    /// The terminals of ended agents whose stop failed: the runner that holds
    /// each and when it was last tried. Each is tried again
    /// after a growing delay beginning at [`STOP_AGAIN_MS`], until it is stopped or its runner says it is
    /// gone or unknown.
    unstopped: BTreeMap<String, (usize, TerminalId, u64, u32)>,
    /// The agents whose stop the loop asked for ([`Effect::StopAgent`]) and
    /// whose last try failed. Each is tried again
    /// after its growing delay, by `due` or when the
    /// loop asks again, until the stop works or its runner says the terminal is
    /// gone or unknown; an ask before then answers with that try's reason.
    /// One its issue waits on again is dropped; one a person stopped never is,
    /// since nothing waits on it.
    refused: BTreeMap<String, Refused>,
    /// The agents whose terminal is starting, by the runner starting it.
    starting: BTreeMap<String, usize>,
    /// The agents whose start is to resume an earlier agent's session: that
    /// agent, the session's id and the numbers of the messages on its issue
    /// the resume was started to hear (none for any other resume), until the
    /// start comes back.
    resuming: BTreeMap<String, (AgentId, String, Vec<u32>)>,
    /// The agents whose terminal resumed a session and has not yet shown it is
    /// past starting ([`Runners::begun`]): one that ends before it does, as
    /// when the runtime finds no such session, is reported as not started, so
    /// the next start is fresh. In memory only: after a restart such an end is
    /// an ordinary one.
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
    /// The last start that failed on each runner and machine.
    start_failed: BTreeMap<(usize, Option<String>), Failure>,
    /// The last number given to a message or a read.
    serial: u64,
    /// When `due` last ran: a start or stop the loop asks for is timed by it,
    /// since the host calls `due` before it starts missing agents.
    due_ms: u64,
    /// The wake each runner's feed is given.
    wake: Wake,
    /// The time zone an error's reset time ("resets 5pm") is read in.
    zone: Zone,
    /// The folder of the daemon's own programs, put first on a local agent's
    /// `PATH`.
    programs: Programs,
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
    /// When each machine's disk was last asked to be read, with the limit it
    /// had then: the next read is asked [`READ_DISK_EVERY_MS`] later, or at
    /// once when its limit changed.
    disk_asked: BTreeMap<MachineId, (u64, Option<u64>)>,
    disk_failed: BTreeMap<MachineId, Failure>,
    /// The machines whose disk a read's work is reading.
    disk_reads: BTreeSet<MachineId>,
    /// When each account's usage windows were last asked to be read. The next
    /// read is asked [`READ_USAGE_EVERY_MS`] later.
    limits_at: BTreeMap<Account, u64>,
    limits_failed: BTreeMap<Account, Failure>,
    /// The accounts whose usage windows a read's work is reading.
    limit_reads: BTreeSet<Account>,
    /// Each declared account's sign-in check ([`World::sign_in_programs`]):
    /// when it was last asked, with the program asked, and what the last
    /// check that came back found. Checked again [`CHECK_SIGN_IN_EVERY_MS`]
    /// later, or at once when its program changes. Not logged.
    sign_ins: BTreeMap<Account, SignInCheck>,
    /// The accounts whose sign-in a check's work is checking.
    sign_in_reads: BTreeSet<Account>,
    /// When the runtime last gave each account's window, by account and the
    /// window's length in minutes, as the reads found it. Not logged: the log
    /// holds a window only when its figures change.
    confirmed: BTreeMap<(Account, u32), u64>,
    /// The work folders whose preparation is running. A folder is prepared
    /// once at a time: the loop asks again after every batch.
    preparing: BTreeSet<FolderId>,
    /// The bug tests running, by issue and review round: each runs once at a
    /// time, however often the loop asks.
    bug_tests: BTreeSet<(IssueId, u8)>,
    /// How long one run of a bug test may take; [`bug_test::LIMIT`] when not
    /// set.
    bug_test_limit: Option<Duration>,
    /// The last preparation of each folder for each issue that failed, or
    /// found a main folder not clean on its default branch. That folder is
    /// prepared for that issue again after its growing retry delay;
    /// an ask before then, or while the next try runs, is answered with its
    /// reason.
    unprepared: BTreeMap<(FolderId, IssueId), Failure>,
    /// The last failed preparation of the readers' folder of each checkout on
    /// each machine; that folder's readers start no sooner than its retry delay.
    readers_unprepared: BTreeMap<(MachineId, String), Failure>,
    /// A lock for each person's checkout on each machine, held while a
    /// program adds, fetches into or removes one of its worktrees: two such
    /// programs at once would each need a ref the other holds locked, as
    /// `refs/remotes/origin/main` in a fetch, and git refuses the second.
    checkouts: BTreeMap<(MachineId, String), Arc<Mutex<()>>>,
    /// Main folders a switch back after a merge left where they were, by
    /// machine and path, with why. Each is listed under Problems until the
    /// folder is next found clean on its default branch, by a switch back or
    /// a preparation.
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
    /// The agents whose last sends were held, typing nothing, because the
    /// input box held text or a dialog was open. One held
    /// [`deliver::HOLD_POLLS`] times in a row is listed under Problems, until
    /// a send goes or its terminal reports a turn. In memory only.
    held: BTreeMap<String, Hold>,
    /// Held input is checked after 30 then 60 seconds, then paused until a
    /// new turn demonstrates that the person sent their input.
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

/// New agents' secrets. 256 bits are read from the system's random source once,
/// when the part is made; each secret is then the SHA-256 of those bits and a
/// count, so making one on the loop reads no file. The bits stay in this
/// process only, so a secret cannot be worked out from the ones before it or
/// from the digests the log keeps.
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
    /// Reads error times in `zone`, instead of the machine's, which is read
    /// when the part is made.
    #[must_use]
    pub fn zone(mut self, zone: jiff::tz::TimeZone) -> Self {
        self.zone = Zone(zone);
        self
    }

    /// Gives each run of a plan's bug test `limit` in place of
    /// [`bug_test::LIMIT`]: tests give a short one.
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
        let feed = adapter.feed();
        feed.wake_with(self.wake.clone());
        self.adapters.push(Adapter {
            id: adapter.id(),
            default: adapter.is_default(),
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
        self.stopping.insert(agent.to_string());
        let held = Arc::clone(&self.adapters[runner].runner);
        let agent = agent.to_string();
        let lost = (agent.clone(), terminal.clone());
        Work::blocking_or(
            move || {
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
    /// ([`deliver::deliver_one`]); the agent is marked as being sent to until
    /// it comes back.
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

    /// Whether `agent` takes no send now: a send or a stop of it is running,
    /// its screen is being read for the error its turn ended in, which may be
    /// a limit that a send would be lost to, or its last send failed and
    /// neither its terminal has reported since nor [`SEND_AGAIN_MS`] has
    /// passed.
    fn cannot_send(&self, agent: &str, now_ms: u64) -> bool {
        self.sending.contains(agent)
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

    /// Reminds an idle agent its issue waits on, `reminders` times (two by default),
    /// `remind_after` minutes (ten) apart; that long after the last reminder it stops
    /// the agent's session, so the loop starts a fresh one. An agent whose turn
    /// ended in an error is idle here, unless it waits for its limit to reset.
    /// A reminder to such an agent starts a turn that may end on the error again,
    /// so its count is kept while it works. The count starts again if that turn
    /// ends between turns. It also starts again, at the error, if the turn ends
    /// in one after it was seen working for at least `remind_after`. A shorter
    /// turn that ends in an error counts toward the stop, timed from the last
    /// reminder. The reminders are queued for [`Runners::deliver`]; returns the
    /// stops' work, whose results end the agents, and notes in `next` when the
    /// next reminder, stop or starting limit is due.
    ///
    /// An agent is counted idle here only once it is past starting: its
    /// terminal has reported working, or its runner reports a finished turn
    /// (a turn count of one or more, or an error). herdr-core can report a
    /// working session idle at turn 0 and never report it working
    /// (`docs/findings/herdr-core.md`), which reads the same as an agent that
    /// finished and stopped. An idle agent not past starting is held as
    /// starting for `remind_after` × [`STARTING_FOR`] (thirty minutes at the
    /// default ten), timed like the reminders from the first `due` that saw it
    /// idle, and is neither reminded nor stopped. After that it is listed
    /// under Problems as never reported working, and is still neither
    /// reminded nor stopped: the daemon cannot tell such an agent working from
    /// stuck, so a person decides. `temet-work status` still shows it idle.
    /// Once it reports working or a finished turn its count starts afresh, so
    /// an agent that leaves starting by working and then goes idle is reminded
    /// `remind_after` after it went idle. The line goes then too, and when the
    /// agent ends or its issue stops waiting on it. An agent whose runner has
    /// reported nothing since this daemon started, as just after a restart, is
    /// timed by its state on record until the first report.
    ///
    /// An agent ends here only once its stop works, or its runner says the
    /// terminal is gone or unknown. After any other error it may still be
    /// running: it is not ended, so no fresh agent starts beside it, it keeps
    /// its terminal and its queued messages, and the stop is tried again, with
    /// no further reminder, after a growing delay starting at [`STOP_AGAIN_MS`] since
    /// the last try. It is listed under Problems while it keeps failing, until
    /// the stop works or the count is dropped. Between tries an agent in a turn,
    /// at a prompt or waiting on a limit, or one its issue no longer waits on, is
    /// not stopped, and the rules above say whether its count is kept. An agent
    /// with no terminal here, as before its runner has reported any after a
    /// restart, is not ended either.
    ///
    /// Whether it ends as lost, which uses up no start, turns on whether the
    /// daemon may have caused the loss. A refused try may have reached the
    /// runner, which may have ended the program before the refusal (herdr-core
    /// carries out the kill, then its `rm` times out or finds the terminal
    /// still live): a loss reported after that, by `due` or here, is the
    /// daemon's doing, and the agent ends as an ordinary end that uses a
    /// start, even when a later try is refused unreached. Otherwise it ends as
    /// lost when its runner's feed holds a loss of the terminal not yet taken
    /// in ([`Feed::latest`]): just before the stop, and again just after one
    /// answered with the terminal gone or unknown, as when herdr-core
    /// restarted and the stop's own call was the first to see it. A stop that
    /// worked is not read again: a loss after the daemon's own kill is the
    /// daemon's.
    ///
    /// Decision: a refusal that never reached the runner
    /// ([`RunnerError::Unreached`], such as herdr-core's socket refusing the
    /// connection) spares the start. Nothing was sent, so no kill of the
    /// daemon's can have ended the program, and its likely cause is
    /// herdr-core going down or a reboot, which is the restart case a lost
    /// end is for, and which must not use up starts.
    fn remind(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        let mut counts = std::mem::take(&mut self.counts);
        let mut work = Vec::new();
        for a in world
            .agents
            .values()
            .filter(|a| world.reminds(a) && world.looks_after(&a.id))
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
        a: &temet_work_core::model::Agent,
        before: Option<Count>,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Option<Work> {
        let issue = a.issue.as_ref();
        let agent = &a.id.0;
        // A turn that ended in an error whose line is being read is timed
        // from now, as an error with no reset; nothing is sent or stopped
        // until the line says whether it waits on a limit.
        let read = self.reading.contains_key(agent);
        let errored = AgentState::Errored {
            line: String::new(),
            resets_ms: None,
        };
        let state = if read {
            &errored
        } else {
            seen.get(&a.id).unwrap_or(&a.state)
        };
        let saw = match state {
            AgentState::Idle => Saw::Idle,
            AgentState::Errored { .. } if state.limit_reset(a.continued).is_none() => Saw::Errored,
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
        // An investigator works on no issue: its group's settings answer.
        let scope = world.agent_scope(&a.group, issue);
        let after_ms = world.number_at(&scope, Some(a.role), "remind_after") * 60_000;
        // A retry that ends between turns, or that worked for `remind_after`
        // before its error, has left the old error behind. An agent that
        // has left starting is timed from now.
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
                stop_failures: 0,
                refusal: None,
                may_have_stopped: false,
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
        if u64::from(count.nudges) < reminders {
            count.since = now_ms;
            count.nudges += 1;
            // The last reminder before the stop also asks for a handoff note.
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
            });
            return None;
        }
        // A stop running already: what it brings back says what follows.
        if self.stopping.contains(agent) {
            self.counts.insert(agent.clone(), count);
            return None;
        }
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
        // A loss its runner received after this `due` took the updates in,
        // which no stop of the daemon's may have caused: the agent ends as
        // lost, so it does not use up a start, and its terminal, where a
        // shell may now be, is still stopped.
        let spared = !count.may_have_stopped;
        let lost_before = spared && self.adapters[i].feed.latest(&terminal) == Some(Status::Lost);
        self.counts.insert(agent.clone(), count);
        Some(self.stop_work(
            agent,
            i,
            terminal,
            Stop::Reminded {
                lost_before,
                spared,
            },
        ))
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

    fn retry_problems(&self) -> impl Iterator<Item = String> + '_ {
        let describe = |operation: String, f: &Failure, base| {
            format!(
                "{operation}: {}; failed {} time(s), next attempt at {} ms",
                f.why,
                f.failures,
                f.next(base)
            )
        };
        self.start_failed.iter().map(move |((runner, machine), f)| {
            describe(format!("start via {} on {}", self.adapters[*runner].id, machine.as_deref().unwrap_or("this machine")), f, START_AGAIN_MS)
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
        .chain(self.usage_failed.iter().map(move |(agent, f)| describe(format!("read usage of {agent}"), f, READ_USAGE_EVERY_MS)))
        .chain(self.limits_failed.iter().map(move |(account, f)| describe(format!("read limits of {account}"), f, READ_USAGE_EVERY_MS)))
        .chain(self.disk_failed.iter().map(move |(machine, f)| describe(format!("read disk on {machine}"), f, READ_DISK_EVERY_MS)))
        .chain(self.refused.iter().map(|(agent, f)| {
            format!("stop {agent}: {}; failed {} time(s), next attempt at {} ms", f.why, f.failures, f.at_ms.saturating_add(retry_delay(STOP_AGAIN_MS, f.failures)))
        }))
        .chain(self.unstopped.iter().map(|(agent, (_, terminal, at, failures))| {
            format!("stop ended {agent}'s terminal {terminal}: failed {failures} time(s), next attempt at {} ms", at.saturating_add(retry_delay(STOP_AGAIN_MS, *failures)))
        }))
    }

    /// A line for each agent held as starting for its limit or longer, in
    /// agent order ([`Runners::remind`]). As with [`Runners::stop_problems`],
    /// a count that is dropped or starts afresh takes its line with it, and an
    /// agent whose terminal is gone has none.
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

    /// A line for each agent whose state has been unknown
    /// ([`AgentState::Unknown`]) for [`STARTING_FOR`] times its
    /// `remind_after` or longer, timed from when its state word last changed
    /// ([`temet_work_core::activity::Activity::since_ms`]), in agent order.
    /// Such an agent is neither reminded nor stopped, so a person hears of it
    /// here: it may be working unseen, or stuck at a prompt its runner does
    /// not know. This holds for every runner, herdr included, whose agents
    /// are unknown while herdr-core, after a restart, has no state for them.
    /// An agent whose change to unknown is not applied yet, or whose state
    /// began at an event with no time, has no line.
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
        self.terminals.remove(agent);
        self.send_failures.remove(agent);
        self.outbox.retain(|m| m.agent != agent);
        self.stopped.insert(agent.to_string());
    }

    /// Tries again each stop the loop asked for that failed [`STOP_AGAIN_MS`] or
    /// more before `now_ms`, and returns the stops' work, whose results end
    /// the agents. A try that fails is the next one's start. An agent that has
    /// ended otherwise, as when its terminal was reported gone, has no terminal
    /// here and is dropped. So is one its issue waits on again, as a reviewer
    /// whose stop failed and that has since heard the next round: the loop put
    /// it back to work, and the reminders take over.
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
                || world
                    .agents
                    .get(&id)
                    .is_none_or(|a| a.state == AgentState::Ended || world.waiting_on(a));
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
            // As at the stop after the last reminder: a loss its runner holds
            // and this `due` has not taken in ends the agent as lost, unless a
            // refused try may have caused it.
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
    fn queue(&mut self, mut message: Message) {
        let waiting = self
            .outbox
            .iter()
            .any(|m| m.agent == message.agent && m.text == message.text);
        if !waiting {
            self.serial += 1;
            message.id = self.serial;
            self.outbox.push(message);
        }
    }

    /// Starts sending what is waiting, at most one message per agent and none
    /// to an agent being sent to or stopped ([`Runners::cannot_send`]), and
    /// keeps what the agent cannot take yet and what is about a paused issue
    /// ([`World::paused`]). What waits for an agent a person stopped is
    /// dropped: it is told nothing more, even while its stop keeps failing.
    /// Returns the sends' work, whose results report each issue whose message
    /// arrived. `seen` holds the states this `due` has seen that `world` does
    /// not have yet; `only` limits it to one agent's messages.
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
            world
                .person_stopped(&AgentId::new(m.agent.clone()))
                .is_none()
        });
        for mut m in std::mem::take(&mut self.outbox) {
            if m.sending || only.is_some_and(|a| a != m.agent) {
                keep.push(m);
                continue;
            }
            // A person moved the agent's issue after it started: its step is over
            // and the loop asks its stop each round. A fix or a round queued for
            // it before the move would put it back to work, so it is dropped.
            if world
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
            // A message about an issue its agent no longer works on is dropped:
            // a person moved the agent to another issue or took it off this
            // one, and its commands for this one are refused.
            if let Some(issue) = &m.issue
                && world
                    .agents
                    .get(&AgentId::new(m.agent.clone()))
                    .is_some_and(|a| !a.works_on(issue))
            {
                continue;
            }
            // A message about a paused issue, as while the daemon is held, waits
            // until the issue is no longer paused: the loop sends no fix or
            // round to one, and one queued before the pause waits the same.
            if m.issue
                .as_ref()
                .and_then(|i| world.issues.get(i))
                .is_some_and(|i| world.paused(i))
            {
                keep.push(m);
                continue;
            }
            // A send to a session that waits on its limit is lost to the error;
            // it goes after continue.
            if world
                .agents
                .get(&AgentId::new(m.agent.clone()))
                .is_some_and(|a| limit_reset(a, seen).is_some())
            {
                keep.push(m);
                continue;
            }
            // Its runner cannot tell its state: it may be in a turn, or at a
            // prompt the runner does not know, so nothing is typed into it
            // until its runner reads a state again.
            let id = AgentId::new(m.agent.clone());
            if seen
                .get(&id)
                .or_else(|| world.agents.get(&id).map(|a| &a.state))
                == Some(&AgentState::Unknown)
            {
                keep.push(m);
                continue;
            }
            // Busy, at a prompt or unreachable last time, or a send already
            // going: it waits its turn.
            if self.cannot_send(&m.agent, now_ms) {
                keep.push(m);
                continue;
            }
            m.sending = true;
            let text = m.text.clone();
            let check = Self::input_check(world, &m.agent);
            work.push(self.send_work(&m.agent, i, terminal, text, Sending::Message(m.id), check));
            keep.push(m);
        }
        // Messages queued while this ran, by none of the above, keep their place
        // after the ones it went through.
        keep.append(&mut self.outbox);
        self.outbox = keep;
        // A hold counts while a message still waits for its agent, or while
        // a continue waits on it.
        let outbox = &self.outbox;
        self.held
            .retain(|agent, h| h.continues || outbox.iter().any(|m| m.agent == *agent));
        let held = &self.held;
        self.hold_until.retain(|agent, _| held.contains_key(agent));
        work
    }

    /// Queues the brief for the issue a person moved `agent` to
    /// ([`World::moved_brief`]), built from the issue as it is now, in place of
    /// any other brief or next-round message still waiting for it. Nothing is
    /// queued for an agent whose brief has reached it, or that no longer works
    /// on `issue`.
    fn brief_moved(&mut self, world: &World, agent: &AgentId, issue: &IssueId) {
        let Some(text) = world
            .agents
            .get(agent)
            .filter(|a| a.awaits_brief() && a.issue.as_ref() == Some(issue))
            .and_then(|_| world.moved_brief(agent))
        else {
            return;
        };
        self.outbox
            .retain(|m| !(m.agent == agent.0 && (m.briefs || m.tells) && m.text != text));
        self.queue(Message {
            id: 0,
            agent: agent.0.clone(),
            issue: Some(issue.clone()),
            text,
            tells: false,
            upto: 0,
            briefs: true,
            hears: None,
            sending: false,
        });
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

    /// Starts typing [`CONTINUE`] into each agent whose limit has reset, once
    /// [`CONTINUE_AFTER_MS`] has passed since the time its error line gave, once
    /// per limit; never into an agent a person stopped. Returns the sends'
    /// work, whose results report a `Continued` event for each and end an
    /// agent whose terminal is gone, and notes in `next` when the next limit
    /// is due. An agent whose terminal is busy or cannot be reached is tried
    /// again once it reports, or [`SEND_AGAIN_MS`] later.
    fn continue_after_reset(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        // Not one started before a person moved its issue: `continue` would put
        // it back to work on a step the issue has left.
        let due: Vec<(AgentId, u64)> = world
            .agents
            .values()
            .filter(|a| !world.before_move(a) && world.looks_after(&a.id))
            .filter(|a| world.person_stopped(&a.id).is_none())
            .filter_map(|a| {
                let at = limit_reset(a, seen)?;
                let when = at.saturating_add(CONTINUE_AFTER_MS);
                next.at(when);
                (now_ms >= when).then(|| (a.id.clone(), at))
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

    /// Starts each read of a live agent's session that is due: once
    /// [`READ_USAGE_EVERY_MS`] has passed since the last was asked for, with the
    /// program the world holds for the agent ([`World::usage_programs`]), run to
    /// its end on the agent's machine by the runner that holds its terminal. An
    /// agent with no program, one that has ended, one whose read is running and
    /// one no runner holds a terminal for yet is not read, and the reading of an
    /// agent no longer read is dropped.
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
            self.read_at.insert(agent.clone(), now_ms);
            next.at(now_ms.saturating_add(READ_USAGE_EVERY_MS));
            self.usage_reads.insert(agent.clone());
            let machine = world
                .agents
                .get(id)
                .map(|a| a.machine.0.clone())
                .filter(|m| m != LOCAL);
            let mut program = program.clone();
            // On this machine the daemon's own `temet-work` reads it, as the
            // program that trusts a folder does; another machine runs its own.
            if machine.is_none()
                && let Ok(env) = daemon_env(None, None, self.programs.0.as_deref())
            {
                program
                    .env
                    .extend(env.into_iter().filter(|(k, _)| k == "PATH"));
            }
            let held = Arc::clone(&self.adapters[*i].runner);
            let (agent, lost) = (agent.clone(), agent.clone());
            work.push(Work::blocking_or(
                move || Called::Usage {
                    agent,
                    result: held.exec(machine.as_deref(), &program),
                },
                move |why| Called::Usage {
                    agent: lost,
                    result: Err(panicked(why)),
                },
            ));
        }
        work
    }

    /// Starts each read of an account's usage windows that is due: at once for
    /// an account with a live agent that has not been read in the last
    /// [`READ_USAGE_EVERY_MS`], then once that has passed, with the program the
    /// world holds for it ([`World::account_programs`]), run to its end on the
    /// account's machine by the runner that holds one of its live agents'
    /// terminals. An account no longer read keeps its windows in the world and
    /// is asked again at once when an agent runs on it.
    fn read_limits(
        &mut self,
        world: &World,
        seen: &BTreeMap<AgentId, AgentState>,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        self.limits_at
            .retain(|account, _| world.account_programs.contains_key(account));
        self.limits_failed
            .retain(|account, _| world.account_programs.contains_key(account));
        self.confirmed
            .retain(|(account, _), _| world.usage.contains_key(account));
        let mut work = Vec::new();
        for (account, program) in &world.account_programs {
            if self.limit_reads.contains(account) {
                continue;
            }
            // The runner that holds a live agent of the account's terminal.
            let Some(i) = world
                .agents
                .values()
                .filter(|a| {
                    a.state != AgentState::Ended
                        && seen.get(&a.id) != Some(&AgentState::Ended)
                        && world.account_of(a).as_ref() == Some(account)
                })
                .find_map(|a| self.terminals.get(&a.id.0).map(|(i, _)| *i))
            else {
                continue;
            };
            if let Some(due) = self
                .limits_failed
                .get(account)
                .map(|f| f.next(READ_USAGE_EVERY_MS))
                .or_else(|| {
                    self.limits_at
                        .get(account)
                        .map(|at| at.saturating_add(READ_USAGE_EVERY_MS))
                })
                .filter(|due| now_ms < *due)
            {
                next.at(due);
                continue;
            }
            self.limits_at.insert(account.clone(), now_ms);
            next.at(now_ms.saturating_add(READ_USAGE_EVERY_MS));
            self.limit_reads.insert(account.clone());
            let machine = Some(account.machine.0.clone()).filter(|m| m != LOCAL);
            let mut program = program.clone();
            // On this machine the daemon's own `temet-work` reads it, as for a
            // session's reading; another machine runs its own.
            if machine.is_none()
                && let Ok(env) = daemon_env(None, None, self.programs.0.as_deref())
            {
                program
                    .env
                    .extend(env.into_iter().filter(|(k, _)| k == "PATH"));
            }
            let held = Arc::clone(&self.adapters[i].runner);
            let (account, lost) = (account.clone(), account.clone());
            work.push(Work::blocking_or(
                move || Called::Limits {
                    account,
                    result: held.exec(machine.as_deref(), &program),
                },
                move |why| Called::Limits {
                    account: lost,
                    result: Err(panicked(why)),
                },
            ));
        }
        work
    }

    /// Takes in what an account's reader printed: one JSON line for each
    /// window ([`temet_work_core::usage::RawReading`]). Each is checked at
    /// `now_ms`, and when its figures are news to the world
    /// ([`World::usage_news`]) it is logged as [`Event::UsageRead`]; the time
    /// it was last given is kept either way. A line that does not parse or
    /// fails the check is left out. A read that failed or printed nothing logs
    /// nothing and keeps what the world holds.
    fn after_limits(
        &mut self,
        account: Account,
        result: Result<String, RunnerError>,
        world: &World,
        now_ms: u64,
    ) -> Outcome {
        self.limit_reads.remove(&account);
        let mut events = Vec::new();
        let out = match result {
            Ok(out) => {
                self.limits_failed.remove(&account);
                out
            }
            Err(e) => {
                remember_failure(&mut self.limits_failed, account, now_ms, &e.to_string());
                return Outcome::done();
            }
        };
        for line in out.lines().filter(|l| !l.trim().is_empty()) {
            let Ok(raw) = serde_json::from_str::<temet_work_core::usage::RawReading>(line) else {
                continue;
            };
            let Ok(window) = temet_work_core::usage::check(&raw, now_ms) else {
                continue;
            };
            let confirmed = self
                .confirmed
                .entry((account.clone(), window.window_mins))
                .or_default();
            *confirmed = (*confirmed).max(raw.confirmed_ms);
            if world.usage_news(&account, &window) {
                events.push(Event::UsageRead {
                    account: account.clone(),
                    window,
                });
            }
        }
        Outcome::Done {
            events,
            effects: Vec::new(),
        }
    }

    /// Starts each check of a declared account's sign-in that is due: the
    /// program the world holds for it ([`World::sign_in_programs`]), when it
    /// is new or changed, and again [`CHECK_SIGN_IN_EVERY_MS`] after the last.
    /// It runs on the account's machine by the runner that reads that
    /// machine's disk. One check per account runs at a time; an account no
    /// longer declared loses its check and its line under Problems.
    fn check_sign_ins(&mut self, world: &World, now_ms: u64, next: &mut Next) -> Vec<Work> {
        self.sign_ins
            .retain(|a, _| world.sign_in_programs.contains_key(a));
        let mut work = Vec::new();
        for (account, program) in &world.sign_in_programs {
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
            // On this machine the daemon's own `temet-work` checks it, as for
            // an account's usage; another machine runs its own.
            if account.machine.0 == LOCAL
                && let Ok(env) = daemon_env(None, None, self.programs.0.as_deref())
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

    /// Starts each read of a machine's work disk that is due: every machine
    /// the world reads ([`World::disk_machines`]), with or without a limit,
    /// once [`READ_DISK_EVERY_MS`] has passed since the last was asked for, or
    /// at once for one never read or whose limit changed. One read per machine
    /// runs at a time, given [`disk::WITHIN`]. The readings of machines no
    /// longer read are dropped.
    fn read_disk(&mut self, world: &World, now_ms: u64, next: &mut Next) -> Vec<Work> {
        let machines = world.disk_machines();
        self.disks.retain(|m, _| machines.contains(m));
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
            let program = disk::program(&paths);
            let (m, lost) = (machine.clone(), machine.clone());
            work.push(self.git_work(
                runner,
                &machine,
                None,
                move |held, on| Called::Disk {
                    machine: m,
                    read_ms: now_ms,
                    result: held.exec_within(on, &program, disk::WITHIN),
                },
                move |e| Called::Disk {
                    machine: lost,
                    read_ms: now_ms,
                    result: Err(e),
                },
            ));
        }
        work
    }

    /// The runner that reads `machine`'s disk: for a machine with work
    /// folders, the one that runs the git programs on them, the first project's
    /// in id order with a folder there (as a worktree's removal picks it); for
    /// this machine with none, the global one.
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

    /// Starts work that opens each runner's feed whose updates are not coming
    /// in, once the wait after the last try has passed ([`FOLLOW_AGAIN_MS`],
    /// doubled by each failed try up to [`FOLLOW_AGAIN_MAX_MS`]), and notes the
    /// next try in `next`.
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
            // A runner's feed says what stops its updates.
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
    /// the agent is logged as started now, so the next start is numbered after
    /// it, and the terminal starts in work. Refused with the reason when the
    /// last start on that runner and machine failed less than
    /// [`START_AGAIN_MS`] ago.
    fn run(
        &mut self,
        world: &World,
        launch: &Launch,
        runtime: &str,
        program: &Program,
        before: Option<&Program>,
        resume: Option<&ResumeRun>,
    ) -> Outcome {
        let brief = &launch.brief;
        let scope = world.agent_scope(&launch.group, brief.issue.as_ref());
        let chosen = match self.pick(world, &scope, brief.role) {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e),
        };
        let machine = (launch.machine.0 != LOCAL).then(|| launch.machine.0.clone());
        let place = machine.clone().unwrap_or_else(|| "this machine".into());
        if let Some(f) = self.start_failed.get(&(chosen, machine.clone()))
            && self.due_ms < f.next(START_AGAIN_MS)
        {
            return Outcome::Failed(format!(
                "{}; the {} runner starts no terminal on {place} until {} ms after {} failures ({} minute wait)",
                f.why,
                self.adapters[chosen].id,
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
            Some(temet_work_core::placement::ReadersCheckout {
                checkout,
                in_use: true,
                ..
            }) => {
                let Some(path) = brief.folder.clone() else {
                    return Outcome::Failed(format!("{} has no folder to prepare", launch.agent));
                };
                let key = (launch.machine.clone(), checkout.path.clone());
                let steps = vec![prepare::refresh_readers_folder(
                    &checkout.path,
                    &path.to_string_lossy(),
                )];
                let lock = Arc::clone(self.checkouts.entry(key.clone()).or_default());
                Some(ReadersPrep {
                    path,
                    steps,
                    lock,
                    key,
                    in_use: true,
                })
            }
            Some(temet_work_core::placement::ReadersCheckout {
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
                let root = world
                    .readers
                    .as_ref()
                    .map(|r| r.to_string_lossy().into_owned())
                    .unwrap_or_default();
                steps.push(prepare::readers_folder(
                    &checkout.path,
                    &path.to_string_lossy(),
                    &root,
                ));
                let lock = Arc::clone(self.checkouts.entry(key.clone()).or_default());
                Some(ReadersPrep {
                    path,
                    steps,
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
        // Commands the agent runs are recorded as its own, carry a secret
        // only it was given, and reach this daemon with this daemon's own
        // command line.
        let secret = match self.secrets.next() {
            Ok(s) => s,
            Err(e) => {
                return Outcome::Failed(format!("cannot make a secret for {}: {e}", launch.agent));
            }
        };
        let secret_digest = digest(&secret);
        // The person token, set to empty: it tells the command line that it runs
        // in an agent's shell, and must send no person token and read no file.
        let mut added = vec![
            (AGENT_VAR.to_string(), launch.agent.0.clone()),
            (SECRET_VAR.to_string(), secret),
            (PERSON_VAR.to_string(), String::new()),
        ];
        let socket = std::env::var("TEMET_WORK_SOCKET").ok();
        let path = match daemon_env(
            remote.as_deref(),
            socket.as_deref(),
            self.programs.0.as_deref(),
        ) {
            Ok(env) => {
                // The programs run first on this machine, which make and trust
                // the folder and check a session with `temet-work`, find the
                // daemon's own command line as the agent does.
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
        // A resume runs its check, then the program that resumes the session,
        // which is the agent as the fresh program would be: the same id,
        // secret and way back to the daemon.
        let mut not_resumed = None;
        // A resume started only to hear messages never falls back to a fresh
        // start, which would know nothing they ask about.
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
        let fresh = hears.is_empty();
        let resume = match resume {
            Some(ResumeRun::Try {
                from,
                session_id,
                check,
                program: resumed,
            }) => {
                let mut check = check.clone();
                check.env.extend(path);
                let mut resumed = resumed.clone();
                resumed.env.extend(added);
                self.resuming.insert(
                    launch.agent.0.clone(),
                    (from.clone(), session_id.clone(), hears.clone()),
                );
                Some((check, resumed))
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
        self.starting.insert(agent.clone(), chosen);
        self.started_here.insert(agent.clone());
        let held = Arc::clone(&self.adapters[chosen].runner);
        let lost = (agent.clone(), machine.clone());
        let work = Work::blocking_or(
            move || {
                if let Some(r) = &readers {
                    let place = start.machine.as_deref().unwrap_or("this machine");
                    match r.run(&held, start.machine.as_deref(), place) {
                        Ok(()) => {}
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
                let (result, resumed) = start_terminal(
                    &held,
                    &agent,
                    &start,
                    before.as_ref(),
                    resume.as_ref(),
                    fresh,
                );
                Called::Started {
                    agent,
                    runner: chosen,
                    machine,
                    result,
                    resumed,
                    readers_ready: readers.filter(|r| !r.in_use).map(|r| r.key),
                }
            },
            // Whether its terminal started is not known.
            move |why| {
                let (agent, machine) = lost;
                Called::Started {
                    agent,
                    runner: chosen,
                    machine,
                    result: Err(NotUp { why, sent: true }),
                    resumed: None,
                    readers_ready: None,
                }
            },
        );
        let started = Event::AgentStarted {
            agent: launch.agent.clone(),
            group: launch.group.clone(),
            role: brief.role,
            issue: brief.issue.clone(),
            machine: launch.machine.clone(),
            folder: launch.folder.clone(),
            secret_digest: Some(secret_digest),
            runtime: Some(runtime.to_string()),
            model: brief.model.clone(),
            effort: brief.effort.clone(),
            session_id: brief.session_id.clone(),
            // The host fills these in from the world it applies the event to.
            brief: None,
            base: None,
            issue_text: None,
        };
        // The account it starts under, logged with its start.
        let under = launch.account.clone().map(|account| Event::AgentAccount {
            agent: launch.agent.clone(),
            account,
        });
        // The variant it runs, by digests and never its text, in the same batch.
        let variant = launch.variant.as_ref().map(|v| Event::AgentVariant {
            agent: launch.agent.clone(),
            variant: temet_work_core::variants::VariantUsed::of(v),
        });
        Outcome::Later {
            events: std::iter::once(started)
                .chain(under)
                .chain(variant)
                .chain(not_resumed)
                .collect(),
            work,
        }
    }

    /// Stops `agent`'s terminal for the loop ([`Effect::StopAgent`]). One whose
    /// terminal is still starting ends now, and its terminal is stopped once it
    /// is up. While its stop runs, or before a failed try is due again, it
    /// answers with that try's reason, and `due` makes the next try.
    fn stop_asked(&mut self, agent: &AgentId) -> Outcome {
        if self.starting.contains_key(&agent.0) {
            return Outcome::Done {
                events: vec![Event::AgentChanged {
                    agent: agent.clone(),
                    state: AgentState::Ended,
                    lost: false,
                }],
                effects: Vec::new(),
            };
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
        if let Some((at, why)) = refusal
            && self.due_ms < at
        {
            return Outcome::Failed(why);
        }
        let Some((i, terminal)) = self.terminals.get(&agent.0).cloned() else {
            return Outcome::Failed(format!("no terminal is known for {agent}"));
        };
        Outcome::later(self.stop_work(&agent.0, i, terminal, Stop::Asked))
    }

    /// Takes in a start that came back. A terminal that started for an agent
    /// that has ended meanwhile, as when the loop asked for its stop, is
    /// stopped, so nothing runs under its labels. A terminal that did not start
    /// ends its agent as not started, and holds back the next start on that
    /// runner and machine for [`START_AGAIN_MS`]. One whose start reached the
    /// runner and failed with no answer, as on a timeout, may be up all the
    /// same: if its terminal has reported already it stands, and otherwise
    /// the agent ends as not started and a terminal later reported for it is
    /// stopped, so a fresh agent is not the second session in its folder.
    fn after_start(
        &mut self,
        agent: String,
        runner: usize,
        machine: Option<String>,
        result: Result<TerminalId, NotUp>,
        world: &World,
        now_ms: u64,
    ) -> Outcome {
        self.starting.remove(&agent);
        let id = AgentId::new(agent.clone());
        let ended = world
            .agents
            .get(&id)
            .is_some_and(|a| a.state == AgentState::Ended);
        match result {
            Ok(terminal) if ended => {
                self.start_failed.remove(&(runner, machine.clone()));
                self.started_here.remove(&agent);
                Outcome::later(self.stop_work(&agent, runner, terminal, Stop::Ended))
            }
            Ok(terminal) => {
                self.start_failed.remove(&(runner, machine.clone()));
                self.terminals.insert(agent.clone(), (runner, terminal));
                self.started_here.insert(agent);
                Outcome::done()
            }
            // Its terminal has reported to the feed: it is up.
            Err(NotUp { sent: true, .. }) if !ended && self.terminals.contains_key(&agent) => {
                self.start_failed.remove(&(runner, machine.clone()));
                Outcome::done()
            }
            Err(NotUp { why, sent }) => {
                if sent {
                    self.unknown.insert(agent.clone());
                }
                self.started_here.remove(&agent);
                remember_failure(&mut self.start_failed, (runner, machine), now_ms, &why);
                if ended {
                    return Outcome::done();
                }
                Outcome::Done {
                    events: vec![Event::AgentNotStarted { agent: id, why }],
                    effects: Vec::new(),
                }
            }
        }
    }

    /// Takes in a stop that came back. One that ended the terminal, or found
    /// it gone or unknown, ends its agent; one of an agent that has ended
    /// already reports nothing, and is tried again with increasing delays if it
    /// failed. A failed stop of a running agent is recorded for its next try.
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
        // A loss that its runner's feed holds, read now: one the stop's own
        // call brought in, as when it reached a restarted herdr-core, is not
        // its doing.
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
        // Stopped for sitting idle after its last reminder: the next agent of
        // its role starts fresh.
        let idle = (reminded && !lost).then(|| Event::StoppedAfterReminders { agent: id.clone() });
        Outcome::Done {
            events: idle
                .into_iter()
                .chain([Event::AgentChanged {
                    agent: id,
                    state: AgentState::Ended,
                    lost,
                }])
                .collect(),
            effects: Vec::new(),
        }
    }

    /// Takes in a send that came back. A message that arrived reports its
    /// issue told, or its agent briefed, and the next message waiting for the
    /// agent goes; one dropped meanwhile, with its agent's end or by a later
    /// one in its place, reports nothing. A terminal found gone ends its
    /// agent. Any other failure keeps the message, to go once the terminal
    /// reports or [`SEND_AGAIN_MS`] later. A send that comes back for an agent
    /// that has ended changes nothing.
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
            // Nothing was typed: the box holds text or a dialog is open. The
            // checks back off; after three holds they pause and name the
            // issue under Problems until the person's input starts a turn.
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
                // The text stays in the box and is not typed again. It still
                // counts as told, so the loop does not ask for it again: a
                // person's Enter sends it.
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
                if let Some(at) = queued {
                    let m = self.outbox.remove(at);
                    if !ended {
                        if m.tells {
                            events.extend(m.issue.map(|issue| Event::Told {
                                issue,
                                upto: m.upto,
                            }));
                        } else if m.briefs {
                            events.extend(m.issue.map(|issue| Event::Briefed {
                                agent: id.clone(),
                                issue,
                            }));
                        } else if let (Some(n), Some(issue)) = (m.hears, m.issue) {
                            events.push(Event::MessageHeard {
                                issue,
                                message: n,
                                agent: id.clone(),
                                resumed: false,
                            });
                        }
                    }
                }
                if let (Sending::Continue { at }, false) = (what, ended) {
                    events.push(Event::Continued {
                        agent: id,
                        resets_ms: at,
                    });
                }
                if ended {
                    return Outcome::Done {
                        events,
                        effects: Vec::new(),
                    };
                }
                // After `continue` it waits on no limit, although the world
                // hears so only from the event above.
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
            // The terminal is gone, so its agent has ended; the loop starts and
            // tells the next one.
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
            // A normal wait for idle is not a failure. Only a new deliverable
            // status can end that wait early, including one seen during send.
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
                // Unreached guarantees nothing was typed. Other failures may
                // have delivered text, so repeating them could send it twice.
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

    /// Takes in the error line read from a terminal's screen: the agent's
    /// errored state, with the reset time the line gives in the daemon's time
    /// zone, unless the agent has reported another state since, has ended, or
    /// is already recorded as errored. What waited on the read is sent, unless
    /// the line names a limit.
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
        let resets_ms = reset::reset_time(&line, seen_ms, &self.zone.0);
        let state = AgentState::Errored { line, resets_ms };
        let events = vec![Event::AgentChanged {
            agent: id.clone(),
            state: state.clone(),
            lost: false,
        }];
        // Its reminders and stop are timed from the error, and what waited on
        // the read goes now, unless the line names a limit.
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

    /// Work that calls `run` with the runner at `runner` and `machine` (none
    /// for this one), holding the lock of the person's checkout at `checkout`
    /// on that machine when one is given, and brings back what `run` returns,
    /// or `lost` with why the work panicked.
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
        let on = (machine.0 != LOCAL).then(|| machine.0.clone());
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
    /// machine, in work: a worktree is made when missing, fetched and put at
    /// its default branch's head, detached, with nothing uncommitted; a main
    /// folder is checked to be clean on its default branch and is not
    /// changed. Then the project's `setup` runs there. While the folder's
    /// preparation runs, or within [`PREPARE_AGAIN_MS`] of one for this issue
    /// that failed, it is answered with that one's reason and nothing runs.
    fn prepare(
        &mut self,
        world: &World,
        issue: &IssueId,
        folder: &FolderId,
        now_ms: u64,
    ) -> Outcome {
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
        let (git, checkout) = match &f.kind {
            // A hand-made clone is given to its author as it is.
            FolderKind::Clone => return Outcome::done(),
            FolderKind::Worktree { checkout } => (
                prepare::worktree(checkout, &f.path, &worktrees_of(world)),
                Some(checkout.as_str()),
            ),
            FolderKind::Main => (
                prepare::main_folder(&f.path),
                f.clones.then_some(f.path.as_str()),
            ),
        };
        let command = world
            .text_at(&Scope::Project(f.project.clone()), None, "setup")
            .filter(|s| !s.trim().is_empty());
        // A checkout the daemon clones when it is missing is cloned, and set
        // up, before the folder's own steps. Neither refusal is kept for a
        // minute: the core asks again after the event that ends it.
        let clone = if f.clones {
            let checkout = checkout.unwrap_or(&f.path);
            // A main folder's own setup runs in the same folder straight after.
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
        let setup = command.map(|s| prepare::setup(&f.path, &s));
        let runner = match self.pick(world, &Scope::Task(issue.clone()), Role::Author) {
            Ok(i) => i,
            Err(e) => return Outcome::Failed(e),
        };
        self.preparing.insert(folder.clone());
        let machine = f.machine.clone();
        let done = Prepared {
            folder: folder.clone(),
            issue: issue.clone(),
            machine: machine.clone(),
            path: f.path.clone(),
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
                let git = match cloned {
                    Ok(Some(prepare::Said::Done { .. })) => held
                        .exec_within(on, &git, prepare::WITHIN)
                        .map(|out| prepare::said(&out)),
                    other => other,
                };
                // The commit is the folder's once its git program is done; the
                // setup after it says only whether it passed.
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
                Called::Prepared(Prepared { result, ..done })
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
    /// ([`Effect::RunBugTest`]) in its first work folder, on that folder's
    /// machine, in work, at the merge base and the head the round's ready read
    /// ([`bug_test::run`]). Where it cannot run, as with no work folder or in
    /// the person's own checkout, it is reported not run at once, so the round
    /// starts. A round no longer waiting, or one whose run is running, is left.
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
            &f.path,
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
            path: f.path.clone(),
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

    /// Takes in a bug test's run that came back: reported with what it found.
    /// One whose program ended badly, as at its runner's time limit, may have
    /// left the folder at the merge base: the folder is put back first
    /// ([`bug_test::restore`]), and it is reported not run once that is done.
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
            place(&tested.machine),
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
    /// `rules` take in `dir` on `machine`, in work, with the runner that runs
    /// the project's git programs. A read that cannot start, or fails, still
    /// ends in the half, with the reason in it, so the manifest says it was not
    /// read ([`corpus::read`]).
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
                let read = corpus::read(dir, &place(machine), Err(e), TEXT_BYTES);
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

    /// Takes in a preparation that came back: the folder is reported prepared
    /// for the issue, or the reason it is not is kept through its growing
    /// retry delay and the effect fails with it, listed under
    /// Problems.
    fn after_prepare(&mut self, prepared: Prepared, now_ms: u64) -> Outcome {
        let Prepared {
            folder,
            issue,
            machine,
            path,
            result,
        } = prepared;
        self.preparing.remove(&folder);
        let place = place(&machine);
        let why = match result {
            Ok(Some(prepare::Said::Done { commit })) => {
                eprintln!("prepared: {folder} ({path}{place}) for {issue}");
                self.unprepared.remove(&(folder.clone(), issue.clone()));
                self.not_switched.remove(&(machine, path));
                return Outcome::Done {
                    events: vec![Event::FolderPrepared {
                        folder,
                        issue,
                        commit,
                    }],
                    effects: Vec::new(),
                };
            }
            Ok(Some(prepare::Said::Waits {
                default,
                branch,
                uncommitted,
            })) => {
                // Back on its default branch: a switch back's line is out of
                // date, and this one says what the folder still waits on.
                if branch.as_deref() == Some(default.as_str()) {
                    self.not_switched.remove(&(machine.clone(), path.clone()));
                }
                format!(
                    "{issue} waits: {}",
                    prepare::waits_why(&path, &place, &default, branch.as_deref(), uncommitted)
                )
            }
            Ok(Some(prepare::Said::Failed { what, last })) => {
                prepare::failed_why(&what, &place, &last)
            }
            Ok(None) => format!("cannot prepare {path}{place}: its program printed no verdict"),
            Err(e) => format!("cannot prepare {path}{place}: {e}"),
        };
        eprintln!("not prepared: {folder} for {issue}: {why}");
        remember_failure(&mut self.unprepared, (folder, issue), now_ms, &why);
        Outcome::Failed(why)
    }

    /// Switches the main folder at `path` on `machine` back to its default
    /// branch after its issue merged ([`Effect::SwitchBack`]), in work, when
    /// nothing there is uncommitted. While its switch back runs, or within
    /// [`PREPARE_AGAIN_MS`] of one that failed, it is answered with that one's
    /// reason and nothing runs.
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

    /// Takes in a switch back that came back. One that ran to its end is
    /// reported finished ([`Event::SwitchBackFinished`]), whether it switched
    /// the folder or left it where it was because something there is
    /// uncommitted; one that left it is listed under Problems, with why, until
    /// the folder is next found clean on its default branch. One that failed
    /// is not reported: its reason is kept during its growing retry delay and the
    /// effect fails with it, listed under Problems.
    fn after_switch_back(
        &mut self,
        machine: MachineId,
        path: String,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        let key = (machine.clone(), path.clone());
        self.switching.remove(&key);
        let place = place(&machine);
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
            Ok(Some(prepare::Said::Failed { what, last })) => {
                not(prepare::failed_why(&what, &place, &last))
            }
            Ok(None) => not("its program printed no verdict".into()),
            Err(e) => not(e.to_string()),
        };
        eprintln!("not switched back: {why}");
        remember_failure(&mut self.unswitched, key, now_ms, &why);
        Outcome::Failed(why)
    }

    /// Removes the worktree of `folder` at `path` of the checkout at
    /// `checkout` on `machine` ([`Effect::RemoveWorktree`]), in work,
    /// whatever it holds, and prunes the checkout's list of worktrees. While
    /// its removal runs, or within [`PREPARE_AGAIN_MS`] of one that failed,
    /// it is answered with that one's reason and nothing runs.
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
        let program = prepare::remove_worktree(checkout, path, &worktrees_of(world));
        let (f, m, p) = (folder.clone(), machine.clone(), path.to_string());
        let (lost_f, lost_m, lost_p) = (folder.clone(), machine.clone(), path.to_string());
        Outcome::later(self.git_work(
            runner,
            machine,
            Some(checkout),
            move |held, on| Called::Removed {
                folder: f,
                machine: m,
                path: p,
                result: held.exec_within(on, &program, prepare::WITHIN),
            },
            move |e| Called::Removed {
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
        let root = world
            .readers
            .as_ref()
            .map(|r| r.to_string_lossy().into_owned())
            .unwrap_or_default();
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
    /// ([`Event::WorktreeRemoved`]), or the reason it is not is kept for
    /// [`PREPARE_AGAIN_MS`] and the effect fails with it, listed under
    /// Problems. One that failed while the configuration lists no work folder
    /// on its machine, which may be retired, would fail for good: it is
    /// reported given up ([`Event::WorktreeLeft`]) and not tried again.
    fn after_remove(
        &mut self,
        world: &World,
        folder: FolderId,
        machine: &MachineId,
        path: &str,
        result: Result<String, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        self.removing.remove(&folder);
        let place = place(machine);
        let why = match result.map(|out| prepare::said(&out)) {
            Ok(Some(prepare::Said::Done { .. })) => {
                eprintln!("removed: the worktree {path}{place}");
                self.unremoved.remove(&folder);
                return Outcome::Done {
                    events: vec![Event::WorktreeRemoved { folder }],
                    effects: Vec::new(),
                };
            }
            Ok(Some(prepare::Said::Failed { what, last })) => {
                prepare::failed_why(&what, &place, &last)
            }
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

/// Starts `start`'s terminal for `agent` through `held`, after running
/// `before` to its end on its machine when there is one: the terminal, or why
/// it did not start. With `resume`, a check and the program that resumes a
/// session, the check runs next, and when it succeeds that program starts in
/// place of `start`'s; the second value says whether it did, or why the fresh
/// program started. Run in work: each call may wait on the runner.
fn start_terminal(
    held: &Held,
    agent: &str,
    start: &Start,
    before: Option<&Program>,
    resume: Option<&(Program, Program)>,
    fresh: bool,
) -> (Result<TerminalId, NotUp>, Option<Result<(), String>>) {
    let place = start.machine.as_deref().unwrap_or("this machine");
    // The folder is trusted on its own machine first; an agent started in a
    // folder that is not would stop at the runtime's prompt.
    if let Some(before) = before {
        if let Err(e) = held.exec(start.machine.as_deref(), before) {
            let why = format!("cannot trust {} on {place}: {e}", start.cwd.display());
            eprintln!("not started: {agent}: {why}");
            return (Err(NotUp { why, sent: false }), None);
        }
        eprintln!("trusted: {} on {place}, for {agent}", start.cwd.display());
    }
    let mut resumed_start = None;
    let resumed = resume.map(
        |(check, program)| match held.exec(start.machine.as_deref(), check) {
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
        },
    );
    // A resume started only to hear messages starts nothing when its check
    // fails.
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
    let how = if resumed_start.is_some() {
        ", resumed"
    } else {
        ""
    };
    (
        start_now(
            held,
            agent,
            resumed_start.as_ref().unwrap_or(start),
            place,
            how,
        ),
        resumed,
    )
}

/// Starts `start`'s terminal for `agent`, on `place`, and says so on standard
/// error, with `how` after the terminal's id.
fn start_now(
    held: &Held,
    agent: &str,
    start: &Start,
    place: &str,
    how: &str,
) -> Result<TerminalId, NotUp> {
    match held.start(start) {
        Ok(terminal) => {
            eprintln!(
                "started: {agent} on {place} in {} (terminal {terminal}){how}",
                start.cwd.display()
            );
            Ok(terminal)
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

/// When the limit `agent` waits on resets, by the state this `due` has seen
/// for it, else the state on record.
fn limit_reset(
    agent: &temet_work_core::model::Agent,
    seen: &BTreeMap<AgentId, AgentState>,
) -> Option<u64> {
    seen.get(&agent.id)
        .unwrap_or(&agent.state)
        .limit_reset(agent.continued)
}

/// What an agent needs to reach the daemon that started it. A local agent gets
/// the folder of the daemon's own programs first on `PATH`, so `temet-work` is the
/// matching command line, the path of that `temet-work` in `TEMET_WORK_BIN` for
/// what runs through a login shell that rebuilds `PATH` (a Claude Code status
/// line), and the daemon's socket when it was given one. An agent
/// on another machine gets `TEMET_WORK_DAEMON=ssh://HOST` instead: a path on the
/// daemon's machine means nothing there, and the other machine needs `temet-work`
/// on its own `PATH`.
fn daemon_env(
    remote_daemon_host: Option<&str>,
    socket: Option<&str>,
    programs: Option<&Path>,
) -> Result<Vec<(String, String)>, String> {
    if let Some(host) = remote_daemon_host {
        // The daemon's own socket rides in the address, so a second daemon on the
        // same machine is reached too; none means the default there.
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
    let mut env = Vec::new();
    if let Some(dir) = programs {
        let path = std::env::var("PATH").unwrap_or_default();
        env.push(("PATH".to_string(), format!("{}:{path}", dir.display())));
        env.push((
            temet_work_core::launch::BIN_VAR.to_string(),
            dir.join("temet-work").to_string_lossy().into_owned(),
        ));
    }
    if let Some(socket) = std::env::var_os("TEMET_WORK_SOCKET").filter(|s| !s.is_empty()) {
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
            place(machine),
        ));
    };
    if !world.project_files.contains_key(project) {
        return Err(format!(
            "{who} waits for {project}'s {} to be read before it may clone {checkout}{}",
            temet_work_core::files::File::Project.path(),
            place(machine)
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
    /// and says why when one did not finish its job.
    fn run(&self, held: &Held, machine: Option<&str>, place: &str) -> Result<(), String> {
        let _one_at_a_time = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        for step in &self.steps {
            let why = match held
                .exec_within(machine, step, prepare::WITHIN)
                .map(|out| prepare::said(&out))
            {
                Ok(Some(prepare::Said::Done { .. })) => continue,
                Ok(Some(prepare::Said::Failed { what, last })) => {
                    prepare::failed_why(&what, "", &last)
                }
                Ok(Some(prepare::Said::Waits { .. }) | None) => "it printed no verdict".into(),
                Err(e) => e.to_string(),
            };
            return Err(format!(
                "cannot prepare the readers' folder {} on {place}: {why}",
                self.path.display()
            ));
        }
        Ok(())
    }
}

/// ` on MACHINE` after a path on another machine; nothing on this one.
fn place(machine: &MachineId) -> String {
    if machine.0 == LOCAL {
        String::new()
    } else {
        format!(" on {}", machine.0)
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
        // What it asks for says more than the kind of prompt.
        Status::Blocked { kind } => Some(AgentState::Blocked {
            reason: doing.map_or_else(|| kind.clone(), String::from),
        }),
        Status::Gone | Status::Lost => Some(AgentState::Ended),
        // An error's state needs its line, which may need its screen, and the
        // time: `due` makes it.
        Status::Error { .. } | Status::Unknown => None,
    }
}

impl Part for Runners {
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

    /// Read away from the loop: the read asks the agent's runner.
    fn screen(&mut self, agent: &AgentId) -> Option<Result<Answer, String>> {
        let Some((i, terminal)) = self.terminals.get(&agent.0).cloned() else {
            return Some(Err(
                RunnerError::Unknown(TerminalId(agent.0.clone())).to_string()
            ));
        };
        let held = Arc::clone(&self.adapters[i].runner);
        Some(Ok(Answer::Later(Box::new(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| held.screen(&terminal)))
                .unwrap_or_else(|_| Err(panicked("the screen read panicked".into())))
                .map_err(|e| e.to_string())
        }))))
    }

    fn problem(&self) -> Option<String> {
        let problems: Vec<String> = self
            .adapters
            .iter()
            .filter_map(|a| a.feed.problem())
            .chain(self.stop_problems())
            .chain(self.retry_problems())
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

    /// Takes in what each runner's feed has brought, in memory, and starts as
    /// work every runner call that is due: stops, sends, continues, the screen
    /// read of a turn that ended in an error, and the opening of a feed whose
    /// updates are not coming in.
    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        self.due_ms = now_ms;
        let mut events = Vec::new();
        let mut work = Vec::new();
        let mut next = Next::after(now_ms);
        // Each agent's state as this `due` has seen it, so a quick turn (idle,
        // working, idle) ends on idle and not on working.
        let mut seen: BTreeMap<AgentId, AgentState> = BTreeMap::new();
        // Every runner's updates first, so each agent's terminal is known to the
        // runner that holds it before any runner's full list is read.
        let mut lists: Vec<(usize, Vec<Update>)> = Vec::new();
        // The terminals to stop, by agent, once every runner's updates are in.
        let mut stops: BTreeMap<String, (usize, TerminalId)> = BTreeMap::new();
        for i in 0..self.adapters.len() {
            let feed = Arc::clone(&self.adapters[i].feed);
            let updates = feed.updates();
            if let Some(listed) = feed.listed() {
                lists.push((i, listed));
            }
            for u in updates {
                let Some(agent) = u.labels.get("agent").cloned() else {
                    continue;
                };
                // Another log's terminal, or an agent this log never started.
                let other_log = world
                    .log
                    .as_ref()
                    .is_some_and(|log| u.labels.get("log") != Some(log));
                let id = AgentId::new(agent.clone());
                if other_log || !world.agents.contains_key(&id) {
                    continue;
                }
                // A wait for idle can end when the terminal is deliverable.
                // Actual delivery failures keep their separate backoff.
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
                    // A gone or lost terminal of an agent that has ended, which
                    // this daemon has not stopped, as when a restart lost the
                    // stop of a shell herdr-core put in place of its program;
                    // and any terminal of one whose start may have come up
                    // after it was recorded as not started.
                    if (matches!(u.status, Status::Gone | Status::Lost)
                        || self.unknown.contains(&agent))
                        && !self.stopped.contains(&agent)
                        && !self.unstopped.contains_key(&agent)
                        && !self.stopping.contains(&agent)
                    {
                        stops.entry(agent).or_insert((i, u.terminal.clone()));
                    }
                    continue;
                }
                if matches!(u.status, Status::Gone | Status::Lost) {
                    // Nothing more is sent to it: text typed now would go to
                    // whatever holds the terminal, such as a shell.
                    self.terminals.remove(&agent);
                    self.outbox.retain(|m| m.agent != agent);
                    self.reading.remove(&agent);
                    seen.insert(id.clone(), AgentState::Ended);
                    // A loss after a stop that may have reached the runner, a
                    // refused one or one still running, is that stop's doing:
                    // an ordinary end.
                    let killed = self.counts.get(&agent).is_some_and(|c| c.may_have_stopped)
                        || self.refused.get(&agent).is_some_and(|r| r.reached)
                        || self.stopping.contains(&agent);
                    // A resumed session that ended before it showed any work,
                    // as when its runtime found no such session, never ran:
                    // the next start is fresh, and this one counts toward no
                    // limit.
                    let at_once = self.resumed.remove(&agent)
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
                // Working, an error or a finished turn: past starting.
                let past = matches!(u.status, Status::Working | Status::Error { .. })
                    || u.turns.is_some_and(|n| n > 0);
                *self.begun.entry(agent.clone()).or_default() |= past;
                if past {
                    self.resumed.remove(&agent);
                }
                // A turn began, as after a person pressed Enter on what a
                // send left in the box, or on their own draft that held a
                // send: neither the stuck text nor the hold is there now.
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
                    // The line is read once, when the error appears: the same
                    // error listed again, as after a restart, keeps the line and
                    // reset time on record, and so does one whose screen is
                    // being read.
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
                                resets_ms: reset::reset_time(line, now_ms, &self.zone.0),
                            },
                            // The runner says nothing of the error: the line
                            // naming it is read from the screen, in work.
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
                                            .and_then(|screen| reset::error_line(&screen))
                                            .unwrap_or_default();
                                        Called::Read {
                                            agent,
                                            read,
                                            seen_ms: now_ms,
                                            line,
                                        }
                                    },
                                    // The line could not be read: the error has none.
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
                    // Its runner cannot tell, as a screen it does not know or
                    // herdr-core after a restart: an agent seen working is
                    // shown unknown, so it is never shown working unseen. Any
                    // other state stays as it was.
                    Status::Unknown if matches!(before, Some(AgentState::Working { .. })) => {
                        self.reading.remove(&agent);
                        AgentState::Unknown
                    }
                    status => match state_of(status, u.doing.as_deref()) {
                        Some(state) => {
                            // Another state since the error: its read is out of date.
                            self.reading.remove(&agent);
                            state
                        }
                        None => continue,
                    },
                };
                if before == Some(&state) {
                    continue;
                }
                seen.insert(id.clone(), state.clone());
                events.push(Event::AgentChanged {
                    agent: id,
                    state,
                    lost: false,
                });
            }
        }
        // A full list from a runner: an agent of this log whose terminal that runner
        // holds, and which is not on its list and was not started since, is gone. An
        // agent no runner holds yet, as after a restart, is judged by the list of the
        // runner its settings name now, else the first runner's: never by another
        // runner's list, which cannot hold its terminal.
        let listed_any = !lists.is_empty();
        let mut judges: BTreeMap<String, usize> = BTreeMap::new();
        if listed_any {
            for a in world.agents.values() {
                if a.state == AgentState::Ended || self.terminals.contains_key(&a.id.0) {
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
            // An agent whose terminal is still starting is not on any list yet.
            let starting = &self.starting;
            self.started_here.retain(|a| starting.contains_key(a));
        }
        for (agent, (i, terminal)) in stops {
            work.push(self.stop_work(&agent, i, terminal, Stop::Ended));
        }
        work.extend(self.stop_again(now_ms, &mut next));
        work.extend(self.stop_refused_again(world, &seen, now_ms, &mut next));
        work.extend(self.continue_after_reset(world, &seen, now_ms, &mut next));
        work.extend(self.remind(world, &seen, now_ms, &mut next));
        self.unreadable = self.unreadable_problems(world, &seen, now_ms, &mut next);
        work.extend(self.deliver(world, &seen, None, now_ms));
        work.extend(self.follow(now_ms, &mut next));
        work.extend(self.read_usage(world, &seen, now_ms, &mut next));
        work.extend(self.read_limits(world, &seen, now_ms, &mut next));
        work.extend(self.read_disk(world, now_ms, &mut next));
        work.extend(self.check_sign_ins(world, now_ms, &mut next));
        for f in self.start_failed.values() {
            next.at(f.next(START_AGAIN_MS));
        }
        for at in self.send_again.values().chain(self.hold_until.values()) {
            next.at(*at);
        }
        for at in self.send_failures.values().filter_map(|f| f.again) {
            next.at(at);
        }
        // A folder's next preparation for an issue whose last one failed: the
        // loop asks for it again in the batch this wakes. A reason is kept
        // while its issue holds the folder, so an ask while the next try runs
        // is answered with it.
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
        // A worktree's next removal after one that failed, the same way: its
        // reason is kept while the loop still asks for the removal.
        self.unremoved.retain(|f, fail| {
            now_ms < fail.next(PREPARE_AGAIN_MS)
                || world.folders.get(f).is_some_and(|f| f.removing.is_some())
        });
        for fail in self.unremoved.values() {
            next.at(fail.next(PREPARE_AGAIN_MS));
        }
        // A main folder's next switch back after one that failed, the same way.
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
        self.begun.retain(|agent, _| live(agent));
        self.resumed.retain(|agent| live(agent));
        self.heard.retain(|agent, _| live(agent));
        self.send_again.retain(|agent, _| live(agent));
        self.send_failures.retain(|agent, _| live(agent));
        self.held.retain(|agent, _| live(agent));
        self.hold_until.retain(|agent, _| live(agent));
        self.stuck.retain(|agent, _| live(agent));
        Due {
            events,
            work,
            next_ms: next.at,
        }
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        let Ok(called) = note.downcast::<Called>() else {
            // Work that ended with nothing: every call here catches its panic,
            // so it is none of this part's.
            return Outcome::done();
        };
        match *called {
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
                self.starting.remove(&agent);
                self.started_here.remove(&agent);
                self.resuming.remove(&agent);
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
                    events: vec![Event::AgentNotStarted { agent: id, why }],
                    effects: Vec::new(),
                }
            }
            Called::Started {
                agent,
                runner,
                machine,
                result,
                resumed,
                readers_ready,
            } => {
                if let Some(key) = readers_ready {
                    self.readers_unprepared.remove(&key);
                }
                let resuming = self.resuming.remove(&agent);
                // A lost start reply may already have been recovered through
                // the terminal feed. That session received its first prompt too.
                let up = result.is_ok() || self.terminals.contains_key(&agent);
                let ended = world
                    .agents
                    .get(&AgentId::new(agent.clone()))
                    .is_some_and(|a| a.state == AgentState::Ended);
                let outcome =
                    self.after_start(agent.clone(), runner, machine, result, world, now_ms);
                // A terminal that came up for an agent still running says
                // whether it resumed the session; one that did not come up, or
                // came up for an agent that has ended, is stopped or reported
                // as not started.
                let issue = world
                    .agents
                    .get(&AgentId::new(agent.clone()))
                    .and_then(|a| a.issue.clone());
                if let (true, false, Some((from, session_id, hears)), Some(resumed)) =
                    (up, ended, resuming.clone(), resumed.clone())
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
                    // Its first prompt held the messages it was resumed to hear.
                    if let Some(issue) = issue {
                        events.extend(hears.into_iter().map(|n| Event::MessageHeard {
                            issue: issue.clone(),
                            message: n,
                            agent: AgentId::new(agent.clone()),
                            resumed: true,
                        }));
                    }
                    return Outcome::Done {
                        events,
                        effects: Vec::new(),
                    };
                }
                // A message-only resume that could not start cannot hear its
                // first prompt, whether its check or its terminal start failed.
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
            Called::Usage { agent, result } => {
                self.usage_reads.remove(&agent);
                let id = AgentId::new(agent.clone());
                let known = world.agents.get(&id);
                let live = known.is_some_and(|a| a.state != AgentState::Ended);
                let mut events = Vec::new();
                match result {
                    // A read that failed, as on a machine that cannot be
                    // reached, keeps the last reading: it is shown, not acted on.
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
                                self.readings.insert(agent, reading);
                            }
                            None => {
                                self.readings.remove(&agent);
                            }
                        }
                        // The session's id, for a runtime that could not be
                        // given one, is logged once, so a lost program's
                        // replacement can resume it.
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
            Called::Limits { account, result } => self.after_limits(account, result, world, now_ms),
            Called::SignIn { account, result } => {
                self.sign_in_reads.remove(&account);
                if let Some(check) = self.sign_ins.get_mut(&account) {
                    let found = sign_in_found(result);
                    check.retry = match &found {
                        Ok(()) => None,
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
                read_ms,
                result,
            } => {
                self.disk_reads.remove(&machine);
                // A failed read keeps the last reading and exposes its retry.
                if !world.disk_machines().contains(&machine) {
                    return Outcome::done();
                }
                let out = match result {
                    Ok(out) => {
                        self.disk_failed.remove(&machine);
                        out
                    }
                    Err(e) => {
                        remember_failure(&mut self.disk_failed, machine, now_ms, &e.to_string());
                        return Outcome::done();
                    }
                };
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
            Called::Prepared(prepared) => self.after_prepare(prepared, now_ms),
            Called::BugTested(tested) => self.after_bug_test(tested),
            Called::BugRestored {
                tested,
                why,
                result,
            } => self.after_bug_restore(tested, &why, result),
            Called::Config {
                subject,
                project,
                machine,
                dir,
                result,
            } => {
                let place = place(&machine);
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
                folder,
                machine,
                path,
                result,
            } => self.after_remove(world, folder, &machine, &path, result, now_ms),
            Called::ReadersRemoved {
                machine,
                path,
                result,
            } => {
                let place = place(&machine);
                match result.map(|out| prepare::said(&out)) {
                    Ok(Some(prepare::Said::Done { .. })) => {
                        eprintln!("removed: the readers' worktree {path}{place}");
                        Outcome::done()
                    }
                    Ok(Some(prepare::Said::Failed { what, last })) => {
                        Outcome::Failed(prepare::failed_why(&what, &place, &last))
                    }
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

    fn disk_free(&self) -> BTreeMap<MachineId, DiskReading> {
        self.disks.clone()
    }

    fn usage_confirmed(&self) -> BTreeMap<(Account, u32), u64> {
        self.confirmed.clone()
    }

    fn utc_offset_s(&self, now_ms: u64) -> Option<i32> {
        let at = jiff::Timestamp::from_millisecond(i64::try_from(now_ms).ok()?).ok()?;
        Some(self.zone.0.to_offset(at).seconds())
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        match effect {
            Effect::Prepare { issue, folder } => self.prepare(world, issue, folder, now_ms),
            Effect::RunBugTest { issue, round } => self.run_bug_test(world, issue, *round),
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
                // With no author running there is nothing to send: the loop starts
                // one, and it hears the fixes in its brief.
                let (Some(author), Some(i)) =
                    (world.running(issue, Role::Author), world.issues.get(issue))
                else {
                    return Outcome::done();
                };
                let text = brief::fixes_hearing(
                    i,
                    &world.repos_of(i),
                    points,
                    &world
                        .notes_since(&author.id)
                        .into_iter()
                        .cloned()
                        .collect::<Vec<_>>(),
                );
                // Fixes still waiting were written with the notes known then:
                // these take their place, with any note written since. One
                // being sent stays, and so does a reminder.
                self.outbox.retain(|m| {
                    !(m.agent == author.id.0 && m.tells && !m.sending && m.text != text)
                });
                self.queue(Message {
                    id: 0,
                    agent: author.id.0.clone(),
                    issue: Some(issue.clone()),
                    text,
                    tells: true,
                    upto: world.applied,
                    briefs: false,
                    hears: None,
                    sending: false,
                });
                self.deliver_to(world, &author.id.0)
            }
            // A reviewer still running hears of the next round, with the pull
            // requests to review now, or, after a commit was pushed during the
            // round, what changed since the head it last heard of; with none, a
            // new one is started elsewhere.
            Effect::StartReview { issue, round } => {
                let (Some(reviewer), Some(i)) = (
                    world.running(issue, Role::Reviewer),
                    world.issues.get(issue),
                ) else {
                    return Outcome::NotMine;
                };
                // A reviewer a person moved here hears the round in its brief,
                // built now, so it names the round and pull requests to review.
                if reviewer.awaits_brief() {
                    self.brief_moved(world, &reviewer.id, issue);
                    return self.deliver_to(world, &reviewer.id.0);
                }
                // A next-round message still waiting may name a pull request
                // since replaced, which the reviewer must not act on: this one
                // takes its place. A reminder stays, and so does the same
                // message, waiting or being sent.
                let notes = world.brief_notes_on(issue, &world.repos_of(i), Role::Reviewer);
                let heard: Vec<_> = world
                    .notes_since(&reviewer.id)
                    .into_iter()
                    .cloned()
                    .collect();
                let text = brief::review_hearing(
                    i,
                    *round,
                    &world.pulled(i),
                    &notes,
                    &heard,
                    &world.reads_of(reviewer),
                );
                self.outbox
                    .retain(|m| !(m.agent == reviewer.id.0 && m.tells && m.text != text));
                self.queue(Message {
                    id: 0,
                    agent: reviewer.id.0.clone(),
                    issue: Some(issue.clone()),
                    text,
                    tells: true,
                    upto: world.applied,
                    briefs: false,
                    hears: None,
                    sending: false,
                });
                self.deliver_to(world, &reviewer.id.0)
            }
            // A person moved a running agent onto `issue`: it hears the brief a
            // fresh agent there would start with once its turn ends.
            Effect::Brief { agent, issue } => {
                self.brief_moved(world, agent, issue);
                self.deliver_to(world, &agent.0)
            }
            // A message from another agent of its issue: typed in once its turn
            // ends. One whose session is being resumed to hear its messages
            // waits for that start; the loop asks again after it.
            Effect::Tell {
                agent,
                issue,
                message,
            } => {
                let (Some(m), Some(i)) = (world.message(issue, *message), world.issues.get(issue))
                else {
                    return Outcome::done();
                };
                if self.resuming.contains_key(&agent.0) {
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
                });
                self.deliver_to(world, &agent.0)
            }
            Effect::StopAgent { agent } => self.stop_asked(agent),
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
            issue: IssueId::new("ankh", "1"),
            title: "Mend the clock".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            closed: false,
        });
        w
    }

    /// Runs `argv` as an author on ankh#1 and applies what the part reports.
    fn run(part: &mut Runners, w: &mut World, argv: &[&str]) -> AgentId {
        match run_events(part, w, argv).as_slice() {
            [Event::AgentStarted { agent, .. }] => agent.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// Runs `argv` as an author on ankh#1, applies what the part reports and
    /// returns it.
    fn run_events(part: &mut Runners, w: &mut World, argv: &[&str]) -> Vec<Event> {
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
                argv: argv.iter().map(|a| a.to_string()).collect(),
                env: vec![],
            },
            runtime: "fake".into(),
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
    fn an_agent_starts_recorded_with_the_runtime_that_made_its_program_and_its_briefs_model() {
        let mut w = world();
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
        let [Event::AgentStarted { runtime, model, .. }] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(
            (runtime.as_deref(), model.as_deref()),
            (Some("hex"), Some("octavo"))
        );
        for e in &events {
            w.apply(e);
        }
        let agent = w.agents.values().next().expect("started");
        assert_eq!(
            (agent.runtime.as_deref(), agent.model.as_deref()),
            (Some("hex"), Some("octavo"))
        );
    }

    #[test]
    fn an_agent_starts_recorded_with_the_effort_its_brief_named_and_the_host_fills_the_rest() {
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
        launch.brief.effort = Some("xhigh".into());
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
        let [
            Event::AgentStarted {
                effort,
                brief,
                base,
                issue_text,
                ..
            },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        assert_eq!(effort.as_deref(), Some("xhigh"));
        assert_eq!((brief, base, issue_text), (&None, &None, &None));
    }

    #[test]
    fn a_launch_with_a_variant_starts_recorded_with_its_variant() {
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

        // One batch: the start, the account, then the variant by its digests.
        let (mut w, events) = start(Some(variant.clone()), true);
        let [
            Event::AgentStarted { .. },
            Event::AgentAccount { .. },
            Event::AgentVariant { variant: used, .. },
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

        // None gives no AgentVariant.
        let (_, events) = start(None, true);
        assert!(
            events
                .iter()
                .all(|e| !matches!(e, Event::AgentVariant { .. })),
            "{events:?}"
        );
    }

    #[test]
    fn starts_a_labelled_terminal_and_reports_only_changes() {
        let mut w = world();
        let mut part = runners();
        let agent = run(&mut part, &mut w, &["cat"]);
        assert_eq!(agent.0, "author-1");
        assert_eq!(w.agents[&agent].state, AgentState::Idle);
        // The terminal's first update says it is between turns: the agent already is.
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

        // An author at a prompt hears the fixes once its turn ends. A note
        // written while they wait is not in them, and so is not heard: the next
        // message carries it.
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
        // The same fixes asked for again wait once, now with that note too.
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
                not_heard: None,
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
        terminals
            .lock()
            .expect("lock")
            .unblock(&TerminalId("t1".into()));
        let polled = step(&mut part, &mut w, 1);
        assert!(
            polled.contains(&Event::MessageHeard {
                issue,
                message: 1,
                agent: author,
                resumed: false,
            }),
            "{polled:?}"
        );
        let screen = screen_of(&terminals);
        assert!(
            screen.contains("Message 1 on ankh#1 from reviewer-9, its reviewer:")
                && screen.contains("Why does the clock skip Hogswatch night?")
                && screen.contains("temet-work tell ankh#1 reviewer -"),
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
                effects: vec![]
            },
            "delivered at once, so the issue's author has been told"
        );
        let screen = part.screen(&idle.0).expect("screen");
        assert!(screen.contains("- no test for a stopped clock"), "{screen}");
        assert!(screen.contains("temet-work ready ankh#1"));

        let mut w = world();
        let mut part = runners();
        let asking = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        carry(&mut part, &fix, &w);
        carry(&mut part, &fix, &w);
        assert_eq!(part.waiting(), 1, "the same message waits once");
        assert!(
            !part
                .screen(&asking.0)
                .expect("screen")
                .contains("stopped clock")
        );
    }

    #[test]
    fn a_running_reviewer_hears_of_the_next_round_and_none_is_not_this_parts() {
        // Round 1 is repeated after a failed check, a conflict or a refused merge.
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
                    effects: vec![]
                }
            );
            let screen = part.screen(&reviewer.0).expect("screen");
            let i = &w.issues[&IssueId::new("ankh", "1")];
            let text = brief::next_round(i, round, &w.pulled(i), &[]);
            assert!(screen.contains(&text), "{screen}");
            assert!(
                screen.contains("- ankh (ankh-morpork/clock): pull request 7\n"),
                "{screen}"
            );
        }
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
        w.apply(&pull_ready("7"));
        let mut part = runners();
        let launch = w
            .launch(&GroupId::new("watch"), Role::Reviewer, &issue, None)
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
        let next = Effect::StartReview {
            issue: issue.clone(),
            round: 2,
        };
        carry(&mut part, &next, &w);
        let screen = part.screen(&reviewer.0).expect("screen");
        let i = &w.issues[&issue];
        let text = brief::next_round(
            i,
            2,
            &w.pulled(i),
            &[(ProjectId::new("ankh"), VARIANT.into())],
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
        // At a prompt, so nothing reaches it yet.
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
        for number in ["7", "8"] {
            w.apply(&pull_ready(number));
            carry(&mut part, &next, &w);
        }
        let waiting: Vec<&str> = part.outbox.iter().map(|m| m.text.as_str()).collect();
        let i = &w.issues[&IssueId::new("ankh", "1")];
        assert_eq!(waiting, [brief::next_round(i, 1, &w.pulled(i), &[])]);
        assert!(waiting[0].contains("pull request 8\n"), "{}", waiting[0]);
    }

    #[test]
    fn a_stopped_agent_ends_and_another_logs_terminals_are_ignored() {
        let mut w = world();
        w.apply(&Event::LogStarted { id: "b".into() });
        let mut part = runners();
        let agent = run(&mut part, &mut w, &[fake::PROMPT_PROGRAM]);
        // The same agent id under another log: its terminal's updates are not this log's.
        let mut other = world();
        other.apply(&Event::LogStarted { id: "a".into() });
        other.apply(&Event::AgentStarted {
            agent: agent.clone(),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(IssueId::new("ankh", "1")),
            machine: MachineId::new(LOCAL),
            folder: None,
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
            let updates = fake.updates();
            if let Some(t) = self.lose_after_read.lock().expect("lose").take() {
                fake.lose_to_shell(&t);
            }
            updates
        }
        fn listed(&self) -> Option<Vec<Update>> {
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
        // Reset times in these tests are read in UTC, whatever the machine's zone.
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
        let mut w = world();
        // A path of its own: no two issues ever hold one path.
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
            issue: IssueId::new("ankh", "2"),
            title: "Ring the bell".into(),
            milestone: None,
            depends_on: vec![],
            order: 2,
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
            let launch = w
                .launch(
                    &GroupId::new("watch"),
                    Role::Reviewer,
                    &IssueId::new("ankh", key),
                    None,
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
        // reviewer-1 is in a turn on ankh#1.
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
        // A next round of ankh#2 while it waits gives way to the brief, built
        // again: the brief names the round.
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
        assert!(text.starts_with("A person moved you from ankh#1 to ankh#2"));
        let taken = w.events(Some(&moved), &approve);
        assert!(taken.is_ok(), "taken after it: {taken:?}");
        // Delivered once: the loop asks for no brief again.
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
        carry(&mut part, &round, &w);
        carry(&mut part, &round, &w);
        assert_eq!(
            part.waiting(),
            1,
            "a second next-round message waits for reviewer-2"
        );
        // A person moves reviewer-1 onto ankh#2, so reviewer-2 is unassigned.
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
        let i = &w.issues[&IssueId::new("ankh", "2")];
        let text = brief::next_round(i, 1, &w.pulled(i), &[]);
        assert_eq!(screen.matches(&text).count(), 1, "the first only: {screen}");
    }

    #[test]
    fn after_a_restart_an_agent_missing_from_the_first_list_has_ended() {
        let mut w = world();
        // A daemon before this one started an author; its terminal is gone since.
        let gone = run(&mut runners(), &mut w, &["cat"]);
        // This daemon's runner lists what it holds on connecting: nothing. An agent
        // it starts after that is not on the list, and has not ended.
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
    }

    #[test]
    fn after_a_restart_an_agent_on_the_list_stays_whatever_poll_its_updates_come_in() {
        let mut w = world();
        let live = run(&mut runners(), &mut w, &["cat"]);
        let (mut part, handle) = shared();
        // The list names the agent; no update for it comes in this poll.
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
    fn sending_to_a_terminal_that_is_gone_ends_its_agent() {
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
            }]
        );
    }

    #[test]
    fn continuing_a_terminal_that_is_gone_ends_its_agent() {
        let t1 = TerminalId("t1".into());
        for answer in [RunnerError::Gone, RunnerError::Unknown(t1.clone())] {
            let mut w = world();
            at_stage(&mut w, temet_work_core::model::Stage::Working);
            let (mut part, handle) = shared();
            let author = run(&mut part, &mut w, &["claude"]);
            handle.fake.lock().expect("fake").end_in_error(&t1, LIMIT);
            step(&mut part, &mut w, nov27(16, 50));
            assert!(limit_reset(&w.agents[&author], &BTreeMap::new()).is_some());
            handle.fake.lock().expect("fake").fail_sends(answer.clone());
            assert_eq!(
                step(&mut part, &mut w, nov27(17, 41)),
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
        // The fake takes the text in one quick turn: working, then idle.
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
    fn an_agent_seen_working_whose_runner_cannot_tell_is_unknown() {
        let mut w = world();
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["cat"]);
        let t1 = TerminalId("t1".into());
        states_at(&mut part, &mut w, &author, 0);
        handle.fake.lock().expect("fake").work(&t1);
        assert_eq!(
            states_at(&mut part, &mut w, &author, 1),
            vec![working_now()]
        );
        handle.fake.lock().expect("fake").no_status(&t1);
        assert_eq!(
            states_at(&mut part, &mut w, &author, 2),
            vec![AgentState::Unknown]
        );
        assert_eq!(w.agents[&author].state, AgentState::Unknown);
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
        // Its runner reads it between turns again: the fix goes.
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
    fn an_idle_agent_whose_runner_cannot_tell_stays_idle() {
        let mut w = world();
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["cat"]);
        states_at(&mut part, &mut w, &author, 0);
        handle
            .fake
            .lock()
            .expect("fake")
            .no_status(&TerminalId("t1".into()));
        assert_eq!(states_at(&mut part, &mut w, &author, 1), vec![]);
        assert_eq!(w.agents[&author].state, AgentState::Idle);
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
        // The daemon starts again, and herdr-core, restarted too, lists the
        // terminal with no state for it yet.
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
        // Three times the default ten minutes of `remind_after`.
        let limit = 1_000 + 3 * 600_000;
        assert_eq!(states_at(&mut part, &mut w, &author, limit - 1), vec![]);
        assert!(!unreadable(&part), "{:?}", part.problem());
        assert_eq!(states_at(&mut part, &mut w, &author, limit), vec![]);
        assert!(unreadable(&part), "{:?}", part.problem());
        assert_eq!(w.agents[&author].state, AgentState::Unknown);
        // Working again, then unknown again: the count starts afresh.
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
        // ankh#1 is being worked on by its author, who sits idle.
        if let Some(i) = w.issues.get_mut(&IssueId::new("ankh", "1")) {
            i.stage = temet_work_core::model::Stage::Working;
        }
        let author = run(&mut part, &mut w, &["cat"]);
        let first = due_here(&mut part, &w, 0).events;
        apply(&mut w, &first);
        let at = |n: u64| n * 600_000;
        let polled = due_here(&mut part, &w, at(1)).events;
        apply(&mut w, &polled);
        let screen = part.screen(&author.0).expect("screen");
        assert!(
            screen.contains("ankh#1 is still waiting on you"),
            "{screen}"
        );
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
            // One reminder, a minute apart, read at the group's first project.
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

    #[test]
    fn an_idle_reviewer_that_approved_is_neither_reminded_nor_stopped() {
        let mut w = world();
        let mut part = runners();
        let id = IssueId::new("ankh", "1");
        // ankh#1 is in review; the reviewer started here has heard the round.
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
        // It approved, and the checks are still running.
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

    #[test]
    fn two_adapters_the_default_runs_until_a_setting_names_the_other() {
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
        // Each agent's terminal is read from the runner that holds it.
        assert!(part.screen(&second.0).is_ok());
        assert!(part.screen(&first.0).is_ok());
    }

    #[test]
    fn two_adapters_each_judge_only_the_agents_they_hold() {
        let mut w = world();
        let mut part = two();
        let first = run(&mut part, &mut w, &["cat"]);
        w.apply(&Event::SettingSet {
            scope: temet_work_core::settings::Scope::Global,
            role: None,
            key: "runner".into(),
            value: temet_work_core::settings::Value::Text("second".into()),
            by: "file".into(),
        });
        let second = run(&mut part, &mut w, &["cat"]);
        // Neither runner lists anything, and nothing is judged gone.
        assert_eq!(due_here(&mut part, &w, 0).events, vec![]);
        assert_eq!(w.agents[&first].state, AgentState::Idle);
        assert_eq!(w.agents[&second].state, AgentState::Idle);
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
        w.apply(&Event::SettingSet {
            scope: temet_work_core::settings::Scope::Global,
            role: None,
            key: "runner".into(),
            value: temet_work_core::settings::Value::Text("second".into()),
            by: "file".into(),
        });
        let mut before = both();
        let agent = run(&mut before, &mut w, &["cat"]);
        step(&mut before, &mut w, 0);
        drop(before);
        // A restart: the part holds no terminal, and no update for the agent
        // comes in. The first runner lists what it holds, none of this agent's.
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
        // Another restart, after its program ended: its own runner's list
        // does not hold it.
        let mut part = both();
        second.list(vec![]);
        let polled = step(&mut part, &mut w, 62_000);
        assert!(ended(&polled, &agent), "{polled:?}");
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
    fn two_adapters_a_setting_naming_one_the_build_lacks_is_a_problem_listing_the_ones_it_has() {
        let mut w = world();
        let mut part = two();
        w.apply(&Event::SettingSet {
            scope: temet_work_core::settings::Scope::Global,
            role: None,
            key: "runner".into(),
            value: temet_work_core::settings::Value::Text("nonesuch".into()),
            by: "file".into(),
        });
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

    #[test]
    fn a_reminder_follows_the_settings_of_its_agents_issue() {
        // remind_after and reminders are read per issue: one minute, no reminders,
        // so a single idle minute stops the agent.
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

    #[test]
    fn keeps_adapters_in_the_order_added() {
        let mut part = Runners::default();
        part.add(Box::new(FakeRunner::named("first")));
        part.add(Box::new(FakeRunner::named("second")));
        assert_eq!(part.ids(), ["first", "second"]);
        assert_eq!(part.id(), "runner");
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
        // The daemon's name as other machines reach it; a local agent ignores it.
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
    fn a_folder_on_another_machine_is_trusted_there_before_its_agent_starts_on_every_start() {
        let fake = FakeRunner::default();
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        // Twice: a folder trusted by an earlier start is trusted again, and the
        // agent still starts.
        for round in 1..=2 {
            let outcome = run_on(&mut part, "far", Some(trust_far()));
            assert!(
                matches!(&outcome, Outcome::Done { events, .. }
                    if matches!(events.as_slice(), [Event::AgentStarted { .. }])),
                "start {round}: {outcome:?}"
            );
        }
        let trust = "exec on far: temet-work trust-folder fake /work";
        assert_eq!(
            calls_of(&calls),
            [trust, "start on far", trust, "start on far"]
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
            Event::SessionResumed {
                agent: resumed,
                from,
                session_id,
            },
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
                not_heard: None,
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
    fn a_message_whose_resume_cannot_start_is_not_queued_again() {
        for check_fails in [true, false] {
            let why = "the octarine fuse blew";
            let mut fake = FakeRunner::default();
            if check_fails {
                fake = fake.exec_fails(RunnerError::Other(why.into()));
            } else {
                fake.fail_next_start(RunnerError::Other(why.into()));
            }
            let mut part = Runners::default();
            part.add(Box::new(fake));
            let mut w = world();
            let issue = IssueId::new("ankh", "1");
            let run = message_run(&mut w);
            let Outcome::Later { events, work } = part.carry_out(&run, &w, 0) else {
                panic!("the start is work");
            };
            // The host commits the new agent before settling its terminal start.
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
            apply(&mut w, &events);
            assert!(w.unheard(&issue, Role::Author).is_empty());
            assert_eq!(w.message(&issue, 1).expect("message").heard_by, None);
        }
    }

    #[test]
    fn a_message_only_resume_reported_by_the_feed_is_heard_once() {
        let mut part = Runners::default();
        part.add(Box::new(Unanswered::default()));
        let mut w = world();
        let run = message_run(&mut w);
        let Outcome::Later { events, work } = part.carry_out(&run, &w, 0) else {
            panic!("the start is work");
        };
        apply(&mut w, &events);
        let note = work.wait();
        // Its terminal reports before the failed start reply arrives.
        step(&mut part, &mut w, 0);
        let Outcome::Done { events, .. } = part.settled(note, &w, 0) else {
            panic!("the feed recovered the start");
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
                ]
            ),
            "{events:?}"
        );
        apply(&mut w, &events);
        assert!(
            w.unheard(&IssueId::new("ankh", "1"), Role::Author)
                .is_empty()
        );
    }

    #[test]
    fn a_resume_whose_check_fails_starts_fresh_in_the_same_work_and_says_why() {
        let fake =
            FakeRunner::default().exec_fails(RunnerError::Other("no transcript at /x".into()));
        let starts = fake.starts();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let events = start_in_place(&mut part, &mut w, resume_lost());
        let [
            Event::AgentStarted { agent, .. },
            Event::SessionNotResumed { from, why, .. },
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
        let t1 = TerminalId("t1".into());
        let mut fake = FakeRunner::default();
        fake.miss_launch_turns();
        let mut handle = fake.clone();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let events = start_in_place(&mut part, &mut w, resume_lost());
        let [
            Event::AgentStarted { agent, .. },
            Event::SessionResumed { .. },
        ] = events.as_slice()
        else {
            panic!("{events:?}");
        };
        // The runtime finds no such session and exits before any work.
        handle.end_program(&t1);
        let ended = step(&mut part, &mut w, 1_000);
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
    fn every_machine_with_a_folder_and_this_one_is_read_once_a_minute_with_or_without_a_limit() {
        assert_eq!(READ_DISK_EVERY_MS, 60_000);
        let fake = FakeRunner::default().prints("-c", DF);
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let w = two_machines();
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
    }

    #[test]
    fn a_machine_whose_limit_changes_is_read_at_once() {
        let fake = FakeRunner::default().prints("-c", DF);
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = two_machines();
        due_here(&mut part, &w, 1_000);
        w.disk_limits.insert(MachineId::new("mac"), 20);
        due_here(&mut part, &w, 2_000);
        let reads = disk_reads(&calls);
        assert_eq!(reads.len(), 3, "{reads:?}");
        assert!(reads[2].starts_with("exec on mac: "), "{reads:?}");
    }

    #[test]
    fn a_failed_disk_read_keeps_the_last_reading_and_a_machine_that_leaves_drops_it() {
        let fake = FakeRunner::default().prints("-c", DF);
        let handle = fake.clone();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = two_machines();
        due_here(&mut part, &w, 1_000);
        assert_eq!(part.disk_free().len(), 2);
        let handle = handle.exec_fails(RunnerError::Unreached("no route to the mac".into()));
        due_here(&mut part, &w, 61_000);
        let free = part.disk_free();
        assert_eq!(free.len(), 2, "a failed read keeps the last one");
        assert_eq!(free[&MachineId::new("mac")].read_ms, 1_000);
        let _ = handle.exec_works().prints("-c", "df: no such file\n");
        due_here(&mut part, &w, 121_000);
        assert_eq!(part.disk_free().len(), 2, "no figure: the last one stays");
        w.apply(&Event::FolderRemoved {
            folder: FolderId::new("f2"),
        });
        due_here(&mut part, &w, 122_000);
        assert_eq!(
            part.disk_free().keys().collect::<Vec<_>>(),
            [&MachineId::new(LOCAL)]
        );
    }

    /// What `temet-work agent-usage` prints for Sam Vimes's session.
    const READING: &str =
        "{\"context_tokens\":84000,\"context_window\":200000,\"total_tokens\":1250000}\n";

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
        for operation in ["usage", "limits", "disk", "sign-in"] {
            let fake = FakeRunner::default()
                .prints("-c", DF)
                .prints("agent-usage", READING)
                .prints("account-limits", &limits_line(42.0, AT_1640))
                .prints("signed-in", "{\"signed_in\":true}\n");
            let mut part = Runners::default();
            part.add(Box::new(fake.clone()));
            let mut w = world();
            let agent = run(&mut part, &mut w, &["cat"]);
            w.usage_programs = [(agent.clone(), usage_program(&agent.0))].into();
            w.account_programs = [(fake_local(), limits_program())].into();
            w.sign_in_programs = [(work_account(), sign_in_program("/home/vimes/.fake"))].into();
            let poll = |part: &mut Runners, at| {
                let mut next = Next::after(at);
                match operation {
                    "usage" => part.read_usage(&w, &BTreeMap::new(), at, &mut next),
                    "limits" => part.read_limits(&w, &BTreeMap::new(), at, &mut next),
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
            // A healthy read restores the usual cadence and resets later errors.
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
    fn the_read_period_is_a_minute() {
        assert_eq!(READ_USAGE_EVERY_MS, 60_000);
    }

    #[test]
    fn a_live_agents_session_is_read_once_a_minute_and_an_ended_agents_not_at_all() {
        let fake = FakeRunner::default().prints("agent-usage", READING);
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        let agent = run(&mut part, &mut w, &["cat"]);
        // Read only for an agent whose runtime has a reader: none yet.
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
            }
        );
        // No batch before the minute is up reads it again; the one at the
        // minute does, and the part asks to be called then.
        for now in [1_001, 30_000, 60_999] {
            let Due { next_ms, .. } = part.due(&w, now);
            assert!(next_ms.is_some_and(|t| t <= 61_000), "{next_ms:?}");
            due_here(&mut part, &w, now);
        }
        assert_eq!(reads(&calls), 1);
        due_here(&mut part, &w, 61_000);
        assert_eq!(reads(&calls), 2);
        // An ended agent is read no more, and its reading goes.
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

    /// What `temet-work account-limits fake` prints: the five-hour window at
    /// `used`%, resetting at 17:40, first seen at 16:40 and last given at
    /// `confirmed_ms`.
    fn limits_line(used: f64, confirmed_ms: u64) -> String {
        format!(
            "{{\"window_mins\":300,\"used_percent\":{used},\"resets_at_s\":1795801200,\
             \"seen_ms\":{AT_1640},\"confirmed_ms\":{confirmed_ms},\"source\":\"statusline\",\
             \"identity\":\"a1b2c3d4e5f60718\"}}\n"
        )
    }

    fn fake_local() -> Account {
        Account {
            runtime: "fake".into(),
            machine: MachineId::new(LOCAL),
            name: None,
        }
    }

    /// The program that reads the fake runtime's account.
    fn limits_program() -> Program {
        Program {
            argv: vec!["temet-work".into(), "account-limits".into(), "fake".into()],
            env: vec![],
        }
    }

    fn limit_reads(calls: &fake::Calls) -> usize {
        calls_of(calls)
            .iter()
            .filter(|c| c.contains("account-limits"))
            .count()
    }

    fn usage_events(events: &[Event]) -> Vec<(u16, u64)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::UsageRead { window, .. } => Some((window.used, window.seen_ms)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_accounts_windows_are_read_once_a_minute_and_logged_only_when_they_change() {
        let fake = FakeRunner::default().prints("account-limits", &limits_line(42.0, AT_1640));
        let (calls, handle) = (fake.calls(), fake.clone());
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        run(&mut part, &mut w, &["cat"]);
        // Read only for an account whose runtime has a reader: none yet.
        due_here(&mut part, &w, AT_1640);
        assert_eq!(limit_reads(&calls), 0);
        w.account_programs = [(fake_local(), limits_program())].into();
        let first = due_here(&mut part, &w, AT_1640 + 1_000).events;
        assert_eq!(limit_reads(&calls), 1);
        assert_eq!(usage_events(&first), [(42, AT_1640)]);
        for e in &first {
            w.apply(e);
        }
        // Not again before the minute; at the minute the same figures log
        // nothing, and a new percent logs a second reading.
        due_here(&mut part, &w, AT_1640 + 30_000);
        assert_eq!(limit_reads(&calls), 1);
        let same = due_here(&mut part, &w, AT_1640 + 61_000).events;
        assert_eq!((limit_reads(&calls), usage_events(&same)), (2, vec![]));
        let _ = handle.prints("account-limits", &limits_line(57.0, AT_1640 + 120_000));
        let changed = due_here(&mut part, &w, AT_1640 + 121_000).events;
        assert_eq!(usage_events(&changed), [(57, AT_1640)]);
    }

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

    #[test]
    fn an_account_not_signed_in_is_listed_under_problems_until_a_check_finds_it_signed_in() {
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
        // Not again before ten minutes, then again, and a yes clears the line.
        let _ = handle.clone().prints("signed-in", "{\"signed_in\":true}\n");
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS - 1);
        assert_eq!(sign_in_checks(&calls), 1);
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS);
        assert_eq!(sign_in_checks(&calls), 2);
        assert_eq!(part.problem(), None);
        // A changed folder is checked at once; an account no longer declared
        // loses its check and its line.
        let _ = handle.prints("signed-in", "{\"signed_in\":false}\n");
        w.sign_in_programs = [(work_account(), sign_in_program("/home/vimes/.fake-new"))].into();
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS + 1);
        assert_eq!(sign_in_checks(&calls), 3);
        assert!(part.problem().is_some());
        w.sign_in_programs.clear();
        due_here(&mut part, &w, AT_1640 + CHECK_SIGN_IN_EVERY_MS + 2);
        assert_eq!(part.problem(), None);
    }

    #[test]
    fn a_check_that_could_not_run_or_answer_never_says_not_signed_in() {
        let unreached = sign_in_found(Err(RunnerError::Unreached("no route to lancre".into())));
        let why = unreached.expect_err("a line");
        assert!(why.starts_with("cannot check the sign-in: "), "{why}");
        assert!(why.contains("lancre"), "{why}");
        let garbled = sign_in_found(Ok("usage: temet-work COMMAND\n".into())).expect_err("a line");
        assert!(
            garbled.starts_with("cannot check the sign-in: "),
            "{garbled}"
        );
        assert_eq!(sign_in_found(Ok("{\"signed_in\":true}\n".into())), Ok(()));
        assert_eq!(
            sign_in_found(Ok("{\"signed_in\":false}".into())),
            Err("not signed in".into())
        );
    }

    #[test]
    fn a_failed_or_empty_account_read_keeps_nothing_and_logs_nothing() {
        let fake =
            FakeRunner::default().exec_fails(RunnerError::Unreached("no route to lancre".into()));
        let handle = fake.clone();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let mut w = world();
        run(&mut part, &mut w, &["cat"]);
        w.account_programs = [(fake_local(), limits_program())].into();
        let failed = due_here(&mut part, &w, AT_1640).events;
        assert!(usage_events(&failed).is_empty());
        let handle = handle.exec_works().prints("account-limits", "");
        let empty = due_here(&mut part, &w, AT_1640 + 61_000).events;
        assert!(usage_events(&empty).is_empty());
        // A line that fails the check is left out too: a reset in milliseconds.
        let _ = handle.prints(
            "account-limits",
            &limits_line(42.0, AT_1640).replace("1795801200", "1795801200000"),
        );
        let refused = due_here(&mut part, &w, AT_1640 + 122_000).events;
        assert!(usage_events(&refused).is_empty());
        assert!(w.usage.is_empty() && part.usage_confirmed().is_empty());
        assert_eq!(
            temet_work_core::text::accounts(&w).as_deref(),
            Some("Accounts\n  fake local: no readings\n")
        );
    }

    #[test]
    fn a_file_confirmed_25_minutes_ago_shows_its_age_after_a_read() {
        let fake = FakeRunner::default().prints("account-limits", &limits_line(42.0, AT_1640));
        let mut part = Runners::default().zone(jiff::tz::TimeZone::UTC);
        part.add(Box::new(fake));
        let mut w = world();
        run(&mut part, &mut w, &["cat"]);
        w.account_programs = [(fake_local(), limits_program())].into();
        let now = AT_1640 + 25 * 60_000;
        for e in due_here(&mut part, &w, now).events {
            w.apply(&e);
        }
        w.usage_confirmed = part.usage_confirmed();
        w.clock = temet_work_core::usage::Clock {
            now_ms: now,
            offset_s: part.utc_offset_s(now).expect("a zone"),
        };
        assert_eq!(
            temet_work_core::text::account_line(&w, &fake_local()),
            "fake local: 5h 42% until 17:40 (read 25 min ago)"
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
    fn a_start_with_nothing_to_run_first_runs_nothing_first() {
        let fake = FakeRunner::default();
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        run_on(&mut part, "far", None);
        run_on(&mut part, LOCAL, None);
        assert_eq!(calls_of(&calls), ["start on far", "start on here"]);
    }

    #[test]
    fn a_folder_on_this_machine_is_trusted_by_the_same_program_with_the_daemons_path() {
        let fake = FakeRunner::default();
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = run_on(&mut part, LOCAL, Some(trust_far()));
        assert!(matches!(outcome, Outcome::Done { .. }), "{outcome:?}");
        assert_eq!(
            calls_of(&calls),
            [
                "exec on here: temet-work trust-folder fake /work",
                "start on here"
            ]
        );
        let calls = calls.lock().expect("calls");
        let fake::Call::Exec { program, .. } = &calls[0] else {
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
                Event::AgentNotStarted { agent: not, why: said },
            ] if agent == not && said == why),
            "recorded as it was decided, then as not started: {events:?}"
        );
        assert_eq!(
            calls_of(&calls),
            ["exec on far: temet-work trust-folder fake /work"],
            "no terminal is started"
        );
    }

    /// The readers' folder of ankh in [`reader_on`]'s world.
    const ANKHS_READERS: &str = "/srv/readers/ankh";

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
        assert_eq!(launch.brief.folder, Some(PathBuf::from(ANKHS_READERS)));
        let run = Effect::Run {
            launch: Box::new(launch),
            before: Some(Program {
                argv: ["temet-work", "trust-folder", "fake", ANKHS_READERS]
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
    fn a_reader_on_a_machine_with_a_checkout_makes_the_readers_folder_its_worktree_before_it_starts()
     {
        let fake =
            FakeRunner::default().prints("-c", "done 0123456789abcdef0123456789abcdef01234567\n");
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = reader_on(&mut part, "far");
        assert!(
            matches!(&outcome, Outcome::Done { events, .. }
                if matches!(events.as_slice(), [Event::AgentStarted { .. }])),
            "{outcome:?}"
        );
        let scripts = scripts_of(&calls);
        let [(machine, script, args)] = scripts.as_slice() else {
            panic!("{scripts:?}");
        };
        assert_eq!(machine.as_deref(), Some("far"));
        assert_eq!(args, &["/home/vimes/ankh", ANKHS_READERS, "/srv/readers"]);
        for step in [
            r#"git -C "$checkout" worktree add --detach "$path""#,
            r#"git -C "$path" fetch --quiet origin"#,
            r#"git -C "$path" reset --quiet --hard "origin/$default""#,
            r#"git -C "$path" clean -fdq"#,
            r#"copy_instructions "$checkout" "$path""#,
        ] {
            assert!(script.contains(step), "{step} in {script}");
        }
        let said = calls_of(&calls);
        assert_eq!(said.len(), 3, "{said:?}");
        assert!(said[0].starts_with("exec on far: sh -c"), "{said:?}");
        assert_eq!(
            said[1..],
            [
                format!("exec on far: temet-work trust-folder fake {ANKHS_READERS}"),
                "start on far".to_string()
            ]
        );
    }

    #[test]
    fn a_reader_on_a_machine_with_no_checkout_runs_in_the_folder_as_it_is() {
        let fake = FakeRunner::default();
        let calls = fake.calls();
        let mut part = Runners::default();
        part.add(Box::new(fake));
        let outcome = reader_on(&mut part, "uberwald");
        assert!(matches!(outcome, Outcome::Done { .. }), "{outcome:?}");
        assert_eq!(
            calls_of(&calls),
            [
                format!("exec on uberwald: temet-work trust-folder fake {ANKHS_READERS}"),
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
        let why = "cannot prepare the readers' folder /srv/readers/ankh on far: git fetch origin \
                   in /srv/readers/ankh exited 128; its last lines: fatal: no route to Uberwald";
        assert!(
            matches!(&outcome, Outcome::Done { events, .. } if matches!(events.as_slice(), [
                Event::AgentStarted { .. },
                Event::AgentNotStarted { why: said, .. },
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
                if matches!(events.as_slice(), [Event::AgentStarted { .. }])),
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
        assert_eq!(args, &["/home/vimes/ankh", ANKHS_READERS, "/srv/readers"]);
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
                if matches!(events.as_slice(), [Event::AgentStarted { .. }])),
            "{outcome:?}"
        );
        let scripts = scripts_of(&calls);
        let [(machine, script, args)] = scripts.as_slice() else {
            panic!("{scripts:?}");
        };
        assert_eq!(machine.as_deref(), Some("far"));
        assert_eq!(args, &["/home/vimes/ankh", ANKHS_READERS, ""]);
        assert!(
            script.contains(r#"if ! worktree_of "$2" "$1"; then"#),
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
                if matches!(events.as_slice(), [Event::AgentStarted { .. }])),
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
    fn an_agent_on_another_machine_reaches_the_daemon_over_ssh() {
        let (starts, problem) = start_on("mac", Some("omit"));
        assert_eq!(problem, None);
        let env = env_of(&starts[0]);
        assert_eq!(starts[0].machine.as_deref(), Some("mac"));
        assert_eq!(env.get("TEMET_WORK_DAEMON"), Some(&"ssh://omit"));
        assert!(!env.contains_key("TEMET_WORK_SOCKET"), "{env:?}");
        assert!(!env.contains_key("PATH"), "{env:?}");
        assert!(env.contains_key("TEMET_WORK_AGENT"));
    }

    #[test]
    fn each_secret_is_new_and_made_without_reading_a_file() {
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
    fn the_daemons_own_socket_rides_in_the_address() {
        assert_eq!(
            daemon_env(
                Some("omit"),
                Some("/run/user/1000/temet-work/daemon.sock"),
                None
            ),
            Ok(vec![(
                "TEMET_WORK_DAEMON".to_string(),
                "ssh://omit/run/user/1000/temet-work/daemon.sock".to_string()
            )])
        );
    }

    #[test]
    fn a_local_agent_gets_the_daemons_own_temet_work_by_its_path() {
        let env = daemon_env(None, None, Some(Path::new("/opt/watch/bin"))).expect("env");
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
        // An agent on another machine runs the `temet-work` on its own PATH.
        let remote =
            daemon_env(Some("omit"), None, Some(Path::new("/opt/watch/bin"))).expect("env");
        assert!(
            remote.iter().all(|(k, _)| k != "TEMET_WORK_BIN"),
            "{remote:?}"
        );
    }

    #[test]
    fn a_relative_daemon_socket_is_a_problem_for_a_remote_agent_not_a_silent_default() {
        let why = daemon_env(Some("omit"), Some("daemon.sock"), None).expect_err("refused");
        assert!(
            why.contains("TEMET_WORK_SOCKET") && why.contains("absolute"),
            "{why}"
        );
        assert!(
            daemon_env(None, Some("daemon.sock"), None).is_ok(),
            "a local agent is unaffected"
        );
    }

    #[test]
    fn a_local_agent_keeps_the_environment_it_had() {
        let (starts, problem) = start_on(LOCAL, Some("omit"));
        assert_eq!(problem, None);
        let env = env_of(&starts[0]);
        assert_eq!(starts[0].machine, None);
        assert!(!env.contains_key("TEMET_WORK_DAEMON"), "{env:?}");
        assert!(env["PATH"].contains(':'), "{env:?}");
        assert!(env.contains_key("TEMET_WORK_AGENT"));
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
        // Two agents on this machine and one on another.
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
        // Each, here and on the other machine, is told its shell is an agent's.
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
            .map(|e| match e {
                Event::AgentStarted { secret_digest, .. } => secret_digest.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            digests,
            secrets.iter().map(|s| Some(digest(s))).collect::<Vec<_>>()
        );
        // Neither the events nor any Debug form shows a secret.
        let shown = format!("{events:?} {starts:?}");
        for secret in &secrets {
            assert!(!shown.contains(secret.as_str()), "{shown}");
        }
        assert!(shown.contains("<hidden>"), "{shown}");
    }

    #[test]
    fn a_digest_is_sha256_in_lowercase_hex() {
        assert_eq!(
            digest("abc").0,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn no_agent_starts_on_another_machine_without_daemon_host() {
        let (starts, problem) = start_on("mac", None);
        assert!(starts.is_empty());
        let why = problem.expect("a problem");
        assert!(
            why.contains("daemon_host") && why.contains("machine"),
            "{why}"
        );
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

    /// Polls at `now_ms` and applies what the part reports, which it returns.
    fn step(part: &mut Runners, w: &mut World, now_ms: u64) -> Vec<Event> {
        let events = due_here(part, w, now_ms).events;
        apply(w, &events);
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
                 the daemon sends continue after it resets"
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

        // A person typed into it and its turn ended: it has left the state.
        fake.lock().expect("lock").unblock(&t1);
        host.advance(nov27(16, 51)).expect("advance");
        assert!(host.problems().is_empty(), "{:?}", host.problems());

        // An error with no reset time is listed the same way, until the agent ends.
        fake.lock()
            .expect("lock")
            .end_in_error(&t1, "API Error: 529 overloaded");
        host.advance(nov27(16, 52)).expect("advance");
        assert_eq!(
            host.problems().values().cloned().collect::<Vec<_>>(),
            [
                "author-1 in . stopped on an error: API Error: 529 overloaded; the daemon reminds \
                 it and stops it as it does an idle agent"
            ]
        );
        fake.lock().expect("lock").stop(&t1).expect("stop");
        host.advance(nov27(16, 53)).expect("advance");
        assert_eq!(
            host.problems().keys().collect::<Vec<_>>(),
            [NEXT_AUTHOR],
            "ended: its line goes"
        );
    }

    #[test]
    fn a_usage_limit_error_is_continued_after_its_reset_without_a_new_start() {
        use temet_work_core::Host;
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let author = run(&mut part, &mut w, &["claude"]);
        let mut host = Host::new(w, vec![Box::new(part)]);
        fake.lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), LIMIT);
        host.advance(nov27(16, 50)).expect("advance");
        assert_eq!(
            host.world().agents[&author].state,
            AgentState::Errored {
                line: LIMIT.into(),
                resets_ms: Some(nov27(17, 40))
            }
        );
        let limited = screen_of(&fake);
        // Every minute up to 17:40 nothing is typed, not even a reminder,
        // although its issue waits on it.
        for minute in 51..=100 {
            host.advance(nov27(16, 0) + minute * 60_000)
                .expect("advance");
            assert_eq!(screen_of(&fake), limited, "typed at 16:00 + {minute} min");
        }
        host.advance(nov27(17, 41)).expect("advance");
        assert_eq!(screen_of(&fake), format!("{limited}\ncontinue"));
        assert_eq!(
            host.world().agents[&author].state,
            AgentState::Working {
                doing: String::new()
            }
        );
        assert!(host.problems().is_empty(), "{:?}", host.problems());
        for minute in [42, 43, 45, 50] {
            host.advance(nov27(17, minute)).expect("advance");
        }
        assert_eq!(continues(&fake), 1, "once");
        // The same one author, never ended, and no start since: `starts` is untouched.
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
            "{events:?}"
        );
        assert!(events.contains(&Event::Continued {
            agent: author.clone(),
            resets_ms: nov27(17, 40)
        }));
        let authors: Vec<&temet_work_core::model::Agent> = host
            .world()
            .agents
            .values()
            .filter(|a| a.role == Role::Author)
            .collect();
        assert_eq!(authors.len(), 1);
        assert_eq!(authors[0].id, author);
        assert_ne!(authors[0].state, AgentState::Ended);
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
    fn a_limit_read_just_after_midnight_is_continued_at_once() {
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let author = run(&mut part, &mut w, &["claude"]);
        fake.lock().expect("lock").end_in_error(
            &TerminalId("t1".into()),
            "You've hit your 5-hour limit · resets 11:40pm",
        );
        let mut events = step(&mut part, &mut w, nov27(0, 20));
        events.extend(step(&mut part, &mut w, nov27(0, 21)));
        assert_eq!(continues(&fake), 1);
        assert!(
            events.contains(&Event::Continued {
                agent: author.clone(),
                resets_ms: nov27(23, 40) - 24 * 60 * 60 * 1000
            }),
            "{events:?}"
        );
        assert!(!ended(&events, &author), "{events:?}");
        assert!(w.missing().start.is_empty(), "{:?}", w.missing());
    }

    #[test]
    fn a_limit_more_than_6_hours_ahead_is_treated_as_idle() {
        use temet_work_core::Host;
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake.clone();
        run(&mut part, &mut w, &["claude"]);
        let mut host = Host::new(w, vec![Box::new(part)]);
        fake.lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), LIMIT);
        host.advance(nov27(11, 0)).expect("advance");
        assert_eq!(
            host.problems().values().cloned().collect::<Vec<_>>(),
            [
                "author-1 in . stopped on an error: You've hit your 5-hour limit · resets 5:40pm; \
                 the daemon reminds it and stops it as it does an idle agent"
            ]
        );
        host.advance(nov27(11, 9)).expect("advance");
        assert_eq!(reminders(&handle), 0);
        host.advance(nov27(11, 10)).expect("advance");
        assert_eq!(reminders(&handle), 1);
    }

    #[test]
    fn an_error_with_no_reset_time_is_reminded_twice_then_stopped() {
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
                    resets_ms: None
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
        // The loop starts a fresh author, as after an idle one is stopped.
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
        // Every 2 s up to a minute after the stop came due, and just before the
        // next try.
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
        // A poll every 2 s for nine minutes.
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
        // The poll at 1 s makes the try that fails.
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

        // Two authors whose stops fail, beside a problem of the runner's own:
        // the runner's first, then a line for each agent.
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

        // The issue stops waiting on the agent.
        let (mut w, mut part, handle, _) = failed();
        at_stage(&mut w, Stage::InReview { round: 1 });
        assert_eq!(poll_after_due(&mut part, &mut w, 3_000).problem, None);
        assert_eq!(poll_after_due(&mut part, &mut w, 61_000).problem, None);
        assert_eq!(stops(&handle), 1);

        // The terminal is reported gone.
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = failed();
        handle.fake.lock().expect("lock").end_program(&t1);
        let polled = poll_after_due(&mut part, &mut w, 3_000);
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert_eq!(polled.problem, None);

        // Its program is reported lost, to a shell: the refused stop may have
        // ended it, so it is an ordinary end that uses a start.
        let (mut w, mut part, handle, author) = failed();
        handle.fake.lock().expect("lock").lose_to_shell(&t1);
        let polled = poll_after_due(&mut part, &mut w, 3_000);
        assert!(ended(&polled.events, &author), "{polled:?}");
        assert!(!ended_lost(&polled.events, &author), "{polled:?}");
        assert!(w.agents[&author].ended_waited_on, "it uses a start");
        assert_eq!(polled.problem, None);

        // A send is answered with the terminal gone.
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
        // A poll at 30 s, then the same stop again, as `World::missing` asks
        // for it at every round: no try, and the first try's reason.
        assert!(!ended(&step(&mut part, &mut w, 30_000), &author));
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(TIMED_OUT.into())
        );
        assert!(!ended(&step(&mut part, &mut w, 59_999), &author));
        assert_eq!(stops(&handle), 1, "not tried again within the minute");
        assert!(part.screen(&author.0).is_ok(), "it keeps its terminal");

        // The poll at the minute tries again; the stop works and ends author-1.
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
        // Nothing tries to stop it after that.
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
        // The loop asks again each round: within the minute the answer is the
        // last try's reason, which Problems lists as `stop author-1`.
        assert_eq!(w.missing().start, std::slice::from_ref(&stop));
        assert_eq!(
            carry(&mut part, &stop, &w),
            Outcome::Failed(TIMED_OUT.into())
        );
        assert_eq!(stop.describe(), "stop author-1");
        assert!(!ended(&step(&mut part, &mut w, 59_999), &author));
        assert_eq!(stops(&handle), 1, "not tried again within the minute");
        // Its issue would wait on an author, but not on one a person stopped:
        // the tries are not dropped.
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

    #[test]
    fn persons_stop_answered_gone_or_unknown_ends_the_agent() {
        for answer in [
            RunnerError::Gone,
            RunnerError::Unknown(TerminalId("t1".into())),
        ] {
            let (mut w, mut part, handle, author) =
                persons_stop_refused(&[timed_out(), answer.clone()]);
            let events = step(&mut part, &mut w, 60_000);
            assert_eq!(stops(&handle), 2, "{answer:?}");
            assert!(ended(&events, &author), "{answer:?}: {events:?}");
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
        // The loop sends it no fix, as it is a person's stopped agent.
        assert!(!w.missing().start.contains(&fix), "{:?}", w.missing());
        terminals
            .lock()
            .expect("lock")
            .unblock(&TerminalId("t1".into()));
        // Between turns for half an hour, its stop failing at every try: no
        // fix, no reminder and no continue.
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

    /// A stop of the loop's that fails, then is answered with `answer` at the
    /// minute: the retries end and the agent is reported ended.
    fn retry_answered(answer: RunnerError) {
        let (mut w, mut part, handle, author, _) = stop_refused(&[timed_out(), answer.clone()]);
        let events = step(&mut part, &mut w, 60_000);
        assert_eq!(stops(&handle), 2, "{answer:?}");
        assert!(ended(&events, &author), "{answer:?}: {events:?}");
        assert!(
            matches!(part.screen(&author.0), Err(RunnerError::Unknown(_))),
            "{answer:?}: its terminal is dropped"
        );
        for at in [62_000, 120_000, 180_000] {
            assert_eq!(step(&mut part, &mut w, at), [], "{answer:?} at {at} ms");
        }
        assert_eq!(stops(&handle), 2, "{answer:?}: no more tries");
    }

    #[test]
    fn stop_agent_retry_answered_gone_ends_the_agent() {
        retry_answered(RunnerError::Gone);
    }

    #[test]
    fn stop_agent_retry_answered_unknown_ends_the_agent() {
        retry_answered(RunnerError::Unknown(TerminalId("t1".into())));
    }

    #[test]
    fn stop_agent_retry_is_dropped_once_the_issue_waits_on_the_agent_again() {
        let (mut w, mut part, handle, author, _) = stop_refused(&[timed_out()]);
        // The loop puts author-1 back to work before the minute is up, as it
        // does a reviewer whose stop failed when it hears the next round.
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
        // A person closed its issue, the stop failed, the person reopened it,
        // and the issue works again in f2, since author-1 still holds f1.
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
        // Each 2 s for 58 s: a poll, then the stop `World::missing` asks for.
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
        // The retry at the minute fails with another reason, which an ask
        // right after it and one at 90 s answer with, without a try.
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
        // The next try is two minutes after that retry, not after the first.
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
        // The poll at the stop reads the updates, and the loss comes in after.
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
        // The next poll reads the loss and the stop, and changes nothing.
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
        // herdr-core kills the idle author's program, then its `rm` times out
        // or finds the terminal still live, and it puts a shell in its place:
        // as the issue saw it every 31 minutes.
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
        // The retry's poll reads the updates, and the loss comes in after.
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
        // herdr-core restarted: the poll's update read found nothing, the stop's
        // call reconnects and reads the terminal lost, and the kill answers
        // that it has no such terminal.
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
        // The next poll reads the loss and changes nothing.
        assert_eq!(poll_after_due(&mut part, &mut w, 2_000).events, vec![]);
        assert_eq!(stops(&handle), 1, "stopped once");

        // A stop that works is not read again: the loss is its own kill's.
        let (mut w, mut part, handle, author) = reminded_twice_with_a_fix_waiting();
        *handle.lose_on_stop.lock().expect("lock") = Some(t1.clone());
        let polled = poll_after_due(&mut part, &mut w, 0);
        assert!(
            ended_using_a_start(&w, &polled.events, &author),
            "{polled:?}"
        );

        // After a refusal that may have reached the runner, the loss is that
        // stop's.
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
        // This daemon's runner cannot reach its terminal service: it reports
        // nothing, past the time of the stop.
        let mut part = Runners::default();
        part.add(Box::new(handle.clone()));
        for minute in [0, 10, 20, 30, 40] {
            let polled = step(&mut part, &mut w, minute * 60_000);
            assert!(!ended(&polled, &author), "at {minute} min: {polled:?}");
        }
        assert!(!starts_an_author(&w), "{:?}", w.missing());
        // It connects: the session was running all along, and is stopped.
        handle.fake.lock().expect("lock").reconnect();
        let polled = step(&mut part, &mut w, 41 * 60_000);
        assert!(ended(&polled, &author), "{polled:?}");
        assert_eq!(stops(&handle), 1);
        assert_eq!(part.waiting(), 0);
    }

    #[test]
    fn a_limit_error_that_returns_after_continue_is_reminded_not_continued_again() {
        let t1 = TerminalId("t1".into());
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let author = run(&mut part, &mut w, &["claude"]);
        fake.lock().expect("lock").end_in_error(&t1, LIMIT);
        step(&mut part, &mut w, nov27(16, 50));
        assert!(
            step(&mut part, &mut w, nov27(17, 41)).contains(&Event::Continued {
                agent: author.clone(),
                resets_ms: nov27(17, 40)
            })
        );
        // The same limit comes straight back.
        fake.lock().expect("lock").end_in_error(&t1, LIMIT);
        step(&mut part, &mut w, nov27(17, 42));
        assert_eq!(
            w.agents[&author].state,
            AgentState::Errored {
                line: LIMIT.into(),
                resets_ms: Some(nov27(17, 40))
            }
        );
        assert_eq!(w.agents[&author].limit_reset(), None, "already acted on");
        let reminders = || screen_of(&fake).matches("still waiting on you").count();
        for minute in 43..=71 {
            let polled = step(&mut part, &mut w, nov27(17, 0) + minute * 60_000);
            assert!(
                !polled.iter().any(|e| matches!(e, Event::Continued { .. })),
                "continued again at 17:00 + {minute} min"
            );
        }
        assert_eq!(continues(&fake), 1, "not continued on every poll");
        assert_eq!(reminders(), 2, "at 17:52 and 18:02");
        assert!(
            step(&mut part, &mut w, nov27(18, 12)).contains(&Event::AgentChanged {
                agent: author,
                state: AgentState::Ended,
                lost: false,
            })
        );

        // A later reset, such as a weekly limit after a 5-hour one, is waited for again.
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let fake = handle.fake;
        let reminders = || screen_of(&fake).matches("still waiting on you").count();
        let author = run(&mut part, &mut w, &["claude"]);
        fake.lock().expect("lock").end_in_error(&t1, LIMIT);
        step(&mut part, &mut w, nov27(16, 50));
        step(&mut part, &mut w, nov27(17, 41));
        fake.lock()
            .expect("lock")
            .end_in_error(&t1, "You've hit your weekly limit · resets 11pm");
        step(&mut part, &mut w, nov27(17, 42));
        assert_eq!(w.agents[&author].limit_reset(), Some(nov27(23, 0)));
        for (hh, mm) in [(17, 52), (18, 2), (18, 12), (23, 0)] {
            assert_eq!(
                step(&mut part, &mut w, nov27(hh, mm)),
                vec![],
                "{hh}:{mm:02}"
            );
        }
        assert_eq!((continues(&fake), reminders()), (1, 0));
        assert_eq!(
            step(&mut part, &mut w, nov27(23, 1)),
            vec![Event::Continued {
                agent: author,
                resets_ms: nov27(23, 0)
            }]
        );
        assert_eq!(continues(&fake), 2);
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
        // Between turns for over half an hour: no fix, no reminder and no stop.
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
    fn fixes_wait_while_the_author_waits_for_its_limit_to_reset() {
        let issue = IssueId::new("ankh", "1");
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Fixing { round: 1 });
        let (mut part, handle) = shared();
        let fake = handle.fake;
        run(&mut part, &mut w, &["claude"]);
        // The fixes came after it started, so its brief did not have them.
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
        for (hh, mm) in [(17, 0), (17, 40)] {
            let polled = step(&mut part, &mut w, nov27(hh, mm));
            assert!(
                !polled.iter().any(|e| matches!(e, Event::Told { .. })),
                "{polled:?}"
            );
        }
        assert!(!screen_of(&fake).contains("stopped clock"));
        assert!(!w.issues[&issue].told);

        let polled = step(&mut part, &mut w, nov27(17, 41));
        let continued = polled
            .iter()
            .position(|e| matches!(e, Event::Continued { .. }));
        let told = polled.iter().position(|e| matches!(e, Event::Told { .. }));
        assert!(
            continued.is_some() && told.is_some() && continued < told,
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
        let mut w = world();
        let base = w.clone();
        let (mut part, handle) = shared();
        let mut log = run_events(&mut part, &mut w, &["claude"]);
        handle
            .fake
            .lock()
            .expect("lock")
            .end_in_error(&TerminalId("t1".into()), LIMIT);
        log.extend(step(&mut part, &mut w, nov27(16, 50)));
        drop(part);

        // The daemon restarts: its state is the log replayed, and its runner
        // lists the terminals it holds again.
        let mut again = base;
        apply(&mut again, &log);
        assert_eq!(again, w, "replaying the log gives the same state");
        let author = AgentId::new("author-1");
        assert_eq!(again.agents[&author].limit_reset(), Some(nov27(17, 40)));
        let mut part = Runners::default();
        part.add(Box::new(handle.clone()));
        handle.fake.lock().expect("lock").reconnect();
        let limited = screen_of(&handle.fake);
        for (hh, mm) in [(17, 0), (17, 40)] {
            assert_eq!(due_here(&mut part, &again, nov27(hh, mm)).events, vec![]);
        }
        assert_eq!(
            screen_of(&handle.fake),
            limited,
            "nothing typed before 17:41"
        );
        assert_eq!(
            due_here(&mut part, &again, nov27(17, 41)).events,
            vec![Event::Continued {
                agent: author,
                resets_ms: nov27(17, 40)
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
        // Not marked: a send ends between turns at once.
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
        // Unmarked, a send ends between turns at once again.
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
            // The turn retries for half a minute, which does not move the clock.
            step(&mut part, &mut w, at + 30_000);
            assert_eq!(
                w.agents[&author].state,
                AgentState::Errored {
                    line: OVERLOADED.into(),
                    resets_ms: None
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
        // The first reminder's turn fails within 30 seconds.
        step(&mut part, &mut w, minute(10));
        assert_eq!(reminders(&handle), 1);
        step(&mut part, &mut w, minute(10) + 2_000);
        step(&mut part, &mut w, minute(10) + 30_000);
        assert!(matches!(
            w.agents[&author].state,
            AgentState::Errored { .. }
        ));
        // The second one's gets through and works for an hour.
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
        // The author's `remind_after` when set, how long the second reminder's
        // turn is seen working before its error, and whether that is recovery.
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
            // The time runs from here, not from the reminder a second before.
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
        // This time the turn gets through and ends.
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
    fn an_errored_agent_whose_reminder_ends_on_a_limit_waits_for_the_reset() {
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
        for (hh, mm) in [(16, 20), (16, 30), (16, 42), (17, 40)] {
            assert_eq!(step(&mut part, &mut w, at(hh, mm)), vec![], "{hh}:{mm:02}");
        }
        assert_eq!((continues(&handle.fake), reminders(&handle)), (0, 1));
        assert_eq!(
            step(&mut part, &mut w, at(17, 41)),
            vec![Event::Continued {
                agent: author.clone(),
                resets_ms: at(17, 40)
            }]
        );
        step(&mut part, &mut w, at(17, 41) + 2_000);
        handle
            .fake
            .lock()
            .expect("lock")
            .end_in_error(&t1, OVERLOADED);
        step(&mut part, &mut w, at(17, 42));
        for (hh, mm, n) in [(17, 51, 1), (17, 52, 2), (18, 2, 3), (18, 11, 3)] {
            let polled = step(&mut part, &mut w, at(hh, mm));
            assert!(!ended(&polled, &author), "stopped at {hh}:{mm:02}");
            assert_eq!(reminders(&handle), n, "at {hh}:{mm:02}");
            // The reminder's turn: working, then the 529 again.
            step(&mut part, &mut w, at(hh, mm) + 2_000);
            step(&mut part, &mut w, at(hh, mm) + 4_000);
        }
        let stopped = step(&mut part, &mut w, at(18, 12));
        assert!(ended(&stopped, &author), "{stopped:?}");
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
        // The issue goes to review while the turn runs, and comes back later.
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

    /// Loses `author`'s terminal t1 to a shell, polls at `at_ms`, then every
    /// minute for 70 minutes, and checks the author ended in that first poll,
    /// a new author is due, the terminal was stopped once and nothing was
    /// typed into the shell.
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
        // Idle: it would be reminded at ten minutes.
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let (mut part, handle) = shared();
        let author = run(&mut part, &mut w, &["claude"]);
        step(&mut part, &mut w, 0);
        assert_eq!(w.agents[&author].state, AgentState::Idle);
        lose_to_a_shell_and_watch(w, part, &handle, &author, 60_000);

        // At its usage limit: it would be continued at 17:41.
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
        assert!(limit_reset(&w.agents[&author], &BTreeMap::new()).is_some());
        lose_to_a_shell_and_watch(w, part, &handle, &author, nov27(16, 51));
    }

    #[test]
    fn the_shell_is_removed_a_minute_after_a_stop_that_failed_and_not_sooner() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = working_author(0);
        let before = screen_of(&handle.fake);
        {
            let mut fake = handle.fake.lock().expect("lock");
            fake.lose_to_shell(&t1);
            // herdr-core will not remove a terminal it is still recovering.
            fake.fail_next_stop(RunnerError::Other("t1 is still live after kill".into()));
        }
        let polled = step(&mut part, &mut w, 1_000);
        assert!(ended_lost(&polled, &author), "{polled:?}");
        assert_eq!(stops(&handle), 1);
        for at in [2_000, 30_000, 60_999] {
            step(&mut part, &mut w, at);
            assert_eq!(stops(&handle), 1, "tried again at {at} ms");
        }
        step(&mut part, &mut w, 61_000);
        assert_eq!(stops(&handle), 2, "a minute after the first");
        for at in [62_000, 121_000, 181_000, 600_000] {
            step(&mut part, &mut w, at);
        }
        assert_eq!(stops(&handle), 2, "stopped");
        assert_eq!(screen_of(&handle.fake), before, "typed into the shell");
    }

    #[test]
    fn the_shell_removal_backs_off_after_each_refusal() {
        let t1 = TerminalId("t1".into());
        let (mut w, mut part, handle, author) = working_author(0);
        let before = screen_of(&handle.fake);
        {
            let mut fake = handle.fake.lock().expect("lock");
            fake.lose_to_shell(&t1);
            // A core that refuses three times in a row, then removes it.
            for _ in 0..3 {
                fake.fail_next_stop(RunnerError::Other("t1 is still live after kill".into()));
            }
        }
        // The first try at 1 s, later tries with doubling delays.
        let tries = [1_000, 61_000, 181_000, 421_000];
        assert!(
            tries
                .windows(2)
                .enumerate()
                .all(|(n, pair)| pair[1] - pair[0] == STOP_AGAIN_MS * (1 << n))
        );
        // A poll every 10 s for nine minutes, and one just before each retry.
        let mut polls: Vec<u64> = (0..54).map(|k| 1_000 + k * 10_000).collect();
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
        // The daemon before this one saw the program lost and ended the author,
        // then restarted before it stopped the shell.
        handle.fake.lock().expect("lock").lose_to_shell(&t1);
        handle.fake.lock().expect("lock").updates();
        w.apply(&Event::AgentChanged {
            agent: author.clone(),
            state: AgentState::Ended,
            lost: true,
        });
        drop(before);
        // This daemon connects, and the runner lists the terminal, lost.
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
        // As on a reboot: herdr-core and the daemon both come back, and the
        // daemon has only its log.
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
                issue: IssueId::new("ankh", "1"),
                title: "Mend the clock".into(),
                milestone: Some(MilestoneId::new("m1")),
                depends_on: vec![],
                order: 1,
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
                // The reboot: nothing reaches the daemon that was running.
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
        // Working and idle reported in separate polls, then in one.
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
        // A daemon before this one started the author, whose launch turn
        // ended: its terminal is idle at turn 1.
        let (mut before, handle) = shared();
        let author = run(&mut before, &mut w, &["claude"]);
        drop(before);
        handle.fake.lock().expect("lock").updates();
        // This daemon's runner lists it on connecting, idle at turn 1, and
        // never sees it working.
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
        fn screen(&self, t: &TerminalId) -> Result<String, RunnerError> {
            self.called();
            self.fake.screen(t)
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
            self.fake.clone().updates()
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

    #[test]
    fn due_makes_no_runner_call_and_the_work_it_hands_out_makes_every_one() {
        let watched = Watched::default();
        let mut part = Runners::default();
        part.add(Box::new(watched.clone()));
        let mut w = two_in_review(&mut part);
        step(&mut part, &mut w, 0);
        // reviewer-1's turn ends in an error its runner names no line for, so
        // the line is read from its screen; reviewer-2's program ends, so its
        // terminal is removed; and the feed has stopped following.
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
                    resets_ms: None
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
        // The loop, on a thread of its own so a wait shows as a timeout.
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
                effects: vec![]
            }
        );
    }

    #[test]
    fn a_feed_that_is_not_following_is_opened_by_one_try_at_a_time_a_few_seconds_apart() {
        let watched = Watched::default();
        watched
            .stopped_following
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut part = Runners::default();
        part.add(Box::new(watched.clone()));
        let w = world();
        disks_read(&mut part, &w);
        let first = part.due(&w, 0);
        assert_eq!(first.work.len(), 1);
        assert!(part.due(&w, 1).work.is_empty(), "one try at a time");
        for work in first.work {
            assert_eq!(settle_all(&mut part, &w, 10, work), []);
        }
        assert_eq!(watched.follows.load(std::sync::atomic::Ordering::SeqCst), 1);
        let due = part.due(&w, 20);
        assert!(due.work.is_empty());
        assert_eq!(due.next_ms, Some(10 + FOLLOW_AGAIN_MS));
        assert_eq!(part.due(&w, 10 + FOLLOW_AGAIN_MS).work.len(), 1);
    }

    #[test]
    fn a_feed_that_stays_closed_is_tried_less_often_and_one_that_opens_starts_over() {
        use std::sync::atomic::Ordering::SeqCst;
        let watched = Watched::default();
        watched.stopped_following.store(true, SeqCst);
        let mut part = Runners::default();
        part.add(Box::new(watched.clone()));
        let w = world();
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
            [5_000, 10_000, 20_000, 40_000, 60_000, 60_000, 60_000]
        );
        // The feed opens: the wait after the next failure is the first again.
        watched.stopped_following.store(false, SeqCst);
        assert!(part.due(&w, now).work.is_empty());
        watched.stopped_following.store(true, SeqCst);
        let due = part.due(&w, now);
        assert_eq!(due.work.len(), 1);
        for work in due.work {
            assert_eq!(settle_all(&mut part, &w, now, work), []);
        }
        assert_eq!(part.due(&w, now).next_ms, Some(now + FOLLOW_AGAIN_MS));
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
            let Effect::StartAgent {
                group,
                role,
                issue,
                folder,
            } = effect
            else {
                return Outcome::NotMine;
            };
            let Some(launch) = world.launch(group, *role, issue, folder.as_ref()) else {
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
            issue: IssueId::new("ankh", *key),
            title: format!("Mend clock {key}"),
            milestone: None,
            depends_on: vec![],
            order: key.parse().unwrap_or(0),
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
        // The group is created last: that one event leads to all five.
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
                Event::AgentNotStarted { agent: b, why },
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
        // A start asked for within the minute is refused, with nothing logged.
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
            matches!(events.as_slice(), [Event::AgentStarted { agent, .. }] if agent.0 == "author-2"),
            "{events:?}"
        );
        assert_eq!(starts(), 2);
    }

    #[test]
    fn starts_that_fail_count_toward_no_limit_so_the_issue_still_gets_its_agent() {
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
        // More failed starts than the `starts` limit of three, with growing delays.
        for n in 0..5_u64 {
            let at = ((1 << n) - 1) * START_AGAIN_MS;
            h.flush(at).expect("flush");
            assert_eq!(starts(), (n + 1) as usize, "one start at {at}");
            let resting = h.flush(at + 30_000).expect("flush");
            assert_eq!(starts(), (n + 1) as usize, "none while the runner rests");
            if n < 4 {
                // Other periodic reads may wake the host before the start is due.
                let next_start = at + (1 << n) * START_AGAIN_MS;
                assert!(resting.next_ms.is_some_and(|next| next <= next_start));
                h.flush(next_start - 1).expect("before retry");
                assert_eq!(starts(), (n + 1) as usize, "no early start at {next_start}");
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
    }

    #[test]
    fn a_terminal_that_starts_for_an_agent_stopped_meanwhile_is_stopped() {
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
        let Outcome::Later { events, work } = part.carry_out(&run, &w, 0) else {
            panic!("the start is work");
        };
        apply(&mut w, &events);
        // The loop asks for its stop before its terminal is up: it ends now.
        let stop = Effect::StopAgent {
            agent: agent.clone(),
        };
        let Outcome::Done { events, .. } = part.carry_out(&stop, &w, 0) else {
            panic!("ended at once");
        };
        assert!(ended(&events, &agent), "{events:?}");
        apply(&mut w, &events);
        assert_eq!(
            settle_all(&mut part, &w, 0, work),
            [],
            "nothing more to say"
        );
        assert_eq!(stops(&handle), 1, "its terminal is stopped");
        assert!(part.terminals.is_empty());
    }

    #[test]
    fn a_send_that_comes_back_for_an_agent_that_ended_meanwhile_changes_nothing() {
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
        assert_eq!(settle_all(&mut part, &w, 0, work), [], "no told");
        assert_eq!(part.waiting(), 0);
    }

    #[test]
    fn a_stop_that_comes_back_for_an_agent_that_ended_meanwhile_is_taken_quietly() {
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
            panic!("the stop is work");
        };
        // Its program ended by itself first.
        w.apply(&Event::AgentChanged {
            agent,
            state: AgentState::Ended,
            lost: false,
        });
        assert_eq!(settle_all(&mut part, &w, 0, work), []);
        assert_eq!(stops(&handle), 1);
        assert!(part.terminals.is_empty());
        assert!(
            part.due(&w, STOP_AGAIN_MS).work.is_empty(),
            "nothing tried again"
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
        // It is working again before the read comes back.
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
                Event::AgentNotStarted { agent, why },
            ] if *agent == author && why.contains("no answer")),
            "{events:?}"
        );
        // Its terminal reports: it is stopped, and nothing is said of it.
        let polled = step(&mut part, &mut w, 0);
        assert_eq!(polled, [], "nothing to report: author-1 has ended");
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
    fn a_start_that_went_unanswered_stands_when_its_terminal_has_reported_already() {
        let runner = Unanswered::default();
        let mut part = Runners::default();
        part.add(Box::new(runner));
        let mut w = world();
        at_stage(&mut w, temet_work_core::model::Stage::Working);
        let run = author_run(&w);
        let Outcome::Later { events, work } = part.carry_out(&run, &w, 0) else {
            panic!("the start is work");
        };
        apply(&mut w, &events);
        let note = work.wait();
        // The terminal reported before the start came back.
        step(&mut part, &mut w, 0);
        assert_eq!(part.settled(note, &w, 0), Outcome::done());
        assert_eq!(
            part.terminals.get("author-1").map(|(_, t)| t.0.as_str()),
            Some("t1")
        );
        assert!(part.unknown.is_empty());
        assert_eq!(w.agents[&AgentId::new("author-1")].state, AgentState::Idle);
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
        // The stop panics: it fails, nothing stays stopping, and it is tried
        // again a minute later.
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
        // A start that panics ends its agent as not started and frees the
        // start; it may have reached the runner, so a terminal reported for
        // it later is to be stopped.
        runner
            .start
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let mut w = world();
        let events = run_events(&mut part, &mut w, &["cat"]);
        assert!(
            matches!(events.as_slice(), [
                Event::AgentStarted { .. },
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
