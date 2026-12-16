//! The core of temet-work: the objects the system works with, the work loop as a
//! pure state machine, and the contract every part meets. It does no I/O, names
//! no tool or service, and holds no UI type.

pub mod accounts;
pub mod activity;
pub mod admission;
pub mod after_merge;
mod assign;
pub mod brief;
pub mod capacity;
pub mod cases;
pub mod claims;
pub mod closed;
pub mod command;
pub mod corpus;
pub mod disk;
pub mod effect;
pub mod escalate;
pub mod event;
pub mod experiment;
pub mod files;
pub mod finding;
mod fit;
pub mod flow;
pub mod follow;
pub mod handover;
pub mod health;
pub mod here;
pub mod history;
pub mod host;
pub mod ids;
pub mod investigation;
pub mod launch;
pub mod leases;
pub mod lifecycle;
pub mod limit;
pub mod links;
pub mod list;
pub mod listing;
mod loop_steps;
pub mod machine;
mod main_red;
mod memo;
pub mod merge_check;
pub mod milestone_run;
pub mod model;
mod moves;
mod naming;
pub mod notes;
pub mod notice;
pub mod objects;
pub mod offering;
pub mod outage;
mod outcome;
pub mod pane;
pub mod placement;
pub mod plans;
pub mod project_reads;
pub mod prompt;
pub mod public;
pub mod question;
pub mod quota;
pub mod reading;
pub mod records;
pub mod redact;
pub mod refine;
pub mod replay;
pub mod reply;
pub mod repository_change;
mod resume;
pub mod review_requests;
pub mod runs;
pub mod schedule;
pub mod schedule_issue;
pub mod schedule_milestone;
pub mod schedule_report;
pub mod schedule_run;
pub mod scores;
pub mod search;
mod selection;
pub mod sender;
pub mod settings;
mod setup;
pub mod socket;
pub mod stage_check;
pub mod stage_run;
pub mod stagecheck;
mod stages;
pub mod stagetext;
pub mod starts;
pub mod steps;
pub mod stream;
pub mod summary;
mod tell;
pub mod tests_changed;
pub mod text;
pub mod tidy;
pub mod transcript;
pub mod trend;
pub mod trial;
pub mod unheld;
pub mod used;
pub mod variants;
pub mod version;
#[cfg(test)]
mod version_tests;
pub mod view;
mod waits;
pub mod warm;
#[cfg(test)]
mod warm_tests;
pub mod wire;
pub mod work;
pub mod work_health;
pub mod workflow;
pub mod world;
pub mod write;

pub use claims::Claims;
pub use command::{At, Command, Request};
pub use effect::Effect;
pub use event::{Event, Verdict};
pub use host::{Batch, Host, Outcome, Performed, Reported};
pub use objects::{AfterLoad, Changes, Loaded, Object, ObjectKey};
pub use public::PublicView;
pub use reply::Reply;
pub use sender::{Digest, Peer, Sender};
pub use stream::Stream;
pub use view::View;
pub use work::{Due, Note, Wake, Work};
pub use world::World;

/// An issue's own text, as a part last read it from where the issue comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueText {
    pub meta: Option<pane::IssueMeta>,
    /// Where the text came from and when it was read, in words that follow
    /// "Text of".
    pub from: String,
    /// The text; empty when the issue has none there.
    pub text: String,
}

/// How a part answers a command that reads code or CI ([`Part::read`]).
pub enum Answer {
    /// The text, made now.
    Now(String),
    /// Blocking work that makes the text, or the reason it could not, which the
    /// daemon runs on a thread of its pool. It holds no part, only what the
    /// read needs.
    Later(Box<dyn FnOnce() -> Result<String, String> + Send>),
    /// The same as a future, which the daemon runs on its runtime, where
    /// waiting on the network holds no thread.
    Future(std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + Send>>),
}

impl Answer {
    /// The text, making it now for [`Answer::Later`] and [`Answer::Future`].
    pub fn wait(self) -> Result<String, String> {
        match self {
            Self::Now(text) => Ok(text),
            Self::Later(work) => work(),
            Self::Future(future) => work::block_on(future),
        }
    }
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Now(text) => f.debug_tuple("Now").field(text).finish(),
            Self::Later(_) => f.write_str("Later(..)"),
            Self::Future(_) => f.write_str("Future(..)"),
        }
    }
}

