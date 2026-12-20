//! The objects the world keeps between runs, each under a key of its own, and
//! what a batch changed among them (`Snapshot`). A daemon starts from them
//! (`World::from_loaded`) instead of replaying every event.

use std::collections::{BTreeMap, BTreeSet};

use crate::activity::Track;
use crate::files::ProjectFileState;
use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId, RuleId,
};
use crate::model::{
    Agent, Area, Channel, Decision, Folder, Group, Investigation, Issue, Note, Plan, Project,
    Review, Role, Rule,
};
use crate::settings::{Entry, Scope};
use crate::write::WriteRecord;

/// What an object is kept under: one kind per kept map of the world, and one
/// for each single value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectKey {
    /// The notices one stream's claimant keeps (`World::notices`).
    Notices(crate::Stream),
    Tidy(crate::Stream),
    SummaryHistory(IssueId),
    SummaryInput(IssueId),
    SummaryBody(IssueId),
    SummaryBudget,
    /// The log's id (`World::log`).
    Log,
    /// Whether a person held the daemon (`World::held`).
    Held,
    /// When the hold began (`World::held_since`).
    HeldSince,
    /// How many events have been applied (`World::applied`).
    Applied,
    /// The agents started of each role and the last decision's number
    /// (`World::counters`).
    Counters,
    /// The models an older log's plain `model` was bound to
    /// (`World::plain_models`).
    PlainModels,
    /// The time of the last event applied with a time
    /// (`Activity::as_of_ms`).
    AsOf,
    /// A project.
    Project(ProjectId),
    /// A project that left the configuration and has gone (`World::gone`).
    Gone(ProjectId),
    /// An area.
    Area(ProjectId),
    /// What a project's own file said (`World::project_files`).
    ProjectFile(ProjectId),
    Merge(crate::history::Key),
    RepositoryFeed(ProjectId),
    /// The open milestones a project's or area's tracker last listed.
    Milestones(ProjectId),
    /// A project's channel.
    Channel(ProjectId),
    /// When a person paused a project's automatic work (`World::project_pauses`).
    ProjectPause(ProjectId),
    /// How a person ran a milestone (`World::milestone_runs`).
    MilestoneRun(ProjectId, MilestoneId),
    /// A session stage's warm session, by project and stage (`World::warm`).
    Warm(ProjectId, String),
    /// The current warm sessions an issue's agents could not fork
    /// (`World::fork_failures`).
    ForkFailures(IssueId),
    /// An issue without its plan and review rounds, with when it last changed.
    Issue(IssueId),
    /// An issue's plan.
    Plan(IssueId),
    /// An issue's review round, by its place in the issue's rounds, from 0.
    Round(IssueId, usize),
    /// An issue a person stopped an agent of (`World::stopped_issues`).
    StoppedIssue(IssueId),
    /// A machine's limits (`World::slots`).
    MachineSlots(MachineId),
    SlotRequest(crate::capacity::Slot),
    SlotGrant(crate::capacity::Slot),
    /// A stored issue-level reservation.
    SlotHolder(IssueId),
    /// An account's failed turns and recovery attempt.
    Health(crate::model::Account),
    /// Launch attempts for a work item and role.
    Launches(crate::admission::Key),
    /// A quota shared across the runtime account's machines.
    Quota(crate::quota::Key),
    /// An account the machine file declares, by name
    /// (`World::account_folders`).
    Account(String),
    /// What a machine's file lists, by the machine ([`crate::listing`]).
    Listing(MachineId),
    /// A corpus variant the machine file declares, by name
    /// (`World::variants`).
    Variant(String),
    PersonalSchedules(ProjectId),
    ScheduleQueue(ProjectId),
    ScheduleRun(ProjectId, u64),
    /// A schedule's comment on one issue or pull request
    /// (`World::schedule_reports`).
    ScheduleReport(ProjectId, String, String),
    /// A group.
    Group(GroupId),
    /// A group's investigation.
    Investigation(GroupId),
    /// An agent.
    Agent(AgentId),
    /// When an agent's state word changed (`World::activity`).
    Activity(AgentId),
    /// An agent a person stopped (`World::person_stops`).
    PersonStop(AgentId),
    /// A work folder.
    Folder(FolderId),
    /// A decision.
    Decision(DecisionId),
    /// A rule.
    Rule(RuleId),
    /// An experiment.
    Experiment(crate::ids::ExperimentId),
    /// A setting, by level, role and key.
    Setting(crate::settings::Key),
    /// The revision of a local setting, even after removal.
    SettingRevision(crate::settings::Key),
    /// The latest reservation of a repository object.
    MirrorRevision(crate::version::MirrorKey),
    /// An outside client's write, by its id.
    Write(String),
    /// A note on an issue, by its id.
    Note(String),
    /// An issue's workflow (`World::workflows`).
    Workflow(IssueId),
    /// An issue's step, by its number (`World::steps`).
    Step(IssueId, u32),
    /// A client's record, by project, kind and key (`World::records`).
    Record(ProjectId, String, String),
    /// The highest record version a project has given (`World::record_tops`).
    RecordTop(ProjectId),
    /// A client's text, by project and key (`World::texts`).
    Text(ProjectId, String),
    /// A project's client lease, by its project, kind and key
    /// (`World::client_leases`).
    Lease(crate::ids::ProjectId, String, String),
    /// A project whose eval cases a person asked for (`World::case_projects`).
    CaseProject(ProjectId),
    /// An eval case without its diff and text, by project and key
    /// (`World::cases`).
    Case(ProjectId, String),
    /// An eval case's diff and text, which the store alone keeps: the host
    /// puts it ([`crate::Effect::KeepCaseBody`]), and the world holds none.
    CaseBody(ProjectId, String),
    /// A group's last analysis (`World::analyses`).
    Analysis(GroupId),
    /// An offering (`World::offerings`).
    Offering(crate::ids::OfferingId),
    /// A score group below its interval (`World::falls`).
    Fall(String),
    /// The latest trend read (`World::trends`).
    Trends,
}

