//! The objects the world keeps between runs, each under a key of its own, and
//! what a batch changed among them ([`Snapshot`]). A daemon starts from them
//! ([`World::from_loaded`]) instead of replaying every event.

use std::collections::{BTreeMap, BTreeSet};

use crate::activity::{Activity, Track};
use crate::files::ProjectFileState;
use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId, RuleId,
};
use crate::model::{
    Agent, Area, Channel, Decision, Folder, Group, Investigation, Issue, Note, Plan, Project,
    Review, Role, Rule,
};
use crate::settings::{Entry, Scope};
use crate::world::{Updated, World};
use crate::write::WriteRecord;

/// What an object is kept under: one kind per kept map of the world, and one
/// for each single value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectKey {
    /// The notices one stream's claimant keeps ([`World::notices`]).
    Notices(crate::Stream),
    Tidy(crate::Stream),
    SummaryHistory(IssueId),
    SummaryInput(IssueId),
    SummaryBody(IssueId),
    SummaryBudget,
    /// The log's id ([`World::log`]).
    Log,
    /// Whether a person held the daemon ([`World::held`]).
    Held,
    /// When the hold began ([`World::held_since`]).
    HeldSince,
    /// How many events have been applied ([`World::applied`]).
    Applied,
    /// The agents started of each role and the last decision's number
    /// ([`World::counters`]).
    Counters,
    /// The models an older log's plain `model` was bound to
    /// ([`World::plain_models`]).
    PlainModels,
    /// The time of the last event applied with a time
    /// ([`Activity::as_of_ms`]).
    AsOf,
    /// A project.
    Project(ProjectId),
    /// A project that left the configuration and has gone ([`World::gone`]).
    Gone(ProjectId),
    /// An area.
    Area(ProjectId),
    /// What a project's own file said ([`World::project_files`]).
    ProjectFile(ProjectId),
    Merge(crate::history::Key),
    RepositoryFeed(ProjectId),
    /// The open milestones a project's or area's tracker last listed.
    Milestones(ProjectId),
    /// A project's channel.
    Channel(ProjectId),
    /// How a person ran a milestone ([`World::milestone_runs`]).
    MilestoneRun(ProjectId, MilestoneId),
    /// A session stage's warm session, by project and stage ([`World::warm`]).
    Warm(ProjectId, String),
    /// The current warm sessions an issue's agents could not fork
    /// ([`World::fork_failures`]).
    ForkFailures(IssueId),
    /// An issue without its plan and review rounds, with when it last changed.
    Issue(IssueId),
    /// An issue's plan.
    Plan(IssueId),
    /// An issue's review round, by its place in the issue's rounds, from 0.
    Round(IssueId, usize),
    /// An issue a person stopped an agent of ([`World::stopped_issues`]).
    StoppedIssue(IssueId),
    /// A machine's limits ([`World::slots`]).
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
    /// ([`World::account_folders`]).
    Account(String),
    /// What a machine's file lists, by the machine ([`crate::listing`]).
    Listing(MachineId),
    /// A corpus variant the machine file declares, by name
    /// ([`World::variants`]).
    Variant(String),
    PersonalSchedules(ProjectId),
    ScheduleQueue(ProjectId),
    ScheduleRun(ProjectId, u64),
    /// A schedule's comment on one issue or pull request
    /// ([`World::schedule_reports`]).
    ScheduleReport(ProjectId, String, String),
    /// A group.
    Group(GroupId),
    /// A group's investigation.
    Investigation(GroupId),
    /// An agent.
    Agent(AgentId),
    /// When an agent's state word changed ([`World::activity`]).
    Activity(AgentId),
    /// An agent a person stopped ([`World::person_stops`]).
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
    /// An issue's workflow ([`World::workflows`]).
    Workflow(IssueId),
    /// An issue's step, by its number ([`World::steps`]).
    Step(IssueId, u32),
    /// A client's record, by project, kind and key ([`World::records`]).
    Record(ProjectId, String, String),
    /// The highest record version a project has given ([`World::record_tops`]).
    RecordTop(ProjectId),
    /// A client's text, by project and key ([`World::texts`]).
    Text(ProjectId, String),
    /// A project's client lease, by its project, kind and key
    /// ([`World::client_leases`]).
    Lease(crate::ids::ProjectId, String, String),
    /// A project whose eval cases a person asked for ([`World::case_projects`]).
    CaseProject(ProjectId),
    /// An eval case without its diff and text, by project and key
    /// ([`World::cases`]).
    Case(ProjectId, String),
    /// An eval case's diff and text, which the store alone keeps: the host
    /// puts it ([`crate::Effect::KeepCaseBody`]), and the world holds none.
    CaseBody(ProjectId, String),
    /// A group's last analysis ([`World::analyses`]).
    Analysis(GroupId),
    /// An offering ([`World::offerings`]).
    Offering(crate::ids::OfferingId),
    /// A score group below its interval ([`World::falls`]).
    Fall(String),
    /// The latest trend read ([`World::trends`]).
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
    /// [`ObjectKey::MilestoneRun`].
    MilestoneRun(crate::milestone_run::MilestoneRun),
    /// [`ObjectKey::Warm`].
    Warm(Box<crate::warm::Warm>),
    /// [`ObjectKey::ForkFailures`].
    ForkFailures(Vec<crate::warm::ForkFailure>),
    /// [`ObjectKey::Issue`]: the issue with no plan and no rounds, and when it
    /// last changed ([`Updated::at`]).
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
    /// a [`Snapshot`] finds without the walk over unchanged ones.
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
    /// The parts' kept answers ([`crate::Part::kept`]), to seed them with.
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