/// A part of temet-work: one job of the loop, such as the tracker, the runner
/// or the store. Services (an outside tool each) plug into the parts they
/// serve.
pub trait Part: Send {
    fn schedule_builders(&self) -> launch::Builders {
        Default::default()
    }
    fn set_schedule_builders(&mut self, _builders: &launch::Builders) {}
    /// How each runtime that can fork a session starts a warm one, by its id.
    fn warm_builders(&self) -> launch::WarmBuilders {
        Default::default()
    }
    fn set_warm_builders(&mut self, _builders: &launch::WarmBuilders) {}
    fn schedule_history(&mut self, _read: schedule_run::Read) {}
    /// Takes the way to read a run's report from the store.
    fn schedule_texts(&mut self, _read: schedule_report::TextOf) {}
    /// The way to read the recent entries of the sources this part reaches.
    fn schedule_finder(&self) -> Option<schedule_report::Finder> {
        None
    }
    fn set_schedule_finders(&mut self, _finders: &[schedule_report::Finder]) {}
    fn schedule_candidate(
        &mut self,
        _w: &World,
        _target: &schedule_run::Target,
        _now: u64,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Verify and conditionally remove remote sources outside the loop.
    fn tidy_sources(&self, _world: &World, _request: &tidy::Request) -> Option<tidy::Checks> {
        None
    }

    /// Own the ticket across both the remote checks and machine work.
    fn tidy(&mut self, _request: &tidy::Request, _checks: &mut Option<tidy::Checks>) -> Outcome {
        Outcome::NotMine
    }

    /// Reads the change for a stage on the blocking pool.
    fn gather(&self, _world: &World, _request: &prompt::Request) -> Option<prompt::Read> {
        None
    }

    fn summary_model(&self, _runtime: &str) -> Option<String> {
        None
    }

    /// A short, stable id. It is also the part's feature name.
    fn id(&self) -> &'static str;

    /// What the part has seen and what it wants done, with no I/O: the events
    /// its services brought in, the work that is due, and when it is next due.
    /// `now_ms` is the daemon's clock.
    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        let _ = (world, now_ms);
        Due::nothing()
    }