/// An object's value, of the kind its key names.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Object {
    /// [`ObjectKey::Notices`].
    Notices(crate::notice::Owned),
    Tidy(crate::tidy::Ledger),
    SummaryHistory(crate::summary::History),
    SummaryInput(crate::summary::Input),
    SummaryBody(crate::summary::Body),
    SummaryBudget(crate::summary::Budget),
    /// [`ObjectKey::Log`].
    Log(Option<String>),
    /// [`ObjectKey::Held`].
    Held(bool),
    /// [`ObjectKey::HeldSince`].
    HeldSince(Option<u64>),
    /// [`ObjectKey::Applied`].
    Applied(u64),
    /// [`ObjectKey::Counters`].
    Counters(crate::world::Counters),
    /// [`ObjectKey::PlainModels`].
    PlainModels(BTreeMap<(Scope, Option<Role>), String>),
    /// [`ObjectKey::AsOf`].
    AsOf(Option<u64>),
    /// [`ObjectKey::Project`].
    Project(Project),
    /// [`ObjectKey::Gone`].
    Gone(Project),
    /// [`ObjectKey::Area`].
    Area(Area),
    /// [`ObjectKey::ProjectFile`].
    ProjectFile(ProjectFileState),
    Merge(crate::history::Record),
    RepositoryFeed(crate::repository_change::Feed),
    /// [`ObjectKey::Milestones`].
    Milestones(crate::schedule::Catalog),
    /// [`ObjectKey::Channel`].
    Channel(Channel),
    /// [`ObjectKey::ProjectPause`], in milliseconds since 1970.
    ProjectPause(u64),
    /// [`ObjectKey::MilestoneRun`].
    MilestoneRun(crate::milestone_run::MilestoneRun),
    /// [`ObjectKey::Warm`].
    Warm(Box<crate::warm::Warm>),
    /// [`ObjectKey::ForkFailures`].
    ForkFailures(Vec<crate::warm::ForkFailure>),
    /// [`ObjectKey::Issue`]: the issue with no plan and no rounds, and when it
    /// last changed (`Updated::at`).
    Issue {
        /// The issue, its plan and rounds left out.
        issue: Issue,
        /// When it last changed, in milliseconds since 1970.
        updated: Option<u64>,
        /// The record revision.
        revision: u64,
    },
    /// [`ObjectKey::Plan`].
    Plan(Plan),
    /// [`ObjectKey::Round`].
    Round(Review),
    /// [`ObjectKey::StoppedIssue`]: the first agent stopped on it.
    StoppedIssue(AgentId),
    /// [`ObjectKey::MachineSlots`]: admission settings.
    MachineSlots(crate::machine::Limits),
    SlotRequest(u64),
    SlotGrant(u64),
    /// [`ObjectKey::SlotHolder`]: the machine.
    SlotHolder(MachineId),
    /// [`ObjectKey::Health`].
    Health(crate::outage::Health),
    /// [`ObjectKey::Launches`].
    Launches(Vec<crate::admission::Attempt>),
    /// [`ObjectKey::Quota`].
    Quota(crate::quota::Quota),
    /// [`ObjectKey::Account`].
    Account(crate::model::AccountFolder),
    /// What a machine's file lists.
    Listing(Box<crate::listing::Listing>),
    /// [`ObjectKey::Variant`].
    Variant(crate::variants::Variant),
    PersonalSchedules(crate::schedule::Definitions),
    ScheduleQueue(crate::schedule::Queue),
    ScheduleRun(Box<crate::schedule_run::Execution>),
    ScheduleReport(Box<crate::schedule_report::Delivery>),
    /// [`ObjectKey::Group`].
    Group(Group),
    /// [`ObjectKey::Investigation`].
    Investigation(Investigation),
    /// [`ObjectKey::Agent`].
    Agent(Agent),
    /// [`ObjectKey::Activity`].
    Activity(Track),
    /// [`ObjectKey::PersonStop`]: when, when the event had a time.
    PersonStop(Option<u64>),
    /// [`ObjectKey::Folder`].
    Folder(Folder),
    /// [`ObjectKey::Decision`].
    Decision(Decision),
    /// [`ObjectKey::Rule`].
    Rule(Rule),
    /// [`ObjectKey::Experiment`].
    Experiment(Box<crate::experiment::Experiment>),
    /// [`ObjectKey::Setting`].
    Setting(Entry),
    /// [`ObjectKey::SettingRevision`].
    SettingRevision(u64),
    /// [`ObjectKey::MirrorRevision`].
    MirrorRevision(u64),
    /// [`ObjectKey::Write`].
    Write(WriteRecord),
    /// [`ObjectKey::Note`].
    Note(Note),
    /// [`ObjectKey::Workflow`].
    Workflow(crate::model::IssueWorkflow),
    /// [`ObjectKey::Step`].
    Step(crate::model::IssueStep),
    /// [`ObjectKey::Record`]: its body is in the store and in a batch that
    /// set it, never in the world.
    Record(crate::records::Record),
    /// [`ObjectKey::RecordTop`].
    RecordTop(u64),
    /// [`ObjectKey::Text`]: its text is in the store and in a batch that kept
    /// it, never in the world.
    Text(crate::records::Text),
    /// [`ObjectKey::Lease`].
    Lease(crate::model::ClientLease),
    /// [`ObjectKey::CaseProject`].
    CaseProject(crate::cases::CaseProject),
    /// [`ObjectKey::Case`].
    Case(crate::cases::Case),
    /// [`ObjectKey::CaseBody`].
    CaseBody(crate::cases::CaseBody),
    /// [`ObjectKey::Analysis`].
    Analysis(crate::offering::Analysis),
    /// [`ObjectKey::Offering`].
    Offering(Box<crate::offering::Offering>),
    /// [`ObjectKey::Fall`].
    Fall(crate::offering::Fall),
    /// [`ObjectKey::Trends`]; none before the first read.
    Trends(Option<Box<crate::trend::TrendsRead>>),
}