impl World {
    /// Puts back the plan and rounds of a done issue held out of the load, from
    /// what the store's `issue` read gave, so a copy of the world can show the
    /// whole issue (`temet-work issue`). The issue stays held out.
    pub fn with_held_out(&mut self, id: &IssueId, read: Loaded) {
        let local = self.counters.local.clone();
        let Some(issue) = self.issues.get_mut(id) else {
            return;
        };
        let mut rounds = BTreeMap::new();
        for (k, o) in read.objects {
            match (k, o) {
                (ObjectKey::Plan(i), Object::Plan(plan)) if &i == id => issue.plan = Some(plan),
                (ObjectKey::Round(i, n), Object::Round(r)) if &i == id => {
                    rounds.insert(n, r);
                }
                (ObjectKey::Note(k), Object::Note(n)) if &n.issue == id => {
                    self.notes.insert(k, n);
                }
                (ObjectKey::Decision(k), Object::Decision(d)) if &d.issue == id => {
                    self.decisions.entry(k).or_insert(d);
                }
                (ObjectKey::Agent(k), Object::Agent(mut a)) if a.issue.as_ref() == Some(id) => {
                    if let Some(machine) = &local {
                        crate::naming::Naming(machine).agent(&mut a);
                    }
                    self.agents.entry(k).or_insert(a);
                }
                _ => {}
            }
        }
        if !rounds.is_empty() {
            issue.reviews = rounds.into_values().collect();
        }
        self.updated.remember(issue);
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
fn bare(issue: &Issue) -> Issue {
    Issue {
        plan: None,
        reviews: Vec::new(),
        ..issue.clone()
    }
}

/// Puts an issue's objects in `out`: the issue, its plan when it has one, and
/// each of its rounds.
fn issue_objects(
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
fn each<K, V>(
    map: &BTreeMap<K, V>,
    out: &mut BTreeMap<ObjectKey, Object>,
    wrap: impl Fn(&K, &V) -> (ObjectKey, Object),
) {
    for (k, v) in map {
        let (key, object) = wrap(k, v);
        out.insert(key, object);
    }
}

impl World {
    /// Everything this world keeps between runs, as objects: what a store
    /// keeps, and what [`World::from_loaded`] starts a world from.
    pub fn objects(&self) -> Loaded {
        let World {
            workflow_graphs: _,
            terminals: _,
            checking: _,
            readiness_waits: _,
            summaries: _,
            plans: _,
            log: _,
            projects: _,
            tracker_asks: _,
            reads_wanted: _,
            merge_commands: _,
            areas: _,
            issues: _,
            groups: _,
            agents: _,
            folders: _,
            decisions: _,
            rules: _,
            experiments: _,
            investigations: _,
            settings: _,
            setting_revisions: _,
            mirror_revisions: _,
            mirror_marks: _,
            plain_models: _,
            project_files: _,
            history: _,
            repository_feeds: _,
            ignored_keys: _,
            milestones: _,
            updated: _,
            held: _,
            held_since: _,
            milestone_runs: _,
            warm: _,
            fork_failures: _,
            fork_runtimes: _,
            personal_schedules: _,
            schedule_runs: _,
            schedule_reports: _,
            schedule_queues: _,
            schedule_plans: _,
            schedule_zones: _,
            order_bodies: _,
            order_lists: _,
            person_stops: _,
            stopped_issues: _,
            tidy: _,
            notices: _,
            slots: _,
            legacy_slot_holders: _,
            requests: _,
            grants: _,
            active_slots: _,
            health: _,
            launches: _,
            quotas: _,
            account_folders: _,
            listings: _,
            here: _,
            variants: _,
            variant_folders: _,
            channels: _,
            writes: _,
            pending_creations: _,
            notes: _,
            workflows: _,
            steps: _,
            records: _,
            record_tops: _,
            texts: _,
            leases: _,
            client_leases: _,
            lease_terms: _,
            gone: _,
            applied: _,
            activity: _,
            catalog: _,
            input_checks: _,
            addresses: _,
            clone_addresses: _,
            readers: _,
            worktrees: _,
            daemon_host: _,
            listed_agents: _,
            readings: _,
            usage_programs: _,
            disk_limits: _,
            reads_issue_branches: _,
            branch_holds: _,
            disk_free: _,
            tree_sizes: _,
            sign_in_programs: _,
            clock: _,
            claims: _,
            links_made: _,
            held_out: _,
            counters: _,
            case_projects: _,
            cases: _,
            handovers: _,
            analyses: _,
            offerings: _,
            falls: _,
            trends: _,
            instruction_rules: _,
            cost_runtimes: _,
            native_agents: _,
            takes_lessons: _,
            takes_replays: _,
            takes_stage_checks: _,
            offering_checks: _,
            gathered: _,
            unheld_paths: _,
        } = self;
        let mut o = BTreeMap::new();
        o.insert(
            ObjectKey::SummaryBudget,
            Object::SummaryBudget(self.summaries.budget.clone()),
        );
        each(&self.summaries.bodies, &mut o, |k, v| {
            (
                ObjectKey::SummaryBody(k.clone()),
                Object::SummaryBody(v.clone()),
            )
        });
        each(&self.summaries.inputs, &mut o, |k, v| {
            (
                ObjectKey::SummaryInput(k.clone()),
                Object::SummaryInput(v.clone()),
            )
        });
        each(&self.summaries.history, &mut o, |k, v| {
            (
                ObjectKey::SummaryHistory(k.clone()),
                Object::SummaryHistory(v.clone()),
            )
        });
        o.insert(ObjectKey::Log, Object::Log(self.log.clone()));
        o.insert(ObjectKey::Held, Object::Held(self.held));
        o.insert(ObjectKey::HeldSince, Object::HeldSince(self.held_since));
        o.insert(ObjectKey::Applied, Object::Applied(self.applied));
        o.insert(ObjectKey::Counters, Object::Counters(self.counters.clone()));
        o.insert(
            ObjectKey::PlainModels,
            Object::PlainModels(self.plain_models.clone()),
        );
        o.insert(ObjectKey::AsOf, Object::AsOf(self.activity.as_of_ms()));
        each(&self.projects, &mut o, |k, v| {
            (ObjectKey::Project(k.clone()), Object::Project(v.clone()))
        });
        each(&self.gone, &mut o, |k, v| {
            (ObjectKey::Gone(k.clone()), Object::Gone(v.clone()))
        });
        each(&self.areas, &mut o, |k, v| {
            (ObjectKey::Area(k.clone()), Object::Area(v.clone()))
        });
        each(&self.history, &mut o, |k, v| {
            (ObjectKey::Merge(k.clone()), Object::Merge(v.clone()))
        });
        each(&self.repository_feeds, &mut o, |k, v| {
            (
                ObjectKey::RepositoryFeed(k.clone()),
                Object::RepositoryFeed(v.clone()),
            )
        });
        each(&self.project_files, &mut o, |k, v| {
            (
                ObjectKey::ProjectFile(k.clone()),
                Object::ProjectFile(v.clone()),
            )
        });
        each(&self.milestones, &mut o, |k, v| {
            (
                ObjectKey::Milestones(k.clone()),
                Object::Milestones(v.clone()),
            )
        });
        each(&self.channels, &mut o, |k, v| {
            (ObjectKey::Channel(k.clone()), Object::Channel(*v))
        });
        each(&self.fork_failures, &mut o, |i, v| {
            (
                ObjectKey::ForkFailures(i.clone()),
                Object::ForkFailures(v.clone()),
            )
        });
        each(&self.warm, &mut o, |(p, stage), v| {
            (
                ObjectKey::Warm(p.clone(), stage.clone()),
                Object::Warm(Box::new(v.clone())),
            )
        });
        each(&self.milestone_runs, &mut o, |(p, m), v| {
            (
                ObjectKey::MilestoneRun(p.clone(), m.clone()),
                Object::MilestoneRun(v.clone()),
            )
        });
        for (id, issue) in &self.issues {
            issue_objects(
                id,
                issue,
                self.updated.at(id),
                self.updated.revision(id),
                &mut o,
            );
        }
        each(&self.stopped_issues, &mut o, |k, v| {
            (
                ObjectKey::StoppedIssue(k.clone()),
                Object::StoppedIssue(v.clone()),
            )
        });
        each(&self.notices, &mut o, |k, v| {
            (ObjectKey::Notices(k.clone()), Object::Notices(v.clone()))
        });
        each(&self.tidy, &mut o, |k, v| {
            (ObjectKey::Tidy(k.clone()), Object::Tidy(v.clone()))
        });
        each(&self.slots, &mut o, |k, v| {
            (
                ObjectKey::MachineSlots(k.clone()),
                Object::MachineSlots(v.clone()),
            )
        });
        each(&self.requests, &mut o, |k, v| {
            (ObjectKey::SlotRequest(k.clone()), Object::SlotRequest(*v))
        });
        each(&self.grants, &mut o, |k, v| {
            (ObjectKey::SlotGrant(k.clone()), Object::SlotGrant(*v))
        });
        each(&self.legacy_slot_holders, &mut o, |k, v| {
            (
                ObjectKey::SlotHolder(k.clone()),
                Object::SlotHolder(v.clone()),
            )
        });
        each(&self.launches, &mut o, |k, v| {
            (ObjectKey::Launches(k.clone()), Object::Launches(v.clone()))
        });
        each(&self.quotas, &mut o, |k, v| {
            (ObjectKey::Quota(k.clone()), Object::Quota(v.clone()))
        });
        each(&self.health, &mut o, |k, v| {
            (ObjectKey::Health(k.clone()), Object::Health(v.clone()))
        });
        each(&self.account_folders, &mut o, |k, v| {
            (ObjectKey::Account(k.clone()), Object::Account(v.clone()))
        });
        each(&self.listings, &mut o, |k, v| {
            (
                ObjectKey::Listing(k.clone()),
                Object::Listing(Box::new(v.clone())),
            )
        });
        each(&self.personal_schedules, &mut o, |p, v| {
            (
                ObjectKey::PersonalSchedules(p.clone()),
                Object::PersonalSchedules(v.clone()),
            )
        });
        each(&self.schedule_runs, &mut o, |(p, id), v| {
            (
                ObjectKey::ScheduleRun(p.clone(), *id),
                Object::ScheduleRun(Box::new(v.clone())),
            )
        });
        each(&self.schedule_reports, &mut o, |(p, name, to), v| {
            (
                ObjectKey::ScheduleReport(p.clone(), name.clone(), to.clone()),
                Object::ScheduleReport(Box::new(v.clone())),
            )
        });
        each(&self.schedule_queues, &mut o, |p, v| {
            (
                ObjectKey::ScheduleQueue(p.clone()),
                Object::ScheduleQueue(v.clone()),
            )
        });
        each(&self.variants, &mut o, |k, v| {
            (ObjectKey::Variant(k.clone()), Object::Variant(v.clone()))
        });
        each(&self.groups, &mut o, |k, v| {
            (ObjectKey::Group(k.clone()), Object::Group(v.clone()))
        });
        each(&self.investigations, &mut o, |k, v| {
            (
                ObjectKey::Investigation(k.clone()),
                Object::Investigation(v.clone()),
            )
        });
        each(&self.agents, &mut o, |k, v| {
            (ObjectKey::Agent(k.clone()), Object::Agent(v.clone()))
        });
        each(self.activity.tracks(), &mut o, |k, v| {
            (ObjectKey::Activity(k.clone()), Object::Activity(v.clone()))
        });
        each(&self.person_stops, &mut o, |k, v| {
            (ObjectKey::PersonStop(k.clone()), Object::PersonStop(*v))
        });
        each(&self.folders, &mut o, |k, v| {
            (ObjectKey::Folder(k.clone()), Object::Folder(v.clone()))
        });
        each(&self.decisions, &mut o, |k, v| {
            (ObjectKey::Decision(*k), Object::Decision(v.clone()))
        });
        each(&self.rules, &mut o, |k, v| {
            (ObjectKey::Rule(*k), Object::Rule(v.clone()))
        });
        each(&self.experiments, &mut o, |k, v| {
            (
                ObjectKey::Experiment(*k),
                Object::Experiment(Box::new(v.clone())),
            )
        });
        each(&self.settings, &mut o, |k, v| {
            (ObjectKey::Setting(k.clone()), Object::Setting(v.clone()))
        });
        each(&self.setting_revisions, &mut o, |k, v| {
            (
                ObjectKey::SettingRevision(k.clone()),
                Object::SettingRevision(*v),
            )
        });
        each(&self.mirror_revisions, &mut o, |k, v| {
            (
                ObjectKey::MirrorRevision(k.clone()),
                Object::MirrorRevision(*v),
            )
        });
        each(&self.writes, &mut o, |k, v| {
            (ObjectKey::Write(k.clone()), Object::Write(v.clone()))
        });
        each(&self.notes, &mut o, |k, v| {
            (ObjectKey::Note(k.clone()), Object::Note(v.clone()))
        });
        each(&self.workflows, &mut o, |k, v| {
            (ObjectKey::Workflow(k.clone()), Object::Workflow(v.clone()))
        });
        each(&self.steps, &mut o, |(i, n), v| {
            (ObjectKey::Step(i.clone(), *n), Object::Step(v.clone()))
        });
        each(&self.records, &mut o, |(p, k, key), v| {
            let mut record = v.clone();
            if k == crate::records::ORDER_KIND
                && let Some((version, body)) = self.order_bodies.get(&(p.clone(), key.clone()))
                && *version == record.version
            {
                record.body = Some(body.clone());
            }
            (
                ObjectKey::Record(p.clone(), k.clone(), key.clone()),
                Object::Record(record),
            )
        });
        each(&self.record_tops, &mut o, |p, v| {
            (ObjectKey::RecordTop(p.clone()), Object::RecordTop(*v))
        });
        each(&self.texts, &mut o, |(p, key), v| {
            (
                ObjectKey::Text(p.clone(), key.clone()),
                Object::Text(v.clone()),
            )
        });
        each(&self.client_leases, &mut o, |(p, kind, key), v| {
            (
                ObjectKey::Lease(p.clone(), kind.clone(), key.clone()),
                Object::Lease(v.clone()),
            )
        });
        each(&self.case_projects, &mut o, |p, v| {
            (
                ObjectKey::CaseProject(p.clone()),
                Object::CaseProject(v.clone()),
            )
        });
        each(&self.cases, &mut o, |(p, k), v| {
            (
                ObjectKey::Case(p.clone(), k.clone()),
                Object::Case(v.clone()),
            )
        });
        each(&self.analyses, &mut o, |k, v| {
            (ObjectKey::Analysis(k.clone()), Object::Analysis(v.clone()))
        });
        each(&self.offerings, &mut o, |k, v| {
            (
                ObjectKey::Offering(*k),
                Object::Offering(Box::new(v.clone())),
            )
        });
        each(&self.falls, &mut o, |k, v| {
            (ObjectKey::Fall(k.clone()), Object::Fall(v.clone()))
        });
        if let Some(t) = &self.trends {
            o.insert(ObjectKey::Trends, Object::Trends(Some(Box::new(t.clone()))));
        }
        Loaded {
            objects: o,
            held_out: BTreeMap::new(),
            after: AfterLoad::default(),
        }
    }

    /// A world started from what a store kept, holding `catalog`, the build's
    /// offer for the settings that name a service. What no event carries is
    /// left empty.
    pub fn from_loaded(loaded: Loaded, catalog: BTreeMap<String, crate::settings::Choice>) -> Self {
        let mut w = World {
            catalog,
            held_out: loaded.held_out,
            ..World::default()
        };
        let mut revisions = BTreeMap::new();
        let mut times = BTreeMap::new();
        let mut plans = BTreeMap::new();
        let mut rounds: BTreeMap<IssueId, BTreeMap<usize, Review>> = BTreeMap::new();
        let mut as_of = None;
        let mut tracks = BTreeMap::new();
        for (key, object) in loaded.objects {
            match (key, object) {
                (ObjectKey::Notices(k), Object::Notices(v)) => {
                    w.notices.insert(k, v);
                }
                (ObjectKey::Tidy(k), Object::Tidy(v)) => {
                    w.tidy.insert(k, v);
                }
                (ObjectKey::SummaryBudget, Object::SummaryBudget(v)) => w.summaries.budget = v,
                (ObjectKey::SummaryBody(k), Object::SummaryBody(v)) => {
                    w.summaries.bodies.insert(k, v);
                }
                (ObjectKey::SummaryInput(k), Object::SummaryInput(v)) => {
                    w.summaries.inputs.insert(k, v);
                }
                (ObjectKey::SummaryHistory(k), Object::SummaryHistory(v)) => {
                    w.summaries.history.insert(k, v);
                }
                (ObjectKey::Log, Object::Log(v)) => w.log = v,
                (ObjectKey::Held, Object::Held(v)) => w.held = v,
                (ObjectKey::HeldSince, Object::HeldSince(v)) => w.held_since = v,
                (ObjectKey::Applied, Object::Applied(v)) => w.applied = v,
                (ObjectKey::Counters, Object::Counters(v)) => w.counters = v,
                (ObjectKey::PlainModels, Object::PlainModels(v)) => w.plain_models = v,
                (ObjectKey::AsOf, Object::AsOf(v)) => as_of = v,
                (ObjectKey::Project(k), Object::Project(v)) => {
                    w.projects.insert(k, v);
                }
                (ObjectKey::Gone(k), Object::Gone(v)) => {
                    w.gone.insert(k, v);
                }
                (ObjectKey::Area(k), Object::Area(v)) => {
                    w.areas.insert(k, v);
                }
                (ObjectKey::Merge(k), Object::Merge(v)) => {
                    w.history.insert(k, v);
                }
                (ObjectKey::RepositoryFeed(k), Object::RepositoryFeed(v)) => {
                    w.repository_feeds.insert(k, v);
                }
                (ObjectKey::ProjectFile(k), Object::ProjectFile(v)) => {
                    w.project_files.insert(k, v);
                }
                (ObjectKey::Milestones(k), Object::Milestones(v)) => {
                    w.milestones.insert(k, v);
                }
                (ObjectKey::Channel(k), Object::Channel(v)) => {
                    w.channels.insert(k, v);
                }
                (ObjectKey::ForkFailures(i), Object::ForkFailures(v)) => {
                    w.fork_failures.insert(i, v);
                }
                (ObjectKey::Warm(p, stage), Object::Warm(v)) => {
                    w.warm.insert((p, stage), *v);
                }
                (ObjectKey::MilestoneRun(p, m), Object::MilestoneRun(v)) => {
                    w.milestone_runs.insert((p, m), v);
                }
                (
                    ObjectKey::Issue(k),
                    Object::Issue {
                        issue,
                        updated,
                        revision,
                    },
                ) => {
                    if revision != 0 {
                        revisions.insert(k.clone(), revision);
                    }
                    if let Some(at) = updated {
                        times.insert(k.clone(), at);
                    }
                    w.issues.insert(k, issue);
                }
                (ObjectKey::Plan(k), Object::Plan(v)) => {
                    plans.insert(k, v);
                }
                (ObjectKey::Round(k, n), Object::Round(v)) => {
                    rounds.entry(k).or_default().insert(n, v);
                }
                (ObjectKey::StoppedIssue(k), Object::StoppedIssue(v)) => {
                    w.stopped_issues.insert(k, v);
                }
                (ObjectKey::MachineSlots(k), Object::MachineSlots(v)) => {
                    if let Some(n) = v.disk_free_min {
                        w.disk_limits.insert(k.clone(), n);
                    }
                    w.slots.insert(k, v);
                }
                (ObjectKey::SlotRequest(k), Object::SlotRequest(v)) => {
                    w.requests.insert(k, v);
                }
                (ObjectKey::SlotGrant(k), Object::SlotGrant(v)) => {
                    w.grants.insert(k, v);
                }
                (ObjectKey::SlotHolder(k), Object::SlotHolder(v)) => {
                    w.legacy_slot_holders.insert(k, v);
                }
                (ObjectKey::Launches(k), Object::Launches(v)) => {
                    w.launches.insert(k, v);
                }
                (ObjectKey::Quota(k), Object::Quota(v)) => {
                    w.quotas.insert(k, v);
                }
                (ObjectKey::Health(k), Object::Health(v)) => {
                    w.health.insert(k, v);
                }
                (ObjectKey::Account(k), Object::Account(v)) => {
                    w.account_folders.insert(k, v);
                }
                (ObjectKey::Listing(k), Object::Listing(v)) => {
                    w.listings.insert(k, *v);
                }
                (ObjectKey::PersonalSchedules(p), Object::PersonalSchedules(v)) => {
                    w.personal_schedules.insert(p, v);
                }
                (ObjectKey::ScheduleRun(p, id), Object::ScheduleRun(v)) => {
                    w.schedule_runs.insert((p, id), *v);
                }
                (ObjectKey::ScheduleReport(p, name, to), Object::ScheduleReport(v)) => {
                    w.schedule_reports.insert((p, name, to), *v);
                }
                (ObjectKey::ScheduleQueue(p), Object::ScheduleQueue(v)) => {
                    w.schedule_queues.insert(p, v);
                }
                (ObjectKey::Variant(k), Object::Variant(v)) => {
                    w.variants.insert(k, v);
                }
                (ObjectKey::Group(k), Object::Group(v)) => {
                    w.groups.insert(k, v);
                }
                (ObjectKey::Investigation(k), Object::Investigation(v)) => {
                    w.investigations.insert(k, v);
                }
                (ObjectKey::Agent(k), Object::Agent(v)) => {
                    w.agents.insert(k, v);
                }
                (ObjectKey::Activity(k), Object::Activity(v)) => {
                    tracks.insert(k, v);
                }
                (ObjectKey::PersonStop(k), Object::PersonStop(v)) => {
                    w.person_stops.insert(k, v);
                }
                (ObjectKey::Folder(k), Object::Folder(v)) => {
                    w.folders.insert(k, v);
                }
                (ObjectKey::Decision(k), Object::Decision(v)) => {
                    w.decisions.insert(k, v);
                }
                (ObjectKey::Rule(k), Object::Rule(v)) => {
                    w.rules.insert(k, v);
                }
                (ObjectKey::Experiment(k), Object::Experiment(v)) => {
                    w.experiments.insert(k, *v);
                }
                (ObjectKey::Setting(k), Object::Setting(v)) => {
                    w.settings.insert(k, v);
                }
                (ObjectKey::SettingRevision(k), Object::SettingRevision(v)) => {
                    w.setting_revisions.insert(k, v);
                }
                (ObjectKey::MirrorRevision(k), Object::MirrorRevision(v)) => {
                    w.mirror_revisions.insert(k, v);
                }
                (ObjectKey::Write(k), Object::Write(v)) => {
                    if v.progress == crate::write::Progress::Pending && v.write.compound() {
                        w.pending_creations.insert(k.clone());
                    }
                    w.writes.insert(k, v);
                }
                (ObjectKey::Note(k), Object::Note(v)) => {
                    w.notes.insert(k, v);
                }
                (ObjectKey::Workflow(k), Object::Workflow(v)) => {
                    w.index_workflow_graph(&v);
                    w.workflows.insert(k, v);
                }
                (ObjectKey::Step(i, n), Object::Step(v)) => {
                    w.steps.insert((i, n), v);
                }
                (ObjectKey::Record(p, k, key), Object::Record(v)) => {
                    w.keep_order_list(&v);
                    w.records
                        .insert((p, k, key), crate::records::Record { body: None, ..v });
                }
                (ObjectKey::RecordTop(p), Object::RecordTop(v)) => {
                    w.record_tops.insert(p, v);
                }
                (ObjectKey::Text(p, key), Object::Text(v)) => {
                    w.texts
                        .insert((p, key), crate::records::Text { text: None, ..v });
                }
                (ObjectKey::Lease(p, kind, key), Object::Lease(v)) => {
                    w.client_leases.insert((p, kind, key), v);
                }
                (ObjectKey::CaseProject(p), Object::CaseProject(v)) => {
                    w.case_projects.insert(p, v);
                }
                (ObjectKey::Case(p, k), Object::Case(v)) => {
                    w.cases.insert((p, k), v);
                }
                (ObjectKey::Analysis(k), Object::Analysis(v)) => {
                    w.analyses.insert(k, v);
                }
                (ObjectKey::Offering(k), Object::Offering(v)) => {
                    w.offerings.insert(k, *v);
                }
                (ObjectKey::Fall(k), Object::Fall(v)) => {
                    w.falls.insert(k, v);
                }
                (ObjectKey::Trends, Object::Trends(v)) => {
                    w.trends = v.map(|t| *t);
                }
                _ => {}
            }
        }
        if let Some(machine) = w.counters.local.clone() {
            w.name_local(&machine);
        }
        for (id, plan) in plans {
            if let Some(issue) = w.issues.get_mut(&id) {
                issue.plan = Some(plan);
            }
        }
        for (id, kept) in rounds {
            if let Some(issue) = w.issues.get_mut(&id) {
                issue.reviews = kept.into_values().collect();
            }
        }
        w.updated = Updated::restore(times, revisions, &w.issues);
        w.activity = Activity::restore(as_of, tracks);
        w.index_leases();
        w.index_client_leases();
        for project in w.projects.keys().cloned().collect::<Vec<_>>() {
            w.index_merge_command(&project);
            w.recover_after_merge(&project);
            w.schedule_inputs(&project, 0);
        }
        w.rebuild_plans();
        w.settle_merge_checks(&mut Vec::new());
        w.index_summaries();
        w
    }
}

/// The objects as the end of the last batch left them, for [`Snapshot::diff`]
/// to compare the world against.
#[derive(Clone, Debug)]
pub struct Snapshot(World);

impl Snapshot {
    /// A copy of `world` as it is now, without a client's records and texts,
    /// which the host collects as it writes them ([`crate::Host::take_batch`]).
    pub fn of(world: &World) -> Self {
        let mut copy = world.clone();
        copy.records.clear();
        copy.record_tops.clear();
        copy.texts.clear();
        Self(copy)
    }

    /// The copy with `id`'s rows `read` from the store put back
    /// ([`World::with_held_out`]): the store holds them, so the next batch
    /// does not write them again.
    pub fn with_held_out(&mut self, id: &IssueId, read: Loaded) {
        self.0.with_held_out(id, read);
    }

    /// [`Snapshot::diff`] of only what changes without the view showing it: the count of
    /// events applied, the counters, the time of the last event, the client leases and the
    /// notices.
    pub fn diff_client_writes(&mut self, now: &World) -> Changes {
        let mut c = Changes::default();
        let old = &mut self.0;
        single(
            &mut c,
            ObjectKey::Applied,
            &mut old.applied,
            &now.applied,
            Object::Applied,
        );
        single(
            &mut c,
            ObjectKey::Counters,
            &mut old.counters,
            &now.counters,
            Object::Counters,
        );
        let (old_as_of, _) = old.activity.parts_mut();
        single(
            &mut c,
            ObjectKey::AsOf,
            old_as_of,
            &now.activity.as_of_ms(),
            Object::AsOf,
        );
        walk(
            &mut c,
            &mut old.client_leases,
            &now.client_leases,
            |(p, kind, key)| ObjectKey::Lease(p.clone(), kind.clone(), key.clone()),
            |v| Object::Lease(v.clone()),
        );
        walk(
            &mut c,
            &mut old.notices,
            &now.notices,
            |k| ObjectKey::Notices(k.clone()),
            |v| Object::Notices(v.clone()),
        );
        c
    }

    /// What changed in `now` since this copy was taken, or last brought up to
    /// date; the copy is brought up to date with it. It compares each object
    /// with its copy and clones only those that differ.
    pub fn diff(&mut self, now: &World) -> Changes {
        let mut c = Changes::default();
        let old = &mut self.0;
        single(
            &mut c,
            ObjectKey::SummaryBudget,
            &mut old.summaries.budget,
            &now.summaries.budget,
            Object::SummaryBudget,
        );
        walk(
            &mut c,
            &mut old.summaries.bodies,
            &now.summaries.bodies,
            |k| ObjectKey::SummaryBody(k.clone()),
            |v| Object::SummaryBody(v.clone()),
        );
        walk(
            &mut c,
            &mut old.summaries.inputs,
            &now.summaries.inputs,
            |k| ObjectKey::SummaryInput(k.clone()),
            |v| Object::SummaryInput(v.clone()),
        );
        walk(
            &mut c,
            &mut old.summaries.history,
            &now.summaries.history,
            |k| ObjectKey::SummaryHistory(k.clone()),
            |v| Object::SummaryHistory(v.clone()),
        );
        single(&mut c, ObjectKey::Log, &mut old.log, &now.log, Object::Log);
        single(
            &mut c,
            ObjectKey::Held,
            &mut old.held,
            &now.held,
            Object::Held,
        );
        single(
            &mut c,
            ObjectKey::HeldSince,
            &mut old.held_since,
            &now.held_since,
            Object::HeldSince,
        );
        single(
            &mut c,
            ObjectKey::Applied,
            &mut old.applied,
            &now.applied,
            Object::Applied,
        );
        single(
            &mut c,
            ObjectKey::Counters,
            &mut old.counters,
            &now.counters,
            Object::Counters,
        );
        single(
            &mut c,
            ObjectKey::PlainModels,
            &mut old.plain_models,
            &now.plain_models,
            Object::PlainModels,
        );
        let (old_as_of, old_tracks) = old.activity.parts_mut();
        single(
            &mut c,
            ObjectKey::AsOf,
            old_as_of,
            &now.activity.as_of_ms(),
            Object::AsOf,
        );
        walk(
            &mut c,
            old_tracks,
            now.activity.tracks(),
            |k| ObjectKey::Activity(k.clone()),
            |v| Object::Activity(v.clone()),
        );
        walk(
            &mut c,
            &mut old.projects,
            &now.projects,
            |k| ObjectKey::Project(k.clone()),
            |v| Object::Project(v.clone()),
        );
        walk(
            &mut c,
            &mut old.gone,
            &now.gone,
            |k| ObjectKey::Gone(k.clone()),
            |v| Object::Gone(v.clone()),
        );
        walk(
            &mut c,
            &mut old.areas,
            &now.areas,
            |k| ObjectKey::Area(k.clone()),
            |v| Object::Area(v.clone()),
        );
        walk(
            &mut c,
            &mut old.history,
            &now.history,
            |k| ObjectKey::Merge(k.clone()),
            |v| Object::Merge(v.clone()),
        );
        walk(
            &mut c,
            &mut old.repository_feeds,
            &now.repository_feeds,
            |k| ObjectKey::RepositoryFeed(k.clone()),
            |v| Object::RepositoryFeed(v.clone()),
        );
        walk(
            &mut c,
            &mut old.project_files,
            &now.project_files,
            |k| ObjectKey::ProjectFile(k.clone()),
            |v| Object::ProjectFile(v.clone()),
        );
        walk(
            &mut c,
            &mut old.milestones,
            &now.milestones,
            |k| ObjectKey::Milestones(k.clone()),
            |v| Object::Milestones(v.clone()),
        );
        walk(
            &mut c,
            &mut old.channels,
            &now.channels,
            |k| ObjectKey::Channel(k.clone()),
            |v| Object::Channel(*v),
        );
        walk(
            &mut c,
            &mut old.personal_schedules,
            &now.personal_schedules,
            |p| ObjectKey::PersonalSchedules(p.clone()),
            |v| Object::PersonalSchedules(v.clone()),
        );
        walk(
            &mut c,
            &mut old.schedule_runs,
            &now.schedule_runs,
            |(p, id)| ObjectKey::ScheduleRun(p.clone(), *id),
            |v| Object::ScheduleRun(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.schedule_reports,
            &now.schedule_reports,
            |(p, name, to)| ObjectKey::ScheduleReport(p.clone(), name.clone(), to.clone()),
            |v| Object::ScheduleReport(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.schedule_queues,
            &now.schedule_queues,
            |p| ObjectKey::ScheduleQueue(p.clone()),
            |v| Object::ScheduleQueue(v.clone()),
        );
        walk(
            &mut c,
            &mut old.fork_failures,
            &now.fork_failures,
            |i| ObjectKey::ForkFailures(i.clone()),
            |v| Object::ForkFailures(v.clone()),
        );
        walk(
            &mut c,
            &mut old.warm,
            &now.warm,
            |(p, stage)| ObjectKey::Warm(p.clone(), stage.clone()),
            |v| Object::Warm(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.milestone_runs,
            &now.milestone_runs,
            |(p, m)| ObjectKey::MilestoneRun(p.clone(), m.clone()),
            |v| Object::MilestoneRun(v.clone()),
        );
        issues(&mut c, old, now);
        held_out(&mut c, old, now);
        walk(
            &mut c,
            &mut old.stopped_issues,
            &now.stopped_issues,
            |k| ObjectKey::StoppedIssue(k.clone()),
            |v| Object::StoppedIssue(v.clone()),
        );
        walk(
            &mut c,
            &mut old.notices,
            &now.notices,
            |k| ObjectKey::Notices(k.clone()),
            |v| Object::Notices(v.clone()),
        );
        walk(
            &mut c,
            &mut old.tidy,
            &now.tidy,
            |k| ObjectKey::Tidy(k.clone()),
            |v| Object::Tidy(v.clone()),
        );
        walk(
            &mut c,
            &mut old.slots,
            &now.slots,
            |k| ObjectKey::MachineSlots(k.clone()),
            |v| Object::MachineSlots(v.clone()),
        );
        walk(
            &mut c,
            &mut old.requests,
            &now.requests,
            |k| ObjectKey::SlotRequest(k.clone()),
            |v| Object::SlotRequest(*v),
        );
        walk(
            &mut c,
            &mut old.grants,
            &now.grants,
            |k| ObjectKey::SlotGrant(k.clone()),
            |v| Object::SlotGrant(*v),
        );
        walk(
            &mut c,
            &mut old.legacy_slot_holders,
            &now.legacy_slot_holders,
            |k| ObjectKey::SlotHolder(k.clone()),
            |v| Object::SlotHolder(v.clone()),
        );
        walk(
            &mut c,
            &mut old.launches,
            &now.launches,
            |k| ObjectKey::Launches(k.clone()),
            |v| Object::Launches(v.clone()),
        );
        walk(
            &mut c,
            &mut old.quotas,
            &now.quotas,
            |k| ObjectKey::Quota(k.clone()),
            |v| Object::Quota(v.clone()),
        );
        walk(
            &mut c,
            &mut old.health,
            &now.health,
            |k| ObjectKey::Health(k.clone()),
            |v| Object::Health(v.clone()),
        );
        walk(
            &mut c,
            &mut old.account_folders,
            &now.account_folders,
            |k| ObjectKey::Account(k.clone()),
            |v| Object::Account(v.clone()),
        );
        walk(
            &mut c,
            &mut old.listings,
            &now.listings,
            |k| ObjectKey::Listing(k.clone()),
            |v| Object::Listing(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.variants,
            &now.variants,
            |k| ObjectKey::Variant(k.clone()),
            |v| Object::Variant(v.clone()),
        );
        walk(
            &mut c,
            &mut old.groups,
            &now.groups,
            |k| ObjectKey::Group(k.clone()),
            |v| Object::Group(v.clone()),
        );
        walk(
            &mut c,
            &mut old.investigations,
            &now.investigations,
            |k| ObjectKey::Investigation(k.clone()),
            |v| Object::Investigation(v.clone()),
        );
        walk(
            &mut c,
            &mut old.agents,
            &now.agents,
            |k| ObjectKey::Agent(k.clone()),
            |v| Object::Agent(v.clone()),
        );
        walk(
            &mut c,
            &mut old.person_stops,
            &now.person_stops,
            |k| ObjectKey::PersonStop(k.clone()),
            |v| Object::PersonStop(*v),
        );
        walk(
            &mut c,
            &mut old.folders,
            &now.folders,
            |k| ObjectKey::Folder(k.clone()),
            |v| Object::Folder(v.clone()),
        );
        walk(
            &mut c,
            &mut old.decisions,
            &now.decisions,
            |k| ObjectKey::Decision(*k),
            |v| Object::Decision(v.clone()),
        );
        walk(
            &mut c,
            &mut old.rules,
            &now.rules,
            |k| ObjectKey::Rule(*k),
            |v| Object::Rule(v.clone()),
        );
        walk(
            &mut c,
            &mut old.experiments,
            &now.experiments,
            |k| ObjectKey::Experiment(*k),
            |v| Object::Experiment(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.settings,
            &now.settings,
            |k| ObjectKey::Setting(k.clone()),
            |v| Object::Setting(v.clone()),
        );
        walk(
            &mut c,
            &mut old.setting_revisions,
            &now.setting_revisions,
            |k| ObjectKey::SettingRevision(k.clone()),
            |v| Object::SettingRevision(*v),
        );
        walk(
            &mut c,
            &mut old.mirror_revisions,
            &now.mirror_revisions,
            |k| ObjectKey::MirrorRevision(k.clone()),
            |v| Object::MirrorRevision(*v),
        );
        walk(
            &mut c,
            &mut old.writes,
            &now.writes,
            |k| ObjectKey::Write(k.clone()),
            |v| Object::Write(v.clone()),
        );
        walk(
            &mut c,
            &mut old.notes,
            &now.notes,
            |k| ObjectKey::Note(k.clone()),
            |v| Object::Note(v.clone()),
        );
        walk(
            &mut c,
            &mut old.workflows,
            &now.workflows,
            |k| ObjectKey::Workflow(k.clone()),
            |v| Object::Workflow(v.clone()),
        );
        walk(
            &mut c,
            &mut old.steps,
            &now.steps,
            |(i, n)| ObjectKey::Step(i.clone(), *n),
            |v| Object::Step(v.clone()),
        );
        walk(
            &mut c,
            &mut old.client_leases,
            &now.client_leases,
            |(p, kind, key)| ObjectKey::Lease(p.clone(), kind.clone(), key.clone()),
            |v| Object::Lease(v.clone()),
        );
        walk(
            &mut c,
            &mut old.case_projects,
            &now.case_projects,
            |p| ObjectKey::CaseProject(p.clone()),
            |v| Object::CaseProject(v.clone()),
        );
        walk(
            &mut c,
            &mut old.cases,
            &now.cases,
            |(p, k)| ObjectKey::Case(p.clone(), k.clone()),
            |v| Object::Case(v.clone()),
        );
        walk(
            &mut c,
            &mut old.analyses,
            &now.analyses,
            |k| ObjectKey::Analysis(k.clone()),
            |v| Object::Analysis(v.clone()),
        );
        walk(
            &mut c,
            &mut old.offerings,
            &now.offerings,
            |k| ObjectKey::Offering(*k),
            |v| Object::Offering(Box::new(v.clone())),
        );
        walk(
            &mut c,
            &mut old.falls,
            &now.falls,
            |k| ObjectKey::Fall(k.clone()),
            |v| Object::Fall(v.clone()),
        );
        single(
            &mut c,
            ObjectKey::Trends,
            &mut old.trends,
            &now.trends,
            |t| Object::Trends(t.map(Box::new)),
        );
        c
    }
}

/// Reports a single value under `key` when it differs from its copy, and
/// brings the copy up to date.
fn single<V: Clone + PartialEq>(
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
fn walk<K: Ord + Clone, V: Clone + PartialEq>(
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

/// Reports the plan and rounds a store kept back for a done issue as removed
/// once the issue is no longer held out, as after a reopen, which cleared
/// them: all but those the issue has gained since, which [`issues`] put.
fn held_out(c: &mut Changes, old: &mut World, now: &World) {
    let ended: Vec<(IssueId, HeldOut)> = old
        .held_out
        .iter()
        .filter(|(id, _)| !now.held_out.contains_key(*id))
        .map(|(id, h)| (id.clone(), *h))
        .collect();
    for (id, h) in ended {
        let issue = now.issues.get(&id);
        if h.plan && issue.is_none_or(|i| i.plan.is_none()) {
            c.removed.insert(ObjectKey::Plan(id.clone()));
        }
        let has = issue.map_or(0, |i| i.reviews.len());
        for n in has..h.rounds {
            c.removed.insert(ObjectKey::Round(id.clone(), n));
        }
        old.held_out.remove(&id);
    }
}

/// Reports each issue that changed at the grain a store keeps it: the issue
/// with its time when either changed, its plan when that changed, and each
/// round that changed, came or went.
fn issues(c: &mut Changes, old: &mut World, now: &World) {
    for (id, issue) in &now.issues {
        let at = now.updated.at(id);
        let revision = now.updated.revision(id);
        let unchanged = old.updated.at(id) == at && old.updated.revision(id) == revision;
        let was = old.issues.get(id);
        if was == Some(issue) && unchanged {
            continue;
        }
        let empty = Issue {
            plan: None,
            reviews: Vec::new(),
            ..issue.clone()
        };
        let before = was.unwrap_or(&empty);
        if was.is_none() || bare(before) != bare(issue) || !unchanged {
            c.put.insert(
                ObjectKey::Issue(id.clone()),
                Object::Issue {
                    issue: bare(issue),
                    updated: at,
                    revision,
                },
            );
        }
        if before.plan != issue.plan {
            match &issue.plan {
                Some(plan) => {
                    c.put
                        .insert(ObjectKey::Plan(id.clone()), Object::Plan(plan.clone()));
                }
                None => {
                    c.removed.insert(ObjectKey::Plan(id.clone()));
                }
            }
        }
        for n in 0..before.reviews.len().max(issue.reviews.len()) {
            match (before.reviews.get(n), issue.reviews.get(n)) {
                (a, Some(b)) if a != Some(b) => {
                    c.put
                        .insert(ObjectKey::Round(id.clone(), n), Object::Round(b.clone()));
                }
                (Some(_), None) => {
                    c.removed.insert(ObjectKey::Round(id.clone(), n));
                }
                _ => {}
            }
        }
        old.issues.insert(id.clone(), issue.clone());
        old.updated.set_at(id, at);
        old.updated.set_revision(id, revision);
    }
    if old.issues.len() == now.issues.len() {
        return;
    }
    let gone: Vec<IssueId> = old
        .issues
        .keys()
        .filter(|k| !now.issues.contains_key(*k))
        .cloned()
        .collect();
    for id in gone {
        if let Some(was) = old.issues.remove(&id) {
            c.removed.insert(ObjectKey::Issue(id.clone()));
            if was.plan.is_some() {
                c.removed.insert(ObjectKey::Plan(id.clone()));
            }
            for n in 0..was.reviews.len() {
                c.removed.insert(ObjectKey::Round(id.clone(), n));
            }
        }
        old.updated.set_at(&id, None);
        old.updated.set_revision(&id, 0);
    }
}
