//! The core of temet-work: the objects the system works with, the work loop as a
//! pure state machine, and the contract every part meets.
//!
//! The core does no I/O, names no tool or service, and holds no UI type. The
//! tests in `tests/parts.rs` check all three. It changes only for something every
//! part gains.

pub mod accounts;
pub mod activity;
mod assign;
pub mod brief;
pub mod claims;
pub mod command;
pub mod corpus;
pub mod disk;
pub mod effect;
pub mod escalate;
pub mod event;
pub mod experiment;
pub mod files;
mod fit;
pub mod host;
pub mod ids;
pub mod investigation;
pub mod launch;
pub mod leases;
pub mod limit;
pub mod links;
pub mod model;
mod moves;
pub mod notes;
pub mod notice;
pub mod objects;
pub mod outage;
mod outcome;
pub mod placement;
pub mod public;
pub mod records;
pub mod refine;
pub mod reply;
pub mod scores;
pub mod sender;
pub mod settings;
mod setup;
pub mod socket;
mod stages;
pub mod steps;
pub mod stream;
mod tell;
pub mod tests_changed;
pub mod text;
pub mod trial;
pub mod usage;
pub mod used;
pub mod variants;
pub mod view;
pub mod wire;
pub mod work;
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
    /// Work that makes the text, or the reason it could not, run away from the
    /// daemon's loop: it may fetch from a code host, and the loop answers other
    /// requests and polls its parts meanwhile. It holds no part, only what the
    /// read needs. It blocks, so the daemon runs it on a thread of its pool.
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
/// serve. The root package registers each compiled-in part once, behind its
/// own feature.
pub trait Part: Send {
    /// A short, stable id. It is also the part's feature name.
    fn id(&self) -> &'static str;

    /// What the part has seen and what it wants done, with no I/O: the events
    /// its services have brought in (an agent that went idle), the work that is
    /// due (a sync with its tracker), and when it is next due on its own. The
    /// host calls it after every batch it applies, at the time it last asked
    /// for, and when the part's [`Wake`] is called. `now_ms` is the daemon's
    /// clock, so a part keeps its own schedule without reading one.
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
    /// work that reads it away from the daemon's loop, since a read asks the
    /// terminal's runner.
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

    /// The web addresses this part gives for the projects and areas it holds,
    /// made from their names in the configuration: a tracker part gives where
    /// their issues are, a code-host part where their code is. It asks nothing
    /// of any service. The host puts them in the world after each batch.
    fn addresses(
        &self,
        world: &World,
    ) -> std::collections::BTreeMap<ids::ProjectId, model::Addresses> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// The address git clones each project's repository from, for the
    /// projects this part's services hold: a code-host part gives them. It asks
    /// nothing of any service. The host puts them in the world after each
    /// batch ([`World::clone_addresses`]).
    fn clone_addresses(&self, world: &World) -> std::collections::BTreeMap<ids::ProjectId, String> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// The program that reads each live agent's session on the agent's
    /// machine, for each agent whose runtime has a reader: it prints one line,
    /// a [`model::Reading`] as JSON, or nothing. A harness part gives them; it
    /// asks nothing of any service. The host puts them in the world after each
    /// batch ([`World::usage_programs`]), for the part that runs programs on
    /// agents' machines.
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

    /// The latest reading of each live agent's session this part has taken
    /// in, from the programs in [`World::usage_programs`]. The host puts them
    /// in the world after each batch ([`World::readings`]). A live agent's is
    /// not logged; the last one of an agent that ends is, as
    /// [`Event::AgentUsed`], built by the host ([`used::at_end`]).
    fn readings(&self) -> std::collections::BTreeMap<ids::AgentId, model::Reading> {
        std::collections::BTreeMap::new()
    }

    /// The latest reading of the free space on the disk that holds each
    /// machine's work folders ([`World::disk_machines`]), as this part has
    /// taken them in. The host puts them in the world after each batch
    /// ([`World::disk_free`]); none is logged.
    fn disk_free(&self) -> std::collections::BTreeMap<ids::MachineId, model::DiskReading> {
        std::collections::BTreeMap::new()
    }

    /// The program that reads each account's usage windows on its machine
    /// ([`usage::RawReading`] lines), for each account with a live agent whose
    /// runtime has a reader. A harness part gives them; it asks nothing of any
    /// service. The host puts them in the world after each batch
    /// ([`World::account_programs`]), for the part that runs programs on
    /// agents' machines.
    fn account_programs(
        &self,
        world: &World,
    ) -> std::collections::BTreeMap<model::Account, launch::Program> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// The program that checks each declared account's sign-in on its machine
    /// ([`World::account_folders`]), for each account whose runtime has a
    /// check: it prints one [`launch::SignIn`] as JSON. A harness part gives
    /// them; it asks nothing of any service. The host puts them in the world
    /// after each batch ([`World::sign_in_programs`]), for the part that runs
    /// programs on machines.
    fn sign_in_programs(
        &self,
        world: &World,
    ) -> std::collections::BTreeMap<model::Account, launch::Program> {
        let _ = world;
        std::collections::BTreeMap::new()
    }

    /// When the runtime last gave each account's usage window, as this part's
    /// reads of [`World::account_programs`] found it, by account and the
    /// window's length in minutes. The host puts them in the world after each
    /// batch ([`World::usage_confirmed`]); none is logged.
    fn usage_confirmed(&self) -> std::collections::BTreeMap<(model::Account, u32), u64> {
        std::collections::BTreeMap::new()
    }

    /// The daemon's time zone at `now_ms`, in seconds east of UTC, for a part
    /// that knows it; the host shows times in it ([`World::clock`]).
    fn utc_offset_s(&self, now_ms: u64) -> Option<i32> {
        let _ = now_ms;
        None
    }

    /// Whether this part delivers notices ([`crate::notice`]), carrying out
    /// [`Effect::Notify`]. The host works notices out only when one does, and
    /// never makes one of such a part's own problem.
    fn delivers_notices(&self) -> bool {
        false
    }

    /// What the part keeps of its services' last answers that a daemon taking
    /// its work over, or starting again, should start from: a tracker's issue
    /// texts with their ETags, so its first requests are conditional. Each
    /// call gives those kept or dropped since the last; a daemon that shares
    /// its store keeps them in the store's facts ([`crate::Batch::facts`]) and
    /// gives them back at start ([`crate::Host::seed`]). None for a part that
    /// keeps nothing.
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