/// What a batch changed: each object it changed or added, with its new value,
/// and each it removed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// The objects changed or added.
    pub put: BTreeMap<ObjectKey, Object>,
    /// The objects removed.
    pub removed: BTreeSet<ObjectKey>,
}

impl Changes {
    /// Whether it changed nothing.
    pub fn is_empty(&self) -> bool {
        self.put.is_empty() && self.removed.is_empty()
    }

    /// Every key it names, changed or removed.
    pub fn keys(&self) -> BTreeSet<ObjectKey> {
        self.put.keys().chain(&self.removed).cloned().collect()
    }

    /// What changed from `old` to `new`, found by comparing every object: what
    /// a `Snapshot` finds without the walk over unchanged ones.
    pub fn between(old: &Loaded, new: &Loaded) -> Self {
        let mut changes = Self::default();
        for (key, value) in &new.objects {
            if old.objects.get(key) != Some(value) {
                changes.put.insert(key.clone(), value.clone());
            }
        }
        for key in old.objects.keys() {
            if !new.objects.contains_key(key) {
                changes.removed.insert(key.clone());
            }
        }
        changes
    }
}

/// Everything the world keeps between runs, as a store gives it back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    /// Every object, by its key.
    pub objects: BTreeMap<ObjectKey, Object>,
    /// The done issues whose plan and rounds the store kept back: `objects`
    /// holds the issue without them. Empty from a store that gives
    /// everything.
    pub held_out: BTreeMap<IssueId, HeldOut>,
    /// Where a reader of the events committed after the load starts, for a
    /// daemon that shares its store: each stream's last number as loaded, and
    /// the transaction from which it reads. Empty from a store one daemon keeps alone.
    pub after: AfterLoad,
}