    /// Takes back what this part's work brought ([`Outcome::Later`],
    /// [`Due::work`]) and says what it leads to, with no I/O; a `Later` asks
    /// for more work. `note` holds the type the part's work returned.
    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        let _ = (note, world, now_ms);
        Outcome::done()
    }

    /// Reconciles in-memory work with the world restored after a failed commit.
    fn reloaded(&mut self, before: &World, restored: &World) {
        let _ = (before, restored);
    }

    /// Takes the pull and worktree observations made since the last batch.
    fn observations(&mut self) -> Vec<unheld::Observation> {
        Vec::new()
    }

    fn flow_problems(&mut self, _world: &World) -> Vec<(String, String)> {
        Vec::new()
    }

    fn claims_changed(&mut self, _world: &World) {}

    fn readiness_waits(&self) -> Vec<admission::ReadinessWait> {
        Vec::new()
    }

    /// What is wrong for this part now, if anything, such as a tracker it
    /// cannot reach. The host lists it after every batch until it is `None`.
    fn problem(&self) -> Option<String> {
        None
    }

    /// Takes the [`Wake`] its services call when something they follow has
    /// news, such as a terminal's new state. A part that follows nothing on
    /// its own ignores it.
    fn wake_with(&mut self, wake: Wake) {
        let _ = wake;
    }

    /// What this part offers for a setting that names one of its services, so a
    /// value naming one the build lacks is refused.
    fn choices(&self) -> Vec<settings::Choice> {
        Vec::new()
    }

    /// Carries out `effect` if it is this part's to do. `now_ms` is the
    /// daemon's clock, as in [`Part::due`].
    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        let _ = (effect, world, now_ms);
        Outcome::NotMine
    }

    /// What `agent`'s terminal shows now, if this part runs it: the text, or
    /// work that reads it away from the daemon's loop.
    fn screen(&mut self, agent: &ids::AgentId) -> Option<Result<Answer, String>> {
        let _ = agent;
        None
    }

    /// The text of `issue` as this part last read it, or why it has not read it,
    /// if this part reads issue text. It asks nothing of any service.
    fn issue_text(&self, world: &World, issue: &ids::IssueId) -> Option<Result<IssueText, String>> {
        let _ = (world, issue);
        None
    }

    /// The answer to a command that reads code or CI ([`Command::reads_code`]):
    /// a pull request's change, a file, a search or CI's results, if this part
    /// reads them. It changes nothing.
    fn read(&mut self, world: &World, command: &Command) -> Option<Result<Answer, String>> {
        let _ = (world, command);
        None
    }

    fn local_documents(
        &self,
        _world: &World,
        _project: &ids::ProjectId,
    ) -> Option<project_reads::LocalDocuments> {
        None
    }

    fn session_program(
        &self,
        _source: &transcript::Source,
        _points: bool,
    ) -> Option<Result<launch::Program, String>> {
        None
    }

    fn read_session(
        &self,
        _world: &World,
        _source: &transcript::Source,
        _program: &launch::Program,
    ) -> Option<Result<Answer, String>> {
        None
    }

    fn terminal_changes(&mut self) -> std::collections::BTreeMap<ids::AgentId, Option<String>> {
        Default::default()
    }

    /// The local project listing or its generation, without contacting the tracker.
    fn listing_source(
        &mut self,
        world: &World,
        project: &ids::ProjectId,
        rows: bool,
    ) -> Option<Result<list::Source, String>> {
        let _ = (world, project, rows);
        None
    }

    /// The service and repository selected for a create.
    fn mirror_repo(&self, _repo: &str) -> Option<String> {
        None
    }

    /// The canonical repository and latest observation of its editable object.
    fn mirror_mark(
        &self,
        world: &World,
        repo: &str,
        object: version::MirrorObject,
    ) -> Option<(String, Option<String>)> {
        let _ = (world, repo, object);
        None
    }

    /// The web addresses this part gives for the projects and areas it holds,
    /// made from their names in the configuration: a tracker part gives where
    /// their issues are, a code-host part where their code is.
    fn addresses(
        &self,
        world: &World,
    ) -> std::collections::BTreeMap<ids::ProjectId, model::Addresses> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// The address git clones each project's repository from, for the
    /// projects this part's services hold ([`World::clone_addresses`]).
    fn clone_addresses(&self, world: &World) -> std::collections::BTreeMap<ids::ProjectId, String> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// The program that reads each live agent's session on the agent's
    /// machine, for each agent whose runtime has a reader: it prints one
    /// [`model::Reading`] as JSON, or nothing ([`World::usage_programs`]).
    fn usage_programs(
        &self,
        world: &World,
    ) -> std::collections::BTreeMap<ids::AgentId, launch::Program> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// Each runtime's check of what an agent's input box shows, by runtime id,
    /// for the runtimes this part makes programs for that have one. The host
    /// puts them in the world once ([`World::input_checks`]).
    fn input_checks(&self) -> std::collections::BTreeMap<String, launch::InputCheck> {
        std::collections::BTreeMap::new()
    }

    /// Each runtime's instruction paths, by runtime id, for the runtimes this part makes
    /// programs for: which files an offering's pieces may name. The host puts them in the
    /// world once ([`World::instruction_rules`]).
    fn instruction_rules(&self) -> std::collections::BTreeMap<String, offering::InstructionRules> {
        std::collections::BTreeMap::new()
    }

    /// Runtimes that accept a named agent directly.
    fn native_agents(&self) -> std::collections::BTreeSet<String> {
        Default::default()
    }

    /// The runtimes this part makes programs for whose reading carries a running cost,
    /// the only ones an analyst starts on. The host puts them in the world once
    /// ([`World::cost_runtimes`]).
    fn cost_runtimes(&self) -> std::collections::BTreeSet<String> {
        std::collections::BTreeSet::new()
    }

    /// Whether this part sends an offering's lesson to the session store, carrying out
    /// [`Effect::Lesson`] and [`Effect::ForgetLesson`].
    fn takes_lessons(&self) -> bool {
        false
    }

    /// Whether this part replays an offering on a case set, carrying out
    /// [`Effect::Replay`].
    fn takes_replays(&self) -> bool {
        false
    }

    /// Whether this part checks an offering's stages, carrying out
    /// [`Effect::CheckStages`].
    fn takes_stage_checks(&self) -> bool {
        false
    }

    /// The latest reading of each live agent's session this part has taken
    /// in, from the programs in [`World::usage_programs`] ([`World::readings`]).
    /// Only the last one of an agent that ends is logged ([`Event::AgentUsed`]).
    fn readings(&self) -> std::collections::BTreeMap<ids::AgentId, model::Reading> {
        std::collections::BTreeMap::new()
    }

    /// The latest reading of the free space on the disk that holds each
    /// machine's work folders ([`World::disk_machines`]), as this part has
    /// taken them in ([`World::disk_free`]); none is logged.
    fn disk_free(&self) -> std::collections::BTreeMap<ids::MachineId, model::DiskReading> {
        std::collections::BTreeMap::new()
    }

    fn reads_issue_branches(&self) -> bool {
        false
    }

    fn branch_holds(
        &self,
    ) -> std::collections::BTreeMap<(ids::FolderId, ids::IssueId), model::BranchHold> {
        std::collections::BTreeMap::new()
    }

    /// The open issues of `project` by milestone, from the last whole read of its tracker.
    fn open_issues(&self, _project: &ids::ProjectId) -> Option<&schedule_milestone::OpenIssues> {
        None
    }

    fn tracker_reads(
        &self,
        _world: &World,
    ) -> std::collections::BTreeMap<ids::ProjectId, view::TrackerState> {
        std::collections::BTreeMap::new()
    }

    /// The latest sizes of the issue worktrees this part measured.
    fn tree_sizes(&self) -> std::collections::BTreeMap<ids::FolderId, work_health::TreeSample> {
        std::collections::BTreeMap::new()
    }

    /// The program that checks each declared account's sign-in on its machine
    /// ([`World::account_folders`]), for each account whose runtime has a
    /// check: it prints one [`launch::SignIn`] as JSON.
    fn sign_in_programs(
        &self,
        world: &World,
    ) -> std::collections::BTreeMap<model::Account, launch::Program> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// The daemon's time zone at `now_ms`, in seconds east of UTC, for a part
    /// that knows it; the host shows times in it ([`World::clock`]).
    fn utc_offset_s(&self, now_ms: u64) -> Option<i32> {
        let _ = now_ms;
        None
    }

    /// Whether this part delivers notices ([`crate::notice`]), carrying out
    /// [`Effect::Notify`]. The host works stage and decision notices out only when one
    /// does, and never makes one of such a part's own problem.
    fn delivers_notices(&self) -> bool {
        false
    }

    /// Delivers the records a batch this daemon committed began.
    fn announce(&mut self, records: &[notice::Record], world: &World, now_ms: u64) -> Outcome {
        let _ = (records, world, now_ms);
        Outcome::NotMine
    }

    /// [`Part::problem`] without what a notice of another kind already tells: a start that
    /// failed, or a stage file that does not read.
    fn untold_problem(&self) -> Option<String> {
        self.problem()
    }

    /// Whether the part has heard from every service it reads since it started, so that no
    /// [`Part::problem`] means nothing is wrong.
    fn heard_all(&self) -> bool {
        true
    }

    /// What the part keeps of its services' last answers for a daemon that
    /// takes its work over or starts again, such as a tracker's issue texts with
    /// their ETags. Each call gives those kept or dropped since the last.
    fn kept(&mut self) -> Vec<Fact> {
        Vec::new()
    }

    /// Starts the part from `facts`, the kept answers of every part, as the
    /// store gave them back; a part takes those of its own kinds.
    fn seed(&mut self, facts: &[Fact]) {
        let _ = facts;
    }
}

/// One kept answer of a part's service ([`Part::kept`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    /// What it is, naming its part and service, as `tracker fake`.
    pub kind: String,
    /// Which answer, within its kind: a request's address.
    pub key: String,
    /// The answer as JSON text, with its ETag; none when the part dropped it.
    pub body: Option<String>,
}

pub mod role_choice;

#[cfg(test)]
#[test]
fn editable_workflow_reaches_only_the_followed_issue_detail() {
    follow::tests::editable_workflow_reaches_only_the_followed_issue_detail();
}