/// Where a reader of the events after a load starts ([`Loaded::after`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AfterLoad {
    /// Each stream's last number, as loaded.
    pub seqs: BTreeMap<crate::Stream, u64>,
    /// The first transaction whose events the load may not hold.
    pub xid: u64,
    /// When the last event kept was applied, in the order a reader takes them.
    pub last_ms: Option<u64>,
    /// The parts' kept answers (`crate::Part::kept`), to seed them with.
    pub facts: Vec<crate::Fact>,
}

/// What a store keeps of a done issue that it did not load: whether it has a
/// plan, and how many review rounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HeldOut {
    /// Whether the store holds a plan for it.
    pub plan: bool,
    /// How many review rounds the store holds for it.
    pub rounds: usize,
}

impl Loaded {
    /// The same, with the plan and rounds of each done issue kept back, as a
    /// store that loads open work only gives it.
    pub fn without_done_plans(mut self) -> Self {
        let done: Vec<IssueId> = self
            .objects
            .iter()
            .filter_map(|(k, o)| match (k, o) {
                (ObjectKey::Issue(id), Object::Issue { issue, .. })
                    if issue.stage == crate::model::Stage::Done =>
                {
                    Some(id.clone())
                }
                _ => None,
            })
            .collect();
        for id in done {
            let plan = self.objects.remove(&ObjectKey::Plan(id.clone())).is_some();
            let mut rounds = 0;
            while self
                .objects
                .remove(&ObjectKey::Round(id.clone(), rounds))
                .is_some()
            {
                rounds += 1;
            }
            if plan || rounds > 0 {
                self.held_out.insert(id, HeldOut { plan, rounds });
            }
        }
        let done: BTreeSet<IssueId> = self
            .objects
            .iter()
            .filter_map(|(k, o)| match (k, o) {
                (ObjectKey::Issue(id), Object::Issue { issue, .. })
                    if issue.stage == crate::model::Stage::Done =>
                {
                    Some(id.clone())
                }
                _ => None,
            })
            .collect();
        self.objects.retain(|k, o| match (k, o) {
            (ObjectKey::Note(_), Object::Note(n)) => !done.contains(&n.issue),
            (ObjectKey::Agent(_), Object::Agent(a)) => {
                a.state != crate::model::AgentState::Ended
                    || a.issue.as_ref().is_none_or(|i| !done.contains(i))
            }
            (ObjectKey::Decision(_), Object::Decision(d)) => {
                !done.contains(&d.issue)
                    || matches!(d.kind, crate::model::DecisionKind::Experiment { .. })
            }
            _ => true,
        });
        self
    }
}

impl Loaded {
    /// Applies a batch's changes, as a store does when it commits them.
    pub fn apply(&mut self, changes: &Changes) {
        for key in &changes.removed {
            self.objects.remove(key);
        }
        for (key, value) in &changes.put {
            let kept = match (value, self.objects.get(key)) {
                (Object::Record(r), Some(Object::Record(k))) if r.body.is_none() => {
                    Object::Record(crate::records::Record {
                        body: k.body.clone(),
                        ..r.clone()
                    })
                }
                (Object::Text(t), Some(Object::Text(k))) if t.text.is_none() => {
                    Object::Text(crate::records::Text {
                        text: k.text.clone(),
                        ..t.clone()
                    })
                }
                (Object::CaseBody(b), Some(Object::CaseBody(k))) => {
                    Object::CaseBody(crate::cases::CaseBody {
                        diff: b.diff.clone().or_else(|| k.diff.clone()),
                        text: b.text.clone().or_else(|| k.text.clone()),
                    })
                }
                _ => value.clone(),
            };
            self.objects.insert(key.clone(), kept);
        }
    }
}

/// An issue without its plan and review rounds: what [`ObjectKey::Issue`]
/// keeps.
pub fn bare(issue: &Issue) -> Issue {
    Issue {
        plan: None,
        reviews: Vec::new(),
        ..issue.clone()
    }
}

/// Puts an issue's objects in `out`: the issue, its plan when it has one, and
/// each of its rounds.
pub fn issue_objects(
    id: &IssueId,
    issue: &Issue,
    updated: Option<u64>,
    revision: u64,
    out: &mut BTreeMap<ObjectKey, Object>,
) {
    out.insert(
        ObjectKey::Issue(id.clone()),
        Object::Issue {
            issue: bare(issue),
            updated,
            revision,
        },
    );
    if let Some(plan) = &issue.plan {
        out.insert(ObjectKey::Plan(id.clone()), Object::Plan(plan.clone()));
    }
    for (n, round) in issue.reviews.iter().enumerate() {
        out.insert(
            ObjectKey::Round(id.clone(), n),
            Object::Round(round.clone()),
        );
    }
}

/// Puts each entry of `map` in `out`, under the key and as the object `wrap`
/// makes of it.
pub fn each<K, V>(
    map: &BTreeMap<K, V>,
    out: &mut BTreeMap<ObjectKey, Object>,
    wrap: impl Fn(&K, &V) -> (ObjectKey, Object),
) {
    for (k, v) in map {
        let (key, object) = wrap(k, v);
        out.insert(key, object);
    }
}

/// Reports a single value under `key` when it differs from its copy, and
/// brings the copy up to date.
pub fn single<V: Clone + PartialEq>(
    c: &mut Changes,
    key: ObjectKey,
    old: &mut V,
    now: &V,
    wrap: impl Fn(V) -> Object,
) {
    if old != now {
        *old = now.clone();
        c.put.insert(key, wrap(now.clone()));
    }
}

/// Reports each entry of `now` that differs from its copy in `old`, and each
/// entry of `old` that `now` no longer has, and brings `old` up to date.
pub fn walk<K: Ord + Clone, V: Clone + PartialEq>(
    c: &mut Changes,
    old: &mut BTreeMap<K, V>,
    now: &BTreeMap<K, V>,
    key: impl Fn(&K) -> ObjectKey,
    wrap: impl Fn(&V) -> Object,
) {
    for (k, v) in now {
        if old.get(k) != Some(v) {
            c.put.insert(key(k), wrap(v));
            old.insert(k.clone(), v.clone());
        }
    }
    if old.len() > now.len() {
        let gone: Vec<K> = old
            .keys()
            .filter(|k| !now.contains_key(*k))
            .cloned()
            .collect();
        for k in gone {
            old.remove(&k);
            c.removed.insert(key(&k));
        }
    }
}
